/* op-gf6.15: raw Orbis 588; edge/error expectations are ASSUMED.
 * No query currently exposes stored names. Host adapter tests inspect names;
 * this guest tests return values and mapping lifetime without inventing 572.
 */
#include "sce_test.h"
#define PAGE16 0x4000UL
#define EFAULT 14
#define ENAMETOOLONG 63
static int fails;
static void check(int ok, const char *name)
{
    out(ok ? "ok   " : "FAIL "); out(name); out("\n");
    if (!ok) fails++;
}
static i64 name_range(u64 addr, u64 len, const char *name, int *f)
{
    return sc6(588, addr, len, (i64)name, 0, 0, 0, f);
}
int main(long *ap)
{
    int f, good;
    i64 a, r;
    char longest[32], toolong[33];
    (void)ap;
    a = sc6(NR_MMAP, 0x880000000UL, 0x1000000, 3, 0x3000, -1, 0, &f);
    check(!f && !(a & (PAGE16-1)), "mname libc-like 16 MiB SYSTEM heap mapping");
    if (f) return fails;
    r = name_range(a, 0x1000000, "SceLibcInternalHeap", &f);
    good = !f && r == 0;
    ((volatile char *)a)[0] = 42;
    ((volatile char *)a)[0xffffff] = 43;
    check(good && ((volatile char *)a)[0] == 42 && ((volatile char *)a)[0xffffff] == 43,
          "mname libc-like heap naming succeeds and preserves RW bytes");
    r = name_range(a+PAGE16+1, 1, "partial", &f);
    check(!f && r == 0, "mname partial range widens to a 16 KiB page (ASSUMED)");
    for (int i=0; i<31; i++) longest[i] = 'a';
    longest[31] = 0;
    for (int i=0; i<32; i++) toolong[i] = 'b';
    toolong[32] = 0;
    r = name_range(a, PAGE16, longest, &f);
    check(!f && r == 0, "mname 31-byte name plus NUL fits (ASSUMED)");
    r = name_range(a, PAGE16, toolong, &f);
    check(f && r == ENAMETOOLONG, "mname 32-byte name fails ENAMETOOLONG (ASSUMED)");
    r = name_range(a, PAGE16, (const char *)1, &f);
    check(f && r == EFAULT, "mname bad name pointer returns EFAULT");
    r = name_range(a, PAGE16, 0, &f);
    check(f && r == EFAULT, "mname NULL name returns EFAULT (ASSUMED)");
    r = name_range(a, PAGE16, "", &f);
    check(!f && r == 0, "mname empty name clears label (ASSUMED)");
    r = name_range(a, 0, "zero", &f);
    check(f && r == EINVAL, "mname zero length returns EINVAL (ASSUMED)");
    r = name_range(a+1, ~0UL, "overflow", &f);
    check(f && r == EINVAL, "mname rounded range overflow returns EINVAL (ASSUMED)");
    sc6(NR_MUNMAP, a+PAGE16, PAGE16, 0, 0, 0, 0, &f);
    check(!f, "mname partial munmap succeeds");
    r = name_range(a+PAGE16, PAGE16, "hole", &f);
    check(f && r == EINVAL, "mname unmapped range returns EINVAL (ASSUMED)");
    r = name_range(a, 3*PAGE16, "across hole", &f);
    check(f && r == EINVAL, "mname partially mapped range returns EINVAL (ASSUMED)");
    r = sc6(NR_MMAP, a+PAGE16, PAGE16, 3, MAP_ANON|MAP_PRIVATE|0x10, -1, 0, &f);
    check(!f && (u64)r == (u64)a+PAGE16, "mname remap of named then unmapped page succeeds");
    r = name_range(a+PAGE16, PAGE16, "fresh", &f);
    check(!f && r == 0, "mname replacement mapping accepts a fresh name");
    sc6(NR_MUNMAP, a, 0x1000000, 0, 0, 0, 0, &f);
    check(!f, "mname heap cleanup succeeds");
    r = name_range(a, PAGE16, "gone", &f);
    check(f && r == EINVAL, "mname heap range gone after munmap (stored-name cleanup host-tested)");
    return fails;
}
