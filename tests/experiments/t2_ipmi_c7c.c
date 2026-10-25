/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * exp-host budget-us 120000000
 * C7 remeasurement: cases 15-17 with corrected sync-method validation.
 * Owner-approved 2026-10-25; own endpoints only; supervisor runs retail.
 * Case 15 is recorded in t2_ipmi_c7c.expected; cases 16-17 were not reached.
 * ps4-abi table
 */
#define T2_IPMI_C7_FIRST_CASE 15
#define T2_IPMI_C7_LAST_CASE 17
#include "t2_ipmi_c7.c"
