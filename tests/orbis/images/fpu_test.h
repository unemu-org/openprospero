/* Shared by fpu.c (Orbis) and fpu_native.c: MXCSR and the x87 control word of
 * the main thread, a signal handler and a thr_new thread (op-5ry.35).
 * FreeBSD types as in start_syscalls.c. */
#ifndef FPU_TEST_H
#define FPU_TEST_H
#include "sce_test.h"

#define SIGUSR1 30
#define FTZ_DAZ 0x8040u

struct fpu_sigaction { u64 handler; int flags; unsigned int mask[4]; };
struct fpu_thr_param {
    void (*entry)(void *);
    void *arg, *stack;
    u64 stack_size;
    void *tls;
    u64 tls_size;
    volatile i64 *child_tid, *parent_tid;
    int flags;
    void *rtp;
    void *spare[3];
};
_Static_assert(sizeof(struct fpu_thr_param) == 104, "thr_param");

static int fails;
static volatile unsigned handler_mxcsr = 0xffffffffu, thread_mxcsr = 0xffffffffu;
static volatile i64 thread_done;
static unsigned char thread_stack[32768] __attribute__((aligned(16384)));

static void check(int ok, const char *name)
{
    out(ok ? "ok   " : "FAIL "); out(name); out("\n");
    if (!ok) fails++;
}

static unsigned get_mxcsr(void)
{
    unsigned m;
    __asm__ volatile("stmxcsr %0" : "=m"(m));
    return m;
}

static void set_mxcsr(unsigned m)
{
    __asm__ volatile("ldmxcsr %0" : : "m"(m));
}

static unsigned short get_fcw(void)
{
    unsigned short c;
    __asm__ volatile("fnstcw %0" : "=m"(c));
    return c;
}

static void on_signal(int sig)
{
    (void)sig;
    handler_mxcsr = get_mxcsr();
}

static void on_thread(void *arg)
{
    int f;
    (void)arg;
    thread_mxcsr = get_mxcsr();
    sc6(431, (i64)&thread_done, 0, 0, 0, 0, 0, &f); /* thr_exit, writes 1 */
    for (;;)
        sc6(331, 0, 0, 0, 0, 0, 0, &f);
}

/* MXCSR in a handler of SIGUSR1 sent to this thread (432 thr_self, 433
 * thr_kill); 0xffffffff when it did not run. */
static __attribute__((unused)) unsigned handler_value(void)
{
    struct fpu_sigaction sa = { (u64)on_signal, 0, { 0, 0, 0, 0 } };
    int f;
    i64 tid = 0;
    sc6(416, SIGUSR1, (i64)&sa, 0, 0, 0, 0, &f);
    if (f)
        return 0xffffffffu;
    sc6(432, (i64)&tid, 0, 0, 0, 0, 0, &f);
    if (f)
        return 0xffffffffu;
    sc6(433, tid, SIGUSR1, 0, 0, 0, 0, &f);
    return handler_mxcsr;
}

/* Orbis maps no sigreturn (417 is ENOSYS, tests/orbis/run.py nosys log), so
 * a handler must not return there: this variant runs in a thr_new thread,
 * which sets MXCSR 0x1f80, signals itself, and whose handler records MXCSR
 * and ends the thread with thr_exit. */
static volatile unsigned exit_handler_mxcsr = 0xffffffffu;
static volatile i64 sig_thread_done;

static void on_signal_exit(int sig)
{
    int f;
    (void)sig;
    exit_handler_mxcsr = get_mxcsr();
    sc6(431, (i64)&sig_thread_done, 0, 0, 0, 0, 0, &f);
    for (;;)
        sc6(331, 0, 0, 0, 0, 0, 0, &f);
}

static void on_sig_thread(void *arg)
{
    struct fpu_sigaction sa = { (u64)on_signal_exit, 0, { 0, 0, 0, 0 } };
    int f;
    i64 tid = 0;
    (void)arg;
    set_mxcsr(0x1f80);
    sc6(416, SIGUSR1, (i64)&sa, 0, 0, 0, 0, &f);
    sc6(432, (i64)&tid, 0, 0, 0, 0, 0, &f);
    sc6(433, tid, SIGUSR1, 0, 0, 0, 0, &f);
    sc6(431, (i64)&sig_thread_done, 0, 0, 0, 0, 0, &f); /* not reached when handled */
    for (;;)
        sc6(331, 0, 0, 0, 0, 0, 0, &f);
}

static unsigned exit_handler_value(void)
{
    static unsigned char stack[32768] __attribute__((aligned(16384)));
    static volatile i64 child_tid, parent_tid;
    struct fpu_thr_param param = { .entry = on_sig_thread, .stack = stack,
                                   .stack_size = sizeof(stack),
                                   .child_tid = &child_tid, .parent_tid = &parent_tid };
    int f, i;
    sc6(455, (i64)&param, sizeof(param), 0, 0, 0, 0, &f);
    if (f)
        return 0xffffffffu;
    for (i = 0; i < 100000 && !sig_thread_done; i++)
        sc6(331, 0, 0, 0, 0, 0, 0, &f);
    return sig_thread_done ? exit_handler_mxcsr : 0xffffffffu;
}

/* MXCSR of a thr_new thread; 0xffffffff when it did not run. */
static unsigned thread_value(void)
{
    static volatile i64 child_tid, parent_tid;
    struct fpu_thr_param param = { .entry = on_thread, .stack = thread_stack,
                                   .stack_size = sizeof(thread_stack),
                                   .child_tid = &child_tid, .parent_tid = &parent_tid };
    int f, i;
    sc6(455, (i64)&param, sizeof(param), 0, 0, 0, 0, &f);
    if (f)
        return 0xffffffffu;
    for (i = 0; i < 100000 && !thread_done; i++)
        sc6(331, 0, 0, 0, 0, 0, 0, &f);
    return thread_done ? thread_mxcsr : 0xffffffffu;
}

#endif
