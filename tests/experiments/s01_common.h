/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Shared by the S01 console experiments (op-5ry.5): raw syscalls with up to six arguments and the
 * ioctl layouts READ from libSceGnmDriver and libSceVideoOut 11.00 (docs/research/s01-gpu-videoout.md).
 * The layouts are this repository's reading, not a measurement; the console's answer is the point.
 * A payload has no writable data, so all state stays on the stack.
 */
#ifndef S01_COMMON_H
#define S01_COMMON_H
#include "ps4abi.h"

static inline long s01_sys6(long nr, long a, long b, long c, long d, long e, long f, int *failed)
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

#define S01_SYS_OPEN 5
#define S01_SYS_CLOSE 6
#define S01_SYS_IOCTL 54
#define S01_SYS_MMAP 477
#define S01_O_RDWR 2
#define S01_MAP_SHARED 1

static inline long s01_ioctl(int fd, unsigned long cmd, void *arg, int *failed)
{
    return s01_sys6(S01_SYS_IOCTL, fd, (long)cmd, (long)arg, 0, 0, 0, failed);
}

static inline void s01_fill(void *p, unsigned char v, ps4abi_size n)
{
    volatile unsigned char *b = p;
    while (n--)
        *b++ = v;
}

/* /dev/gc, group 0x81 (libSceGnmDriver sub_5880 / sub_5940 / sub_8b0). */
#define S01_GC_SUBMIT 0xc0108102UL          /* struct s01_gc_submit, 16 bytes */
#define S01_GC_SUBMIT_FLIP 0xc020810cUL     /* struct s01_gc_submit_flip, 32 bytes */
#define S01_GC_PRE_SUBMIT 0xc0088101UL      /* {u32 0, u32 0}, before submit types 5 and 6 */
#define S01_GC_INFO16 0xc010810bUL          /* 16 bytes out */
#define S01_GC_SUBMIT_DONE 0xc0048116UL     /* u32 0 */

/* One IB packet as libSceGnmDriver builds it: PM4 type-3 INDIRECT_BUFFER (0x3F, DCB) or
 * INDIRECT_BUFFER_CONST (0x33, CCB), the address split low 32 / bits 39:32, the size in dwords in
 * bits 19:0 of the last dword. GnmDriver leaves dw2[31:8] and dw3[31:20] as whatever the stack held. */
struct s01_ib {
    ps4abi_u32 header, addr_lo, addr_hi, size_dw;
};

struct s01_gc_submit {
    ps4abi_u32 queue, count;
    ps4abi_u64 packets;
};

struct s01_gc_submit_flip {
    ps4abi_u32 queue, count;
    ps4abi_u64 packets, flip_token;
    ps4abi_u32 zero, pad;
};

#define S01_PM4_IB 0xC0023F00u
#define S01_PM4_IB_CONST 0xC0023300u
#define S01_PM4_NOP2 0xC0021000u
#define S01_PM4_WRITE_DATA 0xC0033700u
#define S01_WRITE_DATA_MEM 0x500u

/* /dev/dce: one multiplexed request (libSceVideoOut sub_580, sub_1550) and the flip ioctl
 * (sub_7770). */
#define S01_DCE_REQ 0xc0308203UL            /* struct s01_dce_req, 48 bytes */
#define S01_DCE_FLIP 0xc0488204UL           /* struct s01_dce_flip, 72 bytes */

struct s01_dce_req {
    ps4abi_u32 subcmd, pad;
    ps4abi_u64 handle, a, b, c, d;
};

struct s01_dce_flip {
    ps4abi_u64 handle, index;
    ps4abi_u32 flip_mode, pad0;
    ps4abi_u64 flip_arg, zero0;
    ps4abi_u32 has_eop, pad1;
    ps4abi_u64 eop, zero1, status;
};
#endif
