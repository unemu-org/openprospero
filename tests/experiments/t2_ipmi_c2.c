/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * exp-host budget-us 50000000
 * op-gf6.16 C2, owner-authorized own endpoints in the PS4 11.00 GoldHEN host.
 * Raw 622 only: nonnull handler is an opaque local identity, never invoked.
 * Full configs/receive windows, independent cases, no Sony services/devices.
 * Own SceOpT2 names satisfy the measured system-process registration rule.
 * Finite 1s connect budget; saved 201 windows are dumped after teardown.
 */
#include "t2_ipmi_probe.h"

void ps4abi_main(void)
{
    struct ip_runtime r;
    if (!ip_runtime(&r, "ipmic2", 40000000)) return;
    void *watch = ip_start(&r, ip_watch, &r, "OpT2IpcWatch");
    if (!watch) return;
    ps4abi_record(r.tag, "matrix.begin cases 4 connect_budget_us 1000000; receive snapshots dumped after teardown");
    /* Gray order: (0,0), (8,0), (8,1), (0,1). Exactly one field changes
     * between adjacent cases; each owns a fresh endpoint and KIDs. */
    for (unsigned i = 0; i < 4; ++i) {
        struct ip_case c;
        ip_case_init(&c, &r, i + 1);
        c.state = 1;
        c.mode = 4;
        c.verbose = 1;
        c.parameter = i == 1 || i == 2 ? 8 : 0;
        c.flag = i >= 2 ? 1 : 0;
        c.timeout.value = 1000000;
        ip_run_case(&c);
    }
    IP_STORE(r.stop_watch, 1);
    ip_join(&r, watch);
    ps4abi_record(r.tag, "matrix.end cases 4 incomplete %u; inspect records before assigning semantics", r.incomplete);
}
