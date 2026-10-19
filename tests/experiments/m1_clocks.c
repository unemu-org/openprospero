/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * M1 console experiment (op-5xv.7, docs/research/m1-clocks.md): what is still unknown about the
 * PS4's clock ids after s06_edge (2026-10-19). Raw syscalls only; nothing here changes the
 * console's state: reads of clocks and resolutions, and timers that are created without an event
 * (sigevent NULL), never armed, and deleted again.
 *
 *  1. clock_getres (234) for ids 0-12 (s06_edge measured 13-20 only).
 *  2. Three rounds of clock_gettime (232) on ids 4, 15, 20, 4: is 15 (sceKernelGetProcessTime's
 *     id) and is 20 a monotonic clock with a fixed offset from 4? The offsets printed per round
 *     answer it; s06_edge saw 15 about 21.6 s behind 4, and 20 about 2.7 s ahead.
 *  3. clock_gettime on 16-19 again (s06_edge: EIO), and on 21-24 and a negative id.
 *  4. clock_getres with tp NULL for a bad id (20) and a good one (0): which check comes first.
 *  5. ktimer_create (235) with sigevent NULL for ids 0, 4, 13, 15, 16, 20: which clocks a timer
 *     accepts; each created timer is deleted at once with ktimer_delete (236).
 *
 * One line per call: rc and the carry flag (with carry set, rc is the errno).
 * Expected output: tests/experiments/m1_clocks.expected (blank until run on the console).
 */
#include "ps4abi.h"

static long sys4(long nr, long a, long b, long c, int *failed)
{
    unsigned char carry;
    register long r10 __asm__("r10") = 0;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=r"(carry), "+r"(r10)
                     : "D"(a), "S"(b), "d"(c)
                     : "rcx", "r11", "r8", "r9", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

#define NR_CLOCK_GETTIME 232
#define NR_CLOCK_GETRES 234
#define NR_KTIMER_CREATE 235
#define NR_KTIMER_DELETE 236

void ps4abi_main(void)
{
    long ts[2], a[2], b[2], c[2], d[2];
    long rc;
    int fl, id, round, timer;
    static const int timer_ids[] = { 0, 4, 13, 15, 16, 20 };
    static const int more_ids[] = { 16, 17, 18, 19, 21, 22, 23, 24, -2 };
    unsigned i;

    for (id = 0; id <= 12; id++) {
        ts[0] = ts[1] = -1;
        rc = sys4(NR_CLOCK_GETRES, id, (long)ts, 0, &fl);
        ps4abi_record("clocks", "getres id %d rc %ld failed %d sec %ld nsec %ld", id, rc, fl,
                      ts[0], ts[1]);
    }

    for (round = 0; round < 3; round++) {
        int f1, f2, f3, f4;
        a[0] = a[1] = b[0] = b[1] = c[0] = c[1] = d[0] = d[1] = -1;
        sys4(NR_CLOCK_GETTIME, 4, (long)a, 0, &f1);
        sys4(NR_CLOCK_GETTIME, 15, (long)b, 0, &f2);
        sys4(NR_CLOCK_GETTIME, 20, (long)c, 0, &f3);
        sys4(NR_CLOCK_GETTIME, 4, (long)d, 0, &f4);
        ps4abi_record("clocks", "round %d failed %d%d%d%d id4 %ld.%09ld id15 %ld.%09ld id20 %ld.%09ld id4 %ld.%09ld",
                      round, f1, f2, f3, f4, a[0], a[1], b[0], b[1], c[0], c[1], d[0], d[1]);
    }

    for (i = 0; i < sizeof(more_ids) / sizeof(more_ids[0]); i++) {
        ts[0] = ts[1] = -1;
        rc = sys4(NR_CLOCK_GETTIME, more_ids[i], (long)ts, 0, &fl);
        ps4abi_record("clocks", "gettime id %d rc %ld failed %d sec %ld nsec %ld", more_ids[i], rc,
                      fl, ts[0], ts[1]);
    }

    /* clock_getres with tp NULL: FreeBSD answers 0 before it looks at the id; does the PS4
     * check the id first (EINVAL for 20)? Read only. */
    rc = sys4(NR_CLOCK_GETRES, 20, 0, 0, &fl);
    ps4abi_record("clocks", "getres id 20 tp NULL rc %ld failed %d", rc, fl);
    rc = sys4(NR_CLOCK_GETRES, 0, 0, 0, &fl);
    ps4abi_record("clocks", "getres id 0 tp NULL rc %ld failed %d", rc, fl);

    for (i = 0; i < sizeof(timer_ids) / sizeof(timer_ids[0]); i++) {
        timer = -1;
        rc = sys4(NR_KTIMER_CREATE, timer_ids[i], 0, (long)&timer, &fl);
        ps4abi_record("clocks", "ktimer_create id %d sigevent NULL rc %ld failed %d timer %d",
                      timer_ids[i], rc, fl, timer);
        if (!fl) {
            rc = sys4(NR_KTIMER_DELETE, timer, 0, 0, &fl);
            ps4abi_record("clocks", "ktimer_delete %d rc %ld failed %d", timer, rc, fl);
        }
    }
}
