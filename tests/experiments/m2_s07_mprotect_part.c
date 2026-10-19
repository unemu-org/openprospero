/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-5ry.56 (c): does mprotect(+0x1000,0x1000,R) protect the whole 16 KiB?
 * Raw calls: 477 mmap, 74 mprotect, 202 sysctl(hw.pagesize), 73 munmap.
 * Markers are read before any change. Kernel copyout probes at +0 and +0x3000
 * have RW controls before and after R. An EFAULT only in the R phase establishes
 * the lost write permission without SIGSEGV. No raw sigaction/si_addr needed;
 * installing a handler would also require a verified console signal trampoline.
 * Empty .expected until a person runs this on the console. No deliberate user fault.
 */
#include "ps4abi.h"

/* r8/r9/r10 are destroyed by the console syscall path as well as rcx/r11. */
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

/* A kernel copyout tests write permission without a fault in user mode.
 * mincore/msync do not report PROT_WRITE; mprotect has no query operation.
 * A fresh length is required for every sysctl, including after EFAULT.
 */
static int writable(long addr, const char *phase)
{
    int mib[2] = { 6, 7 }, f;
    ps4abi_size len = sizeof(int);
    long rc = sys6(202, (long)mib, 2, addr, (long)&len, 0, 0, &f);
    ps4abi_record("protect", "%s copyout addr 0x%lx rc %ld failed %d len %lu (OpenProspero: RW=0; R=EFAULT 14)", phase, addr, rc, f, len);
    return !f && rc == 0 && len == sizeof(int);
}

void ps4abi_main(void)
{
    int f, w0, w3;
    long rc, a = sys6(477, 0, 0x4000, 3, 0x1002, -1, 0, &f);
    ps4abi_record("protect", "mmap 16KiB rc %ld failed %d low14 0x%lx (OpenProspero: aligned low14=0)", a, f, f ? 0UL : (a & 0x3fffUL));
    if (f)
        return;
    if ((a & 0x3fff) != 0)
        goto cleanup;
    ((volatile unsigned char *)a)[0] = 0x5a;
    ((volatile unsigned char *)a)[0x3000] = 0xa6;
    ps4abi_record("protect", "markers mmap rc %ld failed %d +0=%02x +3000=%02x (OpenProspero: 5a a6)", a, f,
                  (unsigned)((volatile unsigned char *)a)[0], (unsigned)((volatile unsigned char *)a)[0x3000]);
    w0 = writable(a, "before +0");
    w3 = writable(a + 0x3000, "before +3000");
    if (!w0 || !w3)
        goto cleanup;
    rc = sys6(74, a + 0x1000, 0x1000, 1, 0, 0, 0, &f);
    ps4abi_record("protect", "mprotect(+1000,1000,R) rc %ld failed %d (OpenProspero: 0; whole 16KiB R)", rc, f);
    writable(a, "after +0");
    writable(a + 0x3000, "after +3000");
    rc = sys6(74, a, 0x4000, 3, 0, 0, 0, &f);
    ps4abi_record("protect", "restore RW rc %ld failed %d (OpenProspero: 0)", rc, f);
    writable(a, "restored +0");
    writable(a + 0x3000, "restored +3000");
cleanup:
    rc = sys6(73, a, 0x4000, 0, 0, 0, 0, &f);
    ps4abi_record("protect", "munmap rc %ld failed %d (OpenProspero: 0)", rc, f);
}
