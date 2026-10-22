/* SPDX-License-Identifier: BSD-2-Clause
 * A native parent in the dedicated root remains isolated. A separately
 * administrator-assigned child, including its mask, survives Sony exec.
 */
#include "cpusets_test.h"

static int worker(const char *image, const char *mode, i64 value, char **envp)
{
    int f, status;
    i64 parent = sc6(20, 0, 0, 0, 0, 0, 0, &f);
    if (f) return 0;
    i64 child = sc6(2, 0, 0, 0, 0, 0, 0, &f);
    if (f) return 0;
    if (child == 0) {
        int sig = 9;
        sc6(544, 0, 0, 11, (i64)&sig, 0, 0, &f);
        if (f || sc6(39, 0, 0, 0, 0, 0, 0, &f) != parent || f) sys_exit(1);
        char num[24];
        char *args[4];
        args[0] = (char *)image;
        args[1] = mode ? (char *)mode : decimal(num + sizeof num, value);
        args[2] = mode ? decimal(num + sizeof num, value) : 0;
        args[3] = 0;
        sc6(59, (i64)args[0], (i64)args, (i64)envp, 0, 0, 0, &f);
        sys_exit(1);
    }
    i64 r = sc6(7, child, (i64)&status, 0, 0, 0, 0, &f);
    return !f && r == child && status == 0;
}

int main(long *ap)
{
    char **argv = (char **)&ap[1], **envp = argv + ap[0] + 1;
    int base, after, admin, f;
    u64 before[16], got[16], mask[16];
    if (ap[0] != 2) return 2;
    if (!get_id(2, 2, -1, &base) || !get_mask(3, 2, -1, before)) return 1;
    i64 r = sc6(488, 2, 2, -1, 128, (i64)before, 0, &f);
    int ok = f && r == 1;
    i64 parent = sc6(20, 0, 0, 0, 0, 0, 0, &f);
    if (f) return 1;
    int worker_ok = worker(argv[1], 0, parent, envp);
    /* A failed worker must not skip, or masquerade as, an isolation check. */
    ok &= get_id(2, 2, -1, &after) && after == base
        && get_mask(3, 2, -1, got) && same_mask(got, before);
    r = sc6(488, 2, 2, -1, 128, (i64)before, 0, &f);
    ok &= f && r == 1;
    out(ok ? "ok   native jailed base and root denial are unchanged\n"
           : "FAIL native jailed cpuset changed\n");
    if (!worker_ok) out("FAIL Orbis cpuset worker failed\n");
    if (!ok || !worker_ok) return 1;

    r = sc6(484, (i64)&admin, 0, 0, 0, 0, 0, &f);
    if (f || r != 0) return 1;
    zero_mask(mask); mask[0] = 0x3f;
    if (!set_mask(2, 3, admin, 16, mask)) return 1;
    worker_ok = worker(argv[1], "admin", admin, envp);
    ok = get_id(2, 2, -1, &after) && after == admin
        && get_mask(2, 3, admin, got) && same_mask(got, mask);
    out(ok ? "ok   native admin assigned child survives Sony exec\n"
           : "FAIL native admin cpuset assignment changed\n");
    if (!worker_ok) out("FAIL Orbis admin assigned cpuset worker failed\n");
    return !ok || !worker_ok;
}
