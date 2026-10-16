/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * hello601 (F1/F3): the smallest experiment that runs the same on the console and in OpenProspero
 * today. It resolves nothing and calls nothing Sony exports, so it needs only syscall 601 (the
 * runtime's log) and what the payload runtime itself does. Its evidence lines are deterministic:
 * a fixed text and the NID the payload computes, so a diff of the two klogs is meaningful.
 *
 * Built with ps4-abi-console-run's runtime, flags and payload.ld (tests/orbis/build.py), so the
 * same bytes can be sent to the console with `ps4-abi run`. No table: it makes no calls.
 *
 * Known difference until dynlib exists in OpenProspero (M2/M3): the runtime's firmware stamp needs
 * sceKernelGetSystemSwVersion resolved through syscall 591, so the console prints a
 * `stamp    firmware …` line that the VM does not.
 */
#include "ps4abi.h"

void ps4abi_main(void)
{
    char nid[12];

    ps4abi_record("hello", "mdbg_service op 7 reached the log");
    ps4abi_nid("sceKernelDebugOutText", nid);
    ps4abi_record("hello", "nid sceKernelDebugOutText %s", nid);
}
