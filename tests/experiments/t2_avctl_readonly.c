/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-mol.65: root payload observation of /dev/av_control on retail 11.00.
 * Supervisor runs this through ps4-abi run; DO NOT run automatically.
 * Exact probe calls (apart from the harness's logging/stamp):
 *   stat(188, "/dev/av_control", &st): metadata only, mode/uid/gid.
 *   open(5, path, O_RDONLY=0, 0); only if it fails,
 *   open(5, path, O_RDWR=2, 0), matching SysAvControl's access mode.
 *   ioctl(54, fd, CHECK_READY_FLAG=0xc0089a29, &output_address), once.
 *   close(6, fd), once, only for our successfully opened descriptor.
 * Stat observes metadata; open/close acquire/release a descriptor without
 * create/truncate, device writes or configuration requests. O_RDWR is only
 * the fallback access mode, not permission to issue setters.
 *
 * Caller evidence: t2-av-control.md, SysAvControl 11.00 wrapper 0x488c60,
 * mode task 0x41: the 8-byte INOUT argument holds a u32 output pointer;
 * caller initializes that u32 to 0 and only tests the returned value == 1.
 * This is the sole allowed status read; INOUT alone proves no semantics.
 * No other query has been justified here, so no HDMI/EDID/device probes.
 * No setters, mode/PLL/blank/CRTC/formatter/DP/HDMI-notify/CRC/VOID commands,
 * UPDATE_VMODE_PARAMS, loops, retries, library loads or network operations.
 *
 * Stat uses the repository's pre-ino64 stat ABI: mode +8, uid +12, gid +16.
 * Compare metadata with inventory 0600, uid/gid 0/0 and access-mode results.
 * Compare a successful ready word with inventory ASSUMED ready=1 after mode
 * set (timing staged, CRTC enabled). This snapshot neither sets a mode nor
 * establishes a before/after transition or DISPLAY completion; failure or
 * unchanged initial 0 is not proof of readiness. Poisoned adjacent words
 * expose writes beyond the expected u32. Carry set means raw rc is errno;
 * errno is logged as 0 on success, without libc's stale errno convention.
 * Bounded output: at most five sce.avctl records, even on failure.
 * ps4-abi table
 */
#include "ps4abi.h"

struct avctl_stat {
    ps4abi_u32 dev, ino;
    unsigned short mode, nlink;
    ps4abi_u32 uid, gid, rdev;
    ps4abi_u64 rest[12];
};
_Static_assert(sizeof(struct avctl_stat) == 120, "pre-ino64 stat size");
_Static_assert(__builtin_offsetof(struct avctl_stat, mode) == 8, "stat mode");
_Static_assert(__builtin_offsetof(struct avctl_stat, uid) == 12, "stat uid");
_Static_assert(__builtin_offsetof(struct avctl_stat, gid) == 16, "stat gid");
_Static_assert(sizeof(ps4abi_u32) == 4 && sizeof(ps4abi_u64) == 8,
               "ready output and outer pointer widths");

void ps4abi_main(void)
{
    const char *path = "/dev/av_control";
    struct avctl_stat st = {0};
    int cf;
    long rc = ps4abi_syscall3(188, (long)path, (long)&st, 0, &cf);
    ps4abi_record("avctl", "stat /dev/av_control rc %ld cf %d errno %ld mode 0x%04x uid %u gid %u valid %d",
                  rc, cf, cf ? rc : 0L, (unsigned)st.mode, st.uid, st.gid, !cf);

    long fd = ps4abi_syscall3(5, (long)path, 0, 0, &cf);
    ps4abi_record("avctl", "open /dev/av_control O_RDONLY rc %ld cf %d errno %ld",
                  fd, cf, cf ? fd : 0L);
    if (cf) {
        fd = ps4abi_syscall3(5, (long)path, 2, 0, &cf);
        ps4abi_record("avctl", "open /dev/av_control O_RDWR rc %ld cf %d errno %ld",
                      fd, cf, cf ? fd : 0L);
    }
    if (cf)
        return;

    struct { ps4abi_u32 before, ready, after; } b = {0xa5a5a5a5, 0, 0x5a5a5a5a};
    ps4abi_u64 output_address = (ps4abi_u64)&b.ready;
    rc = ps4abi_syscall3(54, fd, 0xc0089a29UL, (long)&output_address, &cf);
    ps4abi_record("avctl", "ioctl CHECK_READY_FLAG 0xc0089a29 rc %ld cf %d errno %ld word %08x guards %08x %08x outer %016lx",
                  rc, cf, cf ? rc : 0L, b.ready, b.before, b.after, output_address);

    rc = ps4abi_syscall3(6, fd, 0, 0, &cf);
    ps4abi_record("avctl", "close av_control rc %ld cf %d errno %ld",
                  rc, cf, cf ? rc : 0L);
}
