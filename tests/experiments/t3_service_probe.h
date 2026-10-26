/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * Shared stack-only helpers for the supervisor-run T3 read-only probes.
 */
#ifndef T3_SERVICE_PROBE_H
#define T3_SERVICE_PROBE_H
#include "ps4abi.h"

typedef ps4abi_u64 Q;
#define GUARD 0x7254335365727663UL
#define POISON 0xa5a5a5a5a5a5a5a5UL
struct answer { long value; int carry; };
struct scalar { Q pre, value, post; };

static inline struct answer raw6(long nr, long a, long b, long c,
                                 long d, long e, long f)
{
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    register long r9 __asm__("r9") = f;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
        : "+a"(nr), "=qm"(carry), "+d"(c), "+r"(r10), "+r"(r8), "+r"(r9)
        : "D"(a), "S"(b)
        : "rcx", "r11", "memory", "cc");
    return (struct answer){nr, carry != 0};
}
static inline void fill(void *p, unsigned char value, Q size)
{
    unsigned char *b = p;
    while (size--) *b++ = value;
}
static inline Q word(const unsigned char *p)
{
    Q v = 0;
    for (unsigned i = 0; i < 8; ++i) v |= (Q)p[i] << (i * 8);
    return v;
}
static inline struct scalar scalar(void)
{
    return (struct scalar){GUARD, POISON, GUARD};
}
static inline int intact(const struct scalar *s)
{
    return s->pre == GUARD && s->post == GUARD;
}
static inline long own_pid(void)
{
    struct answer r = raw6(20, 0, 0, 0, 0, 0, 0);
    ps4abi_record("svc", "getpid rc %ld carry %d", r.value, r.carry);
    return !r.carry && r.value > 0 && r.value < 100000 ? r.value : -1;
}
#endif
