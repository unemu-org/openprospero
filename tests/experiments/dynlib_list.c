/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S04 console experiment E2/E4/E5 (op-5ry.8). What the kernel reports about the modules of the
 * process the payload runs in: 592's order (libkernel calls DT_INIT in it), 608(h, 1) for each
 * handle (name, tls_index and its flag bits, tls offsets, init/fini relative to the first segment,
 * segments, ref_count), 649(h, i) for i = 0..12 on the first three handles, and the number of bytes
 * 660 and 593 write into a 0xA5-filled buffer (their layouts are not known).
 * Expected output: tests/experiments/dynlib_list.expected (blank until run on the console).
 */
#include "dynlib_common.h"

void ps4abi_main(void)
{
    int handles[96];
    ps4abi_u64 n = 0, i;
    int f, k;
    long rc = s04_sys4(592, (long)handles, 96, (long)&n, 0, &f);
    ps4abi_record("dynlib", "592 rc %ld failed %d count %lu", rc, f, n);
    for (i = 0; i < n && i < 96; i++) {
        struct s04_info_ex ie;
        s04_zero(&ie, sizeof ie);
        ie.size = sizeof ie;
        rc = s04_sys4(608, handles[i], 1, (long)&ie, 0, &f);
        if (f) {
            ps4abi_record("dynlib", "608 h %d failed rc %ld", handles[i], rc);
            continue;
        }
        ps4abi_record("dynlib", "608 #%lu h %d name %s tls_index 0x%x tls %x/%x/%x/%x init +0x%lx fini +0x%lx segs %u refs %u",
                      i, handles[i], ie.name, ie.tls_index, ie.tls_init_size, ie.tls_size,
                      ie.tls_offset, ie.tls_align,
                      ie.init_proc ? ie.init_proc - ie.segments[0].addr : 0,
                      ie.fini_proc ? ie.fini_proc - ie.segments[0].addr : 0,
                      ie.segment_count, ie.ref_count);
        if (i < 3) {
            for (k = 0; k <= 12; k++) {
                void *out = 0;
                rc = s04_sys4(649, handles[i], k, (long)&out, 0, &f);
                ps4abi_record("dynlib", "649 h %d index %d rc %ld failed %d value +0x%lx", handles[i], k, rc, f,
                              out ? (ps4abi_u64)out - ie.segments[0].addr : 0);
            }
        }
    }
    if (n > 1) {
        unsigned char buf[0x400];
        int pass, j, last;
        for (pass = 0; pass < 2; pass++) {
            long nr = pass ? 593 : 660;
            for (j = 0; j < (int)sizeof buf; j++)
                buf[j] = 0xa5;
            *(ps4abi_u64 *)buf = pass ? 0x160 : 0x1a8;
            rc = s04_sys4(nr, handles[1], (long)buf, 0, 0, &f);
            for (last = (int)sizeof buf - 1; last >= 0 && buf[last] == 0xa5; last--)
                ;
            ps4abi_record("dynlib", "%ld h %d rc %ld failed %d wrote up to 0x%x", nr, handles[1], rc, f, last + 1);
        }
    }
}
