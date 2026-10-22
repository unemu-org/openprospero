/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * VencProxy main SoC id question: libkernel_sys derives sceKernelGetMainSocId from CPUID leaf 1
 * (docs/research/t2-diag-r32.md). Read-only: the unprivileged CPUID instruction for leaves 0, 1,
 * 7 and 0x80000000/1, printed raw. No syscalls beyond the runtime's log.
 *
 * ps4abi table
 */
#include "ps4abi.h"

static void leaf(unsigned l)
{
    unsigned a, b, c, d;
    __asm__ volatile("cpuid" : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(l), "c"(0));
    ps4abi_record("cpuid", "leaf 0x%x eax 0x%08x ebx 0x%08x ecx 0x%08x edx 0x%08x", l, a, b, c, d);
}

void ps4abi_main(void)
{
    leaf(0);
    leaf(1);
    leaf(7);
    leaf(0x80000000u);
    leaf(0x80000001u);
}
