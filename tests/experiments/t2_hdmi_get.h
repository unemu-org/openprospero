/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * Shared transport for the single-GET AV research experiments. No device setup.
 */
#ifndef T2_HDMI_GET_H
#define T2_HDMI_GET_H

#include "ps4abi.h"

struct av_byte {
    unsigned char before;
    unsigned char value;
    unsigned char after;
};

static inline long av_sys4(long nr, long a, long b, long c, long d, int *failed)
{
    register long r10 __asm__("r10") = d;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=r"(carry), "+r"(r10)
                     : "D"(a), "S"(b), "d"(c)
                     : "rcx", "r8", "r9", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

static inline long av_open(const char *tag)
{
    int failed;
    long rc = av_sys4(5, (long)"/dev/hdmi", 0, 0, 0, &failed);
    ps4abi_record(tag, "open O_RDONLY rc %ld failed %d", rc, failed);
    return failed ? -1 : rc;
}

static inline void av_close(const char *tag, long fd)
{
    int failed;
    long rc = av_sys4(6, fd, 0, 0, 0, &failed);
    ps4abi_record(tag, "close rc %ld failed %d", rc, failed);
}

static inline void av_byte_report(const char *tag, const char *name,
                                 const struct av_byte *b)
{
    ps4abi_record(tag, "%s value 0x%x guards 0x%x 0x%x", name,
                  (unsigned)b->value, (unsigned)b->before, (unsigned)b->after);
}

#endif
