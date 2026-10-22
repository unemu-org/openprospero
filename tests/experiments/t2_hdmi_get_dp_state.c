/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * PS4 11.00 GET_DP_STATE, READ: SceSysAvControl 0x42397b.
 * One read-only open, one GET, close; no setup, writes or O_RDWR fallback.
 * Argument: two u64 pointers to one-byte outputs; enum meanings unestablished.
 * Byte guards start 0x5a/0x3c; untouched outputs start 0xa5.
 * Connected retail result: companion .expected; see docs/research/t2-av-devices.md.
 *
 * ps4-abi table
 */
#include "t2_hdmi_get.h"

void ps4abi_main(void)
{
    struct av_byte first = {0x5a, 0xa5, 0x3c};
    struct av_byte second = {0x5a, 0xa5, 0x3c};
    ps4abi_u64 args[2];
    long fd, rc;
    int failed;

    fd = av_open("avdp");
    if (fd < 0)
        return;
    args[0] = (ps4abi_u64)&first.value;
    args[1] = (ps4abi_u64)&second.value;
    rc = av_sys4(54, fd, 0xc0108d1aUL, (long)args, 0, &failed);
    ps4abi_record("avdp", "GET 0xc0108d1a rc %ld failed %d", rc, failed);
    av_byte_report("avdp", "first", &first);
    av_byte_report("avdp", "second", &second);
    av_close("avdp", fd);
}
