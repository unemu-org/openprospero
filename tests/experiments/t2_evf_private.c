/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-gf6.30 review follow-up: semantics of private (no 0x100) event flags on retail 11.00.
 * Only flags this process creates: duplicate create of a private name (0x21 twice, 0x21 then
 * 0x121, 0x121 then 0x21), creator close of a private flag, create with an empty name. Every
 * created flag is deleted. Raw syscalls 538 create(name, attr, bits), 539 delete, 541 close; no relocations.
 *
 * ps4abi table
 */
#include "ps4abi.h"

static long sys6(long nr, long a, long b, long c, long d, long e, int *failed)
{
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=r"(carry), "+r"(r10), "+r"(r8)
                     : "D"(a), "S"(b), "d"(c)
                     : "rcx", "r9", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

static long create(const char *tag, const char *name, unsigned attr)
{
    int f;
    long rc = sys6(538, (long)name, attr, 0, 0, 0, &f);
    ps4abi_record("evfp", "%s create '%s' attr 0x%x -> %s 0x%lx", tag, name, attr, f ? "errno" : "ok", rc);
    return f ? -1 : rc;
}

static void call1(const char *tag, int nr, long id)
{
    int f;
    long rc;
    if (id < 0)
        return;
    rc = sys6(nr, id, 0, 0, 0, 0, &f);
    ps4abi_record("evfp", "%s %s 0x%lx -> %s %ld", tag, nr == 539 ? "delete" : "close", id, f ? "errno" : "ok", rc);
}

void ps4abi_main(void)
{
    long a, b;
    a = create("P1.first", "OpEvfPrivA", 0x21);
    b = create("P1.dup-private", "OpEvfPrivA", 0x21);
    call1("P1", 539, b);
    call1("P1", 539, a);
    a = create("P2.first-private", "OpEvfPrivB", 0x21);
    b = create("P2.dup-shared", "OpEvfPrivB", 0x121);
    call1("P2", 539, b);
    call1("P2", 539, a);
    a = create("P3.first-shared", "OpEvfPrivC", 0x121);
    b = create("P3.dup-private", "OpEvfPrivC", 0x21);
    call1("P3", 539, b);
    call1("P3", 539, a);
    a = create("P4.private", "OpEvfPrivD", 0x21);
    call1("P4.creator", 541, a);
    call1("P4.after-close", 539, a);
    a = create("P5.empty", "", 0x21);
    call1("P5", 539, a);
}
