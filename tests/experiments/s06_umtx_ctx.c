/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S06 console experiment E2 (op-5ry.10): the two undecided groups of the classification.
 *   U1 _umtx_op (454) through libkernel's own export (orbsdk doc-8: the raw call from outside
 *      libkernel's text could not be issued). Only ops that cannot block, on a word that holds 1:
 *      FreeBSD 11.4 numbering 0/1 (obsolete), 2 WAIT with expected 0 (returns at once), 3 WAKE,
 *      11 WAIT_UINT and 15 WAIT_UINT_PRIVATE with expected 0, 16 WAKE_PRIVATE, and 27, 40, 100
 *      (unknown: EINVAL). Mutex, rwlock, cv and semaphore ops are not tried: on a word that is not
 *      their structure they may sleep forever. Then a raw 454 from the payload for op 3.
 *   U2 getcontext through libkernel's export: mc_len, mc_fpformat, mc_ownedfp, mc_flags and the
 *      words after mc_fsbase/mc_gsbase, to see which mcontext layout Sony fills (FreeBSD 9:
 *      mc_spare[6]; 11: mc_flags at +0x80, mc_xfpustate after the bases; 15: mc_tlsbase).
 * Expected output: tests/experiments/s06_umtx_ctx.expected (blank until run on the console).
 */
#include "ps4abi.h"

typedef int (*s06_umtx)(void *obj, int op, unsigned long val, void *uaddr, void *uaddr2);
typedef int (*s06_getctx)(void *ucp);
typedef int *(*s06_errno)(void);

static long s06_sys5(long nr, long a, long b, long c, long d, long e, int *failed)
{
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=r"(carry), "+r"(r10), "+r"(r8)
                     : "D"(a), "S"(b), "d"(c)
                     : "rcx", "r11", "r9", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

void ps4abi_main(void)
{
    s06_umtx umtx = (s06_umtx)ps4abi_call("s06", "_umtx_op");
    s06_getctx getctx = (s06_getctx)ps4abi_call("s06", "getcontext");
    s06_errno err = (s06_errno)ps4abi_call("s06", "__error");
    unsigned long word, ctx[160];
    long rc;
    int op, r, f, i;

    if (umtx && err) {
        int ops[10] = { 0, 1, 2, 3, 11, 15, 16, 27, 40, 100 };
        for (i = 0; i < 10; i++) {
            op = ops[i];
            word = 1;
            *err() = 0;
            r = umtx(&word, op, 0, 0, 0);
            ps4abi_record("umtx", "U1 op %d rc %d errno %d word %lu", op, r, *err(), word);
        }
    }
    word = 1;
    rc = s06_sys5(454, (long)&word, 3, 1, 0, 0, &f);
    ps4abi_record("umtx", "U1 raw 454 op 3 rc %ld failed %d", rc, f);

    if (getctx) {
        for (i = 0; i < 160; i++)
            ctx[i] = 0xa5a5a5a5a5a5a5a5UL;
        r = getctx(ctx);
        ps4abi_record("umtx", "U2 getcontext rc %d", r);
        /* ucontext: uc_sigmask (16 B) then mcontext at +0x10. */
        for (i = 0; i < 100; i += 4)
            ps4abi_record("umtx", "U2 mc+0x%x %lx %lx %lx %lx", i * 8, ctx[2 + i], ctx[3 + i], ctx[4 + i],
                          ctx[5 + i]);
    }
}
