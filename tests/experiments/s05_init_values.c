/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S05 console experiment E1 (op-5ry.9): the values libkernel 11.00's start-up reads, from inside a
 * running homebrew process (docs/research/s05-init-libkernel.md). The payload runs after start-up,
 * so it asks the same questions again rather than watching them.
 *   V1 sysctl {CTL_KERN, 37} (kern.arandom), 64 bytes: rc and length (libkernel aborts unless 64)
 *   V2 sysctl {CTL_KERN, KERN_PROC, 35, pid}, 0x48 bytes (sceKernelGetAppInfo; FreeBSD 35 is
 *      KERN_PROC_ENV): rc, length, 9 raw qwords
 *   V3 sysctl {CTL_KERN, KERN_PROC, 41}, 4 bytes (READ 0x29fe8; FreeBSD 41 is KERN_PROC_SIGTRAMP and
 *      takes a pid): rc, length, value
 *   V4 sysctl {CTL_KERN, KERN_PROC, 36 (KERN_PROC_AUXV in FreeBSD), pid}: the process's auxv pairs
 *   V5 598 get_proc_param and sceKernelGetProcParam: the procparam's first 0x50 bytes as 10 qwords;
 *      sceKernelGetCompiledSdkVersion
 *   V6 585 is_in_sandbox, 602 randomized_path (buffer, length), 586(-1), 612 get_proc_type_info
 *      (0x40-byte buffer), 605 workaround8849
 * Expected output: tests/experiments/s05_init_values.expected (blank until run on the console).
 */
#include "ps4abi.h"

static long s05_sys6(long nr, long a, long b, long c, long d, long e, long f, int *failed)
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

typedef void *(*s05_pp)(void);
typedef int (*s05_sdk)(int *ver);

static long s05_sysctl(int *mib, int n, void *out, ps4abi_size *len, int *failed)
{
    return s05_sys6(202, (long)mib, n, (long)out, (long)len, 0, 0, failed);
}

void ps4abi_main(void)
{
    s05_pp getpp = (s05_pp)ps4abi_call("s05", "sceKernelGetProcParam");
    s05_sdk getsdk = (s05_sdk)ps4abi_call("s05", "sceKernelGetCompiledSdkVersion");
    ps4abi_u64 q[64];
    ps4abi_size len;
    int mib[4], f, pid, i, sdk = 0;
    long rc;

    pid = (int)s05_sys6(20, 0, 0, 0, 0, 0, 0, &f);
    mib[0] = 1; mib[1] = 37; len = 64;
    rc = s05_sysctl(mib, 2, q, &len, &f);
    ps4abi_record("init", "V1 kern.arandom rc %ld failed %d len %lu", rc, f, len);

    mib[0] = 1; mib[1] = 14; mib[2] = 35; mib[3] = pid; len = 0x48;
    for (i = 0; i < 9; i++) q[i] = 0xa5a5a5a5a5a5a5a5UL;
    rc = s05_sysctl(mib, 4, q, &len, &f);
    ps4abi_record("init", "V2 appinfo rc %ld failed %d len %lu %lx %lx %lx %lx %lx %lx %lx %lx %lx", rc, f, len,
                  q[0], q[1], q[2], q[3], q[4], q[5], q[6], q[7], q[8]);

    mib[0] = 1; mib[1] = 14; mib[2] = 41; len = 4; q[0] = ~0UL;
    rc = s05_sysctl(mib, 3, q, &len, &f);
    ps4abi_record("init", "V3 {1,14,41} rc %ld failed %d len %lu value 0x%x", rc, f, len, (ps4abi_u32)q[0]);

    mib[0] = 1; mib[1] = 14; mib[2] = 36; mib[3] = pid; len = sizeof(q);
    rc = s05_sysctl(mib, 4, q, &len, &f);
    ps4abi_record("init", "V4 auxv rc %ld failed %d len %lu", rc, f, len);
    for (i = 0; !f && i + 1 < (int)(len / 8) && i < 60; i += 2)
        ps4abi_record("init", "V4 auxv type %lu value 0x%lx", q[i], q[i + 1]);

    rc = s05_sys6(598, (long)q, 0, 0, 0, 0, 0, &f);
    ps4abi_record("init", "V5 598 rc 0x%lx failed %d out 0x%lx", rc, f, q[0]);
    if (getpp) {
        ps4abi_u64 *pp = getpp();
        ps4abi_record("init", "V5 procparam %p", pp);
        if (pp)
            for (i = 0; i < 10; i += 2)
                ps4abi_record("init", "V5 procparam +0x%x %lx %lx", i * 8, pp[i], pp[i + 1]);
    }
    if (getsdk) {
        rc = getsdk(&sdk);
        ps4abi_record("init", "V5 compiled sdk rc 0x%lx version 0x%x", rc, sdk);
    }

    rc = s05_sys6(585, 0, 0, 0, 0, 0, 0, &f);
    ps4abi_record("init", "V6 585 is_in_sandbox rc %ld failed %d", rc, f);
    len = 64;
    for (i = 0; i < 8; i++) q[i] = 0;
    rc = s05_sys6(602, (long)q, (long)&len, 0, 0, 0, 0, &f);
    ps4abi_record("init", "V6 602 randomized_path rc %ld failed %d len %lu text %s", rc, f, len, (char *)q);
    rc = s05_sys6(586, -1, 0, 0, 0, 0, 0, &f);
    ps4abi_record("init", "V6 586(-1) rc %ld failed %d", rc, f);
    for (i = 0; i < 8; i++) q[i] = 0;
    q[0] = 0x40;
    rc = s05_sys6(612, (long)q, 0, 0, 0, 0, 0, &f);
    ps4abi_record("init", "V6 612 rc %ld failed %d %lx %lx %lx %lx", rc, f, q[0], q[1], q[2], q[3]);
    rc = s05_sys6(605, 0, 0, 0, 0, 0, 0, &f);
    ps4abi_record("init", "V6 605 workaround8849 rc %ld failed %d", rc, f);
}
