/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Shared by the S04 console experiments: raw dynlib syscalls with up to four arguments (the
 * ps4abi runtime's helper takes three; r10 carries the fourth), and the 608 layout READ from
 * libkernel 11.00 (docs/research/s04-dynlib.md; kernel/sys/compat/sce/sce_dynlib.h).
 */
#ifndef S04_DYNLIB_COMMON_H
#define S04_DYNLIB_COMMON_H
#include "ps4abi.h"

static inline long s04_sys4(long nr, long a, long b, long c, long d, int *failed)
{
    register long r10 __asm__("r10") = d;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=r"(carry), "+r"(r10)
                     : "D"(a), "S"(b), "d"(c)
                     : "rcx", "r11", "r8", "r9", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

struct s04_info_ex {
    ps4abi_u64 size;
    char name[256];
    ps4abi_u32 handle, tls_index;
    ps4abi_u64 tls_init_addr;
    ps4abi_u32 tls_init_size, tls_size, tls_offset, tls_align;
    ps4abi_u64 init_proc, fini_proc, reserved[2], eh_frame_hdr_addr, eh_frame_addr;
    ps4abi_u32 eh_frame_hdr_size, eh_frame_size;
    struct { ps4abi_u64 addr; ps4abi_u32 size, prot; } segments[4];
    ps4abi_u32 segment_count, ref_count;
};

static inline void s04_zero(void *p, ps4abi_size n)
{
    unsigned char *b = p;
    while (n--)
        *b++ = 0;
}
#endif
