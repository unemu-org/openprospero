/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * exp-host budget-us 5000000
 *
 * S06 E2 / op-mol.15. Supervisor only: use the bounded experiment host through ps4-abi.
 * The old first call, LOCK(0) on owner=1, could wait forever. Never do that.
 * Each call now has a BEFORE record; all objects are disposable stack storage.
 * Unknown selectors use NULL and an invalid timeout, rather than a live object.
 * Their semantics remain unknown: the host budget bounds the whole process.
 * No relocations, writable globals or pointer tables. Expected stays empty until
 * a complete console run. See docs/research/t2-umtx.md for interpretation.
 *
 * ps4abi table
 * call umtx _umtx_op
 * call ctx getcontext
 * call err __error
 */
#include "ps4abi.h"

/* The public arity is five in orbdata (FreeBSD-derived kernel table). Sony's
 * internal callers deliberately set r9 too. Supply -1 rather than stack garbage;
 * this is an experimental claim, not proof of a sixth kernel argument.
 */
typedef int (*s06_umtx)(void *, int, unsigned long, void *, void *, unsigned long);
typedef int (*s06_getctx)(void *);
typedef int *(*s06_errno)(void);

static long s06_sys5(long nr, long a, long b, long c, long d, long e, int *failed)
{
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    register long r9 __asm__("r9") = 0xffffffffUL;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=qm"(carry), "+r"(r10), "+r"(r8), "+r"(r9)
                     : "D"(a), "S"(b), "d"(c)
                     : "rcx", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

static int probe(s06_umtx umtx, int *ep, const char *label, void *obj, int op,
                 unsigned long val, unsigned long size, void *timeout)
{
    int rc;

    ps4abi_record("umtx", "BEFORE %s op %d obj %p val %lu uaddr1 %lu uaddr2 %p r9 ffffffff",
                  label, op, obj, val, size, timeout);
    *ep = 0;
    rc = umtx(obj, op, val, (void *)size, timeout, 0xffffffffUL);
    ps4abi_record("umtx", "AFTER %s op %d rc %d errno %d", label, op, rc, *ep);
    return rc;
}

void ps4abi_main(void)
{
    s06_umtx umtx = (s06_umtx)ps4abi_call("umtx", "_umtx_op");
    s06_errno err = (s06_errno)ps4abi_call("err", "__error");
    unsigned long word, ctx[160], mutex[4];
    /* timespec prefix, flags=0, clockid=0 (CLOCK_REALTIME). */
    struct { long sec, nsec; unsigned flags, clockid; } timeout = { 0, 0, 0, 0 };
    long invalid[2] = { 0, 1000000000L };
    long rc;
    int *ep, op, r, f, i;

    if (umtx && err) {
        ps4abi_record("err", "BEFORE __error");
        ep = err();
        ps4abi_record("err", "AFTER __error ptr %p", ep);
        if (!ep) {
            ps4abi_record("umtx", "__error returned NULL; no export probes");
            return;
        }
        /* Compare mismatch and immediate expiry, including the size convention.
         * WAIT uses an unsigned long; WAIT_UINT variants use its low uint32_t.
         */
        for (i = 0; i < 3; i++) {
            op = i == 0 ? 2 : i == 1 ? 11 : 15;
            word = 1;
            probe(umtx, ep, "mismatch", &word, op, 0, 0, 0);
            probe(umtx, ep, "timespec-expired", &word, op, 1, 0, &timeout);
            probe(umtx, ep, "timespec-size16", &word, op, 1, 16, &timeout);
            probe(umtx, ep, "umtx-time-size24", &word, op, 1, sizeof(timeout), &timeout);
        }
        word = 1;
        probe(umtx, ep, "wake", &word, 3, 1, 0, 0);
        probe(umtx, ep, "wake-private", &word, 16, 1, 0, 0);
        /* TRYLOCK is nonblocking. Only unlock a mutex we acquired ourselves. */
        for (i = 0; i < 4; i++)
            mutex[i] = 0;
        r = probe(umtx, ep, "mutex-trylock", mutex, 4, 0, 0, 0);
        ps4abi_record("umtx", "mutex owner-flags %lx", mutex[0]);
        if (r == 0)
            probe(umtx, ep, "mutex-unlock", mutex, 6, 0, 0, 0);
        /* NULL cannot name a lock owned by another thread. Invalid nsec also
         * makes a FreeBSD-style blocking timeout fail before queue insertion.
         * In particular Sony 23 must not become a native SEM2_WAIT on count=0.
         */
        for (i = 0; i < 7; i++) {
            op = i < 2 ? i : i == 2 ? 22 : i == 3 ? 23 : i == 4 ? 27 : i == 5 ? 40 : 100;
            probe(umtx, ep, "null-invalid-timeout", 0, op, 0, 0, invalid);
        }
    }
    word = 1;
    ps4abi_record("umtx", "BEFORE raw 454 op 3");
    rc = s06_sys5(454, (long)&word, 3, 1, 0, 0, &f);
    ps4abi_record("umtx", "AFTER raw 454 op 3 rc %ld failed %d", rc, f);

    /* Keep U2, but resolve it after U1 so a context failure cannot hide umtx. */
    s06_getctx getctx = (s06_getctx)ps4abi_call("ctx", "getcontext");
    if (getctx) {
        for (i = 0; i < 160; i++)
            ctx[i] = 0xa5a5a5a5a5a5a5a5UL;
        ps4abi_record("ctx", "BEFORE getcontext");
        r = getctx(ctx);
        ps4abi_record("ctx", "AFTER getcontext rc %d", r);
        for (i = 0; i < 100; i += 4)
            ps4abi_record("ctx", "mc+0x%x %lx %lx %lx %lx", i * 8, ctx[2 + i], ctx[3 + i],
                          ctx[4 + i], ctx[5 + i]);
    }
}
