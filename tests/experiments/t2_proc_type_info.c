/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-mol.19: identify GoldHEN's host and read its 612 flags, 587 authinfo and 610 ptype.
 * Read-only raw syscalls: no target-process injection, exec, budget changes or device opens.
 * 612 has no pid argument: this measures the host, not fs_cleaner or SysCore. GoldHEN may
 * elevate the host's identity; record its version alongside the capture. No result is assumed.
 * kern.proc.pid layout follows t2_syscore_threads.c: structsize +0, pid +0x48, comm +0x1bf,
 * expected size 0x440. Raw lengths/fields and bounded comm expose a different layout safely.
 * Stack buffers and direct references only; build_payload must reject relocations/writable data.
 *
 * ps4-abi table
 */
#include "ps4abi.h"

typedef unsigned char u8;
typedef ps4abi_u32 u32;
typedef ps4abi_u64 u64;

#define CANARY 0xa5a5a5a5a5a5a5a5UL
#define PROC_CAP 4096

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

static void fill(void *p, unsigned long n)
{
    volatile u8 *b = p;
    while (n--)
        *b++ = 0xa5;
}

static void proc_type(unsigned long size, int attempt)
{
    /* At least 0x40 bytes for the invalid-size control, followed by guards. */
    u64 buf[10];
    long rc;
    int f, i, unchanged;

    fill(buf, sizeof buf);
    buf[0] = size;
    rc = sys6(612, (long)buf, 0, 0, 0, 0, 0, &f);
    unchanged = buf[0] == size;
    for (i = 1; i < 10; i++)
        unchanged &= buf[i] == CANARY;
    ps4abi_record("ptype", "612 size 0x%lx attempt %d rc %ld carry %d size-out 0x%lx"
                  " u32@8 0x%x flags@c 0x%x unchanged %d", size, attempt, rc, f, buf[0],
                  (u32)buf[1], (u32)(buf[1] >> 32), unchanged);
    for (i = 2; i < 10; i++)
        ps4abi_record("ptype", "612 size 0x%lx attempt %d +0x%x 0x%lx", size, attempt, i * 8, buf[i]);
}

static void authinfo(long pid)
{
    u64 buf[19]; /* 0x88-byte result and two guard words. */
    long rc;
    int f, i, unchanged = 1;

    fill(buf, sizeof buf);
    rc = sys6(587, pid, (long)buf, 0, 0, 0, 0, &f);
    for (i = 0; i < 19; i++)
        unchanged &= buf[i] == CANARY;
    ps4abi_record("ptype", "587 pid %ld rc %ld carry %d unchanged %d guard@88 0x%lx"
                  " guard@90 0x%lx", pid, rc, f, unchanged, buf[17], buf[18]);
    /* Include authid, every caps/attrs word and the unknown tail, even on error. */
    for (i = 0; i < 17; i++)
        ps4abi_record("ptype", "587 pid %ld +0x%x 0x%lx", pid, i * 8, buf[i]);
}

static void self_record(long me)
{
    u64 buf[PROC_CAP / 8 + 2];
    unsigned long n = PROC_CAP;
    const u8 *bytes = (const u8 *)buf;
    int mib[4], f, size, pid, i;
    char comm[20];
    long rc;

    fill(buf, sizeof buf);
    mib[0] = 1; mib[1] = 14; mib[2] = 1; mib[3] = (int)me;
    rc = sys6(202, (long)mib, 4, (long)buf, (long)&n, 0, 0, &f);
    ps4abi_record("ptype", "kern.proc self rc %ld carry %d len %lu cap %u"
                  " guard 0x%lx 0x%lx", rc, f, n, PROC_CAP,
                  buf[PROC_CAP / 8], buf[PROC_CAP / 8 + 1]);
    if (f || n < 0x1bf + sizeof comm || n > PROC_CAP)
        return;
    size = *(const int *)bytes;
    pid = *(const int *)(bytes + 0x48);
    for (i = 0; i < (int)sizeof comm - 1; i++)
        comm[i] = (char)bytes[0x1bf + i];
    comm[i] = 0;
    ps4abi_record("ptype", "self pid %ld structsize %d pid@48 %d comm %s layout-ok %d",
                  me, size, pid, comm, size == 0x440 && n >= 0x440 && pid == me);
}

void ps4abi_main(void)
{
    long me, rc;
    int f;

    me = sys6(20, 0, 0, 0, 0, 0, 0, &f);
    ps4abi_record("ptype", "getpid rc %ld carry %d", me, f);
    if (f)
        return;
    self_record(me);
    proc_type(0x10, 1);
    proc_type(0x10, 2);
    proc_type(0x40, 1);
    authinfo(0);
    authinfo(me);
    rc = sys6(610, me, 0, 0, 0, 0, 0, &f);
    ps4abi_record("ptype", "610 self %ld rc %ld carry %d", me, rc, f);
    rc = sys6(610, -1, 0, 0, 0, 0, 0, &f);
    ps4abi_record("ptype", "610 pid -1 rc %ld carry %d", rc, f);
}
