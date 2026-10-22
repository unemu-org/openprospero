/* Own Orbis parent/child fixture. Run jailed, with a timeout (run.py).
 * 42 is the two-register pipe ABI; 542 is Sony evf_wait, never pipe2. */
#include "freebsd_test.h"

extern i64 fork_child(i64, i64, void *, int (*)(void *), void *);
static unsigned char child_stack[65536] __attribute__((aligned(16384)));
struct handover { int pid, reader, socket; };

static int pipe_pair(int pair[2])
{
    i64 nr = 42, second = 0;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=qm"(carry), "+d"(second)
                     : : "rcx", "r11", "r8", "r9", "r10", "memory", "cc");
    if (carry) return 0;
    pair[0] = nr; pair[1] = second;
    return 1;
}

static int wait_child(i64 pid, int expected)
{
    int status = -1;
    return pid > 0 && S(7, pid, &status, 0) == pid && !failed && status == expected;
}

static int handover_child(void *arg)
{
    struct handover *a = arg;
    char byte = 0;
    /* RFCFDG leaves even stdio absent. Install stdout first as fd 0. */
    if (!error(S(92, 0, 1, 0), 9)) return 10;
    if (!error(S(603, a->pid, -1, 0), 9)) return 9;
    if (S(603, a->pid, 1, 0) != 0 || failed) return 11;
    if (S(90, 0, 1, 0) != 1 || failed || S(90, 0, 2, 0) != 2 || failed) return 12;
    if (S(603, a->pid, a->reader, 0) != 3 || failed) return 13;
    if (S(603, a->pid, a->socket, 0) != 4 || failed) return 14;
    if (S(92, 3, 1, 0) != 0 || failed || S(92, 4, 1, 0) != 0 || failed) return 15;
    if (S(3, 3, &byte, 1) != 1 || failed || byte != 'P') return 16;
    if (S(3, 4, &byte, 1) != 1 || failed || byte != 'S') return 17;
    if (S(4, 4, "C", 1) != 1 || failed) return 18;
    /* The duplicate must survive exec even when the source had CLOEXEC. */
    char *argv[] = {"/root/orbis/rdup_native", "inherited", 0};
    S(59, argv[0], argv, 0);
    return 19;
}

static int denied_child(void *arg)
{
    struct handover *a = arg;
    if (!success(S(23, 65534, 0, 0))) return 20; /* setuid, no privileged source access */
    return error(S(603, a->pid, a->reader, 0), 1) ? 0 : 21;
}

int main(long *ap)
{
    (void)ap;
    int pair[2] = {-1, -1}, sockets[2] = {-1, -1};
    int self = S(20, 0, 0, 0);
    if (failed || !pipe_pair(pair) || !success(C(135, 1, 1, 0, sockets, 0, 0))) return 1;
    struct handover a = {self, pair[0], sockets[0]};
    int ready = S(92, pair[0], 2, 1) == 0 && !failed &&
        S(92, sockets[0], 2, 1) == 0 && !failed &&
        S(4, pair[1], "PE", 2) == 2 && !failed &&
        S(4, sockets[1], "S", 1) == 1 && !failed;
    check(ready, "rdup sources are a CLOEXEC pipe and local socket with queued data");
    if (!ready) return 1;
    i64 pid = fork_child(251, 0x1030, child_stack + sizeof(child_stack), handover_child, &a);
    check(wait_child(pid, 0), "603 rfork child pulls parent pipe and socket into its cleared table");
    char reply[2] = {0};
    /* MSG_DONTWAIT keeps a failed child from hanging this verification. */
    check(C(29, sockets[1], reply, 2, 0x80, 0, 0) == 2 && !failed && same(reply, "CE", 2),
          "603 socket replies flow from child before and after native exec");
    check(S(92, pair[0], 1, 0) == 1 && !failed && S(92, sockets[0], 1, 0) == 1 && !failed,
          "603 leaves the source descriptors and their CLOEXEC flags intact");
    i64 dup = S(603, self, pair[0], 0);
    check(success(dup) && dup >= 3 && dup != pair[0], "603 explicit self PID returns a new local descriptor");
    close_fd(dup);
    check(error(S(603, -1, pair[0], 0), 3) && error(S(603, 0, pair[0], 0), 3) &&
          error(S(603, 0x7fffffff, pair[0], 0), 3), "603 invalid PIDs fail ESRCH without TID lookup");
    check(error(S(603, self, -1, 0), 9) && error(S(603, self, 999999, 0), 9),
          "603 bad source descriptors fail EBADF");
    check(error(S(603, 1, 1, 0), 3), "603 cannot pull a descriptor from prison0 init");
    pid = fork_child(251, 0x1030, child_stack + sizeof(child_stack), denied_child, &a);
    check(wait_child(pid, 0), "603 different credentials in the same jail fail EPERM");
    /* A local fd limit failure must not consume the source or leak a slot. */
    struct { u64 soft, hard; } saved = {0}, limited;
    int got = success(S(194, 8, &saved, 0));
    limited = saved; limited.soft = 3;
    int limit_ok = got && success(S(195, 8, &limited, 0));
    int full = limit_ok && error(S(603, self, pair[0], 0), 24);
    int restored = got && success(S(195, 8, &saved, 0));
    dup = restored ? S(603, self, pair[0], 0) : -1;
    check(full && restored && success(dup), "603 descriptor exhaustion fails EMFILE and recovers after restoring the limit");
    int alive = success(dup) && S(4, pair[1], "R", 1) == 1 && !failed;
    close_fd(pair[0]); pair[0] = -1;
    close_fd(pair[1]); pair[1] = -1;
    char byte = 0;
    check(alive && S(3, dup, &byte, 1) == 1 && !failed && byte == 'R',
          "603 keeps the open file alive after the source descriptor closes");
    close_fd(dup);
    close_fd(pair[0]); close_fd(pair[1]); close_fd(sockets[0]); close_fd(sockets[1]);
    return failures;
}
