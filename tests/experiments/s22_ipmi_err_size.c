/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * exp-host budget-us 45000000
 *
 * op-5ry.58; cfg: s22_ipmi_err_size. HOST TMPS10054 / PS4 11.00 only.
 * See s22_ipmi.README.md for scope, bounds, order and expected-file policy.
 * ps4abi table
 */
#include "s22_ipmi_impl.h"

void ps4abi_main(void)
{
    s22_run(S22_BAD_SIZE);
}

