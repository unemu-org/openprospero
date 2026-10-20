/* stable/15: 588 is kcmp. Ignore SIGSYS for kernels where it is absent. */
#include "sce_test.h"
struct sigact { u64 handler; int flags; unsigned int mask[4]; };
static int fails;
static void check(int ok, const char *name)
{
    out(ok ? "ok   " : "FAIL "); out(name); out("\n");
    if (!ok) fails++;
}
int main(long *ap)
{
    struct sigact sa = { 1, 0, {0, 0, 0, 0} };
    int f, ok;
    i64 pid, r;
    (void)ap;
    sc6(416, 12, (i64)&sa, 0, 0, 0, 0, &f);
    if (f) return 1;
    pid = sc6(20, 0, 0, 0, 0, 0, 0, &f);
    if (f) return 1;
    /* Invalid kcmp type; interpreted as an Orbis name pointer this is EFAULT. */
    r = sc6(588, pid, pid, -1, 0, 0, 0, &f);
    ok = f && (r == EINVAL || r == ENOSYS);
    check(ok, "native 588 retains kcmp EINVAL or ENOSYS, never Orbis mname");
    return fails;
}
