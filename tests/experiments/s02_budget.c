/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S02 console experiment E2 (op-5ry.6): the flexible memory budget of a homebrew process on 11.00.
 *   B1 sceKernelConfiguredFlexibleMemorySize (vm.budgets.mlock_total) and
 *      sceKernelAvailableFlexibleMemorySize (mlock_avail, rounded): the VM assumes 448 MiB
 *   B2 sceKernelMapFlexibleMemory in 16 MiB steps until it fails: the error and the MiB reached;
 *      Available after each 64 MiB
 *   B3 a 16 MiB MapNamedSystemFlexibleMemory past the limit (does MAP_SYSTEM count?)
 *   B4 ReleaseFlexibleMemory (madvise MADV_FREE) of one 16 MiB step: does Available grow, and does
 *      one more 16 MiB Map then succeed?
 * The memory is never touched, so nothing is committed. Expected output:
 * tests/experiments/s02_budget.expected (blank until run on the console).
 */
#include "ps4abi.h"

typedef int (*s02_size)(ps4abi_size *out);
typedef int (*s02_mapflex)(void **addr, ps4abi_size len, int prot, int flags);
typedef int (*s02_mapsys)(void **addr, ps4abi_size len, int prot, int flags, const char *name);
typedef int (*s02_relflex)(void *addr, ps4abi_size len);

#define STEP (16UL << 20)

void ps4abi_main(void)
{
    s02_size total = (s02_size)ps4abi_call("s02", "sceKernelConfiguredFlexibleMemorySize");
    s02_size avail = (s02_size)ps4abi_call("s02", "sceKernelAvailableFlexibleMemorySize");
    s02_mapflex mapflex = (s02_mapflex)ps4abi_call("s02", "sceKernelMapFlexibleMemory");
    s02_mapsys mapsys = (s02_mapsys)ps4abi_call("s02", "sceKernelMapNamedSystemFlexibleMemory");
    s02_relflex relflex = (s02_relflex)ps4abi_call("s02", "sceKernelReleaseFlexibleMemory");
    ps4abi_size t = 0, a = 0;
    void *first = 0, *p;
    int r, n;

    if (!total || !avail || !mapflex || !mapsys || !relflex)
        return;
    r = total(&t);
    ps4abi_record("budget", "B1 configured rc 0x%x %lu MiB", r, t >> 20);
    r = avail(&a);
    ps4abi_record("budget", "B1 available rc 0x%x %lu MiB", r, a >> 20);
    for (n = 0; n < 64; n++) {
        p = 0;
        r = mapflex(&p, STEP, 3, 0);
        if (r) {
            ps4abi_record("budget", "B2 step %d failed 0x%x after %d MiB", n, r, n * 16);
            break;
        }
        if (n == 0)
            first = p;
        if ((n & 3) == 3) {
            avail(&a);
            ps4abi_record("budget", "B2 %d MiB mapped, available %lu MiB", (n + 1) * 16, a >> 20);
        }
    }
    p = 0;
    r = mapsys(&p, STEP, 3, 0, "s02");
    ps4abi_record("budget", "B3 system flexible 16 MiB rc 0x%x", r);
    if (first) {
        r = relflex(first, STEP);
        avail(&a);
        ps4abi_record("budget", "B4 release rc 0x%x available %lu MiB", r, a >> 20);
        p = 0;
        r = mapflex(&p, STEP, 3, 0);
        ps4abi_record("budget", "B4 map after release rc 0x%x", r);
    }
}
