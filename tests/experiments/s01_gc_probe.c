/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S01 console experiment E1 (op-5ry.5): what /dev/gc answers to the calls libSceGnmDriver 11.00 makes,
 * through raw syscalls, with nothing reaching the GPU except, at most, one 4-dword NOP in the ring.
 *   G1 open("/dev/gc", O_RDWR)                                  READ: GnmDriver does exactly this
 *   G2 ioctl 0xc010810b, 16 bytes prefilled with 0xff           what the kernel writes back
 *   G3 ioctl 0xc0088101 {0, 0}                                  GnmDriver: before submit types 5, 6
 *   G4 mmap(0, 0x4000, 0x22, MAP_SHARED, gc, 0)                 GnmDriver: the SceGnmDingDong page
 *   G5 ioctl 0xc0108102 {0, 0, NULL}                            does count 0 pass?
 *   G6 ioctl 0xc0108102 {0, 1, &pkt}, pkt = PM4 NOP (0xC0021000) does the kernel check the opcode of
 *      what it puts in the ring (EINVAL) or pass it on (rc 0)?
 *   G7 ioctl 0xc0108102 {7, 0, NULL}                            is the queue field checked?
 *   G8 ioctl 0xc00881ff {0, 0}                                  an unknown command: which errno
 *   G9 ioctl 0xc0048116 {0}                                     SubmitDone
 * Expected output: tests/experiments/s01_gc_probe.expected (blank until run on the console).
 */
#include "s01_common.h"

void ps4abi_main(void)
{
    int f;
    long rc, fd;
    ps4abi_u32 out[4], pair[2], one;
    struct s01_ib pkt;
    struct s01_gc_submit sub;

    fd = s01_sys6(S01_SYS_OPEN, (long)"/dev/gc", S01_O_RDWR, 0, 0, 0, 0, &f);
    ps4abi_record("gc", "G1 open /dev/gc rc %ld failed %d", fd, f);
    if (f)
        return;

    s01_fill(out, 0xff, sizeof out);
    rc = s01_ioctl(fd, S01_GC_INFO16, out, &f);
    ps4abi_record("gc", "G2 0xc010810b rc %ld failed %d out %08x %08x %08x %08x", rc, f, out[0], out[1],
                  out[2], out[3]);

    pair[0] = 0;
    pair[1] = 0;
    rc = s01_ioctl(fd, S01_GC_PRE_SUBMIT, pair, &f);
    ps4abi_record("gc", "G3 0xc0088101 {0,0} rc %ld failed %d after %08x %08x", rc, f, pair[0], pair[1]);

    rc = s01_sys6(S01_SYS_MMAP, 0, 0x4000, 0x22, S01_MAP_SHARED, fd, 0, &f);
    ps4abi_record("gc", "G4 mmap doorbell rc 0x%lx failed %d low14 0x%lx", f ? rc : 0, f, f ? 0 : (rc & 0x3fff));

    sub.queue = 0;
    sub.count = 0;
    sub.packets = 0;
    rc = s01_ioctl(fd, S01_GC_SUBMIT, &sub, &f);
    ps4abi_record("gc", "G5 submit count 0 rc %ld failed %d", rc, f);

    pkt.header = S01_PM4_NOP2;
    pkt.addr_lo = 0;
    pkt.addr_hi = 0;
    pkt.size_dw = 0;
    sub.count = 1;
    sub.packets = (ps4abi_u64)&pkt;
    rc = s01_ioctl(fd, S01_GC_SUBMIT, &sub, &f);
    ps4abi_record("gc", "G6 submit one NOP packet rc %ld failed %d", rc, f);

    sub.queue = 7;
    sub.count = 0;
    sub.packets = 0;
    rc = s01_ioctl(fd, S01_GC_SUBMIT, &sub, &f);
    ps4abi_record("gc", "G7 submit queue 7 count 0 rc %ld failed %d", rc, f);

    pair[0] = 0;
    pair[1] = 0;
    rc = s01_ioctl(fd, 0xc00881ffUL, pair, &f);
    ps4abi_record("gc", "G8 unknown 0xc00881ff rc %ld failed %d", rc, f);

    one = 0;
    rc = s01_ioctl(fd, S01_GC_SUBMIT_DONE, &one, &f);
    ps4abi_record("gc", "G9 0xc0048116 SubmitDone rc %ld failed %d", rc, f);

    rc = s01_sys6(S01_SYS_CLOSE, fd, 0, 0, 0, 0, 0, &f);
    ps4abi_record("gc", "close rc %ld failed %d", rc, f);
}
