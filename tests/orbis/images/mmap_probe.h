/* Local FreeBSD kinfo_vmentry prefix, also used by boundaries.c. No Sony ABI
 * structures: this observes the resulting live map through sysctl(202). */
#include "sce_test.h"
#define PAGE16 0x4000UL
#define MAP_FIXED 0x10
#define MAP_SHARED 1
#define MAP_EXCL 0x4000
#define GUARD_TYPE 9
#define NOCORE_FLAG 4
#define GROWSDOWN_FLAG 0x20

struct map_info { u64 start, end; int type, prot, flags; };
static union { u64 align; char bytes[128 * 1400]; } map_buffer;
static int fails;

static void check(int ok, const char *name)
{
    out(ok ? "ok   " : "FAIL "); out(name); out("\n");
    if (!ok) fails++;
}

static i64 mm_offset(u64 addr, u64 len, int prot, int flags, i64 offset, int *f)
{
    return sc6(NR_MMAP, addr, len, prot, flags, -1, offset, f);
}

static i64 mm(u64 addr, u64 len, int prot, int flags, int *f)
{
    return mm_offset(addr, len, prot, flags, 0, f);
}

static void unmap(u64 addr, u64 len)
{
    int f;
    sc6(NR_MUNMAP, addr, len, 0, 0, 0, 0, &f);
    if (f) fails++;
}

static int map_info(u64 addr, u64 len, struct map_info *found)
{
    int mib[4] = {1, 14, 32, 0}, f, matches = 0;
    u64 size = sizeof map_buffer, off = 0;
    mib[3] = sc6(20, 0, 0, 0, 0, 0, 0, &f);
    if (f) return 0;
    sc6(202, (i64)mib, 4, (i64)map_buffer.bytes, (i64)&size, 0, 0, &f);
    if (f || size > sizeof map_buffer) return 0;
    while (off < size) {
        char *p = map_buffer.bytes + off;
        if (size - off < 64) return 0;
        int stride = *(int *)p;
        if (stride < 64 || (stride & 7) || (u64)stride > size - off) return 0;
        u64 start = *(u64 *)(p + 8), end = *(u64 *)(p + 16);
        if (start <= addr && addr < end && len <= end - addr) {
            *found = (struct map_info){start, end, *(int *)(p + 4),
                                      *(int *)(p + 56) & 7, *(int *)(p + 44)};
            matches++;
        }
        off += stride;
    }
    return matches == 1;
}

static int mapping(u64 addr, u64 len, int prot, int guard, int flags)
{
    struct map_info e;
    return map_info(addr, len, &e) && e.prot == prot &&
           (e.type == GUARD_TYPE) == guard && e.flags == flags;
}
