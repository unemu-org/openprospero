/* SPDX-License-Identifier: BSD-2-Clause
 * Native FreeBSD arm64 syscall shim for the independent M3t-3 reaper only.
 * This is not the x86 guest ABI. FreeBSD uses x8, x0-x5 and carry on svc.
 */
#ifndef FREEBSD_ARM64_TEST_H
#define FREEBSD_ARM64_TEST_H
/* Explicitly preincluded by the arm64 helper build, replacing the guest shim. */
#define SCE_TEST_H

typedef unsigned long u64;
typedef long i64;
static inline i64 sc6(i64 nr, i64 a, i64 b, i64 c, i64 d, i64 e, i64 f, int *failed)
{
    register i64 x8 __asm__("x8") = nr;
    register i64 x0 __asm__("x0") = a;
    register i64 x1 __asm__("x1") = b;
    register i64 x2 __asm__("x2") = c;
    register i64 x3 __asm__("x3") = d;
    register i64 x4 __asm__("x4") = e;
    register i64 x5 __asm__("x5") = f;
    unsigned carry;
    __asm__ volatile("svc #0; cset %w0, cs"
        : "=&r"(carry), "+r"(x0), "+r"(x1), "+r"(x8)
        : "r"(x2), "r"(x3), "r"(x4), "r"(x5)
        : "memory", "cc");
    *failed = carry != 0;
    return x0;
}
static inline void out(const char *s)
{
    i64 n = 0;
    int failed;
    while (s[n])
        n++;
    sc6(4, 1, (i64)s, n, 0, 0, 0, &failed);
}
#endif
