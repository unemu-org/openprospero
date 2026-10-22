/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * PS4 11.00 GET_HDMI_STATE, READ: SceSysAvControl 0x413045/0x424973.
 * One read-only open, one GET, close; no setup, writes or O_RDWR fallback.
 * Argument: u64 pointer to one output byte, not an inline state value.
 * Byte guards start 0x5a/0x3c; untouched output starts 0xa5.
 * Connected retail result: companion .expected; see docs/research/t2-av-devices.md.
 *
 * ps4-abi table
 */
#include "t2_hdmi_get.h"

void ps4abi_main(void)
{
    struct av_byte state = {0x5a, 0xa5, 0x3c};
    ps4abi_u64 args;
    long fd, rc;
    int failed;

    fd = av_open("avstate");
    if (fd < 0)
        return;
    args = (ps4abi_u64)&state.value;
    rc = av_sys4(54, fd, 0xc0088d0cUL, (long)&args, 0, &failed);
    ps4abi_record("avstate", "GET 0xc0088d0c rc %ld failed %d", rc, failed);
    av_byte_report("avstate", "state", &state);
    av_close("avstate", fd);
}
