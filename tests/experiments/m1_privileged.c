/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * M1 console experiment (op-5xv.8, docs/research/m1-privileged.md): what a game process on the
 * PS4 gets from the privileged calls OpenProspero withholds (ENOSYS there), and from the
 * time-setting calls libSceRtc reaches. Raw syscalls only; every call is chosen so that it
 * cannot change the console's state whatever the kernel decides, and the comment after each
 * says why and what each answer would mean. One line per call: rc and the carry flag (with
 * carry set, rc is the errno). FreeBSD 15's order is READ at tools/pins' commit; the PS4's
 * FreeBSD 9 kernel may check in another order, which the answers show.
 * Not called at all: kldload, kldunload, reboot, ptrace(PT_TRACE_ME), and any call with a
 * valid argument that could take effect.
 * Expected output: tests/experiments/m1_privileged.expected (blank until run on the console).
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

#define P(tag, nr, a, b, c, d, meaning)                                                            \
    do {                                                                                           \
        rc = sys6(nr, (long)(a), (long)(b), (long)(c), (long)(d), 0, 0, &fl);                      \
        ps4abi_record("priv", "%s nr %d rc %ld failed %d (%s)", tag, nr, rc, fl, meaning);         \
    } while (0)

void ps4abi_main(void)
{
    char longname[64];
    char value[16];
    long ts[2] = { 0, 0 };
    long old[2] = { 0, 0 };
    long rc;
    int fl, i;

    for (i = 0; i < 63; i++)
        longname[i] = 'x';
    longname[63] = 0;

    /* kld: lookups only. kldstat of id -1 finds nothing (ENOENT); kldfind("") finds nothing;
     * kldnext(0) returns the first file's id. ENOSYS or EPERM here: withheld on the PS4 too. */
    P("kldstat(-1)", 308, -1, 0, 0, 0, "FreeBSD: ENOENT; ENOSYS/EPERM: withheld");
    P("kldfind(\"\")", 306, "", 0, 0, 0, "FreeBSD: ENOENT");
    P("kldnext(0)", 307, 0, 0, 0, 0, "FreeBSD: the first file id");

    /* mount: an empty type names no file system, so nothing can be mounted (FreeBSD: EINVAL
     * after vfs_byname_kld fails). nmount with no iovecs fails EINVAL before anything else.
     * unmount("") matches no mount point: FreeBSD checks PRIV_VFS_UNMOUNT first, so EPERM
     * means unprivileged, EINVAL/ENOENT a privileged lookup that found nothing. */
    P("mount(\"\",\"\")", 21, "", "", 0, 0, "FreeBSD: EINVAL (no such type)");
    P("nmount(NULL,0)", 378, 0, 0, 0, 0, "FreeBSD: EINVAL (iovcnt)");
    P("unmount(\"\")", 22, "", 0, 0, 0, "FreeBSD: EPERM unprivileged, else EINVAL/ENOENT");

    /* swapon(""): no such device. FreeBSD checks PRIV_SWAPON first: EPERM unprivileged,
     * ENOENT privileged. Nothing is added either way. */
    P("swapon(\"\")", 85, "", 0, 0, 0, "FreeBSD: EPERM unprivileged, else ENOENT");

    /* chroot(""): the lookup fails (ENOENT) before the privilege check, so the root never
     * changes; the answer shows only whether the call exists. */
    P("chroot(\"\")", 61, "", 0, 0, 0, "FreeBSD: ENOENT (lookup before the privilege check)");

    /* ktrace with no facility: "need something to trace", EINVAL before any file is opened or
     * any process traced. */
    P("ktrace(\"\",SET,0)", 45, "", 0, 0, 0, "FreeBSD: EINVAL (no facility)");

    /* kenv get of a name no environment has: read-only. FreeBSD: ENOENT. */
    P("kenv(GET,missing)", 390, 0, "m1.privileged.missing", value, sizeof(value),
      "FreeBSD: ENOENT");

    /* setlogin with a 63-character name, longer than MAXLOGNAME: FreeBSD checks
     * PRIV_PROC_SETLOGIN first (EPERM unprivileged), then rejects the name (EINVAL); the login
     * never changes. */
    P("setlogin(long)", 50, longname, 0, 0, 0, "FreeBSD: EPERM unprivileged, else EINVAL");

    /* ptrace(PT_READ_D) of a pid that does not exist: ESRCH, nothing attached. */
    P("ptrace(READ_D,99999)", 26, 2, 99999, 0, 0, "FreeBSD: ESRCH");

    /* Time. settimeofday(NULL, NULL): FreeBSD copies nothing in, checks PRIV_SETTIMEOFDAY, and
     * with no time given changes nothing: 0 means privileged, EPERM unprivileged. */
    P("settimeofday(NULL,NULL)", 122, 0, 0, 0, 0, "FreeBSD: 0 privileged, EPERM unprivileged");
    /* clock_settime(CLOCK_MONOTONIC, {0,0}): FreeBSD copies the time in, checks
     * PRIV_CLOCK_SETTIME (EPERM unprivileged), then refuses any clock but REALTIME (EINVAL).
     * The clock never changes. EINVAL here means privileged, or a kernel that checks the
     * clock id first. */
    P("clock_settime(MONOTONIC)", 233, 4, ts, 0, 0, "FreeBSD: EPERM unprivileged, else EINVAL");
    /* adjtime(NULL, &old): a read of the outstanding adjustment, no privilege needed. */
    P("adjtime(NULL,&old)", 140, 0, old, 0, 0, "FreeBSD: 0 (read only)");
}
