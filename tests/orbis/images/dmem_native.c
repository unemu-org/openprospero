/* Fresh native invocation after Orbis exit, driven by run.py.
 * Inherited-fd rejection is host-tested until Orbis exec exists (op-s98.9). */
#include "sce_test.h"
static int fails;
static void check(int ok, const char *name)
{
    out(ok ? "ok   " : "FAIL "); out(name); out("\n");
    if (!ok) fails++;
}
int main(long *ap)
{
    int f;
    i64 r;
    (void)ap;
    for (int i=0; i<3; i++) {
        char path[] = "/dev/dmem0";
        path[9] += i;
        r = sc6(5, (i64)path, 2, 0, 0, 0, 0, &f);
        check(f && r == 1, "native open of direct memory returns EPERM");
        if (!f) { sc6(6, r, 0, 0, 0, 0, 0, &f); return 1; }
    }
    return fails;
}
