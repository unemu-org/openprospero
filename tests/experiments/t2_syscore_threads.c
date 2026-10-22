/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-mol.20 console question: on a retail PS4 11.00, is SysCore's SceMdbg:Event thread simply
 * asleep in a read of /dev/metadbg during normal operation, and which descriptors does SysCore
 * hold? Read-only: sysctl kern.proc (202) for the process list, SysCore's threads (tdname, wmesg,
 * state) and its descriptor table (kern.proc.filedesc). It never opens /dev/metadbg (a second
 * reader could take SysCore's events) and changes nothing in any process.
 * Layouts are FreeBSD's kinfo_proc (1088 bytes: pid 0x48, stat 0x184, tdname 0x18a, wmesg 0x19b,
 * comm 0x1bf, tid 0x258) and kinfo_file (path 0x170), computed from stable/15 headers and assumed
 * unchanged since FreeBSD 9; the first record (own pid and comm) checks them.
 *
 * ps4-abi table
 */
#include "ps4abi.h"

typedef unsigned char u8;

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

#define SYS_GETPID 20
#define SYS_MUNMAP 73
#define SYS_SYSCTL 202
#define SYS_MMAP 477
#define BUF (2UL << 20)

static int i32(const u8 *p) { return *(const int *)p; }

static int same(const char *a, const char *b)
{
    while (*a && *a == *b) { a++; b++; }
    return *a == *b;
}

static long query(int a, int b, int c, int d, u8 *buf, int *failed)
{
    int mib[4];
    ps4abi_size len = BUF;
    long rc;
    mib[0] = a; mib[1] = b; mib[2] = c; mib[3] = d;
    rc = sys6(SYS_SYSCTL, (long)mib, 4, (long)buf, (long)&len, 0, 0, failed);
    return *failed ? rc : (long)len;
}

void ps4abi_main(void)
{
    u8 *buf;
    long n, off;
    int f, me, syscore = -1, size;

    buf = (u8 *)sys6(SYS_MMAP, 0, BUF, 3, 0x1002, -1, 0, &f);
    if (f) {
        ps4abi_record("sct", "mmap errno %ld", (long)buf);
        return;
    }
    me = (int)sys6(SYS_GETPID, 0, 0, 0, 0, 0, 0, &f);
    n = query(1, 14, 1, me, buf, &f);
    if (f || n < 0x440) {
        ps4abi_record("sct", "self query failed %d n %ld", f, n);
        goto out;
    }
    ps4abi_record("sct", "self pid %d structsize %d pid@0x48 %d comm %s", me, i32(buf), i32(buf + 0x48),
                  (const char *)(buf + 0x1bf));

    n = query(1, 14, 8, 0, buf, &f);
    if (f) {
        ps4abi_record("sct", "proc list errno %ld", n);
        goto out;
    }
    for (off = 0; off + 0x440 <= n; off += size) {
        size = i32(buf + off);
        if (size < 0x440)
            break;
        ps4abi_record("sct", "proc %d %s", i32(buf + off + 0x48), (const char *)(buf + off + 0x1bf));
        if (same((const char *)(buf + off + 0x1bf), "SceSysCore.elf"))
            syscore = i32(buf + off + 0x48);
    }
    ps4abi_record("sct", "syscore pid %d", syscore);
    if (syscore < 0)
        goto out;

    /* Thread records: kern.proc.pid_td (17) first, then the whole-table nodes with threads
     * (KERN_PROC_PROC|INC_THREAD 24, KERN_PROC_ALL|INC_THREAD 16) filtered to SysCore. */
    {
        int variant;
        for (variant = 0; variant < 3; variant++) {
            int sub = variant == 0 ? 17 : variant == 1 ? 24 : 16;
            int found = 0;
            n = query(1, 14, sub, variant == 0 ? syscore : 0, buf, &f);
            if (f) {
                ps4abi_record("sct", "threads node %d errno %ld", sub, n);
                continue;
            }
            for (off = 0; off + 0x440 <= n; off += size) {
                size = i32(buf + off);
                if (size < 0x440)
                    break;
                if (i32(buf + off + 0x48) != syscore)
                    continue;
                found++;
                ps4abi_record("sct", "node %d thread tid %d stat %u tdname %s wmesg %s", sub,
                              i32(buf + off + 0x258), (unsigned)buf[off + 0x184],
                              (const char *)(buf + off + 0x18a), (const char *)(buf + off + 0x19b));
            }
            ps4abi_record("sct", "threads node %d bytes %ld syscore records %d", sub, n, found);
            if (found > 1)
                break;
        }
    }

    n = query(1, 14, 33, syscore, buf, &f);
    if (f) {
        ps4abi_record("sct", "filedesc errno %ld", n);
    } else {
        for (off = 0; off + 0x170 <= n; off += size) {
            size = i32(buf + off);
            if (size <= 0)
                break;
            ps4abi_record("sct", "fd %d type %d path %s", i32(buf + off + 8), i32(buf + off + 4),
                          size > 0x170 ? (const char *)(buf + off + 0x170) : "");
        }
    }
out:
    sys6(SYS_MUNMAP, (long)buf, BUF, 0, 0, 0, 0, &f);
}
