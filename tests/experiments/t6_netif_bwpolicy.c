/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * op-q8o.21, PS4 11.00, Retail record 2026-11-03 in t6_netif_bwpolicy.expected. Read-only policy-1 observation.
 * READ: libSceNet+4f50..4f6b forwards GET to netcontrol(-1,
 * 0x10000012, buffer, 160); libkernel+b90 is syscall 99.
 * ASSUMED: the getter takes the setter's +4 header / +8 selector.
 * One GET, own guarded stack buffer, unchanged authorization. No SET,
 * network connection, library initialization, retry, or daemon restart.
 * This cannot measure the daemon-context setter's return value.
 * See docs/research/t6-library-census.md, NPXS21006 (op-q8o.21).
 * exp-host budget-us 10000000
 * ps4-abi table
 */
#include "dynlib_common.h"

#define TAG "t6_netif_bwpolicy"
#define GUARD 0xa5a5a5a5u

struct guarded_policy {
    unsigned before[4];
    unsigned words[40];
    unsigned after[4];
};
_Static_assert(sizeof(unsigned) == 4, "policy words are four bytes");
_Static_assert(sizeof(((struct guarded_policy *)0)->words) == 160, "GET extent");
_Static_assert(__builtin_offsetof(struct guarded_policy, after) == 176, "end guard");

void ps4abi_main(void)
{
    struct guarded_policy g;
    int carry, guards = 1, unchanged = 1;
    s04_zero(&g, sizeof g);
    for (unsigned i = 0; i < 4; ++i) g.before[i] = g.after[i] = GUARD;
    g.words[1] = 0x100;
    g.words[2] = 1;
    ps4abi_record(TAG, "begin read_only 1 syscall 99 op 10000012 index -1 bytes 160 "
                  "selector 1 header 100 getter_input_ASSUMED 1 attempts 1");
    long rc = s04_sys4(99, -1, 0x10000012, (long)g.words, 160, &carry);
    for (unsigned i = 0; i < 4; ++i)
        guards &= g.before[i] == GUARD && g.after[i] == GUARD;
    for (unsigned i = 0; i < 40; ++i)
        unchanged &= g.words[i] == (i == 1 ? 0x100u : i == 2 ? 1u : 0u);
    int valid = !carry && rc == 0 && guards;
    ps4abi_record(TAG, "result rc %ld errno %ld carry %d guards %d valid %d unchanged %d",
                  carry ? -1L : rc, carry ? rc : 0L, carry, guards, valid, unchanged);
    /* Failed/overrun output is not evidence of a policy. No returned pointers. */
    if (valid)
        for (unsigned i = 0; i < 40; ++i)
            ps4abi_record(TAG, "word offset %u value %08x", i * 4, g.words[i]);
    ps4abi_record(TAG, "done calls 1 guard_error %d", !guards);
}
