/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Shared by the S03 console experiments (op-5ry.7): raw kevent (363) with the 32-byte struct the
 * console uses, and one line per event as the kernel returned it. Layouts and filter numbers are
 * READ from libkernel / libSceGnmDriver / libSceVideoOut 11.00 (docs/research/s03-equeue.md); a
 * payload has no writable data, so all state stays on the stack.
 */
#ifndef S03_COMMON_H
#define S03_COMMON_H
#include "ps4abi.h"

struct s03_kev {
    ps4abi_u64 ident;
    short filter;
    unsigned short flags;
    ps4abi_u32 fflags;
    long data;
    ps4abi_u64 udata;
};

struct s03_ts {
    long sec, nsec;
};

static inline long s03_sys6(long nr, long a, long b, long c, long d, long e, long f, int *failed)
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

static inline void s03_set(struct s03_kev *k, ps4abi_u64 ident, short filter, unsigned short flags,
                           ps4abi_u32 fflags, long data, ps4abi_u64 udata)
{
    k->ident = ident;
    k->filter = filter;
    k->flags = flags;
    k->fflags = fflags;
    k->data = data;
    k->udata = udata;
}

/* kevent(kq, changes, nchanges, events, nevents, timeout in ns; < 0 = none). */
static inline long s03_kevent(int kq, struct s03_kev *ch, int nch, struct s03_kev *ev, int nev,
                              long ns, int *failed)
{
    struct s03_ts t;
    t.sec = ns / 1000000000L;
    t.nsec = ns % 1000000000L;
    return s03_sys6(363, kq, (long)ch, nch, (long)ev, nev, ns < 0 ? 0 : (long)&t, failed);
}

static inline void s03_print(const char *tag, const char *step, const struct s03_kev *e, long n)
{
    long i;
    for (i = 0; i < n && i < 8; i++)
        ps4abi_record(tag, "%s ev %ld ident 0x%lx filter %d flags 0x%x fflags 0x%x data 0x%lx udata 0x%lx", step,
                      i, e[i].ident, (int)e[i].filter, (unsigned)e[i].flags, e[i].fflags, (ps4abi_u64)e[i].data,
                      e[i].udata);
}
#endif
