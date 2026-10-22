/* op-5xv.4: the Orbis half of the parallel-ABI test (docs/research/m1-parallel-abi.md).
 * Started by tests/orbis/parallel.sh with a FIFO on fd 0 and one on fd 1, next to
 * parallel_native (a FreeBSD process). It cannot read (3 is not live), so it waits for each
 * token with kevent: EVFILT_READ with EV_CLEAR on fd 0 fires once per new write. Before each
 * wait it prints "round <k> blocked"; the driver then sees it inside kevent (wchan kqread)
 * while parallel_native sits in read. After each token it calls, on the numbers where the two
 * tables differ, what an Orbis process must get. Records: contracts/orbis/syscalls.toml.
 * "--stall <k>" (parallel.sh's PARALLEL_STALL, by hand only) skips the line of round k, so the
 * driver's bounded wait can be seen to fail loudly.
 */
#include "sce_test.h"

#define NR_KQUEUE 362
#define NR_KEVENT 363
#define NR_DLSYM 591
/* kldload: FreeBSD's, withheld from Sony processes (op-5xv.8); never live for Orbis. */
#define ENOSYS_PROBE_KLDLOAD 304
/* Past the end of FreeBSD's table; Sony's budget_get_ptype_of_budget, not live. */
#define NR_PAST_FREEBSD 1023
#define ESRCH 3
#define EVFILT_READ (-1)
#define EV_ADD 0x0001
#define EV_CLEAR 0x0020
#define ROUNDS 3

struct kev {
    u64 ident;
    short filter;
    unsigned short flags;
    unsigned int fflags;
    i64 data;
    u64 udata;
};

static int fails;

static void check(int ok, const char *what)
{
    out(ok ? "orbis: ok   " : "orbis: FAIL ");
    out(what);
    out("\n");
    if (!ok)
        fails = 1;
}

static void blocked(int k)
{
    char line[] = "orbis: round 0 blocked\n";
    line[13] = (char)('0' + k);
    out(line);
}

static int stall_round(long *ap)
{
    char **argv = (char **)(ap + 1);
    const char *a = argv[1], *b;
    if (*ap != 3 || !a || a[0] != '-' || a[1] != '-' || a[2] != 's' || a[3] != 't')
        return 0;
    b = argv[2];
    return b && b[0] >= '1' && b[0] <= '9' && !b[1] ? b[0] - '0' : 0;
}

int main(long *ap)
{
    struct kev k, e;
    u64 addr = 0;
    int f, kq, round, stall = stall_round(ap);
    i64 r;

    kq = (int)sc6(NR_KQUEUE, 0, 0, 0, 0, 0, 0, &f);
    if (f)
        return 2;
    k.ident = 0;
    k.filter = EVFILT_READ;
    k.flags = EV_ADD | EV_CLEAR;
    k.fflags = 0;
    k.data = 0;
    k.udata = 0;
    if (sc6(NR_KEVENT, kq, (i64)&k, 1, 0, 0, 0, &f), f)
        return 3;
    for (round = 1; round <= ROUNDS + 1; round++) {
        if (round != stall)
            blocked(round);
        r = sc6(NR_KEVENT, kq, 0, 0, (i64)&e, 1, 0, &f);
        if (f || r != 1)
            return 4;
        r = sc6(NR_DLSYM, 0x7fff, (i64)"parallel", (i64)&addr, 0, 0, 0, &f);
        check(f && r == ESRCH, "parallel: 591 is dynlib_dlsym: an unknown handle fails ESRCH");
        r = klog("<118>parallel: 601 is mdbg_service in the Orbis process\n", &f);
        check(!f && r == 0, "parallel: 601 is mdbg_service: op 7 prints a line");
        r = sc6(ENOSYS_PROBE_KLDLOAD, (i64)"", 0, 0, 0, 0, 0, &f);
        check(f && r == ENOSYS, "parallel: 304 kldload fails ENOSYS, no signal");
        r = sc6(NR_PAST_FREEBSD, 0, 0, 0, 0, 0, 0, &f);
        check(f && r == ENOSYS, "parallel: 1023 fails ENOSYS, no signal");
    }
    return fails;
}
