/* S07: 16 KiB page semantics for a Sony process. One bit per failed check in the exit status.
 * The rules checked are FreeBSD's own at a 16 KiB page (kernel/sys/compat/sce/sce_vm.c); that the
 * console behaves the same is an assumption until tests/experiments/pages16k.c runs there. */
#include "sce_test.h"

#define PAGE16 0x4000UL
#define MAP_FIXED 0x0010
#define MAP_EXCL 0x00004000
#define AT_PAGESZ 6
#define AT_PAGESIZES 20
#define AT_PAGESIZESLEN 21
#define NR_SYSCTL 202

static int fails;

static void check(int bit, int ok, const char *what)
{
    out(ok ? "ok   " : "FAIL ");
    out(what);
    out("\n");
    if (!ok)
        fails |= 1 << bit;
}

static i64 mm(u64 addr, u64 len, int prot, int flags, int *f)
{
    return sc6(NR_MMAP, (i64)addr, (i64)len, prot, flags, -1, 0, f);
}

int main(long *ap)
{
    long argc = ap[0], i;
    long *p = ap + 1 + argc + 1;            /* envp */
    u64 pagesz = 0, *sizes = 0;
    int f, all_aligned = 1, val = 0;
    i64 r, a;
    u64 len;
    int mib[2] = { 6 /* CTL_HW */, 7 /* HW_PAGESIZE */ };

    while (*p)
        p++;
    for (p++; p[0] != 0; p += 2) {          /* auxv */
        if (p[0] == AT_PAGESZ)
            pagesz = (u64)p[1];
        if (p[0] == AT_PAGESIZES)
            sizes = (u64 *)p[1];
    }
    check(0, pagesz == PAGE16, "auxv AT_PAGESZ == 16384");
    check(1, sizes && sizes[0] == PAGE16, "auxv AT_PAGESIZES[0] == 16384");

    len = sizeof val;
    r = sc6(NR_SYSCTL, (i64)mib, 2, (i64)&val, (i64)&len, 0, 0, &f);
    check(2, !f && val == 16384 && len == 4, "sysctl hw.pagesize == 16384");

    for (i = 0; i < 8; i++) {
        a = mm(0, 0x1000 * (i + 1), PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, &f);
        if (f || ((u64)a & (PAGE16 - 1)) != 0)
            all_aligned = 0;
    }
    check(3, all_aligned, "8 x mmap without MAP_FIXED: every address 16 KiB aligned");

    a = mm(0, 0x1000, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, &f);
    ((volatile char *)a)[0x3fff] = 1;       /* the length rounds up to a 16 KiB page */
    check(4, !f, "mmap(0x1000) maps a whole 16 KiB page (byte 0x3fff writable)");

    r = mm((u64)a + 0x1000, 0x1000, PROT_READ, MAP_ANON | MAP_PRIVATE | MAP_FIXED, &f);
    check(5, f && r == EINVAL, "MAP_FIXED at 16 KiB + 0x1000 fails EINVAL");

    r = sc6(NR_MUNMAP, a + 0x1000, 0x1000, 0, 0, 0, 0, &f);
    check(6, !f && r == 0, "munmap of 4 KiB in the middle of a 16 KiB page succeeds");
    r = mm((u64)a, PAGE16, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE | MAP_FIXED | MAP_EXCL, &f);
    check(7, !f && r == a, "...and freed the whole 16 KiB page (MAP_FIXED|MAP_EXCL there succeeds)");

    r = sc6(NR_MPROTECT, a + 0x2000, 0x10, PROT_READ, 0, 0, 0, &f);
    check(8, !f && r == 0, "mprotect of 16 bytes inside a 16 KiB page succeeds");
    r = sc6(NR_MPROTECT, a, PAGE16, PROT_READ | PROT_WRITE, 0, 0, 0, &f);
    check(9, !f && r == 0, "mprotect back to RW");

    r = mm(0, 0, PROT_READ, MAP_ANON | MAP_PRIVATE, &f);
    check(10, f && r == EINVAL, "mmap of length 0 fails EINVAL");
    r = sc6(NR_MUNMAP, a, 0, 0, 0, 0, 0, &f);
    check(11, f && r == EINVAL, "munmap of length 0 fails EINVAL");
    r = mm(0, PAGE16, PROT_READ | PROT_WRITE, MAP_ANON, &f);
    check(12, !f && ((u64)r & (PAGE16 - 1)) == 0,
          "mmap(MAP_ANON, neither SHARED nor PRIVATE) succeeds (libkernel's flexible-memory form)");
    r = mm(0, PAGE16, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE | 0x2000, &f);
    check(13, !f && ((u64)r & (PAGE16 - 1)) == 0, "flag 0x2000 (Sony MAP_SYSTEM) maps ordinary aligned memory");
    /* Hardening (op-5xv.6): a buffer without a length is a 0-byte buffer (userland_sysctl). */
    r = sc6(NR_SYSCTL, (i64)mib, 2, (i64)&val, 0, 0, 0, &f);
    check(14, f && r == ENOMEM, "sysctl hw.pagesize with a buffer and no length fails ENOMEM");
    return fails;
}
