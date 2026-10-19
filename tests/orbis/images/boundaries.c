/* op-s98.14: no two mappings of a Sony process share a 16 KiB page, so widening munmap and
 * mprotect to whole 16 KiB pages (kernel/sys/compat/sce/sce_vm.c) can only touch the mapping
 * the process named. Reads its own map (kern.proc.vmmap), prints it, then checks:
 *   - every mapping starts on a 16 KiB boundary and no two share a 16 KiB page, with a MAP_STACK
 *     region mapped; the main stack is one fixed 2 MiB entry with a 16 KiB guard below it,
 *     whatever RLIMIT_STACK the process inherited;
 *   - munmap or mprotect of 4 KiB next to another mapping changes exactly the named mapping's
 *     16 KiB page and nothing else: the MAP_STACK region's second 4 KiB, the stack's top 4 KiB
 *     below the shared page, the stack's lowest 4 KiB above its guard, and an mprotect that runs
 *     past the top of user space (clamped to the map, as FreeBSD does);
 *   - munmap and mprotect whose widened range wraps, and munmap past the top of user space, fail
 *     EINVAL and change nothing.
 * Every "unchanged" compares two complete snapshots of the map; a failed snapshot fails the check.
 * Also: two small MAP_ALIGNED_SUPER mappings land on separate 16 KiB pages, and MAP_STACK|MAP_ANON
 * with an offset fails EINVAL (FreeBSD's order).
 * Run as `sh -c 'ulimit -s 200 && ulimit -d 4100 && exec ./boundaries $$ 200'` (and with 8192):
 * argv[1] is the process's own pid (getpid, 20, is not in the Orbis table yet), argv[2] the
 * RLIMIT_STACK it inherited in KiB, for the AT_USRSTACKLIM check. RLIMIT_DATA 4100 KiB puts
 * kern_mmap's placement hint on a 4 KiB step.
 * One "ok"/"FAIL" line per check; the exit status is the number of failures. */
#include "sce_test.h"

#define PAGE16 0x4000UL
#define NR_SYSCTL 202
#define AT_TIMEKEEP 22
#define AT_USRSTACKBASE 35
#define AT_USRSTACKLIM 36
#define MAP_STACK 0x0400
#define MAP_SHARED 0x0001
#define MAP_ALIGNED_SUPER (1 << 24)          /* MAP_ALIGNED(1) */
#define MAXENT 64
#define SIZE_MAX_ (~0UL)
#define GROW 0x2f800UL                      /* 190 KiB: past the first 128 KiB of stack */
#define MSLEN 0x20000UL                     /* the MAP_STACK region */

struct ent {
    u64 start, end;
    int prot;                               /* KVME_PROT_* (bits 0-2) and KVME_MAX_PROT_* */
    int flags;                              /* KVME_FLAG_* */
    int type;                               /* KVME_TYPE_* */
};

#define KVME_TYPE_GUARD 9                   /* MAP_CREATE_GUARD entries (sys/sys/user.h) */

#define KVME_FLAG_GROWS_DOWN 0x20
#define SCE_MAIN_STACK 0x200000UL

#define PROT(x) ((x).prot & 7)
#define HELPER static __attribute__((unused))

static int fails, pid;
static char buf[MAXENT * 1400];
static struct ent before[MAXENT], after[MAXENT];

HELPER void check(int ok, const char *what)
{
    out(ok ? "ok   " : "FAIL ");
    out(what);
    out("\n");
    if (!ok)
        fails++;
}

HELPER void hex(u64 v)
{
    char s[19];
    int i;
    s[0] = '0';
    s[1] = 'x';
    for (i = 0; i < 16; i++)
        s[2 + i] = "0123456789abcdef"[(v >> (60 - 4 * i)) & 0xf];
    s[18] = 0;
    out(s);
}

HELPER u64 down16(u64 x) { return x & ~(PAGE16 - 1); }
HELPER u64 up16(u64 x) { return (x + PAGE16 - 1) & ~(PAGE16 - 1); }

/* The process's map: kinfo_vmentry records (sys/sys/user.h: kve_structsize at 0, kve_start at 8,
 * kve_type at 4, kve_end at 16, kve_flags at 44, kve_protection at 56), packed. -1 when the sysctl fails or the map does not fit. */
HELPER int vmmap(struct ent *e)
{
    int mib[4], f, n = 0;
    u64 len = sizeof buf, off = 0;

    mib[0] = 1;                             /* CTL_KERN */
    mib[1] = 14;                            /* KERN_PROC */
    mib[2] = 32;                            /* KERN_PROC_VMMAP */
    mib[3] = pid;
    sc6(NR_SYSCTL, (i64)mib, 4, (i64)buf, (i64)&len, 0, 0, &f);
    if (f || pid == 0)
        return -1;
    while (off < len) {
        int size = *(int *)(buf + off);
        if (size < 64 || off + (u64)size > len || n == MAXENT)
            return -1;
        e[n].start = *(u64 *)(buf + off + 8);
        e[n].end = *(u64 *)(buf + off + 16);
        e[n].prot = *(int *)(buf + off + 56);
        e[n].flags = *(int *)(buf + off + 44);
        e[n].type = *(int *)(buf + off + 4);
        n++;
        off += (u64)size;
    }
    return n > 0 ? n : -1;
}

HELPER void dump(const char *tag, const struct ent *e, int n)
{
    int i;
    for (i = 0; i < n; i++) {
        out(tag);
        hex(e[i].start);
        out(" ");
        hex(e[i].end);
        out(PROT(e[i]) == 0 ? " ---\n" : PROT(e[i]) == 1 ? " r--\n" : PROT(e[i]) == 3 ? " rw-\n" :
            PROT(e[i]) == 5 ? " r-x\n" : PROT(e[i]) == 7 ? " rwx\n" : " ???\n");
    }
}

HELPER int find(const struct ent *e, int n, u64 addr)
{
    int i;
    for (i = 0; i < n; i++)
        if (e[i].start <= addr && addr < e[i].end)
            return i;
    return -1;
}

/* An entry [start, end) with protection `prot` and like's flags; and like's type when `typed`.
 * The named mapping's own parts are compared untyped: clipping an untouched anonymous entry gives
 * it a VM object, so its kve_type goes from NONE to SWAP without anything being changed. */
HELPER int has(const struct ent *e, int n, u64 start, u64 end, int prot, const struct ent *like,
               int typed)
{
    int i;
    for (i = 0; i < n; i++)
        if (e[i].start == start && e[i].end == end && e[i].prot == prot &&
            e[i].flags == like->flags && (!typed || e[i].type == like->type))
            return 1;
    return 0;
}

HELPER int same(const struct ent *a, int na, const struct ent *b, int nb)
{
    int i;
    if (na <= 0 || nb <= 0 || na != nb)
        return 0;
    for (i = 0; i < na; i++)
        if (a[i].start != b[i].start || a[i].end != b[i].end || a[i].prot != b[i].prot ||
            a[i].flags != b[i].flags || a[i].type != b[i].type)
            return 0;
    return 1;
}

/*
 * munmap (prot < 0) or mprotect (prot >= 0) of [named, named + len). Passes when:
 *   - before, the only mapping in the widened 16 KiB pages [lo, hi) is the one holding `named`;
 *   - the call returns 0;
 *   - after, the part of that mapping inside [lo, hi), clamped to the mapping, is gone (munmap)
 *     or has the new protection (mprotect), its parts outside [lo, hi) are as they were, and
 *     every other mapping is as it was.
 * A no-op, or a call that touches a neighbour, fails.
 */
HELPER void neighbour(u64 named, u64 len, int prot, const char *what)
{
    struct ent x;
    u64 lo = down16(named), hi = up16(named + len), s, t;
    int nb, na, i, x_i, ok, expect, f;
    i64 r;

    nb = vmmap(before);
    x_i = nb > 0 ? find(before, nb, named) : -1;
    ok = x_i >= 0;
    for (i = 0; ok && i < nb; i++)
        if (i != x_i && before[i].start < hi && lo < before[i].end)
            ok = 0;                         /* another mapping in the widened page */
    if (x_i < 0) {
        check(0, what);
        return;
    }
    x = before[x_i];
    r = sc6(prot < 0 ? NR_MUNMAP : NR_MPROTECT, (i64)named, (i64)len, prot < 0 ? 0 : prot, 0, 0,
            0, &f);
    na = vmmap(after);
    out(prot < 0 ? "  munmap(" : "  mprotect(");
    hex(named);
    out(", ");
    hex(len);
    out(f ? ") errno " : ") returned ");
    hex((u64)r);
    out("\n");
    ok = ok && !f && r == 0 && na > 0;
    s = x.start > lo ? x.start : lo;        /* the part of x inside [lo, hi) */
    t = x.end < hi ? x.end : hi;
    expect = nb - 1 + (x.start < s) + (t < x.end) + (prot >= 0);
    ok = ok && na == expect;
    if (prot >= 0)
        ok = ok && has(after, na, s, t, (x.prot & ~7) | prot, &x, 0);
    else
        for (i = 0; ok && i < na; i++)
            if (after[i].start < t && s < after[i].end)
                ok = 0;
    if (x.start < s)
        ok = ok && has(after, na, x.start, s, x.prot, &x, 0);
    if (t < x.end)
        ok = ok && has(after, na, t, x.end, x.prot, &x, 0);
    for (i = 0; ok && i < nb; i++)
        if (i != x_i && !has(after, na, before[i].start, before[i].end, before[i].prot, &before[i], 1))
            ok = 0;
    if (!ok)
        dump("  map after ", after, na);
    check(ok, what);
}

/* A range that must fail EINVAL and leave the map as it was. */
HELPER void bad_range(int nr, u64 addr, u64 len, const char *what)
{
    int f, nb, na;
    i64 r;
    nb = vmmap(before);
    r = sc6(nr, (i64)addr, (i64)len, PROT_READ, 0, 0, 0, &f);
    na = vmmap(after);
    out(nr == NR_MUNMAP ? "  munmap(" : "  mprotect(");
    hex(addr);
    out(", ");
    hex(len);
    out(f ? ") errno " : ") returned ");
    hex((u64)r);
    out("\n");
    check(f && r == EINVAL && same(before, nb, after, na), what);
}

#ifndef NATIVE
int main(long *ap)
{
    long argc = ap[0];
    long *p = ap + 1 + argc + 1;            /* envp */
    struct ent e[MAXENT], shp, st, gd;
    u64 timekeep = 0, top = 0, stacklim = ~0UL, inherited = 0, want;
    int n, i, j, ok, f, fa, nb, na;
    i64 ms, sa, sb, r;
    const char *d;

    if (argc >= 2)
        for (d = (const char *)ap[2]; *d >= '0' && *d <= '9'; d++)
            pid = pid * 10 + (*d - '0');
    if (argc >= 3)                          /* the RLIMIT_STACK this process inherited, KiB */
        for (d = (const char *)ap[3]; *d >= '0' && *d <= '9'; d++)
            inherited = inherited * 10 + (u64)(*d - '0');
    while (*p)
        p++;
    for (p++; p[0] != 0; p += 2) {          /* auxv */
        if (p[0] == AT_TIMEKEEP)
            timekeep = (u64)p[1];
        if (p[0] == AT_USRSTACKBASE)
            top = (u64)p[1];
        if (p[0] == AT_USRSTACKLIM)
            stacklim = (u64)p[1];
    }
    /* AT_USRSTACKLIM is the limit as the process reads it (orbis_fixlimit): min(inherited,
     * 2 MiB) rounded down to 16 KiB, not the raw inherited value. */
    want = inherited * 1024 > SCE_MAIN_STACK ? SCE_MAIN_STACK : (inherited * 1024) & ~(PAGE16 - 1);
    out("  AT_USRSTACKLIM ");
    hex(stacklim);
    out("\n");
    check(inherited != 0 && stacklim == want,
          "AT_USRSTACKLIM is the inherited RLIMIT_STACK as the Sony process sees it (<= 2 MiB, 16 KiB)");

    /* Map a MAP_STACK region the way libkernel maps a thread stack (flags 0x400 alone, fd -1: orbdata, libkernel 11.00 at 0xd71c). */
    /* The stack top must be known and sane: a missing AT_USRSTACKBASE fails, it is not skipped. */
    check(top != 0 && (top & (PAGE16 - 1)) == 0 && top > 0x40000000UL,
          "AT_USRSTACKBASE gives a 16 KiB-aligned stack top");
    if (top == 0 || top <= 0x40000000UL)
        return fails;
    ms = sc6(NR_MMAP, 0, (i64)MSLEN, PROT_READ | PROT_WRITE, MAP_STACK, -1, 0, &f);
    check(!f, "mmap(0x20000, RW, MAP_STACK, fd -1) succeeds");
    /* MAP_ALIGNED_SUPER of small shared anonymous mappings (an object, so no clustering): the
     * placement comes from the RLIMIT_DATA hint (run.py sets 4100 KiB), rounded to 4 KiB only. */
    sa = sc6(NR_MMAP, 0, 0x1000, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANON | MAP_ALIGNED_SUPER,
             -1, 0, &f);
    fa = f;
    sb = sc6(NR_MMAP, 0, 0x1000, PROT_READ, MAP_SHARED | MAP_ANON | MAP_ALIGNED_SUPER, -1, 0, &f);
    out("  MAP_ALIGNED_SUPER placements ");
    hex((u64)sa);
    out(" ");
    hex((u64)sb);
    out("\n");
    check(!fa && !f && (((u64)sa | (u64)sb) & (PAGE16 - 1)) == 0 &&
          ((u64)sa + PAGE16 <= (u64)sb || (u64)sb + PAGE16 <= (u64)sa),
          "two small MAP_SHARED|MAP_ANON|MAP_ALIGNED_SUPER mappings (RW, R) land on separate 16 KiB pages");
    /* FreeBSD's order: MAP_ANON with an offset fails before MAP_STACK clears the offset. */
    nb = vmmap(before);
    r = sc6(NR_MMAP, 0, PAGE16, PROT_READ | PROT_WRITE, MAP_STACK | MAP_ANON, -1, PAGE16, &f);
    na = vmmap(after);
    check(f && r == EINVAL && same(before, nb, after, na),
          "mmap(MAP_STACK|MAP_ANON, offset 0x4000) fails EINVAL, map unchanged");

    n = vmmap(e);
    check(n >= 6, "kern.proc.vmmap lists the mappings (image, MAP_STACK region, stack guard, stack, shared page)");
    dump("  map ", e, n);
    ok = n > 0;
    for (i = 0; i < n; i++)
        if ((e[i].start & (PAGE16 - 1)) != 0)
            ok = 0;
    check(ok, "every mapping starts on a 16 KiB boundary");
    ok = n > 0;
    for (i = 0; i + 1 < n; i++)
        if (up16(e[i].end) > e[i + 1].start)
            ok = 0;
    check(ok, "no two mappings share a 16 KiB page");

    /* The shared page holds the timekeep (AT_TIMEKEEP); the stack ends where it starts and the
     * stack's guard reservation lies directly below the stack. */
    i = n > 0 && timekeep ? find(e, n, timekeep) : -1;
    if (i < 2) {
        check(0, "the shared page (AT_TIMEKEEP) is found, with the stack and its guard below it");
        return fails;
    }
    shp = e[i];
    /* The stack: the contiguous rw- entries ending at the shared page (a grown stack is several);
     * st spans them, gd is the entry below. */
    j = i - 1;
    st = e[j];
    while (j > 1 && PROT(e[j - 1]) == 3 && e[j - 1].end == e[j].start)
        st.start = e[--j].start;
    gd = e[j - 1];
    check(PROT(shp) == 5 && st.end == shp.start && PROT(st) == 3 && gd.end == st.start &&
          PROT(gd) == 0, "the shared page (r-x), the stack (rw-, as on the PS4) below it, the guard below that");
    /* The main stack is fixed (imgact_sce.c, as measured on the PS4): one entry of exactly
     * 2 MiB ending at the stack top, not grow-down, and a 16 KiB guard right below it, whatever
     * RLIMIT_STACK the process inherited (run.py runs this under 200 KiB and 8 MiB). */
    check(i >= 2 && e[i - 1].start == top - SCE_MAIN_STACK && e[i - 1].end == top &&
          shp.start == top && (e[i - 1].flags & KVME_FLAG_GROWS_DOWN) == 0,
          "the main stack is one entry of exactly 2 MiB below the stack top, not grow-down");
    check(gd.start == st.start - PAGE16 && gd.end == st.start && PROT(gd) == 0 &&
          gd.type == KVME_TYPE_GUARD && (gd.flags & KVME_FLAG_GROWS_DOWN) == 0,
          "a 16 KiB guard entry (MAP_CREATE_GUARD, not just PROT_NONE) lies directly below the main stack");

    neighbour((u64)ms + 0x1000, 0x1000, -1,
              "munmap of the MAP_STACK region's second 4 KiB removes its first 16 KiB page and nothing else");
    /* rw- to rwx: a change the map shows, and one that leaves this test's own frames, argv and
     * auxv in the top page writable (R there would fault the test itself). */
    neighbour(shp.start - 0x1000, 0x1000, PROT_READ | PROT_WRITE | PROT_EXEC,
              "mprotect(rwx) of the stack's top 4 KiB changes the stack's top 16 KiB page and nothing else");
    sc6(NR_MPROTECT, (i64)(shp.start - 0x1000), 0x1000, PROT_READ | PROT_WRITE, 0, 0, 0, &f);
    check(!f, "...and the stack's top page goes back to rw-");
    neighbour(st.start, 0x1000, -1,
              "munmap of the stack's lowest 4 KiB removes its lowest 16 KiB page and nothing else");
    neighbour(shp.start + 0x10, 0x8000, PROT_READ,
              "mprotect from the shared page past the top of user space is clamped: only the shared page changes");
    sc6(NR_MPROTECT, (i64)shp.start, 0x1000, PROT_READ | PROT_EXEC, 0, 0, 0, &f);
    check(!f, "...and the shared page goes back to r-x");

    /* Ranges that wrap once widened, and munmap past the top (sce_page_range, kern_munmap,
     * kern_mprotect). */
    ms = sc6(NR_MMAP, 0, PAGE16, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0, &f);
    check(!f, "an anonymous 16 KiB mapping to aim at");
    bad_range(NR_MUNMAP, (u64)ms, SIZE_MAX_, "munmap(a, SIZE_MAX) fails EINVAL, map unchanged");
    bad_range(NR_MUNMAP, (u64)ms + 1, SIZE_MAX_ - 0x10,
              "munmap(a + 1, SIZE_MAX - 0x10) fails EINVAL, map unchanged");
    bad_range(NR_MUNMAP, (u64)ms, SIZE_MAX_ - 0x3fff - PAGE16,
              "munmap(a, a 16 KiB multiple whose end wraps) fails EINVAL, map unchanged");
    bad_range(NR_MUNMAP, shp.start + 0x10, 0x8000,
              "munmap past the top of user space fails EINVAL, map unchanged");
    bad_range(NR_MUNMAP, 0xffffffffffffe000UL, 0x1000,
              "munmap at the top of the 64-bit space (end wraps to 0) fails EINVAL, map unchanged");
    bad_range(NR_MPROTECT, (u64)ms, SIZE_MAX_, "mprotect(a, SIZE_MAX) fails EINVAL, map unchanged");
    bad_range(NR_MPROTECT, (u64)ms + 1, SIZE_MAX_ - 0x10,
              "mprotect(a + 1, SIZE_MAX - 0x10) fails EINVAL, map unchanged");
    bad_range(NR_MPROTECT, (u64)ms, SIZE_MAX_ - 0x3fff - PAGE16,
              "mprotect(a, a 16 KiB multiple whose end wraps) fails EINVAL, map unchanged");
    bad_range(NR_MPROTECT, 0xffffffffffffe000UL, 0x1000,
              "mprotect at the top of the 64-bit space (end wraps to 0) fails EINVAL, map unchanged");
    return fails;
}
#endif
