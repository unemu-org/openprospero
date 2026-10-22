/* SPDX-License-Identifier: BSD-2-Clause
 * op-mol.15: real named sets, scheduler masks, inheritance and native errors.
 * The native driver remains in the jail root while this image changes only
 * its own exec-created child. Sony guests require at least eight CPUs, with
 * CPUs 0..7 available for the literal SysCore mask checks below.
 */
#include "cpusets_test.h"

static int failures;
static void check(int ok, const char *name)
{
    out(ok ? "ok   " : "FAIL "); out(name); out("\n");
    if (!ok) failures++;
}

static int make_pipe(int fd[2])
{
    /* Sony 42 returns both descriptors in registers. Native pipe2's 542
     * is evf_wait in the Sony table, not a pipe syscall. */
    i64 result = 42, second = 0;
    unsigned char failed;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(result), "=qm"(failed), "+d"(second)
                     : : "rcx", "r11", "r8", "r9", "r10", "memory", "cc");
    if (failed) return 0;
    fd[0] = (int)result;
    fd[1] = (int)second;
    return 1;
}

int main(long *ap)
{
    char **argv = (char **)&ap[1], **envp = argv + ap[0] + 1;
    int f, base, root, newset = -1, observed, status, pipefd[2];
    u64 allowed[16], original[16], request[16], expected[16], got[16], native[16];
    i64 r, child, native_pid;

    if (ap[0] == 3 && argv[1][0] == 'i') {
        check(get_id(2, 2, -1, &base) && base == number(argv[2]),
              "a 485 assigned named child survives Sony exec");
        return failures;
    }
    if (ap[0] == 3 && argv[1][0] == 'a') {
        zero_mask(expected); expected[0] = 0x3f;
        check(get_id(2, 2, -1, &base) && base == number(argv[2])
              && get_mask(2, 3, base, got) && same_mask(got, expected),
              "native-to-Sony exec retains the administrator's named set and mask");
        return failures;
    }
    if (ap[0] != 2) return 2;
    native_pid = number(argv[1]);
    int ok = get_id(2, 2, -1, &base) && get_id(1, 2, -1, &root)
        && base != root && get_mask(1, 2, -1, allowed)
        && get_mask(2, 3, base, original) && get_mask(3, 2, native_pid, native);
    check(ok, "486 returns a mutable jail child distinct from the jail root");
    if (!ok) return 1;

    /* SysCore's r20 sequence literally, including the 16-byte ABI mask.
     * Do not mix unavailable bits or a substitute mask into this oracle. */
    ok = get_id(2, 2, -1, &base) && (allowed[0] & 0xff) == 0xff;
    for (int expand = 0; expand < 2; expand++) {
        zero_mask(request); zero_mask(expected); zero_mask(got);
        request[0] = expected[0] = expand ? 0xe0 : 0xc0;
        r = sc6(488, 2, 3, base, 16, (i64)request, 0, &f);
        ok &= !f && r == 0;
        r = sc6(487, 2, 3, base, 16, (i64)got, 0, &f);
        ok &= !f && r == 0 && same_mask(got, expected)
            && get_mask(3, 1, -1, got) && same_mask(got, expected);
    }
    check(ok, "488 applies SysCore r20 masks 0xc0 then 0xe0 unchanged");
    if (!ok) return 1;

    /* Separately submit an unavailable bit to test clipping. */
    u64 first_cpu = allowed[0] & (0UL - allowed[0]);
    u64 outside = ~allowed[0] & (0UL - ~allowed[0]);
    ok = first_cpu != 0 && outside != 0;
    for (int expand = 0; expand < 2; expand++) {
        zero_mask(request); zero_mask(expected);
        u64 retail = expand ? 0xe0 : 0xc0;
        expected[0] = retail;
        request[0] = retail | outside;
        ok &= set_mask(2, 3, base, 16, request)
            && get_mask(2, 3, base, got) && same_mask(got, expected)
            && get_mask(3, 1, -1, got) && same_mask(got, expected)
            && get_mask(3, 2, native_pid, got) && same_mask(got, native);
    }
    check(ok, "488 updates the returned base with clipped system and expansion masks");
    check(set_mask(2, 3, base, 128, original), "base affinity is restored before lifecycle checks");

    zero_mask(request);
    r = sc6(488, 2, 3, base, 16, (i64)request, 0, &f);
    ok = f && r == 11; /* EDEADLK, an empty mask is never success. */
    request[0] = outside;
    r = sc6(488, 2, 3, base, 16, (i64)request, 0, &f);
    ok &= f && r == 11;
    r = sc6(488, 2, 3, base, 16, 1, 0, &f);
    ok &= f && r == 14;
    r = sc6(486, 3, 2, -1, (i64)&observed, 0, 0, &f);
    ok &= f && r == 22;
    r = sc6(487, 2, 3, 0x7fffffff, 16, (i64)got, 0, &f);
    ok &= f && r == 3;
    r = sc6(485, 2, -1, 0x7fffffff, 0, 0, 0, &f);
    ok &= f && r == 3;
    r = sc6(488, 2, 3, 0x7fffffff, 16, (i64)request, 0, &f);
    ok &= f && r == 3; /* ESRCH even though this mask would clip empty. */
    r = sc6(488, 1, 2, -1, 128, (i64)allowed, 0, &f);
    ok &= f && r == 1;
    r = sc6(484, 1, 0, 0, 0, 0, 0, &f);
    ok &= f && r == 14 && get_id(2, 2, -1, &observed) && observed == base;
    check(ok, "empty masks bad pointers root writes selectors and unknown ids keep native errors");

    /* Keep the old base alive in a copying child while 484 moves the parent.
     * EOF also releases it if this process dies. The driver bounds the run. */
    ok = make_pipe(pipefd);
    check(ok, "42 creates the lifecycle pipe using the Sony ABI");
    if (!ok) return 1;
    child = sc6(2, 0, 0, 0, 0, 0, 0, &f);
    if (f) { check(0, "fork creates the lifecycle child"); return 1; }
    if (child == 0) {
        char byte, num[24]; int temporary;
        sc6(6, pipefd[1], 0, 0, 0, 0, 0, &f);
        r = sc6(3, pipefd[0], (i64)&byte, 1, 0, 0, 0, &f);
        if (f || r != 1) return 1;
        /* Move away, then explicitly assign the pinned original base
         * with 485 before exec. This tests assignment, not just fork. */
        r = sc6(484, (i64)&temporary, 0, 0, 0, 0, 0, &f);
        if (f || r != 0) return 1;
        r = sc6(485, 2, -1, base, 0, 0, 0, &f);
        if (f || r != 0) return 1;
        char *args[] = {argv[0], "inherit", decimal(num + sizeof num, base), 0};
        sc6(59, (i64)args[0], (i64)args, (i64)envp, 0, 0, 0, &f);
        return 1;
    }
    sc6(6, pipefd[0], 0, 0, 0, 0, 0, &f);
    r = sc6(484, (i64)&newset, 0, 0, 0, 0, 0, &f);
    ok = !f && r == 0 && newset >= 0 && newset != base && newset != root
        && get_id(2, 2, -1, &observed) && observed == newset;
    zero_mask(request); request[0] = first_cpu | outside;
    zero_mask(expected); expected[0] = first_cpu;
    ok &= set_mask(2, 3, newset, 16, request)
        && get_mask(3, 1, -1, got) && same_mask(got, expected);
    check(ok, "484 creates and attaches a distinct jail child");
    r = sc6(485, 2, -1, base, 0, 0, 0, &f);
    ok = !f && r == 0 && get_id(2, 2, -1, &observed) && observed == base
        && get_mask(2, 3, base, got) && same_mask(got, original);
    check(ok, "485 restores an inherited base held by a child");
    /* Do not query newset after release: native numeric IDs may be reused
     * concurrently. The checks above refer to base, still pinned by child. */
    char byte = 'G';
    sc6(4, pipefd[1], (i64)&byte, 1, 0, 0, 0, &f);
    sc6(6, pipefd[1], 0, 0, 0, 0, 0, &f);
    r = sc6(7, child, (i64)&status, 0, 0, 0, 0, &f);
    check(!f && r == child && status == 0, "cpuset lifecycle child is reaped");
    return failures;
}
