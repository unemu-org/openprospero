/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Question: What identity (587 authinfo), process type (610) and appinfo does
 * retail PS4 11.00 CommonDialog app NPXS22010 (SceCdlgApp) have?
 * Context: op-q8o.20; docs/research/t6-library-census.md. The S27 daemon
 * snapshot ended at pid 61 and missed SceCdlgApp (pid 66 in
 * t2_syscore_threads.expected). NPXS22010 has no exec policy row in the VM.
 * Compare SceShellUI in the same snapshot; discover PIDs, never assume them.
 * Use the same privileged host as s27_authinfo_daemons.c; record refusals.
 * SAFETY LIMIT: One kern.proc listing (202, {1,14,8,0}); only exact comm
 * matches SceCdlgApp and SceShellUI are logged and queried, once per PID.
 * Read-only 587, 610 and kern.proc.appinfo (202, {1,14,35,pid}, 0x48 B).
 * No polling, launches, resumes, suspension, injection, identity changes or
 * writes to other processes. Only own buffer allocation/release and normal
 * runner logging. No 612: neither S27 nor t2_authinfo_* reads it; process
 * type flags remain unmeasured. Missing targets are reported, not launched.
 * Output retains S27's svcauth tag and record layout for fixture citations.
 * Retail record 2026-11-03 (right after a reboot): t6_authinfo_cdlg.expected.
 *
 * ps4abi table
 */
#include "ps4abi.h"

typedef unsigned char u8;
typedef unsigned long u64;

#define PROC_BUFFER_SIZE (1UL << 18)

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

static int same(const char *a, const char *b)
{
    while (*a && *a == *b) { a++; b++; }
    return *a == *b;
}

static void identity(int pid, const char *comm)
{
    u64 info[0x90 / 8];
    long rc;
    int f, i;
    for (i = 0; i < (int)(sizeof info / sizeof info[0]); i++)
        info[i] = 0xa5a5a5a5a5a5a5a5UL;
    rc = sys6(587, pid, (long)info, 0, 0, 0, 0, &f);
    ps4abi_record("svcauth", "%s pid %d 587 rc %ld failed %d", comm, pid, rc, f);
    if (!f && rc == 0)
        for (i = 0; i < 0x88 / 8; i++)
            ps4abi_record("svcauth", "%s +0x%x 0x%lx", comm, i * 8, info[i]);
    rc = sys6(610, pid, 0, 0, 0, 0, 0, &f);
    ps4abi_record("svcauth", "%s pid %d 610 rc %ld failed %d", comm, pid, rc, f);
    {
        int mib[4] = {1, 14, 35, 0};
        u64 app[0x48 / 8];
        u64 len = sizeof app;
        mib[3] = pid;
        for (i = 0; i < (int)(sizeof app / sizeof app[0]); i++)
            app[i] = 0;
        rc = sys6(202, (long)mib, 4, (long)app, (long)&len, 0, 0, &f);
        ps4abi_record("svcauth", "%s pid %d appinfo rc %ld failed %d len %lu", comm, pid, rc, f, len);
        if (!f && rc == 0 && len == sizeof app)
            for (i = 0; i < (int)(sizeof app / sizeof app[0]); i++)
                ps4abi_record("svcauth", "%s pid %d app+0x%x 0x%lx", comm, pid, i * 8, app[i]);
    }
}

void ps4abi_main(void)
{
    int mib[4] = {1, 14, 8, 0};
    u64 len = PROC_BUFFER_SIZE, off;
    long rc;
    int f, cdlg = 0, shellui = 0;
    u8 *buf = (u8 *)sys6(477, 0, PROC_BUFFER_SIZE, 3, 0x1002, -1, 0, &f);
    if (f) {
        ps4abi_record("svcauth", "mmap errno %ld", (long)buf);
        return;
    }
    rc = sys6(202, (long)mib, 4, (long)buf, (long)&len, 0, 0, &f);
    if (f) {
        ps4abi_record("svcauth", "kern.proc errno %ld", rc);
        goto done;
    }
    if (len > PROC_BUFFER_SIZE) {
        ps4abi_record("svcauth", "kern.proc oversized len %lu", len);
        goto done;
    }
    for (off = 0; off < len;) {
        int size, pid, i;
        char comm[20];
        if (len - off < 0x440) {
            ps4abi_record("svcauth", "kern.proc short record offset %lu", off);
            goto done;
        }
        size = *(int *)(buf + off);
        if (size < 0x440 || (u64)size > len - off) {
            ps4abi_record("svcauth", "kern.proc invalid record offset %lu size %d", off, size);
            goto done;
        }
        /* S27's PS4 11.00 kinfo_proc offsets; bound the comm string. */
        for (i = 0; i < (int)sizeof comm - 1; i++)
            comm[i] = (char)buf[off + 0x1bf + i];
        comm[sizeof comm - 1] = 0;
        pid = *(int *)(buf + off + 0x48);
        if (same(comm, "SceCdlgApp") || same(comm, "SceShellUI")) {
            ps4abi_record("svcauth", "proc pid %d comm %s", pid, comm);
            identity(pid, comm);
            if (same(comm, "SceCdlgApp")) cdlg++;
            else shellui++;
        }
        off += (u64)size;
    }
    if (!cdlg) ps4abi_record("svcauth", "SceCdlgApp not found");
    if (!shellui) ps4abi_record("svcauth", "SceShellUI not found");
done:
    rc = sys6(73, (long)buf, PROC_BUFFER_SIZE, 0, 0, 0, 0, &f);
    if (f) ps4abi_record("svcauth", "munmap errno %ld", rc);
}
