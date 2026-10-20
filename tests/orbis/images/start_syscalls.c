/* op-gf6.10: FreeBSD-numbered calls used by libkernel's start sequence.
 * Freestanding, raw calls only; no Sony code or library. The runner supplies
 * a regular stdin containing "start\n" and execs us with our PID as argv[1].
 * No signal delivery: sigreturn/ucontext and 454 remain undecided.
 */
#include "sce_test.h"

#define EBADF 9
#define EFAULT 14
#define ESRCH 3
#define SIGUSR1 30
#define SIG_BLOCK 1
#define SIG_SETMASK 3

#ifndef NATIVE
/* Keep these unavailable until the supervisor resolves their ABI. The
 * contract checker also refuses any live ENOSYS_PROBE_* number. */
#define ENOSYS_PROBE_SIGRETURN 417
#define ENOSYS_PROBE_GETCONTEXT 421
#define ENOSYS_PROBE_SETCONTEXT 422
#define ENOSYS_PROBE_SWAPCONTEXT 423
#define ENOSYS_PROBE_UMTX_OP 454
#endif

struct timespec { i64 sec, nsec; };
struct iovec { const void *base; u64 len; };
struct sigset { unsigned int bits[4]; };
struct sigaction { u64 handler; int flags; struct sigset mask; };
struct rtprio { unsigned short type, prio; };
struct thr_param {
    void (*entry)(void *);
    void *arg, *stack;
    u64 stack_size;
    void *tls;
    u64 tls_size;
    volatile i64 *child_tid, *parent_tid;
    int flags;
    struct rtprio *rtp;
    void *spare[3];
};
_Static_assert(sizeof(struct sigset) == 16, "sigset_t");
_Static_assert(sizeof(struct sigaction) == 32, "sigaction");
_Static_assert(__builtin_offsetof(struct sigaction, mask) == 12, "sa_mask");
_Static_assert(sizeof(struct thr_param) == 104, "thr_param");
_Static_assert(__builtin_offsetof(struct thr_param, rtp) == 72, "thr_param.rtp");

static int fails;
static unsigned char stack[32768] __attribute__((aligned(16384)));
static volatile i64 child_tid, parent_tid, done;
static int release_child, exit_returned;

/* FreeBSD test-harness oracle, not a Sony layout claim. 202 already forwards
 * this read-only MIB. stable/15 sys/sys/user.h: kinfo_file starts with three
 * ints (record size, type, fd); records are variable length. Host tests check
 * these offsets and KF_TYPE_SHM against the actual FreeBSD headers. */
static int fd_before[16384], fd_after[16384];

static int fd_snapshot(int pid, int *data, u64 *len)
{
    int mib[] = { 1, 14, 33, pid }; /* CTL_KERN, KERN_PROC, KERN_PROC_FILEDESC */
    int f;
    *len = sizeof(fd_before);
    i64 r = sc6(202, (i64)mib, 4, (i64)data, (i64)len, 0, 0, &f);
    if (f || r != 0 || *len == 0 || *len > sizeof(fd_before)) {
        *len = 0;
        return 0;
    }
    return 1;
}

static int fd_type(const int *data, u64 len, i64 fd)
{
    int type = -1; /* absent; -2 means malformed or duplicate */
    for (u64 off = 0; off < len;) {
        if (len - off < 3 * sizeof(int))
            return -2;
        const int *record = data + off / sizeof(int);
        int size = record[0];
        if (size < 3 * (int)sizeof(int) || (u64)size > len - off || size % sizeof(int))
            return -2;
        if (record[2] == fd) {
            if (type != -1 || record[1] < 0)
                return -2;
            type = record[1];
        }
        off += size;
    }
    return type;
}

static void check(int ok, const char *what)
{
    out(ok ? "ok   " : "FAIL ");
    out(what);
    out("\n");
    if (!ok)
        fails = 1;
}

static int equal(const char *a, const char *b, int n)
{
    for (int i = 0; i < n; i++)
        if (a[i] != b[i])
            return 0;
    return 1;
}

static void child(void *arg)
{
    int f;
    (void)arg;
    while (!__atomic_load_n(&release_child, __ATOMIC_ACQUIRE))
        sc6(331, 0, 0, 0, 0, 0, 0, &f);
    sc6(431, (i64)&done, 0, 0, 0, 0, 0, &f);
    /* Keep the TID alive if thr_exit returns, even after writing done=1.
     * The parent must observe ESRCH independently; _exit would race its check. */
    __atomic_store_n(&exit_returned, 1, __ATOMIC_RELEASE);
    for (;;)
        sc6(331, 0, 0, 0, 0, 0, 0, &f);
}

static int wait_for_exit(i64 tid)
{
    struct timespec pause = { 0, 1000000 };
    int f, terminated = 0;
    for (int i = 0; i < 2000; i++) {
        i64 r = sc6(433, tid, 0, 0, 0, 0, 0, &f);
        if (f && r == ESRCH) {
            terminated = 1;
            break;
        }
        if (f || r != 0 || __atomic_load_n(&exit_returned, __ATOMIC_ACQUIRE))
            break;
        r = sc6(240, (i64)&pause, 0, 0, 0, 0, 0, &f);
        if (f || r != 0)
            break;
    }
    return terminated && done == 1 && !__atomic_load_n(&exit_returned, __ATOMIC_ACQUIRE);
}

int main(long *ap)
{
    struct timespec ts = { 0, 0 };
    struct iovec iov[2] = { { "start: ", 7 }, { "writev\n", 7 } };
    struct sigset saved = { { 0 } }, mask = { { 1U << (SIGUSR1 - 1) } }, got = { { 0 } };
    struct sigaction sa = { .handler = 1 }, old = { 0 }, current = { 0 };
    struct rtprio rtp = { 0 };
    struct thr_param param = { .entry = child, .stack = stack, .stack_size = sizeof(stack),
                              .child_tid = &child_tid, .parent_tid = &parent_tid };
    u64 cpus[16] = { 0 }, any = 0, owner = 0, before_len = 0, after_len = 0;
    char buf[6] = { 0 };
    i64 r, tid = 0, expected_pid = 0, fd;
    int f, ok, i, created;

    if (ap[0] == 2)
        for (const char *p = (const char *)ap[2]; *p >= '0' && *p <= '9'; p++)
            expected_pid = expected_pid * 10 + *p - '0';
    r = sc6(20, 0, 0, 0, 0, 0, 0, &f);
    check(!f && r > 0 && r == expected_pid, "20 getpid matches the execing shell PID");

    r = sc6(3, 0, (i64)buf, sizeof(buf), 0, 0, 0, &f);
    ok = !f && r == sizeof(buf) && equal(buf, "start\n", sizeof(buf));
    r = sc6(3, -1, (i64)buf, sizeof(buf), 0, 0, 0, &f);
    check(ok && f && r == EBADF, "3 read returns input bytes and EBADF for a bad fd");
    r = sc6(478, 0, 0, 0, 0, 0, 0, &f);
    ok = !f && r == 0;
    r = sc6(3, 0, (i64)buf, sizeof(buf), 0, 0, 0, &f);
    ok &= !f && r == sizeof(buf) && equal(buf, "start\n", sizeof(buf));
    r = sc6(478, -1, 0, 0, 0, 0, 0, &f);
    check(ok && f && r == EBADF, "478 lseek rewinds a regular fd and rejects a bad fd");
    /* Isolated stderr is compared byte for byte by run.py (including newline). */
    r = sc6(121, 2, (i64)iov, 2, 0, 0, 0, &f);
    ok = !f && r == 14;
    r = sc6(121, -1, (i64)iov, 2, 0, 0, 0, &f);
    check(ok && f && r == EBADF, "121 writev writes both vectors and rejects a bad fd");

    r = sc6(240, (i64)&ts, 0, 0, 0, 0, 0, &f);
    ok = !f && r == 0;
    r = sc6(240, 0, 0, 0, 0, 0, 0, &f);
    check(ok && f && r == EFAULT, "240 nanosleep accepts zero time and rejects NULL");
    r = sc6(253, 0, 0, 0, 0, 0, 0, &f);
    check(!f && r == 0, "253 issetugid is zero for this ordinary executable");
    r = sc6(331, 0, 0, 0, 0, 0, 0, &f);
    check(!f && r == 0, "331 sched_yield succeeds");

    r = sc6(340, 99, 0, (i64)&saved, 0, 0, 0, &f);
    ok = !f && r == 0; /* S06 how=99 used a NULL set: native also succeeds. */
    r = sc6(340, SIG_BLOCK, (i64)&mask, 0, 0, 0, 0, &f);
    ok &= !f && r == 0;
    r = sc6(340, 99, 0, (i64)&got, 0, 0, 0, &f);
    ok &= !f && r == 0 && (got.bits[0] & mask.bits[0]) != 0;
    r = sc6(340, SIG_SETMASK, (i64)&saved, 0, 0, 0, 0, &f);
    ok &= !f && r == 0;
    r = sc6(340, 99, (i64)&mask, 0, 0, 0, 0, &f);
    check(ok && f && r == EINVAL, "340 sigprocmask sets and restores masks; how 99 needs a set to fail");

    r = sc6(416, SIGUSR1, (i64)&sa, (i64)&old, 0, 0, 0, &f);
    ok = !f && r == 0;
    r = sc6(416, SIGUSR1, 0, (i64)&current, 0, 0, 0, &f);
    ok &= !f && r == 0 && current.handler == 1;
    r = sc6(416, SIGUSR1, (i64)&old, 0, 0, 0, 0, &f);
    ok &= !f && r == 0;
    r = sc6(416, 0, 0, 0, 0, 0, 0, &f);
    ok &= f && r == EINVAL;
    r = sc6(416, 200, 0, 0, 0, 0, 0, &f);
    check(ok && f && r == EINVAL, "416 sigaction round trips SIG_IGN and rejects signals 0 and 200");

    r = sc6(432, (i64)&tid, 0, 0, 0, 0, 0, &f);
    ok = !f && r == 0 && tid > 0;
    r = sc6(432, 0, 0, 0, 0, 0, 0, &f);
    check(ok && f && r == EFAULT, "432 thr_self writes a positive TID and rejects NULL");
    r = sc6(433, tid, 0, 0, 0, 0, 0, &f);
    ok = !f && r == 0;
    r = sc6(433, -1, 0, 0, 0, 0, 0, &f);
#ifdef NATIVE
    check(ok && f && r == ESRCH, "native 433 thr_kill retains ESRCH with no other threads");
#else
    check(ok && !f && r == 0, "433 thr_kill finds self and accepts the measured minus-one probe");
#endif
    r = sc6(433, tid, 200, 0, 0, 0, 0, &f);
    check(f && r == EINVAL, "433 thr_kill preserves invalid-signal EINVAL");
    r = sc6(464, tid, (i64)"start-test", 0, 0, 0, 0, &f);
    ok = !f && r == 0;
    r = sc6(464, -1, (i64)"x", 0, 0, 0, 0, &f);
#ifdef NATIVE
    check(ok && f && r == ESRCH, "native 464 thr_set_name retains ESRCH for minus one");
#else
    check(ok && !f && r == 0, "464 thr_set_name names self and accepts the measured minus-one probe");
#endif
    r = sc6(464, tid, 1, 0, 0, 0, 0, &f);
    check(f && r == EFAULT, "464 thr_set_name preserves bad-pointer EFAULT");
    r = sc6(466, 0, 0, (i64)&rtp, 0, 0, 0, &f); /* RTP_LOOKUP, current thread */
    ok = !f && r == 0 && rtp.type == 3; /* RTP_PRIO_NORMAL */
    r = sc6(466, 99, 0, 0, 0, 0, 0, &f);
    check(ok && f && r == EINVAL, "466 rtprio_thread reads normal priority and rejects function 99");

    r = sc6(434, (i64)&owner, 0, 0, 0, 0, 0, &f);
    ok = !f && r == 0 && owner == (u64)tid;
    r = sc6(434, 0, 0, 0, 0, 0, 0, &f);
    check(ok && f && r == EFAULT, "434 COMPAT10 umtx_lock acquires the owner word and rejects NULL");
    r = sc6(435, (i64)&owner, 0, 0, 0, 0, 0, &f);
    ok = !f && r == 0 && owner == 0;
    r = sc6(435, 0, 0, 0, 0, 0, 0, &f);
    check(ok && f && r == EFAULT, "435 COMPAT10 umtx_unlock clears the owner word and rejects NULL");

    ok = fd_snapshot(expected_pid, fd_before, &before_len);
    r = sc6(482, 1, 2, 0600, 0, 0, 0, &f); /* SHM_ANON, O_RDWR */
    fd = r;
    created = !f && fd >= 3;
    ok &= created && fd_type(fd_before, before_len, fd) == -1;
    if (created) {
        ok &= fd_snapshot(expected_pid, fd_after, &after_len);
        ok &= fd_type(fd_after, after_len, fd) == 8; /* KF_TYPE_SHM */
        r = sc6(6, fd, 0, 0, 0, 0, 0, &f);
        ok &= !f && r == 0;
        r = sc6(6, fd, 0, 0, 0, 0, 0, &f);
        ok &= f && r == EBADF;
    }
    r = sc6(482, 0, 2, 0600, 0, 0, 0, &f);
    check(ok && f && r == EFAULT, "482 COMPAT12 shm_open creates a new shm descriptor, closes it and rejects NULL");
    r = sc6(487, 3, 1, -1, sizeof(cpus), (i64)cpus, 0, &f);
    ok = !f && r == 0; /* CPU_LEVEL_WHICH, CPU_WHICH_TID, self */
    for (i = 0; i < 16; i++)
        any |= cpus[i];
    r = sc6(487, 3, 1, -1, sizeof(cpus), 1, 0, &f);
    check(ok && any != 0 && f && r == EFAULT, "487 cpuset_getaffinity returns CPUs and rejects a bad mask pointer");

    r = sc6(455, 0, sizeof(param), 0, 0, 0, 0, &f);
    ok = f && r == EFAULT;
    r = sc6(455, (i64)&param, sizeof(param) + 1, 0, 0, 0, 0, &f);
    ok &= f && r == EINVAL;
    r = sc6(455, (i64)&param, sizeof(param), 0, 0, 0, 0, &f);
    created = !f && r == 0 && parent_tid > 0 && parent_tid == child_tid;
    if (created) {
        r = sc6(433, parent_tid, 0, 0, 0, 0, 0, &f);
        created = !f && r == 0; /* Must exist before it is released. */
    }
    check(ok && created,
          "455 thr_new starts a thread with matching TIDs and validates pointer and size");
    __atomic_store_n(&release_child, 1, __ATOMIC_RELEASE);
    check(created && wait_for_exit(parent_tid),
          "431 thr_exit writes completion and removes the child TID without returning");

#ifndef NATIVE
    static const int undecided[] = { ENOSYS_PROBE_SIGRETURN, ENOSYS_PROBE_GETCONTEXT,
                                   ENOSYS_PROBE_SETCONTEXT, ENOSYS_PROBE_SWAPCONTEXT,
                                   ENOSYS_PROBE_UMTX_OP };
    ok = 1;
    for (i = 0; i < 5; i++) {
        r = sc6(undecided[i], 0, 0, 0, 0, 0, 0, &f);
        ok &= f && r == ENOSYS;
    }
    check(ok, "undecided 417, 421-423 and 454 remain ENOSYS");
#endif
    return fails;
}
