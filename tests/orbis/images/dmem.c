/* Slice 1: raw Orbis init/carve path. No Sony library or binary inputs. */
#include "sce_test.h"
#define PAGE16 0x4000UL
#define CARVE (128UL<<20)
#define CAPACITY (768UL<<20)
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
static i64 open_unit(int unit, int *f)
{
    char path[] = "/dev/dmem0";
    path[9] += unit;
    return sc6(5, (i64)path, 2, 0, 0, 0, 0, f);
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
    i64 fd = open_unit(0, &f), va;
    char ready = 'R', go;
    struct allocation a = {0, CAPACITY, CARVE, 1UL<<21, 0, 0};
    if (f) return 1;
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
    i64 r, fd[3], va, alias;
    u64 size;
    struct allocation a = {0, CAPACITY, CARVE, 1UL<<21, 0, 0xffffffff};
    struct available av = {0, CAPACITY, 1UL<<21, 0};
    struct release rel;
    char **argv = (char **)(ap+1);
    if (ap[0] > 1 && argv[1][0] == 'i') return isolate(argv[1][1]);
    r = sc6(586, -1, 0, 0, 0, 0, 0, &f);
    check(!f && r == 0, "586 query selects direct pool zero");
    r = sc6(586, 0, 0, 0, 0, 0, 0, &f);
    check(f && r == 1, "586 set returns EPERM (ASSUMED)");
    for (int i=0; i<3; i++) {
        fd[i] = open_unit(i, &f);
        if (f) return 1;
        size = ~0UL;
        ioctl(fd[i], SIZE, &size, &f);
        check(!f && size == (i == 0 ? CAPACITY : 0),
              "raw init opens all three units and reads their capacity");
    }
    if (ap[0] != 1) return 1;
    /* ASSUMED policy A; MEASURED s02_dmem D4 aliases already work. */
    ok = 1;
    for (int mode=0; mode<=4; mode++) {
        r = sc6(643, mode, 0, 0, 0, 0, 0, &f);
        ok &= mode==0 || mode==3 ? f && r==22 : !f && r==0;
    }
    check(ok, "643 aliasing modes accept 1 2 4 and reject 0 3");
    /* MEASURED s02_dmem D5 hole; ASSUMED partial coverage is atomic. */
    rel = (struct release){0, PAGE16};
    r = ioctl(fd[0], CHECKED_RELEASE, &rel, &f);
    check(f && r==2, "checked release hole returns ENOENT");
    struct allocation checked = {0, CAPACITY, PAGE16, 0, 3, 0};
    ioctl(fd[0], ALLOC, &checked, &f);
    if (f) return 1;
    rel = (struct release){checked.start, 2*PAGE16};
    r = ioctl(fd[0], CHECKED_RELEASE, &rel, &f);
    ok = f && r==2;
    struct get_type ty = {.token=checked.start};
    ioctl(fd[0], GET_TYPE, &ty, &f);
    check(ok && !f && ty.start==checked.start && ty.end==checked.start+PAGE16 && ty.type==3,
          "checked release partial hole returns ENOENT without releasing");
    rel.len = PAGE16;
    ioctl(fd[0], CHECKED_RELEASE, &rel, &f);
    ok = !f;
    r = ioctl(fd[0], GET_TYPE, &ty, &f);
    check(ok && f && r==2, "checked release covered range succeeds then GetType ENOENT");
    /* Exercise the real 54 INOUT transport: copyin can read this page but
     * result delivery must fail without committing any of the full pool. */
    va = sc6(477, 0, PAGE16, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON,
             -1, 0, &f);
    check(!f, "allocation argument page maps writable");
    if (f) return 1;
    *(struct allocation *)va = (struct allocation){0, CAPACITY, CAPACITY, 0, 0, 0};
    sc6(74, va, PAGE16, PROT_READ, 0, 0, 0, &f);
    check(!f, "allocation argument page becomes read-only");
    if (f) return 1;
    ok = 1;
    failed = 0;
    for (int i=0; i<3; i++) {
        r = ioctl(fd[0], ALLOC, (void *)va, &f);
        ok = ok && f && r == 14; /* EFAULT */
        av = (struct available){0, CAPACITY, 0, 0};
        ioctl(fd[0], AVAILABLE, &av, &f);
        failed = failed || f || av.start != 0 || av.size != CAPACITY;
    }
    check(ok, "read-only allocation argument returns EFAULT on every ioctl");
    check(!failed, "failed allocation delivery preserves full direct capacity");
    unmap(va, PAGE16);
    av = (struct available){0, CAPACITY, 1UL<<21, 0};
    ioctl(fd[0], AVAILABLE, &av, &f);
    check(!f && av.start == 0 && av.size == CAPACITY,
          "new image starts with a fresh full direct domain");
    ioctl(fd[0], ALLOC, &a, &f);
    check(!f && (a.start & ((1UL<<21)-1)) == 0 && a.pad == 0,
          "direct 128 MiB type zero allocation at 2 MiB alignment");
    if (f) return 1;
    va = map(fd[0], CARVE, a.start, &f);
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
    alias = map(fd[0], CARVE, a.start, &f);
    if (f) return 1;
    ok = 1;
    for (u64 i=0; i<PAGE16; i++) {
        volatile unsigned char *p = (void *)alias;
        ok = ok && p[i] == (unsigned char)(i+1) &&
             p[CARVE-PAGE16+i] == (unsigned char)(i+7);
    }
    ((volatile char *)alias)[17] = 92;
    check(ok && ((volatile char *)va)[17] == 92, "shared direct aliases are coherent both ways");
    closefd(fd[0]);
    check(((volatile char *)alias)[17] == 92 && ((volatile char *)va)[17] == 92,
          "closing direct fd preserves live mappings and allocation");
    fd[0] = open_unit(0, &f);
    if (f) return 1;
    unmap(va, CARVE);
    unmap(alias, CARVE);
    av = (struct available){0, CAPACITY, 0, 0};
    ioctl(fd[0], AVAILABLE, &av, &f);
    check(!f && av.start == CARVE && av.size == CAPACITY-CARVE,
          "73 unmap keeps the direct allocation occupied");
    rel = (struct release){a.start, CARVE};
    ioctl(fd[0], RELEASE, &rel, &f);
    av = (struct available){0, CAPACITY, 0, 0};
    failed = f;
    ioctl(fd[0], AVAILABLE, &av, &f);
    check(!failed && !f && av.size == CAPACITY, "unmap then release returns direct capacity");
    /* READ NPXS21003 +5c70: allocate 24 MiB, protect the first 16 KiB,
     * then map it. Same bounded domain and rollback transport as ALLOC. */
    a = (struct allocation){0, 0, 24UL<<20, PAGE16, 0, 0xffffffff};
    ioctl(fd[0], ALLOC_MAIN, &a, &f);
    check(!f && a.pad == 0 && a.end == 0 && !(a.start & (PAGE16-1)),
          "AV Capture main direct allocation returns a real owned range");
    if (f) return 1;
    struct protect prot = {a.start, PAGE16, 0, 0x11};
    ioctl(fd[0], PROTECT, &prot, &f);
    check(!f, "AV Capture main range accepts its device protection");
    if (f) return 1;
    va = sc6(477, 0, a.len, 3, 1, fd[0], a.start, &f);
    check(!f, "AV Capture main range maps through the direct device");
    if (f) return 1;
    ((volatile char *)va)[0] = 37;
    check(((volatile char *)va)[0] == 37, "main allocation has writable backing");
    unmap(va, a.len);
    rel = (struct release){a.start, a.len};
    ioctl(fd[0], RELEASE, &rel, &f);
    failed = f;
    av = (struct available){0, CAPACITY, 0, 0};
    ioctl(fd[0], AVAILABLE, &av, &f);
    check(!failed && !f && av.size == CAPACITY,
          "main allocation release restores the original capacity");
    av = (struct available){0x8000, 0x10000, PAGE16, 0};
    ioctl(fd[0], AVAILABLE, &av, &f);
    check(!f && av.start == 0x8000 && av.size == 0x8000,
          "bounded Available returns token coordinates");
    if (f || av.size != 0x8000) return 1;
    a = (struct allocation){av.start, av.start+av.size, av.size, PAGE16, 3, 0xffffffff};
    ioctl(fd[0], ALLOC_MINIAPP, &a, &f);
    check(!f && a.start == av.start && a.pad == 0,
          "MiniApp allocates the exact advertised token interval");
    if (f) return 1;
    va = map(fd[0], a.len, a.start, &f);
    check(!f, "bounded MiniApp token maps its backing offset");
    if (f) return 1;
    ((volatile char *)va)[0] = 41;
    check(((volatile char *)va)[0] == 41, "MiniApp backing is writable");
    unmap(va, a.len);
    rel = (struct release){a.start, a.len};
    ioctl(fd[0], CHECKED_RELEASE, &rel, &f);
    check(!f, "bounded MiniApp allocation accepts CheckedRelease");
    r = ioctl(fd[0], 0x2000807f, &size, &f);
    check(f && r == 25, "unknown direct ioctl returns ENOTTY");
    /* run.py launches each lifetime from the native shell. Leave the domain
     * and live pages to exit; the next invocation must start fresh. Orbis
     * exec/fork (including slot 59) remains outside this slice. */
    a = (struct allocation){0, CAPACITY, CARVE, 1UL<<21, 0, 0};
    ioctl(fd[0], ALLOC, &a, &f);
    if (f) return 1;
    va = map(fd[0], CARVE, a.start, &f);
    if (f) return 1;
    ((volatile char *)va)[0] = 99;
    check(((volatile char *)va)[0] == 99,
          "direct allocation and live bytes left for process exit");
    return fails;
}
