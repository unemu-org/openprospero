/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-mol.13 console questions (docs/research/t2-budgets.md section 4): what the budget family
 * answers in GoldHEN's elevated host process. Read-only: 609 (own budget id), 610 (process type),
 * 650 (type of a budget), 570 (budget table query, own id and limit tables -1..-5), and an
 * evf_open (540) + non-clearing evf_trywait (543, mode OR without clear bits) + evf_close (541) of
 * SceBootStatusFlags. No 568/569/571 and no evf set/clear/delete. Raw syscalls, no relocations.
 *
 * ps4abi table
 */
#include "ps4abi.h"

typedef unsigned long u64;

static long sys4(long nr, long a, long b, long c, long d, int *failed)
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

static void fill(void *p, unsigned char v, unsigned long n)
{
    volatile unsigned char *b = p;
    while (n--)
        *b++ = v;
}

static void table(long id, int want)
{
    u64 e[11 * 3];
    int count = want, f, i;
    long rc;
    fill(e, 0xa5, sizeof e);
    rc = sys4(570, id, (long)e, (long)&count, 0, &f);
    ps4abi_record("budget", "570 id %ld want %d rc %ld carry %d count %d", id, want, rc, f, count);
    if (f)
        return;
    for (i = 0; i < count && i < 11; i++)
        ps4abi_record("budget", "570 id %ld entry %d w0 0x%lx w1 0x%lx w2 0x%lx", id, i, e[i * 3], e[i * 3 + 1],
                      e[i * 3 + 2]);
}

void ps4abi_main(void)
{
    u64 buf[2], result = 0xa5a5a5a5a5a5a5a5UL;
    long rc, id, evf;
    int f;

    fill(buf, 0xa5, sizeof buf);
    id = sys4(609, (long)buf, 0, 0, 0, &f);
    ps4abi_record("budget", "609 rc %ld carry %d buf 0x%lx 0x%lx", id, f, buf[0], buf[1]);
    rc = sys4(610, -1, 0, 0, 0, &f);
    ps4abi_record("budget", "610(-1) rc %ld carry %d", rc, f);
    if (!f || id >= 0) {
        rc = sys4(650, id, 0, 0, 0, &f);
        ps4abi_record("budget", "650(%ld) rc %ld carry %d", id, rc, f);
    }
    table(id, 11);
    table(id, 1);
    table(-1, 11);
    table(-2, 11);
    table(-3, 11);
    table(-4, 11);
    table(-5, 11);

    evf = sys4(540, (long)"SceBootStatusFlags", 0, 0, 0, &f);
    ps4abi_record("budget", "evf_open SceBootStatusFlags rc %ld carry %d", evf, f);
    if (!f) {
        rc = sys4(543, evf, -1, 2, (long)&result, &f);
        ps4abi_record("budget", "evf_trywait rc %ld carry %d pattern 0x%lx", rc, f, result);
        rc = sys4(541, evf, 0, 0, 0, &f);
        ps4abi_record("budget", "evf_close rc %ld carry %d", rc, f);
    }
}
