/* op-gf6.14: raw Sony bits, observed through native kern.proc.vmmap.
 * Run with ASLR disabled for the exact-free-hint check. No Sony libraries. */
#include "mmap_probe.h"

static int ordinary(int prot, int bits, int expected_flags, u64 alignment)
{
    int f;
    i64 a = mm(0, PAGE16, prot, MAP_ANON | bits, &f);
    if (f) return 0;
    int ok = ((u64)a & (alignment - 1)) == 0 &&
             mapping(a, PAGE16, prot & 7, 0, expected_flags);
    unmap(a, PAGE16);
    return ok;
}

/* RLIMIT_AS is checked before vm_map_fixed deletes anything. Use the native
 * kern.proc.rlimit sysctl (194/195 are unimplemented for Orbis), lower only
 * our soft limit, and restore it before inspecting the surviving mapping. */
static int fixed_rlimit_failure(void)
{
    struct { u64 cur, max; } saved, limited;
    int mib[5] = {1, 14, 37, 0, 10}, f, failed, restored;
    u64 size = sizeof saved;
    i64 r, a = mm(0, PAGE16, 0x33, MAP_ANON | 0x2000, &f);
    if (f) return 0;
    ((volatile char *)a)[0] = 0x35;
    mib[3] = sc6(20, 0, 0, 0, 0, 0, 0, &f);
    if (f) { unmap(a, PAGE16); return 0; }
    sc6(202, (i64)mib, 5, (i64)&saved, (i64)&size, 0, 0, &f);
    if (f || size != sizeof saved) { unmap(a, PAGE16); return 0; }
    limited = saved;
    limited.cur = 0;
    sc6(202, (i64)mib, 5, 0, 0, (i64)&limited, sizeof limited, &f);
    if (f) { unmap(a, PAGE16); return 0; }
    r = mm(a, PAGE16, 1, MAP_ANON | MAP_FIXED, &failed);
    sc6(202, (i64)mib, 5, 0, 0, (i64)&saved, sizeof saved, &f);
    restored = !f;
    int ok = restored && failed && r == ENOMEM && mapping(a, PAGE16, 3, 0, 0);
    if (ok) ok = ((volatile char *)a)[0] == 0x35;
    unmap(a, PAGE16);
    return ok;
}

int main(long *ap)
{
    int f, ok;
    i64 a, b, r;
    struct map_info e;
    (void)ap;
    check(ordinary(1, MAP_PRIVATE, 0, PAGE16), "Sony PROT_READ and MAP_PRIVATE: kinfo r--");
    check(ordinary(2, MAP_PRIVATE, 0, PAGE16), "Sony PROT_WRITE: kinfo -w-");
    check(ordinary(4, MAP_PRIVATE, 0, PAGE16), "Sony PROT_EXEC: kinfo --x");
    check(ordinary(3, MAP_SHARED, 0, PAGE16), "Sony MAP_SHARED: kinfo ordinary RW mapping");
    check(ordinary(3, 0, 0, PAGE16), "Sony MAP_ANON defaults to private: kinfo ordinary RW mapping");
    check(ordinary(3 | 0x10, 0, 0, PAGE16), "Sony GPU_READ: kinfo CPU RW without extra CPU protection");
    check(ordinary(3 | 0x20, 0, 0, PAGE16), "Sony GPU_WRITE: kinfo CPU RW without extra CPU protection");
    check(ordinary(3 | 0x30, 0, 0, PAGE16), "Sony GPU_RW: kinfo CPU RW without extra CPU protection");
    check(ordinary(3, 0x80, 0, PAGE16), "Sony NO_OVERWRITE without FIXED: ordinary kinfo mapping");
    check(ordinary(3, 0x200, 0, PAGE16), "Sony BSD HASSEMAPHORE: ordinary kinfo mapping (ASSUMED)");
    a = mm(0, PAGE16, 3, 0x400, &f);
    check(!f && mapping(a, PAGE16, 3, 0, 0), "Sony STACK alone: one plain RW mapping without GROWS_DOWN");
    if (!f) unmap(a, PAGE16);
    check(ordinary(3, 0x800, 0, PAGE16), "Sony BSD NOSYNC: ordinary kinfo mapping (ASSUMED)");
    check(ordinary(3, 0x20000, NOCORE_FLAG, PAGE16), "Sony BSD NOCORE: kinfo NOCOREDUMP (ASSUMED)");
    check(ordinary(3, 0x40000, 0, PAGE16), "Sony BSD PREFAULT_READ: ordinary kinfo mapping (ASSUMED)");
    a = mm(0, PAGE16, 3, 0x81000, &f);
    check(!f && (u64)a + PAGE16 <= 0x80000000UL &&
          mapping(a, PAGE16, 3, 0, 0), "Sony BSD 32BIT: kinfo mapping below 2 GiB (ASSUMED)");
    if (!f) unmap(a, PAGE16);
    check(ordinary(3, 0x200000, 0, PAGE16), "Sony bit 0x200000: ordinary kinfo mapping");
    check(ordinary(3, 0x400000, 0, PAGE16), "Sony bit 0x400000: ordinary kinfo mapping");
    check(ordinary(3, 20 << 24, 0, 1UL << 20), "Sony ALIGNED(20): kinfo range starts on 1 MiB");
    check(ordinary(3, 1 << 24, 0, PAGE16), "Sony ALIGNED_SUPER small mapping: still 16 KiB aligned");

    a = mm(0x880000000UL, 0x1000000, 3, 0x3000, &f);
    ok = !f;
    if (ok) {
        ((volatile char *)a)[0] = 0x35;
        ((volatile char *)a)[0xffffff] = 0x5a;
        ok = a == 0x880000000UL && mapping(a, 0x1000000, 3, 0, 0);
        b = mm(a, PAGE16, 3, 0x3000, &f);
        ok = ok && !f && b != a && ((u64)b & (PAGE16 - 1)) == 0 &&
             mapping(b, PAGE16, 3, 0, 0) && ((volatile char *)a)[0] == 0x35;
        if (!f) unmap(b, PAGE16);
        unmap(a, 0x1000000);
    }
    check(ok, "Sony MAP_SYSTEM libc heap: writable at free hint; occupied hint relocates without replacing");
    a = mm(0x880000001UL, 1, 3, 0x3000, &f);
    check(!f && a == 0x880004000UL && mapping(a, PAGE16, 3, 0, 0),
          "Sony MAP_SYSTEM unaligned hint: rounds to 16 KiB and maps a whole page");
    if (!f) unmap(a, PAGE16);

    a = mm(0, PAGE16, 3, MAP_ANON, &f);
    ok = !f;
    if (ok) {
        ((volatile char *)a)[0] = 0x35;
        r = mm(a, PAGE16, 1, MAP_ANON | MAP_FIXED | 0x80, &f);
        ok = f && r == ENOMEM && mapping(a, PAGE16, 3, 0, 0) &&
             ((volatile char *)a)[0] == 0x35;
        r = mm(a, PAGE16, 1, MAP_ANON | MAP_FIXED | MAP_EXCL, &f);
        ok = ok && f && r == ENOMEM;
        r = mm(a, PAGE16, 1, MAP_ANON | MAP_FIXED, &f);
        ok = ok && !f && r == a && mapping(a, PAGE16, 1, 0, 0);
        unmap(a, PAGE16);
    }
    check(ok, "Sony FIXED and NO_OVERWRITE: ENOMEM preserves old map; FIXED alone replaces (BSD EXCL retained)");
    check(fixed_rlimit_failure(), "Sony FIXED RLIMIT_AS failure before deletion preserves old map and contents");

    a = mm(0, 1, 0, 0x101 | (20 << 24), &f);
    ok = !f;
    if (ok) {
        ok = ((u64)a & ((1UL << 20) - 1)) == 0 && mapping(a, PAGE16, 0, 1, 3);
        r = mm(a, PAGE16, 3, MAP_ANON | MAP_FIXED | 0x80, &f);
        ok = ok && f && r == ENOMEM && mapping(a, PAGE16, 0, 1, 3);
        r = mm(a, PAGE16, 3, MAP_ANON | MAP_FIXED, &f);
        ok = ok && !f && r == a && mapping(a, PAGE16, 3, 0, 0);
        r = mm(a, PAGE16, 0, MAP_FIXED | 0x100, &f); /* libkernel stack guard form */
        ok = ok && !f && r == a && mapping(a, PAGE16, 0, 1, 3);
        unmap(a, PAGE16);
    }
    check(ok, "Sony RESERVE: kinfo GUARD with no CPU protection; excludes overlap and supports FIXED stack guard");
    r = mm(0, PAGE16, 3, 0x1100, &f);
    check(f && r == EINVAL, "Sony RESERVE rejects nonzero CPU protection");
    ok = 1;
    for (u64 offset = 1; offset <= PAGE16; offset <<= 1) {
        r = mm_offset(0, 1, 0, 0x100, offset, &f);
        ok = ok && f && r == EINVAL;
        if (!f) unmap(r, 1);
    }
    r = mm_offset(0, 1, 0, 0x100, PAGE16 - 1, &f);
    ok = ok && f && r == EINVAL;
    if (!f) unmap(r, 1);
    r = mm_offset(0, 1, 0, 0x100, -1, &f);
    ok = ok && f && r == EINVAL;
    if (!f) unmap(r, 1);
    check(ok, "Sony RESERVE rejects original nonzero offsets before 16 KiB rounding");
    a = mm(0, PAGE16, 3, MAP_ANON | 0x2000, &f);
    ok = !f;
    if (ok) {
        ((volatile char *)a)[0] = 0x35;
        r = mm_offset(a + 1, 1, 0, MAP_FIXED | 0x100, 1, &f);
        ok = f && r == EINVAL && mapping(a, PAGE16, 3, 0, 0);
        if (ok) ok = ((volatile char *)a)[0] == 0x35;
        r = mm(a + 1, 1, 0, MAP_FIXED | 0x100, &f);
        ok = ok && f && r == EINVAL && mapping(a, PAGE16, 3, 0, 0);
        unmap(a, PAGE16);
    }
    check(ok, "Sony FIXED RESERVE rejects unaligned address with matching or zero offset and preserves old map");
    r = mm(0, PAGE16, 3, 0x500, &f);
    check(f && r == EINVAL, "Sony RESERVE rejects STACK before stack normalization");
    r = sc6(NR_MMAP, 0, PAGE16, 0, 0x100, 0, 0, &f);
    check(f && r == EINVAL, "Sony RESERVE rejects fd other than -1");
    r = mm(0, PAGE16, 0, 0x20100, &f);
    check(f && r == EINVAL, "Sony RESERVE rejects flags outside native GUARD preconditions");
    r = mm(0, PAGE16, 3, MAP_ANON | 0x800000, &f);
    check(f && r == EINVAL, "Sony unknown flag bit 0x800000: EINVAL");
    r = mm(0, PAGE16, 3 | 0x40, MAP_ANON, &f);
    check(f && r == EINVAL, "Sony unknown protection bit 0x40: EINVAL");
    r = mm(0, PAGE16, 3, MAP_ANON | MAP_PRIVATE | MAP_SHARED, &f);
    check(f && r == EINVAL, "Sony SHARED plus PRIVATE: EINVAL");
    /* Snapshot oracle itself must reject a hole, not mistake a failed sysctl for success. */
    check(!map_info(~0UL - PAGE16, 1, &e), "mmap kinfo oracle rejects absent range");
    return fails;
}
