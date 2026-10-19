/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-5ry.56 (a): distinguish rejected, rounded and address-shifted file offsets.
 * Raw calls: 5 open, 4 write, 6 close, 10 unlink, 73 munmap, 477 mmap.
 * /data is preferred (persistent writable data); /user/temp is the fallback.
 * O_EXCL prevents replacing somebody else's file. Only a file we created is unlinked.
 * Each 4 KiB block p contains byte[i] = (17*p+i)&255; first bytes identify p.
 * MAP_FIXED probes replace only a reservation owned by this experiment.
 * Current OpenProspero has open/unlink UNIMPL; mmap predictions assume an open fd.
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

static void unmap(long addr, long len)
{
    int f;
    long rc = sys6(73, addr, len, 0, 0, 0, 0, &f);
    ps4abi_record("fileoff", "munmap addr 0x%lx len 0x%lx rc %ld failed %d (OpenProspero: 0)", addr, len, rc, f);
}

static void probe(long fd, long off, long addr, int fixed)
{
    int f;
    long a = sys6(477, addr, 0x1000, 1, 2 | fixed, fd, off, &f);
    ps4abi_record("fileoff", "mmap off 0x%lx hint 0x%lx fixed %d rc %ld failed %d addr 0x%lx low14 0x%lx (OpenProspero: offset carried; FIXED low14 must match)",
                  off, addr, fixed != 0, a, f, f ? 0UL : (unsigned long)a, f ? 0UL : (a & 0x3fffUL));
    if (!f) {
        const volatile unsigned char *p = (const volatile unsigned char *)a;
        ps4abi_record("fileoff", "read off 0x%lx rc %ld failed %d bytes %02x %02x %02x %02x (OpenProspero: off1000=11 12 13 14; off4000=44 45 46 47)",
                      off, a, f, (unsigned)p[0], (unsigned)p[1], (unsigned)p[2], (unsigned)p[3]);
        /* Let munmap apply its native rounding to the returned address.
         * Rounding here could remove neighbours if the kernel uses 4 KiB.
         */
        if (!fixed)
            unmap(a, 0x1000);
    }
}

void ps4abi_main(void)
{
    const char *path = "/data/openprospero-m2-s07-file-offset.tmp";
    unsigned char buf[0x1000];
    int f, p, i, good = 1;
    long fd, rc, reservation;

    fd = sys6(5, (long)path, 0xa02, 0600, 0, 0, 0, &f); /* RDWR|CREAT|EXCL */
    ps4abi_record("fileoff", "open %s rc %ld failed %d (OpenProspero: ENOSYS 78)", path, fd, f);
    if (f) {
        path = "/user/temp/openprospero-m2-s07-file-offset.tmp";
        fd = sys6(5, (long)path, 0xa02, 0600, 0, 0, 0, &f);
        ps4abi_record("fileoff", "fallback open %s rc %ld failed %d (OpenProspero: ENOSYS 78)", path, fd, f);
        if (f)
            return;
    }
    for (p = 0; p < 8 && good; p++) {
        long done = 0;
        for (i = 0; i < 0x1000; i++)
            buf[i] = (unsigned char)(17 * p + i);
        while (done < 0x1000) {
            rc = sys6(4, fd, (long)(buf + done), 0x1000 - done, 0, 0, 0, &f);
            ps4abi_record("fileoff", "write block %d at 0x%lx rc %ld failed %d (OpenProspero: bytes written with valid fd)", p, done, rc, f);
            if (f || rc <= 0 || rc > 0x1000 - done) {
                good = 0;
                break;
            }
            done += rc;
        }
    }
    if (good) {
        probe(fd, 0x1000, 0, 0);
        probe(fd, 0x4000, 0, 0);
        reservation = sys6(477, 0, 0x8000, 3, 0x1002, -1, 0, &f);
        ps4abi_record("fileoff", "reserve 32KiB rc %ld failed %d (OpenProspero: aligned low14=0)", reservation, f);
        if (!f) {
            if ((reservation & 0x3fff) == 0) {
                probe(fd, 0x1000, reservation, 0x10);          /* mismatch: EINVAL */
                probe(fd, 0x1000, reservation + 0x1000, 0x10); /* match: shifted */
            }
            unmap(reservation, 0x8000);
        }
    }
    rc = sys6(6, fd, 0, 0, 0, 0, 0, &f);
    ps4abi_record("fileoff", "close rc %ld failed %d (OpenProspero: 0 with valid fd)", rc, f);
    rc = sys6(10, (long)path, 0, 0, 0, 0, 0, &f);
    ps4abi_record("fileoff", "unlink %s rc %ld failed %d (OpenProspero: ENOSYS 78)", path, rc, f);
}
