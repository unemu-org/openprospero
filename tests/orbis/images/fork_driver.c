/* Native parent isolates the stress test in its own process group and
 * sends SIGCONT repeatedly while the Orbis child forks with a sibling. */
#include "sce_test.h"
static i64 child_pid;
static void cleanup(int sig)
{
    int f;
    (void)sig;
    if (child_pid > 0) sc6(37, -child_pid, 9, 0, 0, 0, 0, &f);
    sys_exit(124);
}
int main(long *ap)
{
    struct action { u64 handler; int flags; unsigned mask[4]; } sa = {(u64)cleanup, 0, {0}};
    int f, status = -1, signals = 0;
    sc6(416, 15, (i64)&sa, 0, 0, 0, 0, &f);
    if (f) return 1;
    child_pid = sc6(2, 0, 0, 0, 0, 0, 0, &f);
    if (f) return 2;
    if (!child_pid) {
        /* argv[1]: the file whose existence ends the stress rounds. */
        char *args[] = {"fork_orbis", "stress", *ap > 1 ? ((char **)(ap + 1))[1] : 0, 0};
        char *env[] = {0};
        sc6(82, 0, 0, 0, 0, 0, 0, &f);
        if (f) return 3;
        sc6(59, (i64)"/root/orbis/fork_orbis", (i64)args, (i64)env, 0, 0, 0, &f);
        return 4;
    }
    for (;;) {
        i64 r = sc6(7, child_pid, (i64)&status, 1, 0, 0, 0, &f);
        if (f) { cleanup(0); }
        if (r == child_pid) break;
        sc6(37, -child_pid, 19, 0, 0, 0, 0, &f);
        if (!f) signals++;
        sc6(331, 0, 0, 0, 0, 0, 0, &f);
    }
    if (status || !signals) { out("FAIL fork group signal driver\n"); return 1; }
    out("ok   fork sibling stress completes during process group signals\n");
    return 0;
}
