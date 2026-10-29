/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 */
#ifndef EXP_HOST_H
#define EXP_HOST_H

#include "ps4abi.h"

struct experiment {
    const char *name;
    void (*main)(void);
    /* Total run budget in process-time microseconds from the source marker
     * "exp-host budget-us N"; 0 = no process-wide run enforcer. */
    ps4abi_u64 budget_us;
};

extern const struct experiment exp_table[];
extern const ps4abi_size exp_count;

int ps4abi_host_flush(void);
void ps4abi_host_incomplete(const char *reason);
int ps4abi_host_open(void);
int ps4abi_host_log_ok(void);
int ps4abi_host_arm(ps4abi_u64 budget_us);
int ps4abi_host_run(const struct experiment *experiment);
/* Finalize the file, then publish run.end to klog. Returns 1 when published. */
int ps4abi_host_finish(int publish_end);

#endif /* EXP_HOST_H */
