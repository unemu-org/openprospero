/* SPDX-License-Identifier: BSD-2-Clause
 * op-mol.47: black-box lifecycle observations, not retail expected results.
 * Read-only with respect to system state: only our newly forked child is
 * signalled or passed to 614/561/651/562. No files, devices, system processes,
 * self-suspension, pid-zero/group operations, identity changes or kernel reads.
 * An owned guard forks the target and kills it after ~15 seconds even if a
 * lifecycle call blocks. The guard retains the target (including its zombie)
 * until the controller is done or dead: the target PID cannot be reused while
 * the controller can still name it. Both children execute
 * raw syscalls only and _exit; neither returns into the payload loader.
 * No RFMEM/vfork: their stacks and executable mappings are independent.
 * Host identity is observed, never elevated. EPERM is an observation, not a
 * reason to bypass authorization. See docs/research/t2-process-suspend.md.
 *
 * ps4-abi table
 */
#include "ps4abi.h"

struct shared {
    unsigned heartbeat, done, expired;
    long target;
    int fork_errno, cleaned;
};
struct event {
    unsigned long ident;
    short filter;
    unsigned short flags;
    unsigned fflags;
    long data;
    void *udata;
};
struct interval { long sec, nsec; };
_Static_assert(sizeof(struct event) == 32, "Orbis kevent layout");

#ifndef T2_PROCESS_SUSPEND_TEST
static long raw6(long nr, long a, long b, long c, long d, long e, long f,
                 int *failed)
{
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    register long r9 __asm__("r9") = f;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
        : "+a"(nr), "=r"(carry), "+r"(r10), "+r"(r8), "+r"(r9)
        : "D"(a), "S"(b), "d"(c)
        : "rcx", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}
#endif

/* Bounded retries. Do not let an interrupt storm prevent the guard timeout. */
static int pause_tick(void)
{
    struct interval t = { 0, 10000000 }, remaining;
    int f;
    for (unsigned i = 0; i < 4; i++) {
        long rc = raw6(240, (long)&t, (long)&remaining, 0, 0, 0, 0, &f);
        if (!f) return 1;
        if (rc != 4) return 0;
        t = remaining;
    }
    return 0;
}

static void child_exit(void) __attribute__((noreturn));
static void child_exit(void)
{
    int f;
    raw6(1, 0, 0, 0, 0, 0, 0, &f);
    __builtin_trap();
}

static void target_loop(struct shared *s)
{
    for (unsigned i = 0; i < 2000; i++) {
        if (__atomic_load_n(&s->done, __ATOMIC_ACQUIRE)) break;
        __atomic_fetch_add(&s->heartbeat, 1, __ATOMIC_RELAXED);
        if (!pause_tick()) break;
    }
    child_exit();
}

static void guard_loop(struct shared *s, long controller)
{
    int f, status;
    unsigned blocked[4] = { ~0U, ~0U, ~0U, ~0U };
    struct { unsigned long handler; int flags; unsigned mask[4]; } action = { 0 };
    _Static_assert(sizeof(action) == 32, "Orbis sigaction layout");
    /* No inherited handler may reap our target or run the app's runtime in
     * a fork child. Reset SIGCHLD's SA_NOCLDWAIT/SIG_IGN disposition too. */
    raw6(340, 1, (long)blocked, 0, 0, 0, 0, &f);
    if (!f) raw6(416, 20, (long)&action, 0, 0, 0, 0, &f);
    if (f) {
        s->fork_errno = -2;
        __atomic_store_n(&s->target, -1, __ATOMIC_RELEASE);
        child_exit();
    }
    long target = raw6(2, 0, 0, 0, 0, 0, 0, &f);
    if (f || target < 0) {
        s->fork_errno = f ? (int)target : -1;
        __atomic_store_n(&s->target, -1, __ATOMIC_RELEASE);
        child_exit();
    }
    if (target == 0) target_loop(s);
    __atomic_store_n(&s->target, target, __ATOMIC_RELEASE);
    for (unsigned i = 0; i < 1500; i++) {
        if (__atomic_load_n(&s->done, __ATOMIC_ACQUIRE)) goto finish;
        if (!pause_tick()) break;
    }
    __atomic_store_n(&s->expired, 1, __ATOMIC_RELEASE);
finish:
    raw6(37, target, 9, 0, 0, 0, 0, &f);
    /* Keep the zombie pinned if the controller is still inside a syscall.
     * getppid checks parent death without signalling or looking up its PID. */
    while (!__atomic_load_n(&s->done, __ATOMIC_ACQUIRE)) {
        long parent = raw6(39, 0, 0, 0, 0, 0, 0, &f);
        if (!f && parent != controller) break;
        (void)pause_tick();
    }
    long rc = raw6(7, target, (long)&status, 0, 0, 0, 0, &f);
    __atomic_store_n(&s->cleaned, !f && rc == target, __ATOMIC_RELEASE);
    child_exit();
}

static long observe_call(const char *stage, long nr, long target, int *failed)
{
    long rc = raw6(nr, target, 0, 0, 0, 0, 0, failed);
    ps4abi_record("suspend", "%s nr %ld pid %ld rc %ld carry %d",
                  stage, nr, target, rc, *failed);
    return rc;
}

static int sample(const char *stage, struct shared *s, long queue)
{
    unsigned before = __atomic_load_n(&s->heartbeat, __ATOMIC_RELAXED);
    unsigned slept = 0;
    for (unsigned i = 0; i < 30; i++) slept += pause_tick();
    unsigned after = __atomic_load_n(&s->heartbeat, __ATOMIC_RELAXED);
    unsigned expired = __atomic_load_n(&s->expired, __ATOMIC_ACQUIRE);
    ps4abi_record("suspend", "%s heartbeat_before %u after %u ticks %u guard_expired %u",
                  stage, before, after, slept, expired);
    if (queue >= 0) {
        struct event ev[4];
        struct interval zero = { 0, 0 };
        int f;
        long n = raw6(363, queue, 0, 0, (long)ev, 4, (long)&zero, &f);
        ps4abi_record("suspend", "%s kevent rc %ld carry %d", stage, n, f);
        if (!f && n >= 0 && n <= 4)
            for (long i = 0; i < n; i++)
                ps4abi_record("suspend", "%s event pid %lu filter %d flags %u fflags %u data %ld",
                              stage, ev[i].ident, ev[i].filter, ev[i].flags,
                              ev[i].fflags, ev[i].data);
    }
    return !expired && slept == 30;
}

/* WNOHANG polling is bounded, including on failed cleanup. Never issue
 * wait4(-1): all waits and signals name a PID returned by our own fork. */
static int reap(long pid)
{
    int f, status = 0;
    for (unsigned i = 0; i < 200; i++) {
        long rc = raw6(7, pid, (long)&status, 1, 0, 0, 0, &f);
        if (f || rc == pid) {
            ps4abi_record("suspend", "reap pid %ld rc %ld carry %d status %d", pid, rc, f, status);
            return !f && rc == pid;
        }
        if (!pause_tick()) break;
    }
    ps4abi_record("suspend", "reap pid %ld incomplete 1", pid);
    return 0;
}

void ps4abi_main(void)
{
    struct shared *s;
    long target, guard, queue = -1, rc;
    int f, complete = 0;
    long me = raw6(20, 0, 0, 0, 0, 0, 0, &f);
    if (f || me <= 0) return;
    observe_call("caller_ptype", 610, me, &f);
    unsigned long auth[19];
    for (unsigned i = 0; i < 19; i++) auth[i] = 0xa5a5a5a5a5a5a5a5UL;
    rc = raw6(587, me, (long)auth, 0, 0, 0, 0, &f);
    int intact = auth[17] == 0xa5a5a5a5a5a5a5a5UL &&
                 auth[18] == 0xa5a5a5a5a5a5a5a5UL;
    ps4abi_record("suspend", "caller_authinfo rc %ld carry %d guards %d", rc, f, intact);
    if (!f && intact)
        ps4abi_record("suspend", "caller authid 0x%lx caps 0x%lx 0x%lx 0x%lx 0x%lx",
                      auth[0], auth[1], auth[2], auth[3], auth[4]);
    if (!intact) return;
    /* Impossible positive FreeBSD/Orbis PID, never a group/self selector. */
    observe_call("bad_pid", 614, 2147483647, &f);
    observe_call("bad_pid", 561, 2147483647, &f);
    observe_call("bad_pid", 651, 2147483647, &f);
    observe_call("bad_pid", 562, 2147483647, &f);
    /* A personality lacking kill must never create a target it cannot
     * recover. This is only kill(self, 0), with no signal delivered. */
    rc = raw6(37, me, 0, 0, 0, 0, 0, &f);
    ps4abi_record("suspend", "preflight kill_self_zero rc %ld carry %d", rc, f);
    if (f || rc != 0) {
        ps4abi_record("suspend", "preflight signal_cleanup_unavailable incomplete 1 no_children 1");
        return;
    }
    s = (struct shared *)raw6(477, 0, 0x4000, 3, 0x1001, -1, 0, &f);
    if (f) {
        ps4abi_record("suspend", "setup mmap errno %ld incomplete 1", (long)s);
        return;
    }
    s->heartbeat = s->done = s->expired = 0;
    s->target = s->fork_errno = s->cleaned = 0;
    guard = raw6(2, 0, 0, 0, 0, 0, 0, &f);
    if (f || guard < 0) {
        ps4abi_record("suspend", "setup guard_fork rc %ld carry %d incomplete 1", guard, f);
        goto unmap;
    }
    if (guard == 0) guard_loop(s, me);
    target = 0;
    for (unsigned i = 0; i < 200 && !target; i++) {
        target = __atomic_load_n(&s->target, __ATOMIC_ACQUIRE);
        if (!target && !pause_tick()) break;
    }
    if (target <= 0) {
        ps4abi_record("suspend", "setup target_fork pid %ld errno %d incomplete 1",
                      target, s->fork_errno);
        goto cleanup;
    }
    queue = raw6(362, 0, 0, 0, 0, 0, 0, &f);
    if (!f) {
        struct event ev = { (unsigned long)target, -5, 0x21, 0x80000000U, 0, 0 };
        rc = raw6(363, queue, (long)&ev, 1, 0, 0, 0, &f);
        ps4abi_record("suspend", "register NOTE_EXIT rc %ld carry %d", rc, f);
        if (f) goto cleanup;
    } else {
        queue = -1;
        ps4abi_record("suspend", "setup kqueue incomplete 1");
        goto cleanup;
    }
    if (!sample("baseline", s, queue) ||
        !__atomic_load_n(&s->heartbeat, __ATOMIC_RELAXED)) goto cleanup;
    /* Calibrate the heartbeat against ordinary stop/continue on this child. */
    rc = raw6(37, target, 17, 0, 0, 0, 0, &f);
    ps4abi_record("suspend", "SIGSTOP rc %ld carry %d", rc, f);
    if (f || !sample("signal_stopped", s, queue)) goto cleanup;
    rc = raw6(37, target, 19, 0, 0, 0, 0, &f);
    ps4abi_record("suspend", "SIGCONT rc %ld carry %d", rc, f);
    if (f || !sample("signal_continued", s, queue)) goto cleanup;
    observe_call("resume_running", 562, target, &f);
    if (!sample("after_resume_running", s, queue)) goto cleanup;
    observe_call("prepare_resume_running", 651, target, &f);
    if (!sample("after_prepare_resume_running", s, queue)) goto cleanup;
    observe_call("resume_after_prepare_running", 562, target, &f);
    if (!sample("after_resume_after_prepare_running", s, queue)) goto cleanup;
    observe_call("prepare_suspend", 614, target, &f);
    if (!sample("after_prepare_suspend", s, queue) || f) goto cleanup;
    observe_call("prepare_suspend_again", 614, target, &f);
    observe_call("suspend", 561, target, &f);
    if (!sample("after_suspend", s, queue) || f) goto cleanup;
    observe_call("suspend_again", 561, target, &f);
    if (!sample("after_suspend_again", s, queue)) goto cleanup;
    observe_call("prepare_resume", 651, target, &f);
    if (!sample("after_prepare_resume", s, queue) || f) goto cleanup;
    observe_call("prepare_resume_again", 651, target, &f);
    observe_call("resume", 562, target, &f);
    if (!sample("after_resume", s, queue) || f) goto cleanup;
    observe_call("resume_again", 562, target, &f);
    if (!sample("after_resume_again", s, queue)) goto cleanup;
    complete = 1;
cleanup:
    /* No lifecycle call after done: the guard can now reap its target. */
    __atomic_store_n(&s->done, 1, __ATOMIC_RELEASE);
    if (!reap(guard)) {
        ps4abi_record("suspend", "cleanup guard incomplete 1 backing_retained 1");
        return;
    }
    ps4abi_record("suspend", "cleanup target_reaped %d sequence_complete %d",
                  __atomic_load_n(&s->cleaned, __ATOMIC_ACQUIRE), complete);
    if (queue >= 0) raw6(6, queue, 0, 0, 0, 0, 0, &f);
unmap:
    rc = raw6(73, (long)s, 0x4000, 0, 0, 0, 0, &f);
    ps4abi_record("suspend", "munmap rc %ld carry %d", rc, f);
}
