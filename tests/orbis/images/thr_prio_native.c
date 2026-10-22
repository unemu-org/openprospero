/* op-mol.12: native FreeBSD in the SAME jail must retain realtime EPERM. */
#include "sce_test.h"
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
static unsigned char stack[32768] __attribute__((aligned(16384)));
static void child(void *arg) { (void)arg; sys_exit(99); }
int main(long *ap)
{
    (void)ap;
    struct rtprio rtp = {10, 1};
    struct thr_param param = {.entry = child, .stack = stack,
        .stack_size = sizeof(stack), .rtp = &rtp};
    int f, ok = 1;
    for (int i = 0; i < 2; i++) {
        rtp.prio = i ? 700 : 1;
        i64 r = sc6(455, (i64)&param, sizeof(param), 0, 0, 0, 0, &f);
        ok &= f && r == 1;
        r = sc6(466, 1, 0, (i64)&rtp, 0, 0, 0, &f);
        ok &= f && r == 1;
    }
    out(ok ? "ok   native jailed FIFO still returns EPERM\n" :
             "FAIL native jailed FIFO still returns EPERM\n");
    return !ok;
}
