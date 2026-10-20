/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * exp-host budget-us 135000000
 * op-5ry.58; seven raw IPMI subcases, one owner-launched cfg.
 */
#include "s22_ipmi_impl.h"
void ps4abi_main(void)
{
    const enum s22_mode modes[] = { S22_CONNECT, S22_SYNC, S22_ASYNC,
        S22_QUEUE, S22_FLAGS, S22_RECREATE, S22_REJECT };
    for (unsigned i = 0; i < sizeof(modes)/sizeof(modes[0]); ++i)
        if (!s22_run(modes[i])) return;
}
