/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * exp-host budget-us 55000000
 * op-gf6.16 C1, owner-authorized own endpoints in the PS4 11.00 GoldHEN host.
 * No Sony service connect, device access, import hook or signal injection.
 *
 * ps4-abi table
 * call c1_ctor _ZN4IPMI4impl10ClientImplC1Ev library=libSceIpmi module=/system/common/lib/libSceIpmi.sprx
 * call c1_default _ZN4IPMI4impl10ClientImpl7connectEPKvmPi library=libSceIpmi module=/system/common/lib/libSceIpmi.sprx
 * call c1_dtor _ZN4IPMI4impl10ClientImplD1Ev library=libSceIpmi module=/system/common/lib/libSceIpmi.sprx
 */
#include "t2_ipmi_probe.h"

/* C2's system-process prefix fatal is fixed in the shared own-name builder.
 * Rerun all non-NULL cases. Define T2_IPMI_C1_LAST_CASE=5 for absent names only.
 * Original IDs are unchanged; NULL cases stay deferred in every build.
 */
#ifndef T2_IPMI_C1_LAST_CASE
#define T2_IPMI_C1_LAST_CASE 20
#endif
_Static_assert(T2_IPMI_C1_LAST_CASE >= 1 && T2_IPMI_C1_LAST_CASE <= 20, "C1 case range");

void ps4abi_main(void)
{
    struct ip_runtime r;
    if (!ip_runtime(&r, "ipmic1", 45000000)) return;
    void *watch = ip_start(&r, ip_watch, &r, "OpT2IpcWatch");
    if (!watch) return; /* No object or other thread exists. */
    /* Take our own loader reference, even when the module was already loaded.
     * Raw 594 relocates it; no module-start/service initializer is called. */
    struct ip_word module = ip_word(-1);
    int carry;
    IP_STORE(r.main_deadline, r.clock() + 2000000);
    long rc = s04_sys4(594, (long)"/system/common/lib/libSceIpmi.sprx", 0,
                       (long)&module.value, 0, &carry);
    ps4abi_record(r.tag, "load 594 rax %ld carry %d errno %ld handle %d", rc, carry,
        carry ? rc : 0, module.value);
    ip_guard(&r, ip_word_ok(&module));
    if ((!carry && rc == 0 && module.value < 0) || ((carry || rc) && module.value != -1))
        ip_fatal(&r); /* Ambiguous loader ownership; process teardown releases it. */
    if (!carry && rc == 0 && module.value >= 0) {
        r.ctor = (void (*)(void *))ps4abi_call("c1_ctor", "_ZN4IPMI4impl10ClientImplC1Ev");
        r.connect_default = (int (*)(void *, const void *, ip_q, int *))
            ps4abi_call("c1_default", "_ZN4IPMI4impl10ClientImpl7connectEPKvmPi");
        r.dtor = (void (*)(void *))ps4abi_call("c1_dtor", "_ZN4IPMI4impl10ClientImplD1Ev");
    }
    IP_STORE(r.main_deadline, 0);
    /* Preserve original IDs. NULL-timeout cases 2/7/12/17 are deferred:
     * retail C1 proved a pending absent-name connect cannot be cancelled by
     * deleting its client (EBUSY). Do not create an unbounded waiter again.
     * No pointer/dispatch tables: integer loops enumerate the other 16 cases.
     * state 0 absent, 1 published/gated receive, 2 delayed accept, 3 delayed reject.
     * mode 0 public default, 1 DEFERRED raw NULL, 2 raw &zero,
     * 3 raw &20ms, 4 raw &200ms. */
    unsigned executed = 0, deferred = 0;
    ps4abi_record(r.tag, "matrix.begin last_case %u; NULL cases deferred, no destroy-to-cancel", T2_IPMI_C1_LAST_CASE);
    for (unsigned state = 0; state < 4; ++state) {
        for (unsigned mode = 0; mode < 5; ++mode) {
            if (state * 5 + mode + 1 > T2_IPMI_C1_LAST_CASE) continue;
            if (mode == 1) {
                ps4abi_record(r.tag, "case.defer %u state %u mode 1 reason NULL-timeout has no measured bounded cancellation; no objects created",
                    state * 5 + mode + 1, state);
                ++deferred;
                continue;
            }
            struct ip_case c;
            ip_case_init(&c, &r, state * 5 + mode + 1);
            c.state = state;
            c.mode = mode;
            c.timeout.value = mode == 3 ? 20000 : mode == 4 ? 200000 : 0;
            ip_run_case(&c);
            ++executed;
        }
    }
    if (!carry && rc == 0 && module.value >= 0) {
        IP_STORE(r.main_deadline, r.clock() + 2000000);
        rc = s04_sys4(595, module.value, 0, 0, 0, &carry);
        ps4abi_record(r.tag, "unload 595 rax %ld carry %d errno %ld", rc, carry, carry ? rc : 0);
        if (carry || rc) ip_fatal(&r);
        IP_STORE(r.main_deadline, 0);
    }
    IP_STORE(r.stop_watch, 1);
    ip_join(&r, watch);
    ps4abi_record(r.tag, "matrix.end last_case %u executed %u deferred %u incomplete %u; NULL cases remain unmeasured",
        T2_IPMI_C1_LAST_CASE, executed, deferred, r.incomplete);
}
