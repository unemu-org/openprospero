/* Native freestanding probes of separate console/deci tty lifetimes. */
#include "sce_test.h"

static i64 fork_process(void)
{
    /* FreeBSD fork changes rdx in the child. Declare that output instead
     * of letting the generic syscall helper assume its input stayed zero. */
    i64 result = 2, second = 0;
    unsigned char failed;
    __asm__ volatile("syscall\n\tsetc %1" : "+a"(result), "=qm"(failed), "+d"(second)
                     : : "rcx", "r11", "r8", "r9", "r10", "memory", "cc");
    return failed ? -1 : result;
}
static i64 open_node(const char *path, int mode)
{
    int f;
    i64 fd = sc6(5, (i64)path, mode, 0, 0, 0, 0, &f);
    return f ? -1 : fd;
}
static int marker(i64 fd, const char *text)
{
    int f;
    i64 n = sc6(4, fd, (i64)text, slen(text), 0, 0, 0, &f);
    return !f && n == (i64)slen(text);
}
static int byte_read(int fd)
{
    char byte;
    int f;
    i64 n = sc6(3, fd, (i64)&byte, 1, 0, 0, 0, &f);
    return !f && n == 1 && byte == 'G';
}
static int make_pipe(int fd[2])
{
    int f;
    sc6(542, (i64)fd, 0, 0, 0, 0, 0, &f);
    return !f;
}
static int wait_ok(i64 child)
{
    int f, status = -1;
    i64 r = sc6(7, child, (i64)&status, 0, 0, 0, 0, &f);
    return !f && r == child && status == 0;
}
static int claim_console(void)
{
    int f;
    i64 tty = open_node("/dev/console", 2);
    if (tty < 0) return -1;
    sc6(147, 0, 0, 0, 0, 0, 0, &f);
    if (f) return -1;
    sc6(54, tty, 0x20007461UL, 0, 0, 0, 0, &f); /* TIOCSCTTY */
    return f ? -1 : (int)tty;
}
static int deci_raw(i64 fd)
{
    /* Native stable/15 termios, sys/sys/_termios.h and ttycom.h. */
    struct termios_native {
        unsigned input, output, control, local;
        unsigned char cc[20];
        unsigned ispeed, ospeed;
    } t;
    _Static_assert(sizeof(t) == 44, "native termios");
    int f;
    sc6(54, fd, 0x402c7413UL, (i64)&t, 0, 0, 0, &f); /* TIOCGETA */
    return !f && (t.control & 0x8000) && !(t.local & (0x100 | 0x8)); /* CLOCAL, ICANON, ECHO */
}

/* Called by a session leader whose controlling tty is console. A reader
 * in another pgrp of that SAME session must block on deci, not SIGTTIN-stop.
 * WUNTRACED distinguishes a stopped reader from a sleeping read syscall.
 */
static int blocked_reader(i64 input)
{
    int f, ready[2], status = -1, ok = 1;
    if (!make_pipe(ready)) return 20;
    i64 child = fork_process();
    if (child < 0) return 21;
    if (child == 0) {
        struct action { u64 handler; int flags; unsigned mask[4]; } sa = {0, 0, {0}};
        unsigned mask[4] = {0};
        char byte;
        sc6(82, 0, 0, 0, 0, 0, 0, &f); /* setpgid(0,0): background pgrp */
        if (f) sys_exit(22);
        sc6(416, 21, (i64)&sa, 0, 0, 0, 0, &f); /* SIGTTIN default */
        if (f) sys_exit(23);
        sc6(340, 3, (i64)mask, 0, 0, 0, 0, &f); /* unblock signals */
        if (f || !marker(ready[1], "G")) sys_exit(24);
        sc6(3, input, (i64)&byte, 1, 0, 0, 0, &f);
        sys_exit(25); /* EOF, input or EIO are all unexpected */
    }
    if (!byte_read(ready[0])) ok = 0;
    for (int i = 0; ok && i < 50; i++) {
        i64 r = sc6(7, child, (i64)&status, 3, 0, 0, 0, &f); /* WNOHANG|WUNTRACED */
        if (f || r != 0) { ok = 0; break; }
        const i64 ts[2] = {0, 20000000};
        sc6(240, (i64)ts, 0, 0, 0, 0, 0, &f);
        if (f) ok = 0;
    }
    sc6(37, child, 9, 0, 0, 0, 0, &f);
    if (f) ok = 0;
    i64 reaped = sc6(7, child, (i64)&status, 0, 0, 0, 0, &f);
    if (f || reaped != child || status != 9) ok = 0;
    if (!ok) return 26;
    out("deci read blocked without job-control stop: ok\n");
    return 0;
}

/* The outer observer waits for the console leader's exit before releasing
 * its grandchild (a different session) to write through pre-existing stdio.
 * Pipe completion reports failure even when the deci tty has been revoked.
 */
static int survives_console_exit(i64 input, i64 output, i64 error)
{
    int f, ready[2], go[2], done[2];
    if (!make_pipe(ready) || !make_pipe(go) || !make_pipe(done)) return 30;
    i64 leader = fork_process();
    if (leader < 0) return 31;
    if (leader == 0) {
        if (claim_console() < 0) sys_exit(32);
        i64 child = fork_process();
        if (child < 0) sys_exit(33);
        if (child == 0) {
            sc6(147, 0, 0, 0, 0, 0, 0, &f);
            if (f) sys_exit(34);
            i64 source[3] = {input, output, error};
            for (int i = 0; i < 3; i++) {
                sc6(90, source[i], i, 0, 0, 0, 0, &f);
                if (f) sys_exit(35);
            }
            /* Two bytes: one for the leader, one for the observer. */
            if (!marker(1, "OP-DECI-BEFORE-LEADER-EXIT\n") ||
                !marker(ready[1], "GG") || !byte_read(go[0])) sys_exit(36);
            struct { int fd; short events, revents; } p = {0, 1, 0};
            i64 polled = sc6(209, (i64)&p, 1, 0, 0, 0, 0, &f);
            int ok = !f && polled == 0 && p.revents == 0 && deci_raw(0) &&
                     marker(1, "OP-DECI-AFTER-LEADER-EXIT\n") &&
                     marker(2, "OP-DECI-ERR-AFTER-LEADER-EXIT\n");
            if (ok) marker(done[1], "G");
            else marker(done[1], "F");
            sys_exit(ok ? 0 : 37);
        }
        sys_exit(byte_read(ready[0]) ? 0 : 38);
    }
    if (!byte_read(ready[0]) || !wait_ok(leader) || !marker(go[1], "G") ||
        !byte_read(done[0])) return 39;
    out("deci stdio survives console leader exit: ok\n");
    return 0;
}

int main(long *ap)
{
    i64 input = open_node("/dev/deci_stdin", 0);
    i64 output = open_node("/dev/deci_stdout", 1);
    i64 error = open_node("/dev/deci_stderr", 1);
    if (input < 0 || output < 0 || error < 0) return 10;
    if (!deci_raw(input)) return 11;
    char **argv = (char **)(ap + 1);
    if (*ap > 1 && argv[1][0] == 's')
        return survives_console_exit(input, output, error);
    if (*ap == 1 && (!marker(output, "OP-CONSOLE-OUT\n") ||
        !marker(error, "OP-CONSOLE-ERR\n"))) return 12;
    /* Fork so setsid also works when the runner made main a pgrp leader. */
    i64 child = fork_process();
    if (child < 0) return 13;
    if (child == 0) {
        int tty = claim_console();
        if (tty < 0) sys_exit(14);
        if (*ap > 1) sys_exit(blocked_reader(input));
        sys_exit(marker(tty, "OP-CONSOLE-TTY\n") ? 0 : 17);
    }
    if (!wait_ok(child)) return 18;
    if (*ap == 1) out("console opens, writes and TIOCSCTTY: ok\n");
    return 0;
}
