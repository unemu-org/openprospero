/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * PS4 11.00 raw EDID GET, READ: SceSysAvControl 0x4135d6.
 * One read-only open, one GET, close; no setup, writes or O_RDWR fallback.
 * Argument: u64 pointer to 512-byte block buffer, u64 pointer to byte count.
 * Reports count, changes, block checksums and guards, never raw EDID identity.
 * Guards/buffer and untouched count start 0xa5, count guards 0x5a/0x3c.
 * Connected retail result: companion .expected; see docs/research/t2-av-devices.md.
 *
 * ps4-abi table
 */
#include "t2_hdmi_get.h"

void ps4abi_main(void)
{
    struct av_byte count = {0x5a, 0xa5, 0x3c};
    unsigned char storage[16 + 512 + 16];
    ps4abi_u64 args[2];
    unsigned i, block, changed, sum, guards = 1;
    long fd, rc;
    int failed;

    fd = av_open("avedid");
    if (fd < 0)
        return;
    for (i = 0; i < sizeof storage; i++)
        storage[i] = 0xa5;
    args[0] = (ps4abi_u64)(storage + 16);
    args[1] = (ps4abi_u64)&count.value;
    rc = av_sys4(54, fd, 0xc0108d1bUL, (long)args, 0, &failed);
    ps4abi_record("avedid", "GET 0xc0108d1b rc %ld failed %d", rc, failed);
    av_byte_report("avedid", "block_count", &count);
    for (i = 0; i < 16; i++)
        if (storage[i] != 0xa5 || storage[528 + i] != 0xa5)
            guards = 0;
    ps4abi_record("avedid", "buffer_guards_intact %u", guards);
    /* Fixed bounds even if the returned count is corrupt or unchanged. */
    for (block = 0; block < 4; block++) {
        changed = sum = 0;
        for (i = 0; i < 128; i++) {
            unsigned char value = storage[16 + block * 128 + i];
            changed += value != 0xa5;
            sum += value;
        }
        ps4abi_record("avedid", "block %u changed %u checksum_mod256 0x%x",
                      block, changed, sum & 255);
    }
    av_close("avedid", fd);
}
