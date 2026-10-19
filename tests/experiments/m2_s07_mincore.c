/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-5ry.56 (b): vector stride and per-byte values, without reading an unmapped page.
 * 78 is mincore in FreeBSD syscalls.master at tools/pins commit
 * 03d26200a599dfab5dfe4a1b5f1d2356d6210ef7. Console support remains a hypothesis.
 * A fresh 32 KiB anonymous map, only [0,0x1000) touched. Probe lengths 32K/4K/16K.
 * All 64 vector bytes are reported, including sentinels; prefix count is inferred
 * from changed bytes (0xa5 includes reserved bits, not an ordinary mincore value).
 * Do not interpret an error's partial vector as a successful result.
 * OpenProspero currently routes 78 to ENOSYS; sce_vm.c has no mincore adapter.
 * Empty .expected until a person runs this on the console. No deliberate user fault.
 */
#include "ps4abi.h"

/* r8/r9/r10 are destroyed by the console syscall path as well as rcx/r11. */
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
    unsigned char vec[64];
    long lengths[3] = { 0x8000, 0x1000, 0x4000 };
    long a, rc;
    int f, n, i, prefix, changed;
    a = sys6(477, 0, 0x8000, 3, 0x1002, -1, 0, &f);
    ps4abi_record("mincore", "mmap 32KiB rc %ld failed %d low14 0x%lx (OpenProspero: aligned low14=0)", a, f, f ? 0UL : (a & 0x3fffUL));
    if (f)
        return;
    for (i = 0; i < 0x1000; i++)
        ((volatile unsigned char *)a)[i] = 0x5a;
    for (n = 0; n < 3; n++) {
        for (i = 0; i < 64; i++)
            vec[i] = 0xa5;
        rc = sys6(78, a, lengths[n], (long)vec, 0, 0, 0, &f);
        for (prefix = 0; prefix < 64 && vec[prefix] != 0xa5; prefix++)
            ;
        changed = 0;
        for (i = 0; i < 64; i++)
            changed += vec[i] != 0xa5;
        ps4abi_record("mincore", "len 0x%lx rc %ld failed %d changed-prefix %d changed-total %d (OpenProspero: ENOSYS 78, untouched vector)", lengths[n], rc, f, prefix, changed);
        for (i = 0; i < 64; i += 8)
            ps4abi_record("mincore", "len 0x%lx rc %ld failed %d vec[%d..+7] %02x %02x %02x %02x %02x %02x %02x %02x (OpenProspero: all a5)",
                          lengths[n], rc, f, i, (unsigned)vec[i], (unsigned)vec[i+1],
                          (unsigned)vec[i+2], (unsigned)vec[i+3], (unsigned)vec[i+4],
                          (unsigned)vec[i+5], (unsigned)vec[i+6], (unsigned)vec[i+7]);
    }
    rc = sys6(73, a, 0x8000, 0, 0, 0, 0, &f);
    ps4abi_record("mincore", "munmap rc %ld failed %d (OpenProspero: 0)", rc, f);
}
