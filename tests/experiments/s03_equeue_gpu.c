/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S03 console experiment E2 (op-5ry.7): the kernel-raised Sony filters, registered the way
 * libSceGnmDriver and libSceVideoOut 11.00 register them, and whatever the host process's own GPU
 * and display work raises in 200 ms.
 *   G1 kqueue (362)
 *   G2 filter -14 ident 0x40 data 0x40 (sceGnmAddEqEvent with the EOP id, READ)
 *   G3 filter -13 idents 6 << 48 (flip) and 7 << 48 (vblank) on port 0 (READ: port << 40)
 *   G4 filter -13 with an ident whose top 16 bits are 0x7fff: does the kernel check the ident?
 *   G5 filter -20 ident 0 (sceKernelAddGpuExceptionEvent), filter -23 ident 0 (Cpumode)
 *   G6 wait 200 ms, three times: every event printed raw (vblank should arrive at 60 Hz;
 *      EOP and flip only if the host process renders), data layout and clearing
 * Expected output: tests/experiments/s03_equeue_gpu.expected (blank until run on the console).
 */
#include "s03_common.h"

static void s03_add(int kq, ps4abi_u64 ident, short filter, long data, ps4abi_u64 udata, const char *what)
{
    struct s03_kev ch, ev[1];
    long n;
    int f;
    s03_set(&ch, ident, filter, 1, 0, data, udata);
    n = s03_kevent(kq, &ch, 1, ev, 1, 0, &f);
    ps4abi_record("eqgpu", "%s rc %ld failed %d", what, n, f);
    if (!f && n > 0)
        s03_print("eqgpu", what, ev, n);
}

void ps4abi_main(void)
{
    struct s03_kev ev[8];
    long n;
    int f, kq, i;

    kq = (int)s03_sys6(362, 0, 0, 0, 0, 0, 0, &f);
    ps4abi_record("eqgpu", "G1 kqueue rc %d failed %d", kq, f);
    if (f)
        return;
    s03_add(kq, 0x40, -14, 0x40, 0x14, "G2 graphics 0x40");
    s03_add(kq, 6UL << 48, -13, 0, 0x16, "G3 display flip port 0");
    s03_add(kq, 7UL << 48, -13, 0, 0x17, "G3 display vblank port 0");
    s03_add(kq, 0x7fffUL << 48, -13, 0, 0x1f, "G4 display unknown type");
    s03_add(kq, 0, -20, 0, 0x20, "G5 gpu exception");
    s03_add(kq, 0, -23, 0, 0x23, "G5 cpumode");
    for (i = 0; i < 3; i++) {
        n = s03_kevent(kq, 0, 0, ev, 8, 200000000L, &f);
        ps4abi_record("eqgpu", "G6 wait %d rc %ld failed %d", i, n, f);
        if (!f)
            s03_print("eqgpu", "G6", ev, n);
    }
    n = s03_sys6(6, kq, 0, 0, 0, 0, 0, &f);
    ps4abi_record("eqgpu", "close rc %ld failed %d", n, f);
}
