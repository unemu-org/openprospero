/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S07 console experiment (op-5ry.11): does munmap of 4 KiB in the middle of a 16 KiB page remove
 * the whole 16 KiB page? Map 16 KiB, write a marker to byte 0, munmap(+0x1000, 0x1000), then read
 * byte 0. If the page went (16 KiB granularity, what OpenProspero does), the read faults and the run
 * ends after "reading byte 0 next". If only 4 KiB went, the read returns the marker.
 * Expected output: tests/experiments/pages16k_unmap.expected (blank until run on the console).
 */
#include "ps4abi.h"

static long sys6(long nr, long a, long b, long c, long d, long e, long f, int *failed)
{
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    register long r9 __asm__("r9") = f;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=r"(carry), "+r"(r10), "+r"(r8), "+r"(r9)
                     : "D"(a), "S"(b), "d"(c)
                     : "rcx", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

void ps4abi_main(void)
{
    int f;
    long rc;
    long a = sys6(477, 0, 0x4000, 3, 0x1002, -1, 0, &f);
    if (f) {
        ps4abi_record("unmap", "mmap failed %ld", a);
        return;
    }
    ((volatile char *)a)[0] = 0x5a;
    rc = sys6(73, a + 0x1000, 0x1000, 0, 0, 0, 0, &f);
    ps4abi_record("unmap", "munmap(+0x1000, 0x1000) rc %ld failed %d; reading byte 0 next", rc, f);
    ps4abi_record("unmap", "byte 0 reads 0x%x: only 4 KiB was unmapped", (unsigned)((volatile unsigned char *)a)[0]);
}
