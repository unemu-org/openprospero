/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * BUILD ONLY by worker. Supervisor reviews/runs; see t3-service-syscalls.md.
 * 616: own PID and current TID only. No rename, thread creation or foreign ID.
 * READ libkernel_sys +15c90/+15cd0 and +9100: same two-argument name query.
 * Third-register variations are a capacity hypothesis, not a known parameter.
 * Every non-null destination has 128 writable bytes plus guards on the stack.
 * ps4-abi table
 */
#include "t3_service_probe.h"

struct names { Q pre; unsigned char text[128]; Q post; };
static void query(long id, int thread, unsigned mode)
{
    struct names b;
    b.pre = b.post = GUARD;
    fill(b.text, 0xa5, sizeof b.text);
    long rc;
    int carry = -1;
    if (mode < 4) {
        long extra = mode == 1 ? 1 : mode == 2 ? 128 : 0;
        struct answer r = raw6(616, id, mode == 3 ? 0 : (long)b.text,
                              extra, 0, 0, 0);
        rc = r.value; carry = r.carry;
    } else {
        int (*get)(int, char *) = (int (*)(int, char *))ps4abi_resolve(
            thread ? "sceKernelGetThreadName" : "sceKernelGetProcessName");
        if (!get) { ps4abi_record("svc", "616 wrapper unavailable thread %d", thread); return; }
        rc = get((int)id, (char *)b.text);
    }
    unsigned nul = 128, changed = 0;
    for (unsigned i = 0; i < 128; ++i) {
        if (!b.text[i] && nul == 128) nul = i;
        if (b.text[i] != 0xa5) changed = i + 1;
    }
    ps4abi_record("svc", "616 thread %d mode %u rc %ld carry %d guards %d nul %u changed-end %u",
                  thread, mode, rc, carry, b.pre == GUARD && b.post == GUARD, nul, changed);
    for (unsigned i = 0; i < 128; i += 16)
        ps4abi_record("svc", "616 off %u words %lx %lx", i, word(b.text+i), word(b.text+i+8));
}
void ps4abi_main(void)
{
    long pid = own_pid();
    if (pid < 0) return;
    for (unsigned mode = 0; mode < 5; ++mode) query(pid, 0, mode);
    struct scalar tid = scalar();
    struct answer r = raw6(432, (long)&tid.value, 0, 0, 0, 0, 0);
    ps4abi_record("svc", "thr_self rc %ld carry %d guards %d tid %lu",
                  r.value, r.carry, intact(&tid), tid.value);
    if (r.carry || r.value || !intact(&tid) || tid.value == POISON ||
        tid.value < 100000 || tid.value > 0x7fffffffUL) return;
    for (unsigned mode = 0; mode < 5; ++mode) query((long)tid.value, 1, mode);
    ps4abi_record("svc", "616 complete");
}
