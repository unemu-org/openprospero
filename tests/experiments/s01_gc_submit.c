/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S01 console experiment E2 (op-5ry.5): one real submit, the way libSceGnmDriver 11.00 builds it,
 * with a DCB of a single WRITE_DATA to a label the payload then polls. It answers what reading the
 * library cannot: does the kernel accept the 16-byte IB packet as GnmDriver writes it, does it touch
 * the bits GnmDriver leaves undefined, and does it check the IB address against the process.
 *   S1 sceKernelAllocateDirectMemory(0, size, 0x10000, 0x10000, 0 WB_ONION) + MapDirectMemory(RW|GPU RW)
 *   S2 submit {0, 1, IB(dcb, 5 dw)}; poll label for value 1          expected: rc 0, label 1
 *   S3 same with dw2[31:8] = 0xffffff and dw3[31:20] = 0xfff (stack garbage in GnmDriver), value 2
 *                                                                    rc and label: masked or refused
 *   S4 submit-and-flip 0xc020810c {0, 1, IB, token 0}, value 3       is token 0 refused?
 *   S5 submit {0, 1, CCB-only IB_CONST}, value 4                     is a CCB without DCB refused?
 *   S6 LAST — submit an IB whose address is not mapped in the process (dcb + 1 GiB), value 5.
 *      If the kernel does not check, the GPU faults; the run may end or the console may need a reboot.
 * ⚠ S2..S6 put work on the GPU of the process the payload runs in. Run on a console you can reboot.
 * Expected output: tests/experiments/s01_gc_submit.expected (blank until run on the console).
 */
#include "s01_common.h"

typedef long (*s01_get_dmem_size)(void);
typedef int (*s01_alloc_dmem)(long start, long end, long len, long align, int type, long *phys);
typedef int (*s01_map_dmem)(void **addr, long len, int prot, int flags, long phys, long align);

static long s01_poll(volatile ps4abi_u32 *label, ps4abi_u32 want)
{
    long n;
    for (n = 0; n < 200000000L; n++)
        if (*label == want)
            return n;
    return -1;
}

static long s01_submit(int fd, unsigned long cmd, struct s01_ib *pkt, int *failed)
{
    struct s01_gc_submit_flip sf;
    struct s01_gc_submit s;
    if (cmd == S01_GC_SUBMIT_FLIP) {
        sf.queue = 0;
        sf.count = 1;
        sf.packets = (ps4abi_u64)pkt;
        sf.flip_token = 0;
        sf.zero = 0;
        sf.pad = 0;
        return s01_ioctl(fd, cmd, &sf, failed);
    }
    s.queue = 0;
    s.count = 1;
    s.packets = (ps4abi_u64)pkt;
    return s01_ioctl(fd, cmd, &s, failed);
}

/* WRITE_DATA of `value` to `label`, 5 dwords at `dcb`. */
static void s01_dcb(volatile ps4abi_u32 *dcb, ps4abi_u64 label, ps4abi_u32 value)
{
    dcb[0] = S01_PM4_WRITE_DATA;
    dcb[1] = S01_WRITE_DATA_MEM;
    dcb[2] = (ps4abi_u32)label;
    dcb[3] = (ps4abi_u32)(label >> 32);
    dcb[4] = value;
}

static void s01_pkt(struct s01_ib *p, ps4abi_u32 header, ps4abi_u64 va, ps4abi_u32 dw)
{
    p->header = header;
    p->addr_lo = (ps4abi_u32)va;
    p->addr_hi = (ps4abi_u32)(va >> 32) & 0xff;
    p->size_dw = dw & 0xfffff;
}

void ps4abi_main(void)
{
    s01_get_dmem_size get_size = (s01_get_dmem_size)ps4abi_call("s01", "sceKernelGetDirectMemorySize");
    s01_alloc_dmem alloc = (s01_alloc_dmem)ps4abi_call("s01", "sceKernelAllocateDirectMemory");
    s01_map_dmem map = (s01_map_dmem)ps4abi_call("s01", "sceKernelMapDirectMemory");
    long phys = 0, rc, fd, n;
    void *va = 0;
    int f, r;
    volatile ps4abi_u32 *dcb, *label;
    ps4abi_u64 base;
    struct s01_ib pkt;

    if (!get_size || !alloc || !map)
        return;
    r = alloc(0, get_size(), 0x10000, 0x10000, 0, &phys);
    ps4abi_record("submit", "S1 allocate rc 0x%x phys 0x%lx", r, phys);
    if (r)
        return;
    r = map(&va, 0x10000, 0x33, 0, phys, 0x10000);
    ps4abi_record("submit", "S1 map rc 0x%x va 0x%lx", r, (ps4abi_u64)va);
    if (r)
        return;
    base = (ps4abi_u64)va;
    dcb = (volatile ps4abi_u32 *)va;
    label = (volatile ps4abi_u32 *)(base + 0x1000);
    *label = 0;

    fd = s01_sys6(S01_SYS_OPEN, (long)"/dev/gc", S01_O_RDWR, 0, 0, 0, 0, &f);
    ps4abi_record("submit", "open /dev/gc rc %ld failed %d", fd, f);
    if (f)
        return;

    s01_dcb(dcb, base + 0x1000, 1);
    s01_pkt(&pkt, S01_PM4_IB, base, 5);
    rc = s01_submit(fd, S01_GC_SUBMIT, &pkt, &f);
    n = f ? -2 : s01_poll(label, 1);
    ps4abi_record("submit", "S2 submit rc %ld failed %d polls %ld label %x", rc, f, n, *label);

    s01_dcb(dcb + 0x40, base + 0x1000, 2);
    s01_pkt(&pkt, S01_PM4_IB, base + 0x100, 5);
    pkt.addr_hi |= 0xffffff00u;
    pkt.size_dw |= 0xfff00000u;
    rc = s01_submit(fd, S01_GC_SUBMIT, &pkt, &f);
    n = f ? -2 : s01_poll(label, 2);
    ps4abi_record("submit", "S3 submit high bits set rc %ld failed %d polls %ld label %x", rc, f, n, *label);

    s01_dcb(dcb + 0x80, base + 0x1000, 3);
    s01_pkt(&pkt, S01_PM4_IB, base + 0x200, 5);
    rc = s01_submit(fd, S01_GC_SUBMIT_FLIP, &pkt, &f);
    n = f ? -2 : s01_poll(label, 3);
    ps4abi_record("submit", "S4 submit-and-flip token 0 rc %ld failed %d polls %ld label %x", rc, f, n, *label);

    s01_dcb(dcb + 0xc0, base + 0x1000, 4);
    s01_pkt(&pkt, S01_PM4_IB_CONST, base + 0x300, 5);
    rc = s01_submit(fd, S01_GC_SUBMIT, &pkt, &f);
    n = f ? -2 : s01_poll(label, 4);
    ps4abi_record("submit", "S5 submit CCB only rc %ld failed %d polls %ld label %x", rc, f, n, *label);

    ps4abi_note("S6 next: an IB outside the process; a GPU fault may end the run here");
    s01_pkt(&pkt, S01_PM4_IB, base + 0x40000000UL, 5);
    rc = s01_submit(fd, S01_GC_SUBMIT, &pkt, &f);
    n = f ? -2 : s01_poll(label, 5);
    ps4abi_record("submit", "S6 submit unmapped IB rc %ld failed %d polls %ld label %x", rc, f, n, *label);
}
