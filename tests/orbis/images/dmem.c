/* Slice 1: raw Orbis init/carve path. No Sony library or binary inputs. */
#include "memory_expect.h"
#define PAGE16 0x4000UL
#define CARVE (128UL<<20)
#define SIZE 0x4008800aUL
#define ALLOC 0xc0288001UL
#define ALLOC_MAIN 0xc0288011UL
#define ALLOC_MINIAPP 0xc0288010UL
#define PROTECT 0xc018800fUL
#define RELEASE 0x80108002UL
#define CHECKED_RELEASE 0x80108015UL
#define GET_TYPE 0xc0208004UL
#define AVAILABLE 0xc0208016UL
struct allocation { u64 start, end, len, align; unsigned type, pad; };
struct available { u64 start, end, align, size; };
struct release { u64 start, len; };
struct get_type { u64 token, start, end; unsigned type, pad; };
struct protect { u64 start, len; int pid; unsigned prot; };
static int fails;
static void check(int ok, const char *name)
{
    out(ok ? "ok   " : "FAIL "); out(name); out("\n");
    if (!ok) fails++;
}
static i64 ioctl(i64 fd, u64 cmd, void *p, int *f)
{
    return sc6(54, fd, cmd, (i64)p, 0, 0, 0, f);
}
static i64 map(i64 fd, u64 len, u64 token, int *f)
{
    return sc6(477, 0, len, 3, 1 | (21<<24), fd, token, f);
}
static void closefd(i64 fd)
{
    int f;
    sc6(6, fd, 0, 0, 0, 0, 0, &f);
}
static void unmap(i64 va, u64 len)
{
    int f;
    sc6(73, va, len, 0, 0, 0, 0, &f);
    if (f) fails++;
}
/* Native parent coordinates two independently exec'd Orbis processes through
 * pipes at fd 0/1. Both keep mappings until both have verified their bytes. */
static int isolate(int id)
{
    int f;
    struct dmem_selection selected;
    i64 fd = dmem_select(&selected, &f), va;
    if (f) return 1;
    const u64 capacity = selected.capacity;
    char ready = 'R', go;
    struct allocation a = {0, capacity, CARVE, 1UL<<21, 0, 0};
    ioctl(fd, ALLOC, &a, &f);
    if (f || (a.start & (PAGE16-1)) != 0) return 2;
    va = map(fd, CARVE, a.start, &f);
    if (f || ((volatile char *)va)[0] != 0) return 3;
    ((volatile char *)va)[0] = id;
    sc6(4, 1, (i64)&ready, 1, 0, 0, 0, &f);
    if (f) return 4;
    sc6(3, 0, (i64)&go, 1, 0, 0, 0, &f);
    if (f || ((volatile char *)va)[0] != id) return 5;
    sc6(4, 1, (i64)&ready, 1, 0, 0, 0, &f);
    sc6(3, 0, (i64)&go, 1, 0, 0, 0, &f);
    return f ? 6 : 0; /* deliberately leave domain/map to exit */
}
int main(long *ap)
{
    int f, ok, failed;
    i64 r, units[3], fd, va, alias;
    struct dmem_selection selected;
    u64 size;
    struct allocation a;
    struct available av;
    struct release rel;
    char **argv = (char **)(ap+1);
    if (ap[0] > 1 && argv[1][0] == 'i') return isolate(argv[1][1]);
    int system = ap[0] == 2 && argv[1][0] == 's';
    if (ap[0] != 1 && !system) return 1;
    const struct memory_expectation *expected = &memory_expected[system];
    r = sc6(586, -1, 0, 0, 0, 0, 0, &f);
    check(!f && r == expected->unit, "586 query selects the profile direct pool");
    r = sc6(586, 0, 0, 0, 0, 0, 0, &f);
    check(f && r == 1, "586 set returns EPERM (ASSUMED)");
    int closed_ok = 1;
    for (int i=0; i<3; i++) {
        units[i] = dmem_open_unit(i, &f);
        if (f) return 1;
        size = ~0UL;
        r = ioctl(units[i], SIZE, &size, &f);
        int denied = expected->closed_errno[i];
        check(denied ? f && r == denied && size == ~0UL :
              !f && size == expected->capacity[i],
              "raw init opens all three units and checks profile capacities and canaries");
        if (denied) {
            struct allocation untouched = {0, PAGE16, PAGE16, PAGE16, 3, 0xa5a5a5a5};
            struct available untouched_av = {0, PAGE16, PAGE16, ~0UL};
            r = ioctl(units[i], ALLOC, &untouched, &f);
            closed_ok &= f && r == denied && untouched.start == 0 &&
                untouched.end == PAGE16 && untouched.len == PAGE16 &&
                untouched.align == PAGE16 && untouched.type == 3 && untouched.pad == 0xa5a5a5a5;
            r = ioctl(units[i], AVAILABLE, &untouched_av, &f);
            closed_ok &= f && r == denied && untouched_av.start == 0 &&
                untouched_av.end == PAGE16 && untouched_av.align == PAGE16 && untouched_av.size == ~0UL;
            r = map(units[i], PAGE16, 0, &f);
            closed_ok &= f && r == denied;
            if (!f) unmap(r, PAGE16);
        }
    }
    check(closed_ok, "closed profile units deny allocate available and mmap without output changes");
    for (int i=0; i<3; i++) closefd(units[i]);
    fd = dmem_select(&selected, &f);
    if (f) return 1;
    const u64 capacity = selected.capacity;
    a = (struct allocation){0, capacity, CARVE, 1UL<<21, 0, 0xffffffff};
    av = (struct available){0, capacity, 1UL<<21, 0};
    /* READ libkernel 11.00 +0x1941d..0x1943a: addr,len,type,prot,flags,offset.
     * ASSUMED zero length follows 477 EINVAL in either profile. */
    r = sc6(628, 0, 0, -1, 3, 0, 0, &f);
    check(f && r == expected->map_direct2_errno, "raw 628 rejects zero length and process survives");
    /* MEASURED t4_dmem_alias 24-93: every mode succeeds without effect. */
    ok = 1;
    for (int mode=0; mode<=4; mode++) {
        r = sc6(643, mode, 0, 0, 0, 0, 0, &f);
        ok &= !f && r==0;
    }
    check(ok, "643 aliasing modes accept 0 through 4 without effect");
    /* MEASURED s02_dmem D5 hole; ASSUMED partial coverage is atomic. */
    rel = (struct release){0, PAGE16};
    r = ioctl(fd, CHECKED_RELEASE, &rel, &f);
    check(f && r==2, "checked release hole returns ENOENT");
    r = ioctl(fd, RELEASE, &rel, &f);
    check(!f && r==0, "ordinary release hole succeeds without changes");
    struct allocation checked = {0, capacity, PAGE16, 0, 3, 0};
    ioctl(fd, ALLOC, &checked, &f);
    if (f) return 1;
    /* MEASURED t4_dmem_alloc 242/289/344: an occupied exact interval
     * returns ENOMEM through 54 without touching any output or guard. */
    struct { u64 pre; struct available av; u64 post; } empty =
        {17, {checked.start, checked.start+PAGE16, PAGE16, ~0UL}, 19};
    r = ioctl(fd, AVAILABLE, &empty.av, &f);
    check(f && r==12 && empty.pre==17 && empty.post==19 &&
          empty.av.start==checked.start && empty.av.end==checked.start+PAGE16 &&
          empty.av.align==PAGE16 && empty.av.size==~0UL,
          "empty Available returns ENOMEM with untouched output and guards");
    /* ASSUMED 628 shares the selected direct unit and DIRECT query metadata. */
    va = sc6(628, 0, PAGE16, 2, 3, 21UL << 24, checked.start, &f);
    ok = !f && (va & ((1UL << 21)-1)) == 0;
    if (!f) {
        ((volatile unsigned *)va)[0] = 0x628;
        alias = map(fd, PAGE16, checked.start, &f);
        ok &= !f;
        if (!f) {
            ok &= ((volatile unsigned *)alias)[0] == 0x628;
            unmap(alias, PAGE16);
        }
        struct { u64 start, end, offset; unsigned prot, mtype; unsigned char rest[40]; } query = {0};
        sc6(572, va, 0, (i64)&query, sizeof(query), 0, 0, &f);
        ok &= !f && query.offset == checked.start && query.mtype == 2;
        unmap(va, PAGE16);
    }
    check(ok, "628 selected direct mapping aliases 477 and reports the direct token");
    rel = (struct release){checked.start, 2*PAGE16};
    r = ioctl(fd, CHECKED_RELEASE, &rel, &f);
    ok = f && r==2;
    struct get_type ty = {.token=checked.start};
    ioctl(fd, GET_TYPE, &ty, &f);
    check(ok && !f && ty.start==checked.start && ty.end==checked.start+PAGE16 && ty.type==3,
          "checked release partial hole returns ENOENT without releasing");
    rel.len = PAGE16;
    ioctl(fd, CHECKED_RELEASE, &rel, &f);
    ok = !f;
    r = ioctl(fd, GET_TYPE, &ty, &f);
    check(ok && f && r==2, "checked release covered range succeeds then GetType ENOENT");
    r = ioctl(fd, RELEASE, &rel, &f);
    ok = !f && r==0;
    r = ioctl(fd, GET_TYPE, &ty, &f);
    check(ok && f && r==2, "ordinary repeated release succeeds and leaves token absent");
    /* Exercise the real 54 INOUT transport: copyin can read this page but
     * result delivery must fail without committing any of the full pool. */
    va = sc6(477, 0, PAGE16, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON,
             -1, 0, &f);
    check(!f, "allocation argument page maps writable");
    if (f) return 1;
    *(struct allocation *)va = (struct allocation){0, capacity, capacity, 0, 0, 0};
    sc6(74, va, PAGE16, PROT_READ, 0, 0, 0, &f);
    check(!f, "allocation argument page becomes read-only");
    if (f) return 1;
    ok = 1;
    failed = 0;
    for (int i=0; i<3; i++) {
        r = ioctl(fd, ALLOC, (void *)va, &f);
        ok = ok && f && r == 14; /* EFAULT */
        av = (struct available){0, capacity, 0, 0};
        ioctl(fd, AVAILABLE, &av, &f);
        failed = failed || f || av.start != 0 || av.size != capacity;
    }
    check(ok, "read-only allocation argument returns EFAULT on every ioctl");
    check(!failed, "failed allocation delivery preserves full direct capacity");
    unmap(va, PAGE16);
    av = (struct available){0, capacity, 1UL<<21, 0};
    ioctl(fd, AVAILABLE, &av, &f);
    check(!f && av.start == 0 && av.size == capacity,
          "new image starts with a fresh full direct domain");
    ioctl(fd, ALLOC, &a, &f);
    check(!f && a.start < capacity && CARVE <= capacity-a.start &&
          (a.start & ((1UL<<21)-1)) == 0 && a.pad == 0,
          "direct 128 MiB type zero allocation at 2 MiB alignment");
    if (f) return 1;
    va = map(fd, CARVE, a.start, &f);
    check(!f && !(va & ((1UL<<21)-1)), "477 direct carve maps SHARED at 2 MiB alignment");
    if (f) return 1;
    ok = 1;
    for (u64 i=0; i<PAGE16; i++) {
        volatile unsigned char *p = (void *)va;
        ok = ok && p[i] == 0 && p[CARVE-PAGE16+i] == 0;
        p[i] = (unsigned char)(i+1);
        p[CARVE-PAGE16+i] = (unsigned char)(i+7);
    }
    check(ok, "direct first and last 16 KiB are zero then writable");
    alias = map(fd, CARVE, a.start, &f);
    if (f) return 1;
    ok = 1;
    for (u64 i=0; i<PAGE16; i++) {
        volatile unsigned char *p = (void *)alias;
        ok = ok && p[i] == (unsigned char)(i+1) &&
             p[CARVE-PAGE16+i] == (unsigned char)(i+7);
    }
    ((volatile char *)alias)[17] = 92;
    check(ok && ((volatile char *)va)[17] == 92, "shared direct aliases are coherent both ways");
    closefd(fd);
    check(((volatile char *)alias)[17] == 92 && ((volatile char *)va)[17] == 92,
          "closing direct fd preserves live mappings and allocation");
    fd = dmem_open_unit(selected.unit, &f);
    if (f) return 1;
    unmap(va, CARVE);
    unmap(alias, CARVE);
    av = (struct available){0, capacity, 0, 0};
    ioctl(fd, AVAILABLE, &av, &f);
    check(!f && av.start == CARVE && av.size == capacity-CARVE,
          "73 unmap keeps the direct allocation occupied");
    rel = (struct release){a.start, CARVE};
    ioctl(fd, RELEASE, &rel, &f);
    av = (struct available){0, capacity, 0, 0};
    failed = f;
    ioctl(fd, AVAILABLE, &av, &f);
    check(!failed && !f && av.size == capacity, "unmap then release returns direct capacity");
    /* READ NPXS21003 +5c70: allocate 24 MiB, protect the first 16 KiB,
     * then map it. Same bounded domain and rollback transport as ALLOC. */
    a = (struct allocation){0, 0, 24UL<<20, PAGE16, 0, 0xffffffff};
    ioctl(fd, ALLOC_MAIN, &a, &f);
    check(!f && a.pad == 0 && a.end == 0 && !(a.start & (PAGE16-1)),
          "AV Capture main direct allocation returns a real owned range");
    if (f) return 1;
    struct protect prot = {a.start, PAGE16, 0, 0x11};
    ioctl(fd, PROTECT, &prot, &f);
    check(!f, "AV Capture main range accepts its device protection");
    if (f) return 1;
    va = sc6(477, 0, a.len, 3, 1, fd, a.start, &f);
    check(!f, "AV Capture main range maps through the direct device");
    if (f) return 1;
    ((volatile char *)va)[0] = 37;
    check(((volatile char *)va)[0] == 37, "main allocation has writable backing");
    unmap(va, a.len);
    rel = (struct release){a.start, a.len};
    ioctl(fd, RELEASE, &rel, &f);
    failed = f;
    av = (struct available){0, capacity, 0, 0};
    ioctl(fd, AVAILABLE, &av, &f);
    check(!failed && !f && av.size == capacity,
          "main allocation release restores the original capacity");
    av = (struct available){0x8000, 0x10000, PAGE16, 0};
    ioctl(fd, AVAILABLE, &av, &f);
    check(!f && av.start == 0x8000 && av.size == 0x8000,
          "bounded Available returns token coordinates");
    if (f || av.size != 0x8000) return 1;
    a = (struct allocation){av.start, av.start+av.size, av.size, PAGE16, 3, 0xffffffff};
    ioctl(fd, ALLOC_MINIAPP, &a, &f);
    check(!f && a.start == av.start && a.pad == 0,
          "MiniApp allocates the exact advertised token interval");
    if (f) return 1;
    va = map(fd, a.len, a.start, &f);
    check(!f, "bounded MiniApp token maps its backing offset");
    if (f) return 1;
    ((volatile char *)va)[0] = 41;
    check(((volatile char *)va)[0] == 41, "MiniApp backing is writable");
    unmap(va, a.len);
    rel = (struct release){a.start, a.len};
    ioctl(fd, CHECKED_RELEASE, &rel, &f);
    check(!f, "bounded MiniApp allocation accepts CheckedRelease");
    r = ioctl(fd, 0x2000807f, &size, &f);
    check(f && r == 25, "unknown direct ioctl returns ENOTTY");
    /* run.py launches each lifetime from the native shell. Leave the domain
     * and live pages to exit; the next invocation must start fresh. Orbis
     * exec/fork (including slot 59) remains outside this slice. */
    a = (struct allocation){0, capacity, CARVE, 1UL<<21, 0, 0};
    ioctl(fd, ALLOC, &a, &f);
    if (f) return 1;
    va = map(fd, CARVE, a.start, &f);
    if (f) return 1;
    ((volatile char *)va)[0] = 99;
    check(((volatile char *)va)[0] == 99,
          "direct allocation and live bytes left for process exit");
    return fails;
}
