/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * M1 console experiment (op-5xv.3, docs/research/m1-struct-layouts.md): how many bytes 608
 * dynlib_get_info_ex writes, and which preset `size` it accepts. orbdata bounds the structure
 * from below only (sceKernelGetModuleInfoFromAddr clears 0x1a8 bytes); contracts/orbis/types.toml
 * says 0x1a8, ASSUMED to be the whole structure.
 *
 * For the first handle 592 lists, and for each preset size below, a 0x200-byte buffer filled with
 * 0xA5, the size in its first 8 bytes, then 608(h, 1, buf). The record line gives rc, the carry
 * flag, the size field after the call, the last offset the call changed (+1, so "wrote up to")
 * and whether 0x1a8..0x1af kept the pattern.
 * Expected output: tests/experiments/m1_info_ex_size.expected (blank until run on the console).
 */
#include "dynlib_common.h"

#define BUF 0x200

void ps4abi_main(void)
{
    static const ps4abi_u64 sizes[] = { 0x1a8, 0x1b0, 0x1a0, 0x160, 0x130, 0 };
    unsigned char buf[BUF];
    int handles[96];
    ps4abi_u64 n = 0;
    unsigned s;
    int f, j, last, tail;
    long rc = s04_sys4(592, (long)handles, 96, (long)&n, 0, &f);
    ps4abi_record("layout", "592 rc %ld failed %d count %lu", rc, f, n);
    if (f || n == 0)
        return;
    for (s = 0; s < sizeof sizes / sizeof sizes[0]; s++) {
        for (j = 0; j < BUF; j++)
            buf[j] = 0xa5;
        *(ps4abi_u64 *)buf = sizes[s];
        rc = s04_sys4(608, handles[0], 1, (long)buf, 0, &f);
        for (last = BUF - 1; last >= 8 && buf[last] == 0xa5; last--)
            ;
        for (tail = 1, j = 0x1a8; j < 0x1b0; j++)
            tail &= buf[j] == 0xa5;
        ps4abi_record("layout", "608 h %d preset 0x%lx rc %ld failed %d size_after 0x%lx wrote up to 0x%x tail_untouched %d",
                      handles[0], sizes[s], rc, f, *(ps4abi_u64 *)buf, last + 1, tail);
    }
}
