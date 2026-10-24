/* SPDX-License-Identifier: BSD-2-Clause
 * Probe safety tests. The lifecycle model here is NOT a retail contract.
 * Real host children/heartbeat/stop/continue exercise isolation and cleanup.
 */
#define _POSIX_C_SOURCE 200809L
#define _DARWIN_C_SOURCE
#include <assert.h>
#include <errno.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define T2_PROCESS_SUSPEND_TEST
static long raw6(long, long, long, long, long, long, long, int *);
#include "../t2_process_suspend.c"

static const char *mode;
static struct shared *backing;
static long controller;
static int forks, suspended, unmaps;

static int is_mode(const char *name) { return !strcmp(mode, name); }
static long result(long rc, int *cf)
{
    if (rc == -1) { *cf = 1; return errno; }
    return rc;
}

static long raw6(long nr, long a, long b, long c, long d, long e, long f, int *cf)
{
    *cf = 0;
    switch (nr) {
    case 1: _exit(0);
    case 20: return getpid();
    case 39: return getppid();
    case 610: assert(a == controller); return 2;
    case 587:
        assert(a == controller && b && !c && !d && !e && !f);
        memset((void *)b, 0, 0x88);
        return 0;
    case 477:
        assert(!a && b == 0x4000 && c == 3 && d == 0x1001 && e == -1 && !f);
        backing = mmap(NULL, 0x4000, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANON, -1, 0);
        return result((long)backing, cf);
    case 73:
        assert((void *)a == backing && b == 0x4000 && !c && !d && !e && !f);
        assert(!backing->target || backing->target == -1 || backing->cleaned);
        unmaps++;
        return result(munmap(backing, 0x4000), cf);
    case 2: {
        forks++;
        if ((forks == 1 && is_mode("guard_fork_fail")) ||
            (forks == 2 && is_mode("target_fork_fail"))) {
            *cf = 1; return 35;
        }
        long pid = result(fork(), cf);
        if (!*cf && pid == 0 && forks == 1) {
            struct sigaction sa;
            memset(&sa, 0, sizeof sa);
            sa.sa_handler = SIG_IGN;
            sa.sa_flags = SA_NOCLDWAIT;
            assert(!sigaction(SIGCHLD, &sa, NULL));
        }
        return pid;
    }
    case 240: {
        struct timespec t = { 0, 1000000 }, rem;
        int rc = nanosleep(&t, &rem);
        if (rc && errno == EINTR) {
            *(struct interval *)b = (struct interval){ rem.tv_sec, rem.tv_nsec };
            *cf = 1; return 4;
        }
        return result(rc, cf);
    }
    case 340: {
        assert(getpid() != controller && a == 1 && b && !c);
        sigset_t mask;
        sigfillset(&mask);
        return result(sigprocmask(SIG_BLOCK, &mask, NULL), cf);
    }
    case 416: {
        assert(getpid() != controller && a == 20 && b && !c);
        struct sigaction sa;
        memset(&sa, 0, sizeof sa);
        sa.sa_handler = SIG_DFL;
        return result(sigaction(SIGCHLD, &sa, NULL), cf);
    }
    case 7:
        assert(a > 0 && !d && !e && !f && (c == 0 || c == 1));
        return result(waitpid((pid_t)a, (int *)b, c ? WNOHANG : 0), cf);
    case 37:
        if (a == controller && !b) {
            assert(!backing);
            if (is_mode("kill_missing")) { *cf = 1; return 78; }
            return 0;
        }
        assert(a > 0 && a == backing->target && !c && !d && !e && !f);
        assert(b == 9 || b == 17 || b == 19);
        return result(kill((pid_t)a, b == 17 ? SIGSTOP : b == 19 ? SIGCONT : SIGKILL), cf);
    case 362:
        if (is_mode("kqueue_fail")) { *cf = 1; return 24; }
        return 1234;
    case 363:
        assert(a == 1234);
        if (b) {
            struct event *ev = (struct event *)b;
            assert(c == 1 && ev->ident == (unsigned long)backing->target &&
                   ev->filter == -5 && ev->flags == 0x21 && ev->fflags == 0x80000000U);
            if (is_mode("register_fail")) { *cf = 1; return 3; }
        } else {
            assert(!c && d && e == 4 && f && !((struct interval *)f)->sec &&
                   !((struct interval *)f)->nsec);
        }
        return 0;
    case 6: assert(a == 1234); return 0;
    case 614: case 561: case 651: case 562:
        assert(getpid() == controller && !b && !c && !d && !e && !f);
        if (is_mode("eperm")) { *cf = 1; return 1; }
        if (is_mode("enosys")) { *cf = 1; return 78; }
        if (a == 2147483647) { *cf = 1; return 3; }
        assert(backing && a > 0 && a == backing->target && !backing->done);
        if (nr == 614) {
            /* prepare has no visible state effect */
        } else if (nr == 561) {
            if (suspended) { *cf = 1; return 16; }
            suspended = 1;
            assert(!kill((pid_t)a, SIGSTOP));
            if (is_mode("blocked_suspend")) {
                while (!__atomic_load_n(&backing->expired, __ATOMIC_ACQUIRE)) {
                    struct timespec t = { 0, 1000000 };
                    nanosleep(&t, NULL);
                }
                assert(!kill((pid_t)a, 0)); /* Guard still owns the zombie. */
                puts("MODEL guard retained target during blocked syscall");
                *cf = 1; return 3;
            }
        } else if (nr == 651) {
            /* preparation is repeatable, including while running */
        } else {
            if (!suspended) { *cf = 1; return 16; }
            suspended = 0;
            assert(!kill((pid_t)a, SIGCONT));
        }
        return 0;
    default: abort();
    }
}

void ps4abi_record(const char *tag, const char *fmt, ...)
{
    assert(getpid() == controller && !strcmp(tag, "suspend"));
    va_list ap;
    printf("sce.%s ", tag);
    va_start(ap, fmt);
    vprintf(fmt, ap);
    va_end(ap);
    putchar('\n');
}

int main(int argc, char **argv)
{
    assert(argc == 2);
    mode = argv[1];
    controller = getpid();
    ps4abi_main();
    assert(unmaps == !is_mode("kill_missing"));
    int status;
    errno = 0;
    assert(waitpid(-1, &status, WNOHANG) == -1 && errno == ECHILD);
    puts("MODEL no controller children remain");
    return 0;
}
