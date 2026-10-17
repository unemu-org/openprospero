/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S02 console experiment E1 (op-5ry.6): direct memory through libkernel 11.00's exports and the
 * raw syscalls behind them, for what reading cannot settle (docs/research/s02-direct-memory.md).
 *   D1 586(-1): the process's dmem container; GetDirectMemorySize
 *   D2 Allocate errors: len 4 KiB, align 4 KiB, align 48 KiB, type 11, 8 GiB, start 4 KiB
 *      (ASSUMED in the VM: EINVAL x5, EAGAIN for 8 GiB)
 *   D3 Allocate 64 KiB type 3 align 2 MiB, Map RW|GPU RW (0x33): offset, address, bytes; 572 info
 *      as 9 raw qwords (the VM's layout is ASSUMED)
 *   D4 a second Map of the same offset without aliasing (VM: EBUSY)
 *   D5 GetDirectMemoryType on a hole (VM: ENOENT), CheckedRelease of a hole (VM: ENOENT),
 *      DirectMemoryQuery with flag 1 from offset 16 KiB
 *   D6 Release while mapped, then 572 on the address (VM: unmapped, EACCES); allocate again and
 *      read byte 0 of a new mapping (VM: 0)
 * Expected output: tests/experiments/s02_dmem.expected (blank until run on the console).
 */
#include "ps4abi.h"

static long s02_sys4(long nr, long a, long b, long c, long d, int *failed)
{
    register long r10 __asm__("r10") = d;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=r"(carry), "+r"(r10)
                     : "D"(a), "S"(b), "d"(c)
                     : "rcx", "r11", "r8", "r9", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

typedef long (*s02_size)(void);
typedef int (*s02_alloc)(long start, long end, long len, long align, int type, long *phys);
typedef int (*s02_map)(void **addr, long len, int prot, int flags, long phys, long align);
typedef int (*s02_range)(long start, long len);
typedef int (*s02_type)(long start, int *type, long *rs, long *re);
typedef int (*s02_query)(long offset, int flags, void *info, long size);

void ps4abi_main(void)
{
    s02_size size = (s02_size)ps4abi_call("s02", "sceKernelGetDirectMemorySize");
    s02_alloc alloc = (s02_alloc)ps4abi_call("s02", "sceKernelAllocateDirectMemory");
    s02_map map = (s02_map)ps4abi_call("s02", "sceKernelMapDirectMemory");
    s02_range rel = (s02_range)ps4abi_call("s02", "sceKernelReleaseDirectMemory");
    s02_range crel = (s02_range)ps4abi_call("s02", "sceKernelCheckedReleaseDirectMemory");
    s02_type gtype = (s02_type)ps4abi_call("s02", "sceKernelGetDirectMemoryType");
    s02_query query = (s02_query)ps4abi_call("s02", "sceKernelDirectMemoryQuery");
    long phys = 0, phys2 = 0, rs = 0, re = 0, total, info[3], r;
    ps4abi_u64 vq[9];
    void *va = 0, *va2 = 0;
    int f, t = -1, i;

    if (!size || !alloc || !map || !rel || !crel || !gtype || !query)
        return;
    r = s02_sys4(586, -1, 0, 0, 0, &f);
    total = size();
    ps4abi_record("dmem", "D1 586(-1) rc %ld failed %d size 0x%lx", r, f, total);

    ps4abi_record("dmem", "D2 len 4K 0x%x", alloc(0, total, 0x1000, 0, 0, &phys));
    ps4abi_record("dmem", "D2 align 4K 0x%x", alloc(0, total, 0x4000, 0x1000, 0, &phys));
    ps4abi_record("dmem", "D2 align 48K 0x%x", alloc(0, total, 0x4000, 0xc000, 0, &phys));
    ps4abi_record("dmem", "D2 type 11 0x%x", alloc(0, total, 0x4000, 0, 11, &phys));
    ps4abi_record("dmem", "D2 8 GiB 0x%x", alloc(0, total, 0x200000000L, 0, 0, &phys));
    ps4abi_record("dmem", "D2 start 4K 0x%x", alloc(0x1000, total, 0x4000, 0, 0, &phys));

    r = alloc(0, total, 0x10000, 0x200000, 3, &phys);
    ps4abi_record("dmem", "D3 alloc rc 0x%lx phys 0x%lx", r, phys);
    if (r)
        return;
    r = map(&va, 0x10000, 0x33, 0, phys, 0);
    ps4abi_record("dmem", "D3 map rc 0x%lx va 0x%lx", r, (ps4abi_u64)va);
    if (!r) {
        ((volatile unsigned char *)va)[0] = 0x5a;
        for (i = 0; i < 9; i++)
            vq[i] = 0xa5a5a5a5a5a5a5a5UL;
        r = s02_sys4(572, (long)va, 0, (long)vq, sizeof(vq), &f);
        ps4abi_record("dmem", "D3 572 rc %ld failed %d %lx %lx %lx %lx %lx %lx %lx %lx %lx", r, f, vq[0], vq[1],
                      vq[2], vq[3], vq[4], vq[5], vq[6], vq[7], vq[8]);
        r = map(&va2, 0x10000, 0x33, 0, phys, 0);
        ps4abi_record("dmem", "D4 second map rc 0x%lx", r);
    }

    ps4abi_record("dmem", "D5 type of hole 0x%x", gtype(0x100000, &t, &rs, &re));
    ps4abi_record("dmem", "D5 checked release of hole 0x%x", crel(0x300000, 0x4000));
    info[0] = info[1] = info[2] = -1;
    r = query(0x4000, 1, info, sizeof(info));
    ps4abi_record("dmem", "D5 query next rc 0x%lx start 0x%lx end 0x%lx type 0x%lx", r, info[0], info[1], info[2]);

    r = rel(phys, 0x10000);
    ps4abi_record("dmem", "D6 release while mapped rc 0x%lx", r);
    r = s02_sys4(572, (long)va, 0, (long)vq, sizeof(vq), &f);
    ps4abi_record("dmem", "D6 572 after release rc %ld failed %d start 0x%lx", r, f, vq[0]);
    r = alloc(0, total, 0x10000, 0x200000, 3, &phys2);
    ps4abi_record("dmem", "D6 alloc again rc 0x%lx phys 0x%lx", r, phys2);
    if (!r) {
        va2 = 0;
        r = map(&va2, 0x10000, 0x33, 0, phys2, 0);
        ps4abi_record("dmem", "D6 map rc 0x%lx byte0 0x%x", r, r ? 0 : ((volatile unsigned char *)va2)[0]);
        rel(phys2, 0x10000);
    }
}
