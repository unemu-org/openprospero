/* op-gf6.5: a FreeBSD process keeps FreeBSD's 587 (timerfd_settime), has no 607 or 610
 * (beyond stable/15's table: SIGSYS, ignored here, then ENOSYS) and no machdep.idps. */
#include "sce_test.h"
#define EBADF 9
#define ENOENT 2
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
    static unsigned char buf[0x90];
    int f, meta[2] = {0, 3}, oid[24];
    u64 len = sizeof(oid);
    i64 r;
    (void)ap;
    sc6(416, 12, (i64)&sa, 0, 0, 0, 0, &f);
    if (f) return 1;
    /* timerfd_settime(fd 999, 0, zero itimerspec, NULL): valid times, no such descriptor. */
    r = sc6(587, 999, 0, (i64)buf, 0, 0, 0, &f);
    check(f && r == EBADF, "native 587 is timerfd_settime, never Orbis get_authinfo");
    r = sc6(607, (i64)"/", (i64)buf, 0, 0, 0, 0, &f);
    check(f && r == ENOSYS, "native 607 is not a syscall");
    r = sc6(610, 0, 0, 0, 0, 0, 0, &f);
    check(f && r == ENOSYS, "native 610 is not a syscall");
    r = sc6(202, (i64)meta, 2, (i64)oid, (i64)&len, (i64)"machdep.idps", 12, &f);
    check(f && r == ENOENT, "native sysctl has no machdep.idps");
    return fails;
}
