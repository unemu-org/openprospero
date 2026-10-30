/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S27 authinfo question (docs/research/s27-home.md): what identity (587 authinfo) and process
 * type (610) the retail first-boot daemons have. VideoRecording (NPXS21003) is refused by
 * ShellCore in the VM because the default title profile lacks capability bit 62; the policy
 * needs measured profiles, not invented bits. Read-only: 587, 610 and kern.proc.appinfo
 * ({1, 14, 35, pid}, 0x48 B, which names the title) for every process except
 * the services t2_authinfo_services already measured, found through kern.proc (202); every
 * process name is listed first. A refusal (errno) is recorded as such. No writes, no injection.
 *
 * ps4abi table
 */
#include "ps4abi.h"

typedef unsigned char u8;
typedef unsigned long u64;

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
    if (!f)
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
        if (!f)
            for (i = 0; i < (int)(sizeof app / sizeof app[0]); i++)
                ps4abi_record("svcauth", "%s pid %d app+0x%x 0x%lx", comm, pid, i * 8, app[i]);
    }
}

void ps4abi_main(void)
{
    int mib[4] = {1, 14, 8, 0};
    u64 len = 1 << 18;
    long rc, off;
    int f;
    u8 *buf = (u8 *)sys6(477, 0, 1 << 18, 3, 0x1002, -1, 0, &f);
    if (f) {
        ps4abi_record("svcauth", "mmap errno %ld", (long)buf);
        return;
    }
    rc = sys6(202, (long)mib, 4, (long)buf, (long)&len, 0, 0, &f);
    if (f) {
        ps4abi_record("svcauth", "kern.proc errno %ld", rc);
        return;
    }
    for (off = 0; off + 0x440 <= (long)len; off += *(int *)(buf + off)) {
        const char *comm = (const char *)(buf + off + 0x1bf);
        int pid = *(int *)(buf + off + 0x48);
        if (*(int *)(buf + off) < 0x440)
            break;
        ps4abi_record("svcauth", "proc pid %d comm %s", pid, comm);
        if (!(same(comm, "SceSysCore.elf") || same(comm, "SceShellCore") || same(comm, "mini-syscore.elf") ||
              same(comm, "SceSysAvControl.elf") || same(comm, "orbis_audiod.elf") || same(comm, "fs_cleaner.elf") ||
              same(comm, "GnmCompositor.elf") || same(comm, "SceVdecProxy.elf") || same(comm, "SceVencProxy.elf")))
            identity(pid, comm);
    }
}
