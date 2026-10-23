/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-mol.42: read-only, bounded loader snapshot. NEVER RUN BY THE WORKER.
 * Required phase/context protocol: t2_dynlib_startup.md. A normal experiment
 * host invocation is late and cannot measure startup eligibility by itself.
 * Queries only 592/659, 608(flags 1/2), 649(index 1/8), 591. Never calls
 * 594/595/599, a resolved function, module init/fini, or a Sony memory reader.
 * The output runtime writes diagnostics; the observer changes no loader state.
 *
 * ps4-abi table
 */
#include "dynlib_common.h"

/* Set by the phase-aware observer harness, never inferred from a late snapshot.
 * 0 = ordinary late payload; 1/2/3 = the boundaries in the accompanying note. */
#ifndef T2_DYNLIB_PHASE
#define T2_DYNLIB_PHASE 0
#endif
#define T2_DYNLIB_MAX 128

_Static_assert(sizeof(struct s04_info_ex) == 0x1a8, "608 size");

static void info(int h, int flags, long list, ps4abi_u64 ordinal)
{
    struct s04_info_ex ie;
    long rc;
    int f;
    ps4abi_u64 base = 0;

    s04_zero(&ie, sizeof ie);
    ie.size = sizeof ie;
    rc = s04_sys4(608, h, flags, (long)&ie, 0, &f);
    if (f) {
        ps4abi_record("dlstart", "list %ld ordinal %lu h %d flags %d 608 errno %ld",
                      list, ordinal, h, flags, rc);
        return;
    }
    ie.name[sizeof ie.name - 1] = 0;
    if (ie.segment_count > 0 && ie.segment_count <= 4)
        base = ie.segments[0].addr;
    /* Raw addresses plus explicit null flags: base+0 is a real initializer,
     * whereas old dynlib_list.expected prints both cases as init +0x0. */
    ps4abi_record("dlstart", "list %ld ordinal %lu h %d flags %d rc %ld name %s tlsword 0x%x refs %u segs %u base 0x%lx init 0x%lx init_null %u fini 0x%lx fini_null %u",
                  list, ordinal, h, flags, rc, ie.name, ie.tls_index,
                  ie.ref_count, ie.segment_count, base, ie.init_proc,
                  ie.init_proc == 0, ie.fini_proc, ie.fini_proc == 0);
}

static void members(int h)
{
    int j, f;
    long rc;
    void *out;

    for (j = 0; j < 2; j++) {
        int index = j == 0 ? 1 : 8;
        out = 0;
        rc = s04_sys4(649, h, index, (long)&out, 0, &f);
        ps4abi_record("dlstart", "h %d 649 index %d rc %ld failed %d value 0x%lx null %u",
                      h, index, rc, f, (ps4abi_u64)out, out == 0);
    }
    for (j = 0; j < 2; j++) {
        const char *name = j == 0 ? "module_start" : "BaOKcng8g88";
        out = 0;
        rc = s04_sys4(591, h, (long)name, (long)&out, 0, &f);
        ps4abi_record("dlstart", "h %d 591 form %d rc %ld failed %d value 0x%lx null %u",
                      h, j, rc, f, (ps4abi_u64)out, out == 0);
    }
}

void ps4abi_main(void)
{
    int handles[T2_DYNLIB_MAX], pass, f;
    ps4abi_u64 count, i;
    long rc, list;

    ps4abi_record("dlstart", "phase %u context self; phase 0 is late-only; no load/start calls",
                  (unsigned)T2_DYNLIB_PHASE);
    for (pass = 0; pass < 2; pass++) {
        list = pass == 0 ? 592 : 659;
        count = 0;
        s04_zero(handles, sizeof handles);
        rc = s04_sys4(list, (long)handles, T2_DYNLIB_MAX, (long)&count, 0, &f);
        ps4abi_record("dlstart", "list %ld rc %ld failed %d count %lu cap %u",
                      list, rc, f, count, (unsigned)T2_DYNLIB_MAX);
        if (f || count > T2_DYNLIB_MAX) {
            ps4abi_record("dlstart", "list %ld incomplete; do not interpret as absence", list);
            continue;
        }
        for (i = 0; i < count; i++) {
            info(handles[i], 1, list, i);
            info(handles[i], 2, list, i);
            if (pass == 0)
                members(handles[i]);
        }
    }
}
