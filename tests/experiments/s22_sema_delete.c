/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * exp-host budget-us 45000000
 *
 * op-5ry.58; cfg: s22_sema_delete. HOST TMPS10054 / PS4 11.00 only.
 * See s22_ipmi.README.md for scope, bounds, order and expected-file policy.
 */
#include "s22_evf_sema_impl.h"

void ps4abi_main(void)
{
    s22_sync_run(S22_SEMA_DELETE);
}

