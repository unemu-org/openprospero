/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S01 console experiment E3 (op-5ry.5): /dev/dce as libSceVideoOut 11.00 uses it (sub_580, sub_1550,
 * sub_7770), through raw syscalls.
 *   D1 open("/dev/dce", O_RDWR)
 *   D2 request 0xc0308203 subcmd 0 {.., a = 0, c = &handle}         port open: handle, or EBUSY when
 *      the process already holds the main port
 *   D3 subcmd 9 {handle, a = &offset, b = &size}, then mmap(0, size, 0x33, MAP_SHARED, dce, offset)
 *      the shared area libSceVideoOut keeps per port; first 0x40 bytes printed
 *   D4 subcmd 0xa {handle, a = &status, b = 0x48}                   flip status, 9 qwords printed
 *   D5 flip 0xc0488204 {handle, index -1, mode 1, arg 0x5301, no EOP, &status16}
 *      a blank flip: the status code (READ: 0x58 ok, 0x23 queue full)
 *   D6 subcmd 0xa again: has flipArg become 0x5301?
 * Expected output: tests/experiments/s01_dce_probe.expected (blank until run on the console).
 */
#include "s01_common.h"

static void s01_status(const char *step, int fd, ps4abi_u64 handle)
{
    struct s01_dce_req q;
    ps4abi_u64 st[9];
    long rc;
    int f;
    s01_fill(&q, 0, sizeof q);
    s01_fill(st, 0, sizeof st);
    q.subcmd = 0xa;
    q.handle = handle;
    q.a = (ps4abi_u64)st;
    q.b = sizeof st;
    rc = s01_ioctl(fd, S01_DCE_REQ, &q, &f);
    ps4abi_record("dce", "%s status rc %ld failed %d %lx %lx %lx %lx %lx %lx %lx %lx %lx", step, rc, f, st[0],
                  st[1], st[2], st[3], st[4], st[5], st[6], st[7], st[8]);
}

void ps4abi_main(void)
{
    struct s01_dce_req q;
    struct s01_dce_flip fl;
    ps4abi_u64 handle = 0, off = 0, size = 0, st16[2];
    long rc, fd, a;
    int f;

    fd = s01_sys6(S01_SYS_OPEN, (long)"/dev/dce", S01_O_RDWR, 0, 0, 0, 0, &f);
    ps4abi_record("dce", "D1 open /dev/dce rc %ld failed %d", fd, f);
    if (f)
        return;

    s01_fill(&q, 0, sizeof q);
    q.subcmd = 0;
    q.c = (ps4abi_u64)&handle;
    rc = s01_ioctl(fd, S01_DCE_REQ, &q, &f);
    ps4abi_record("dce", "D2 port open rc %ld failed %d handle 0x%lx", rc, f, handle);
    if (f)
        return;

    s01_fill(&q, 0, sizeof q);
    q.subcmd = 9;
    q.handle = handle;
    q.a = (ps4abi_u64)&off;
    q.b = (ps4abi_u64)&size;
    rc = s01_ioctl(fd, S01_DCE_REQ, &q, &f);
    ps4abi_record("dce", "D3 subcmd 9 rc %ld failed %d offset 0x%lx size 0x%lx", rc, f, off, size);
    if (!f && size) {
        a = s01_sys6(S01_SYS_MMAP, 0, (long)size, 0x33, S01_MAP_SHARED, fd, (long)off, &f);
        ps4abi_record("dce", "D3 mmap rc 0x%lx failed %d", f ? a : 0, f);
        if (!f) {
            volatile ps4abi_u64 *p = (volatile ps4abi_u64 *)a;
            ps4abi_record("dce", "D3 area %lx %lx %lx %lx %lx %lx %lx %lx", p[0], p[1], p[2], p[3], p[4], p[5],
                          p[6], p[7]);
        }
    }

    s01_status("D4", fd, handle);

    s01_fill(&fl, 0, sizeof fl);
    s01_fill(st16, 0, sizeof st16);
    fl.handle = handle;
    fl.index = (ps4abi_u64)-1L;
    fl.flip_mode = 1;
    fl.flip_arg = 0x5301;
    fl.status = (ps4abi_u64)st16;
    rc = s01_ioctl(fd, S01_DCE_FLIP, &fl, &f);
    ps4abi_record("dce", "D5 blank flip rc %ld failed %d status %lx %lx", rc, f, st16[0], st16[1]);

    s01_status("D6", fd, handle);
}
