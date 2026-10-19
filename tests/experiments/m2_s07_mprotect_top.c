/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-5ry.56 (d): mprotect beyond the user map, without touching host mappings.
 * Raw calls: 20 getpid, 202 kern.proc.vmmap / hw.pagesize, 477 mmap, 74 mprotect,
 * 73 munmap. vmmap uses the FreeBSD 9/15 variable record prefix (size,type,start,end).
 * Unknown/malformed/truncated layouts fail closed; no guessed protection offsets.
 * Map above the highest vmmap entry, using a hint only, NEVER MAP_FIXED. Verify
 * with another complete snapshot that our 16 KiB is the highest mapping, and that
 * stack/code/snapshot buffer entries exist. Otherwise release it and SKIP.
 * End 0x800000004000 exceeds even the amd64 LA48 user ceiling, without integer
 * wrap; PS4 has LA48, not LA57. The exact console ceiling is not assumed.
 * Only our mapping can be changed. No guarantee a high gap exists: a SKIP is
 * not evidence of EINVAL or clamping. Other threads must be quiescent while run.
 * Use the same kernel-copyout RW/R/restored controls as mprotect_part.
 * Current OpenProspero has getpid UNIMPL; conditional on setup, sce_vm.c widens
 * the range and FreeBSD vm_map_protect clamps it, returning 0.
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

#define SNAPLEN 0x40000
#define CEILING 0x800000000000UL

/* Read only the common prefix, including packed records without native alignment. */
static unsigned long getword(const unsigned char *p, int bytes)
{
    unsigned long v = 0;
    int i;
    for (i = 0; i < bytes; i++)
        v |= (unsigned long)p[i] << (8 * i);
    return v;
}

static int snapshot(long pid, long buf, long own, unsigned long *highest)
{
    int mib[4] = { 1, 14, 32, (int)pid }, f;
    ps4abi_size len = SNAPLEN;
    unsigned long at = 0, last = 0;
    int stack_seen = 0, code_seen = 0, buf_seen = 0, own_seen = own == 0;
    long rc = sys6(202, (long)mib, 4, buf, (long)&len, 0, 0, &f);
    ps4abi_record("protect", "vmmap rc %ld failed %d len %lu (OpenProspero: native sysctl; requires valid pid)", rc, f, len);
    if (f || rc != 0 || len == 0 || len > SNAPLEN)
        return 0;
    while (at < len) {
        const unsigned char *p = (const unsigned char *)buf + at;
        unsigned long size, start, end;
        if (len - at < 24)
            return 0;
        size = getword(p, 4);
        start = getword(p + 8, 8);
        end = getword(p + 16, 8);
        if (size < 24 || size > len - at || start >= end || start < last ||
            end > CEILING || ((start | end) & 0xfff) != 0)
            return 0;
        stack_seen |= start <= (unsigned long)&len && (unsigned long)&len < end;
        code_seen |= start <= (unsigned long)ps4abi_main && (unsigned long)ps4abi_main < end;
        buf_seen |= start <= (unsigned long)buf && (unsigned long)buf + SNAPLEN <= end;
        own_seen |= own != 0 && start <= (unsigned long)own && (unsigned long)own + 0x4000 == end;
        last = end;
        at += size;
    }
    *highest = last;
    ps4abi_record("protect", "vmmap validation rc %ld failed %d highest 0x%lx stack %d code %d buf %d own %d (OpenProspero: native entry prefixes)",
                  rc, f, last, stack_seen, code_seen, buf_seen, own_seen);
    return stack_seen && code_seen && buf_seen && own_seen;
}

void ps4abi_main(void)
{
    long pid, buf, a = 0, rc;
    unsigned long highest, hint, len;
    int f;
    pid = sys6(20, 0, 0, 0, 0, 0, 0, &f);
    ps4abi_record("protect", "getpid rc %ld failed %d (OpenProspero: ENOSYS 78; setup unavailable)", pid, f);
    if (f)
        return;
    buf = sys6(477, 0, SNAPLEN, 3, 0x1002, -1, 0, &f);
    ps4abi_record("protect", "snapshot mmap rc %ld failed %d (OpenProspero: 0 low14)", buf, f);
    if (f)
        return;
    if (!snapshot(pid, buf, 0, &highest))
        goto skip;
    hint = (highest + 0x3fff) & ~0x3fffUL;
    if (hint >= CEILING || CEILING - hint < 0x4000)
        goto skip;
    rc = sys6(477, (long)hint, 0x4000, 3, 0x1002, -1, 0, &f);
    ps4abi_record("protect", "high mmap hint 0x%lx rc %ld failed %d (OpenProspero: hint only; may fail or relocate)", hint, rc, f);
    if (f)
        goto skip;
    a = rc;
    if ((unsigned long)a < hint || (a & 0x3fff) != 0 ||
        (unsigned long)a > CEILING - 0x4000)
        goto skip;
    if (!snapshot(pid, buf, a, &highest) || highest != (unsigned long)a + 0x4000)
        goto skip;
    if (!writable(a, "top before"))
        goto skip;
    len = CEILING + 0x4000 - (unsigned long)a;
    rc = sys6(74, a + 0x1000, (long)(len - 0x1000), 1, 0, 0, 0, &f);
    ps4abi_record("protect", "top mprotect addr 0x%lx len 0x%lx end 0x%lx rc %ld failed %d (OpenProspero: widen then clamp; 0, own page R)",
                  a + 0x1000, len - 0x1000, CEILING + 0x4000, rc, f);
    writable(a, "top after");
    rc = sys6(74, a, 0x4000, 3, 0, 0, 0, &f);
    ps4abi_record("protect", "top restore RW rc %ld failed %d (OpenProspero: 0)", rc, f);
    writable(a, "top restored");
    goto cleanup;
skip:
    ps4abi_record("protect", "SKIP rc 0 failed 0 no verified private highest page; synthetic rc, no boundary syscall (OpenProspero: no clamp evidence)");
cleanup:
    if (a != 0) {
        rc = sys6(73, a, 0x4000, 0, 0, 0, 0, &f);
        ps4abi_record("protect", "top munmap rc %ld failed %d (OpenProspero: 0)", rc, f);
    }
    rc = sys6(73, buf, SNAPLEN, 0, 0, 0, 0, &f);
    ps4abi_record("protect", "snapshot munmap rc %ld failed %d (OpenProspero: 0)", rc, f);
}
