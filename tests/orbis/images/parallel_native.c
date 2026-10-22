/* op-5xv.4: the FreeBSD half of the parallel-ABI test (docs/research/m1-parallel-abi.md).
 * A plain FreeBSD ELF (tests/orbis/build.py build_native: the images' freestanding style, no
 * libc, no Sony e_type), started by tests/orbis/parallel.sh next to parallel_orbis. It reads
 * one token per round from fd 0 (a FIFO; wchan piperd while it waits), then calls the numbers
 * where the Orbis table differs and must get FreeBSD's answers. EOF on fd 0 ends it.
 */
#include "sce_test.h"

#define NR_READ 3
#define NR_CLOCK_GETTIME 232
#define NR_NANOSLEEP 240
#define NR_KLDLOAD 304
#define NR_SIGACTION 416
#define NR_SETCRED 591
#define NR_PDWAIT 601
#define NR_PAST_FREEBSD 1023
#define SIGSYS 12
#define SIG_IGN 1
#define WEXITED 16
#define ENOENT 2
#define EBADF 9
#define EIO 5
/* kldload("") at the pin, recorded from the first run (docs/research/m1-parallel-abi.md). */
#define KLDLOAD_EMPTY_ERRNO ENOENT

struct sigact {
    u64 handler;
    int flags;
    unsigned int mask[4];
};

static int fails;

static void check(int ok, const char *what)
{
    out(ok ? "native: ok   " : "native: FAIL ");
    out(what);
    out("\n");
    if (!ok)
        fails = 1;
}

static void number(const char *what, i64 v)
{
    char d[24];
    int n = 0;
    u64 x = v < 0 ? (u64)-v : (u64)v;
    out(what);
    do
        d[n++] = (char)('0' + x % 10);
    while ((x /= 10) != 0 && n < 23);
    if (v < 0)
        out("-");
    while (n > 0) {
        char c[2] = { d[--n], 0 };
        out(c);
    }
    out("\n");
}

static void blocked(int k)
{
    char line[] = "native: round 0 blocked\n";
    line[14] = (char)('0' + k);
    out(line);
}

/* "--ignore-eof" (parallel.sh's PARALLEL_NATIVE_IGNORE_EOF, by hand only): on EOF, sleep an
 * hour with its output still open instead of exiting, so the driver's bounded drain can be
 * seen to fail loudly. */
static int ignore_eof(long *ap)
{
    const char *a = ((char **)(ap + 1))[1];
    return *ap == 2 && a && a[0] == '-' && a[1] == '-' && a[2] == 'i';
}

int main(long *ap)
{
    i64 hour[2] = { 3600, 0 };
    int ignore = ignore_eof(ap);
    struct sigact sa = { SIG_IGN, 0, { 0, 0, 0, 0 } };
    char token[16];
    int f, round;
    i64 r;

    sc6(NR_SIGACTION, SIGSYS, (i64)&sa, 0, 0, 0, 0, &f);
    check(!f, "parallel: sigaction(SIGSYS, SIG_IGN)");
    {
        /* op-5xv.7: the Sony clock ids stay in the personality. A Sony process gets EIO for
         * 16-19 (the PS4's answer); FreeBSD has no clock 18 (EINVAL) and 16 is its TAI clock
         * (whatever FreeBSD answers for it here, never Sony's EIO). */
        i64 t16[2], t18[2];
        int f16, f18;
        i64 r16 = sc6(NR_CLOCK_GETTIME, 16, (i64)t16, 0, 0, 0, 0, &f16);
        i64 r18 = sc6(NR_CLOCK_GETTIME, 18, (i64)t18, 0, 0, 0, 0, &f18);
        check(f18 && r18 == EINVAL && !(f16 && r16 == EIO),
              "parallel: native clocks 16 and 18 are FreeBSD's, not Sony's EIO");
    }
    for (round = 1;; round++) {
        blocked(round);
        r = sc6(NR_READ, 0, (i64)token, sizeof(token), 0, 0, 0, &f);
        if (f || r <= 0) {
            if (ignore) {
                int f2;
                sc6(NR_WRITE, 2, (i64)"native: ignoring EOF\n", 21, 0, 0, 0, &f2);
                r = sc6(NR_NANOSLEEP, (i64)hour, 0, 0, 0, 0, 0, &f);
                sc6(NR_WRITE, 2, (i64)(f ? "native: nanosleep failed\n" : "native: nanosleep ok\n"),
                    f ? 25 : 21, 0, 0, 0, &f2);
            }
            break;
        }
        r = sc6(NR_SETCRED, 0, 0, 0, 0, 0, 0, &f);
        check(f && r == EINVAL, "parallel: 591 is setcred: size 0 fails EINVAL");
        /* WEXITED: options without a wait event fail EINVAL before the fd is looked at
         * (wait6_checkopt); with it, fd -1 fails in fget, EBADF (READ kern_exit.c). */
        r = sc6(NR_PDWAIT, -1, 0, WEXITED, 0, 0, 0, &f);
        check(f && r == EBADF, "parallel: 601 is pdwait: fd -1 fails EBADF");
        r = sc6(NR_KLDLOAD, (i64)"", 0, 0, 0, 0, 0, &f);
        number(f ? "native: kldload(\"\") errno " : "native: kldload(\"\") returned ", r);
        check(f && r == KLDLOAD_EMPTY_ERRNO, "parallel: 304 is kldload: an empty name fails as FreeBSD says");
        r = sc6(NR_PAST_FREEBSD, 0, 0, 0, 0, 0, 0, &f);
        check(f && r == ENOSYS, "parallel: 1023 fails ENOSYS, SIGSYS ignored");
    }
    return fails;
}
