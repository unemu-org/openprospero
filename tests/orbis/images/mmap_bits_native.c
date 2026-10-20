/* The same number and bit retain native FreeBSD semantics. */
#include "mmap_probe.h"
int main(long *ap)
{
    int f, ok;
    i64 a, r;
    (void)ap;
    a = mm(0, PAGE16, 0, 0x2000, &f);
    ok = !f;
    if (ok) {
        ok = mapping(a, PAGE16, 0, 1, 3);
        r = mm(a, PAGE16, 3, MAP_ANON | MAP_PRIVATE | MAP_FIXED | MAP_EXCL, &f);
        ok = ok && f && r == ENOMEM && mapping(a, PAGE16, 0, 1, 3);
        unmap(a, PAGE16);
    }
    check(ok, "native FreeBSD 0x2000: kinfo GUARD reservation, overlap ENOMEM");
    r = mm(0, PAGE16, 3, 0x3000, &f);
    check(f && r == EINVAL, "native FreeBSD libc-shaped 0x3000 RW request still fails EINVAL");
    return fails;
}
