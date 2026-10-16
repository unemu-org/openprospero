/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S07 console experiment (op-5ry.11): the PS4 kernel's page granularity, through raw syscalls, so
 * that OpenProspero's sce_vm.c rules (FreeBSD's own rules with a 16 KiB page) can be compared.
 * Each line prints rc and the carry flag; the comment after each probe says what OpenProspero does.
 *   P1  sysctl hw.pagesize (202, {6, 7})                         VM: 16384
 *   P2  8 x mmap(0, n*0x1000, RW, ANON|PRIVATE): address & 0x3fff VM: all 0
 *   P3  mmap MAP_FIXED at a + 0x1000                             VM: EINVAL (22)
 *   P4  munmap(a + 0x1000, 0x1000), then mprotect(a, 0x1000, R) and mprotect(a + 0x3000, 0x1000, R)
 *       on the same 16 KiB page                                  VM: 0, 0, 0 — FreeBSD 15's mprotect
 *       does not fail on an unmapped range, so this does not show what was unmapped; the console
 *       may differ (FreeBSD 9). pages16k_unmap.c settles granularity with a read that faults.
 *   P5  mprotect(b + 0x2000, 0x10, R), then mprotect(b, 0x1000, RW) VM: 0 and 0
 *   P6  mmap/munmap with length 0                                VM: EINVAL (22) both
 *   P7  mmap(0, 0x1000) and a write to byte 0x3fff — LAST, a fault ends the run here
 *                                                                VM: the write succeeds
 * Expected output: tests/experiments/pages16k.expected (blank until run on the console).
 */
#include "ps4abi.h"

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

#define RW 3
#define ANONPRIV 0x1002
#define FIXED 0x10

void ps4abi_main(void)
{
    int f, mib[2] = { 6, 7 }, val = 0, i;
    ps4abi_size len = sizeof val;
    long rc, a, b;

    rc = sys6(202, (long)mib, 2, (long)&val, (long)&len, 0, 0, &f);
    ps4abi_record("pages", "P1 sysctl hw.pagesize rc %ld failed %d value %d len %lu", rc, f, val, len);

    for (i = 1; i <= 8; i++) {
        a = sys6(477, 0, i * 0x1000, RW, ANONPRIV, -1, 0, &f);
        ps4abi_record("pages", "P2 mmap len 0x%x failed %d low14 0x%lx", i * 0x1000, f, f ? -1L : (a & 0x3fff));
    }

    a = sys6(477, 0, 0x4000, RW, ANONPRIV, -1, 0, &f);
    if (f) {
        ps4abi_record("pages", "mmap 16 KiB failed %ld", a);
        return;
    }
    rc = sys6(477, a + 0x1000, 0x1000, 1, ANONPRIV | FIXED, -1, 0, &f);
    ps4abi_record("pages", "P3 mmap FIXED at +0x1000 rc %ld failed %d", f ? rc : 0, f);

    rc = sys6(73, a + 0x1000, 0x1000, 0, 0, 0, 0, &f);
    ps4abi_record("pages", "P4 munmap(+0x1000, 0x1000) rc %ld failed %d", rc, f);
    rc = sys6(74, a, 0x1000, 1, 0, 0, 0, &f);
    ps4abi_record("pages", "P4 mprotect(+0, 0x1000) after it rc %ld failed %d", rc, f);
    rc = sys6(74, a + 0x3000, 0x1000, 1, 0, 0, 0, &f);
    ps4abi_record("pages", "P4 mprotect(+0x3000, 0x1000) after it rc %ld failed %d", rc, f);

    b = sys6(477, 0, 0x4000, RW, ANONPRIV, -1, 0, &f);
    rc = sys6(74, b + 0x2000, 0x10, 1, 0, 0, 0, &f);
    ps4abi_record("pages", "P5 mprotect(+0x2000, 0x10, R) rc %ld failed %d", rc, f);
    rc = sys6(74, b, 0x1000, RW, 0, 0, 0, &f);
    ps4abi_record("pages", "P5 mprotect(+0, 0x1000, RW) rc %ld failed %d", rc, f);

    rc = sys6(477, 0, 0, 1, ANONPRIV, -1, 0, &f);
    ps4abi_record("pages", "P6 mmap len 0 rc %ld failed %d", f ? rc : 0, f);
    rc = sys6(73, b, 0, 0, 0, 0, 0, &f);
    ps4abi_record("pages", "P6 munmap len 0 rc %ld failed %d", rc, f);

    a = sys6(477, 0, 0x1000, RW, ANONPRIV, -1, 0, &f);
    ps4abi_record("pages", "P7 mmap(0x1000) failed %d; writing byte 0x3fff next", f);
    if (!f) {
        ((volatile char *)a)[0x3fff] = 1;
        ps4abi_record("pages", "P7 write to byte 0x3fff went through");
    }
}
