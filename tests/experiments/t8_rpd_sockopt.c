/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * op-1y2.13, PS4 11.00. Owner-run, isolated userspace measurement on owned handles only.
 * The Remote Play daemon NPXS21006 sets SOL_SOCKET (0xffff) option 0x04000000 to 1 on a bound
 * TCP socket; OpenProspero answers ENOPROTOOPT and the daemon retries forever
 * (docs/research/rpd-memory.md). This records what the console answers to the same call.
 * Two private IPv4 stream sockets, one bound to 127.0.0.1 with an ephemeral port. No listen,
 * connect, send or external traffic; no bad pointers. Syscalls: 97 socket, 104 bind,
 * 105 setsockopt, 118 getsockopt, 6 close (FreeBSD numbers).
 * exp-host budget-us 10000000
 * ps4-abi table
 */
#include "dynlib_common.h"

#define TAG "t8_rpd_sockopt"
#define OPT 0x04000000L
#define SOL 0xffffL

/* r8/r9/r10 are destroyed by the console syscall path as well as rcx/r11. */
static long sys6(long nr, long a, long b, long c, long d, long e, long f, int *failed)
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

struct guarded_int {
    unsigned before;
    int value;
    unsigned after;
};

static void get_opt(const char *when, long s)
{
    struct guarded_int g = {0xa5a5a5a5u, 0x5a5a5a5a, 0xa5a5a5a5u};
    int len = 4, failed;
    long rc = sys6(118, s, SOL, OPT, (long)&g.value, (long)&len, 0, &failed);
    ps4abi_record(TAG, "get %s rc %ld errno %ld carry %d len %d value %08x guards %d", when,
                  failed ? -1L : rc, failed ? rc : 0L, failed, len, (unsigned)g.value,
                  g.before == 0xa5a5a5a5u && g.after == 0xa5a5a5a5u);
}

static void set_opt(const char *when, long s, int value, long size)
{
    struct guarded_int g = {0xa5a5a5a5u, value, 0xa5a5a5a5u};
    int failed;
    long rc = sys6(105, s, SOL, OPT, (long)&g.value, size, 0, &failed);
    ps4abi_record(TAG, "set %s value %d size %ld rc %ld errno %ld carry %d guards %d", when,
                  value, size, failed ? -1L : rc, failed ? rc : 0L, failed,
                  g.before == 0xa5a5a5a5u && g.after == 0xa5a5a5a5u);
}

void ps4abi_main(void)
{
    int failed;
    ps4abi_record(TAG, "begin level ffff option 04000000 sockets 2 loopback_bind 1 traffic 0");

    long s = sys6(97, 2, 1, 0, 0, 0, 0, &failed); /* AF_INET, SOCK_STREAM */
    ps4abi_record(TAG, "socket rc %ld errno %ld carry %d", failed ? -1L : s, failed ? s : 0L, failed);
    if (failed)
        goto second;
    get_opt("fresh", s);
    int one = 1;
    long rc = sys6(105, s, SOL, 4, (long)&one, 4, 0, &failed); /* SO_REUSEADDR */
    ps4abi_record(TAG, "reuseaddr rc %ld errno %ld carry %d", failed ? -1L : rc, failed ? rc : 0L,
                  failed);
    unsigned char sin[16];
    s04_zero(sin, sizeof sin);
    sin[0] = 16;                       /* sin_len */
    sin[1] = 2;                        /* AF_INET */
    sin[4] = 127, sin[7] = 1;          /* 127.0.0.1, port 0 */
    rc = sys6(104, s, (long)sin, 16, 0, 0, 0, &failed);
    ps4abi_record(TAG, "bind rc %ld errno %ld carry %d", failed ? -1L : rc, failed ? rc : 0L, failed);
    set_opt("bound", s, 1, 4);
    get_opt("after_set_1", s);
    set_opt("bound", s, 0, 4);
    get_opt("after_set_0", s);
    set_opt("bound_short", s, 1, 2);
    set_opt("bound_again", s, 1, 4);
    get_opt("final", s);
    rc = sys6(6, s, 0, 0, 0, 0, 0, &failed);
    ps4abi_record(TAG, "close rc %ld errno %ld carry %d", failed ? -1L : rc, failed ? rc : 0L, failed);

second:;
    long t = sys6(97, 2, 1, 0, 0, 0, 0, &failed);
    ps4abi_record(TAG, "socket2 rc %ld errno %ld carry %d", failed ? -1L : t, failed ? t : 0L, failed);
    if (!failed) {
        set_opt("unbound", t, 1, 4);
        get_opt("unbound_after", t);
        rc = sys6(6, t, 0, 0, 0, 0, 0, &failed);
        ps4abi_record(TAG, "close2 rc %ld errno %ld carry %d", failed ? -1L : rc,
                      failed ? rc : 0L, failed);
    }
    ps4abi_record(TAG, "done");
}
