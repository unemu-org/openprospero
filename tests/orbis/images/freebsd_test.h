/* Shared freestanding test helpers; all constants use the FreeBSD/Orbis ABI.
 * Evidence and coverage limits: docs/research/m3-freebsd-class.md. */
#ifndef ORBIS_FREEBSD_TEST_H
#define ORBIS_FREEBSD_TEST_H
#include "sce_test.h"
static int failed, failures;
#define C(n,a,b,c,d,e,f) sc6((n),(i64)(a),(i64)(b),(i64)(c),(i64)(d),(i64)(e),(i64)(f),&failed)
#define S(n,a,b,c) C(n,a,b,c,0,0,0)
static int success(i64 value) { return !failed && value >= 0; }
static int error(i64 value, int code) { return failed && value == code; }
static void check(int ok, const char *name)
{
    out(ok ? "ok   " : "FAIL "); out(name); out("\n");
    if (!ok) failures = 1;
}
static int same(const void *av, const void *bv, u64 len)
{
    const unsigned char *a = av, *b = bv;
    for (u64 i = 0; i < len; i++) if (a[i] != b[i]) return 0;
    return 1;
}
static inline void close_fd(i64 fd) { if (fd >= 0) S(6,fd,0,0); }
struct fb_time { i64 sec, frac; };
struct fb_iovec { void *base; u64 len; };
struct fb_sigset { unsigned int bits[4]; };
#endif
