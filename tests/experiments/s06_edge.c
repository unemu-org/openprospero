/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S06 console experiment E1 (op-5ry.10): edge-case inputs to the FreeBSD-class numbers that
 * libkernel 11.00's start-up reaches (docs/research/s06-syscalls-orbis.md), as raw syscalls. Each
 * line prints rc and the carry flag; the comment after each call is FreeBSD 11.4's answer, which the
 * console line is compared with. A different errno moves the number from freebsd to adapter.
 * Also: clock_gettime for clock ids 0..20 (FreeBSD 9 knows 0-14; libkernel uses 15).
 * Expected output: tests/experiments/s06_edge.expected (blank until run on the console).
 */
#include "ps4abi.h"

static long s06_sys6(long nr, long a, long b, long c, long d, long e, long f, int *failed)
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

#define E(tag, nr, a, b, c, d, e, f, want)                                                          \
    do {                                                                                            \
        rc = s06_sys6(nr, (long)(a), (long)(b), (long)(c), (long)(d), (long)(e), (long)(f), &fl);  \
        ps4abi_record("edge", "%s nr %d rc %ld failed %d (FreeBSD 11.4: %s)", tag, nr, rc, fl, want); \
    } while (0)

void ps4abi_main(void)
{
    long rc, ts[2];
    char buf[16];
    int fl, id;

    E("read bad fd", 3, -1, buf, 1, 0, 0, 0, "EBADF 9");
    E("write bad fd", 4, -1, buf, 1, 0, 0, 0, "EBADF 9");
    E("open NULL path", 5, 0, 0, 0, 0, 0, 0, "EFAULT 14");
    E("close bad fd", 6, -1, 0, 0, 0, 0, 0, "EBADF 9");
    E("getpid", 20, 0, 0, 0, 0, 0, 0, "pid");
    E("setlogin NULL", 50, 0, 0, 0, 0, 0, 0, "EPERM 1 or EFAULT 14");
    E("ioctl bad fd", 54, -1, 0x40045400, buf, 0, 0, 0, "EBADF 9");
    E("revoke NULL", 56, 0, 0, 0, 0, 0, 0, "EFAULT 14 or EPERM 1");
    E("writev bad fd", 121, -1, 0, 0, 0, 0, 0, "EBADF 9");
    E("sysarch bad op", 165, 999, buf, 0, 0, 0, 0, "EINVAL 22");
    E("__sysctl namelen 0", 202, buf, 0, 0, 0, 0, 0, "EINVAL 22");
    E("nanosleep NULL", 240, 0, 0, 0, 0, 0, 0, "EFAULT 14");
    E("sched_yield", 331, 0, 0, 0, 0, 0, 0, "0");
    E("sigprocmask how 99", 340, 99, 0, 0, 0, 0, 0, "EINVAL 22 (FreeBSD checks how only with a set; 0 here)");
    E("sigaction signal 0", 416, 0, 0, 0, 0, 0, 0, "EINVAL 22");
    E("sigaction signal 200", 416, 200, 0, 0, 0, 0, 0, "EINVAL 22");
    E("thr_self NULL", 432, 0, 0, 0, 0, 0, 0, "EFAULT 14");
    E("thr_kill bad id", 433, -1, 0, 0, 0, 0, 0, "ESRCH 3");
    E("_umtx_lock NULL", 434, 0, 0, 0, 0, 0, 0, "ENOSYS 78 (11.4 has no 434; FreeBSD 9: EFAULT 14)");
    E("_umtx_unlock NULL", 435, 0, 0, 0, 0, 0, 0, "ENOSYS 78 (FreeBSD 9: EFAULT 14)");
    E("thr_wake bad id", 443, -1, 0, 0, 0, 0, 0, "ESRCH 3");
    E("kldunloadf bad id", 444, -1, 0, 0, 0, 0, 0, "EPERM 1 or ENOENT 2");
    E("thr_set_name bad id", 464, -1, "x", 0, 0, 0, 0, "ESRCH 3");
    E("rtprio_thread bad func", 466, 99, 0, 0, 0, 0, 0, "EINVAL 22");
    E("pread bad fd", 475, -1, buf, 1, 0, 0, 0, "EBADF 9");
    E("pwrite bad fd", 476, -1, buf, 1, 0, 0, 0, "EBADF 9");
    E("mmap len 0", 477, 0, 0, 3, 0x1002, -1, 0, "EINVAL 22");
    E("lseek bad fd", 478, -1, 0, 0, 0, 0, 0, "EBADF 9");
    E("truncate NULL", 479, 0, 0, 0, 0, 0, 0, "EFAULT 14");
    E("ftruncate bad fd", 480, -1, 0, 0, 0, 0, 0, "EBADF 9");
    E("thr_kill2 bad pid", 481, -1, -1, 0, 0, 0, 0, "ESRCH 3 or EINVAL 22");
    for (id = 0; id <= 20; id++) {
        ts[0] = ts[1] = -1;
        rc = s06_sys6(232, id, (long)ts, 0, 0, 0, 0, &fl);
        ps4abi_record("edge", "clock_gettime id %d rc %ld failed %d sec %ld nsec %ld", id, rc, fl, ts[0], ts[1]);
    }
    for (id = 13; id <= 20; id++) {
        ts[0] = ts[1] = -1;
        rc = s06_sys6(234, id, (long)ts, 0, 0, 0, 0, &fl);
        ps4abi_record("edge", "clock_getres id %d rc %ld failed %d sec %ld nsec %ld", id, rc, fl, ts[0], ts[1]);
    }
}
