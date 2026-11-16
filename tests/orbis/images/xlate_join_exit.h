/* SPDX-License-Identifier: BSD-2-Clause
 * Deterministic join precondition, as in the M2t-3 CPUID witness. This removes
 * concurrent join/exit access to library metadata, not any observed syscall.
 * One fixed sleep is only a grace period: ESRCH on the published child TID
 * must prove kernel retirement before the caller may join. No syscall polling.
 */
#ifndef XLATE_JOIN_EXIT_H
#define XLATE_JOIN_EXIT_H

static long xlate_join_tid;
static unsigned xlate_join_done, xlate_join_release;

static long
xlate_join_raw(long nr, long a, long b, unsigned char *failed)
{
    register long r10 __asm__("r10") = 0;
    register long r8 __asm__("r8") = 0;
    register long r9 __asm__("r9") = 0;
    unsigned char carry;
    __asm__ volatile("syscall; setc %1" : "+a"(nr), "=qm"(carry)
        : "D"(a), "S"(b), "d"(0L), "r"(r10), "r"(r8), "r"(r9)
        : "rcx", "r11", "cc", "memory");
    *failed = carry;
    return nr;
}

static int xlate_join_identity(void)
{
    unsigned char failed;
    long rc = xlate_join_raw(432, (long)&xlate_join_tid, 0, &failed);
    return failed || rc || xlate_join_tid <= 0;
}

static void xlate_join_complete(int failed)
{
    __atomic_store_n(&xlate_join_done, failed ? 2 : 1, __ATOMIC_RELEASE);
    /* A successful child stays live until the parent returns from create.
     * Do not race teardown against either create's tail or the later join. */
    if (!failed) {
        while (!__atomic_load_n(&xlate_join_release, __ATOMIC_ACQUIRE))
            ;
    }
}

static int xlate_join_retired(void)
{
    unsigned done;
    do {
        done = __atomic_load_n(&xlate_join_done, __ATOMIC_ACQUIRE);
    } while (done == 0); /* The outer fixture watchdog bounds lost handoffs. */
    if (done != 1)
        return 1;
    __atomic_store_n(&xlate_join_release, 1, __ATOMIC_RELEASE);
    static const long grace[2] = {1, 0};
    unsigned char failed;
    long rc = xlate_join_raw(240, (long)grace, 0, &failed);
    if (failed || rc)
        return 1;
    rc = xlate_join_raw(433, xlate_join_tid, 0, &failed);
    return !failed || rc != 3; /* ESRCH only, never time as completion proof. */
}
#endif
