/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * BUILD ONLY. 615(own pid, count*, count*); no PID 0/-1, no allocation/setter.
 * READ ShellCore +328169 consumes 64-bit outputs; +6237b4 consumes low words.
 * Each output has 16 writable bytes, allowing width/tail observation, and guards.
 * ps4-abi table
 */
#include "t3_service_probe.h"

struct counts { Q pre, value[2], post; };
void ps4abi_main(void)
{
    long pid = own_pid();
    if (pid < 0) return;
    int (*get)(int, void *, void *) =
        (int (*)(int, void *, void *))ps4abi_resolve("sceKernelGetResidentFmemCount");
    for (unsigned mode = 0; mode < 5; ++mode) {
        struct counts a = {GUARD, {POISON, POISON}, GUARD};
        struct counts b = {GUARD, {POISON, POISON}, GUARD};
        void *ap = mode & 1 ? 0 : a.value;
        void *bp = mode & 2 ? 0 : b.value;
        long rc; int carry = -1;
        if (mode < 4) {
            struct answer r = raw6(615, pid, (long)ap, (long)bp, 0, 0, 0);
            rc = r.value; carry = r.carry;
        } else {
            if (!get) { ps4abi_record("svc", "615 wrapper unavailable"); break; }
            rc = get((int)pid, ap, bp);
        }
        ps4abi_record("svc", "615 mode %u rc %ld carry %d guards %d a %lx %lx b %lx %lx",
                      mode, rc, carry, a.pre == GUARD && a.post == GUARD &&
                      b.pre == GUARD && b.post == GUARD,
                      a.value[0], a.value[1], b.value[0], b.value[1]);
    }
    ps4abi_record("svc", "615 complete");
}
