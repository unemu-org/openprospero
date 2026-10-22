/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * PS4 11.00 GET_HDMI_CONFIG, READ: SceSysAvControl 0x4237a6/0x4134bc.
 * One read-only open, one GET, close; no setup, writes or O_RDWR fallback.
 * Measures hardware topology with the current display left connected.
 * Argument: two u64 user pointers, device output first, transmitter type second.
 * Byte output guards start 0x5a/0x3c; untouched output starts 0xa5.
 * Connected retail result: companion .expected; see docs/research/t2-av-devices.md.
 *
 * ps4-abi table
 */
#include "t2_hdmi_get.h"

void ps4abi_main(void)
{
    struct av_byte output = {0x5a, 0xa5, 0x3c};
    struct av_byte transmitter = {0x5a, 0xa5, 0x3c};
    ps4abi_u64 args[2];
    long fd, rc;
    int failed;

    fd = av_open("avcfg");
    if (fd < 0)
        return;
    args[0] = (ps4abi_u64)&output.value;
    args[1] = (ps4abi_u64)&transmitter.value;
    rc = av_sys4(54, fd, 0xc0108d10UL, (long)args, 0, &failed);
    ps4abi_record("avcfg", "GET 0xc0108d10 rc %ld failed %d", rc, failed);
    av_byte_report("avcfg", "device_output", &output);
    av_byte_report("avcfg", "transmitter_type", &transmitter);
    av_close("avcfg", fd);
}
