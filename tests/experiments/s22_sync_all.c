/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * exp-host budget-us 150000000
 * op-5ry.58; eight ordinary EVF/sema subcases, one owner-launched cfg.
 */
#include "s22_evf_sema_impl.h"
void ps4abi_main(void)
{
    const enum s22_sync_mode modes[] = { S22_EVF, S22_SEMA, S22_EVF_WAIT,
        S22_SEMA_WAIT, S22_EVF_PRIO, S22_SEMA_PRIO, S22_EVF_DELETE, S22_SEMA_DELETE };
    for (unsigned i = 0; i < sizeof(modes)/sizeof(modes[0]); ++i)
        if (!s22_sync_run(modes[i])) return;
}
