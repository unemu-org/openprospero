/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-xe1.12: OPEN console probe, authored PM4 and this process's objects only.
 * NOT RUN. Build one T5_NOP_CASE per process; see t5_ib_nop_tail.md.
 * No writable globals/.data; the experiment host supplies the hard watchdog.
 * exp-host budget-us 8000000
 */
#include "s01_common.h"
#include "s03_common.h"

#ifndef T5_NOP_CASE
#define T5_NOP_CASE 3
#endif
#if T5_NOP_CASE < 0 || T5_NOP_CASE > 8
#error T5_NOP_CASE must be between 0 and 8
#endif

typedef long (*t5_size_fn)(void);
typedef int (*t5_alloc_fn)(long, long, long, long, int, long *);
typedef int (*t5_map_fn)(void **, long, int, int, long, long);
typedef int (*t5_unmap_fn)(void *, long);
typedef int (*t5_release_fn)(long, long);

static void t5_write(volatile ps4abi_u32 *p, ps4abi_u64 va, ps4abi_u32 value)
{
    p[0] = S01_PM4_WRITE_DATA;
    p[1] = S01_WRITE_DATA_MEM;
    p[2] = (ps4abi_u32)va;
    p[3] = (ps4abi_u32)(va >> 32);
    p[4] = value;
}

static void t5_eop(volatile ps4abi_u32 *p, ps4abi_u64 va, ps4abi_u32 value)
{
    p[0] = 0xc0044700u; /* EVENT_WRITE_EOP, five body dwords. */
    p[1] = 0x514;       /* CACHE_FLUSH_AND_INV_TS_EVENT, EOP index. */
    p[2] = (ps4abi_u32)va;
    p[3] = (ps4abi_u32)(va >> 32) | (2u << 29) | (2u << 24);
    p[4] = value;
    p[5] = 0;
}

static void t5_ib(struct s01_ib *ib, ps4abi_u64 va, unsigned dw)
{
    ib->header = S01_PM4_IB;
    ib->addr_lo = (ps4abi_u32)va;
    ib->addr_hi = (ps4abi_u32)(va >> 32) & 0xff;
    ib->size_dw = dw;
}

static int t5_wait(int kq, volatile ps4abi_u32 *labels, unsigned slot,
    ps4abi_u32 want)
{
    struct s03_kev events[8];
    int f, i;
    long n;
    for (i = 0; i < 20; ++i) {
        n = s03_kevent(kq, 0, 0, events, 8, 100000000L, &f);
        ps4abi_record("nop_tail", "wait slot %u rc %ld failed %d", slot, n, f);
        if (!f && n > 0)
            s03_print("nop_tail", "own queue", events, n);
        if (labels[slot] == want && labels[slot + 1] == 0)
            return 1;
        if (f)
            return 0;
    }
    return 0;
}

void ps4abi_main(void)
{
    t5_size_fn size = (t5_size_fn)ps4abi_call("nop_tail", "sceKernelGetDirectMemorySize");
    t5_alloc_fn alloc = (t5_alloc_fn)ps4abi_call("nop_tail", "sceKernelAllocateDirectMemory");
    t5_map_fn map = (t5_map_fn)ps4abi_call("nop_tail", "sceKernelMapDirectMemory");
    t5_unmap_fn unmap = (t5_unmap_fn)ps4abi_call("nop_tail", "sceKernelMunmap");
    t5_release_fn release = (t5_release_fn)ps4abi_call("nop_tail", "sceKernelReleaseDirectMemory");
    struct s01_ib ibs[2];
    struct s01_gc_submit submit;
    struct s03_kev change;
    ps4abi_u32 info[4];
    volatile ps4abi_u32 *dcb, *labels;
    ps4abi_u64 base;
    void *va = 0;
    long phys = 0, rc;
    int f, fd, kq, r, done;
    unsigned i, extent = 6, body = 1;

    if (!size || !alloc || !map || !unmap || !release)
        return;
    r = alloc(0, size(), 0x10000, 0x10000, 0, &phys);
    ps4abi_record("nop_tail", "case %d allocate rc %x", T5_NOP_CASE, r);
    if (r)
        return;
    r = map(&va, 0x10000, 0x33, 0, phys, 0x10000);
    ps4abi_record("nop_tail", "map rc %x", r);
    if (r) {
        release(phys, 0x10000);
        return;
    }
    base = (ps4abi_u64)va;
    dcb = (volatile ps4abi_u32 *)va;
    labels = (volatile ps4abi_u32 *)(base + 0x1000);
    for (i = 0; i < 8; ++i)
        labels[i] = 0;
    for (i = 0; i < 128; ++i)
        dcb[i] = 0x80000000u;
    t5_write(dcb, base + 0x1000, 1); /* Initial progress. */
    dcb[5] = 0xc0001000u;
    if (T5_NOP_CASE == 0) { dcb[5] = 0x80000000u; body = 0; }
    if (T5_NOP_CASE == 1) { dcb[5] = 0xffff1000u; body = 0; }
    if (T5_NOP_CASE == 2 || T5_NOP_CASE == 5) extent = 7;
    if (T5_NOP_CASE == 4 || T5_NOP_CASE == 7) {
        dcb[5] = 0xc0071000u;
        body = 8;
        if (T5_NOP_CASE == 7) extent = 9;
    }
    if (T5_NOP_CASE == 6) extent = 5;
    if (T5_NOP_CASE == 8) {
        /* A valid WRITE_DATA body, wholly outside its advertised extent. */
        t5_write(dcb + 5, base + 0x1008, 0xdead);
        body = 4;
    } else {
        for (i = 0; i < body; ++i) dcb[6 + i] = 0;
    }
    t5_write(dcb + 6 + body, base + 0x1008, 0xdead);
    t5_eop(dcb + 64, base + 0x1010, 2); /* Independent next root. */
    t5_eop(dcb + 96, base + 0x1018, 3); /* Subsequent valid submit. */
    t5_ib(&ibs[0], base, extent);
    t5_ib(&ibs[1], base + 256, 6);
    submit.queue = 0;
    submit.count = 2;
    submit.packets = (ps4abi_u64)ibs;
    fd = (int)s01_sys6(S01_SYS_OPEN, (long)"/dev/gc", S01_O_RDWR, 0, 0, 0, 0, &f);
    ps4abi_record("nop_tail", "own gc open rc %d failed %d", fd, f);
    if (f) goto release_memory;
    kq = (int)s03_sys6(362, 0, 0, 0, 0, 0, 0, &f);
    ps4abi_record("nop_tail", "own kqueue rc %d failed %d", kq, f);
    if (f) goto close_gc;
    s03_set(&change, 0x40, -14, 1, 0, 0x40, 0x14);
    rc = s03_kevent(kq, &change, 1, 0, 0, 0, &f);
    ps4abi_record("nop_tail", "graphics registration rc %ld failed %d", rc, f);
    if (f) goto close_queue;
    s03_set(&change, 0, -20, 1, 0, 0, 0x20);
    rc = s03_kevent(kq, &change, 1, 0, 0, 0, &f);
    ps4abi_record("nop_tail", "exception registration rc %ld failed %d", rc, f);
    if (f) goto close_queue;
    ps4abi_record("nop_tail", "before submit case %d extent_dw %u header_dw 5 body_dw %u sentinel_dw %u",
        T5_NOP_CASE, extent, body, 6 + body);
    /* Record every authored dword, including mapped guard storage. */
    for (i = 0; i < 128; ++i)
        ps4abi_record("nop_tail", "input dw %u value %08x", i, dcb[i]);
    rc = s01_ioctl(fd, S01_GC_SUBMIT, &submit, &f);
    ps4abi_record("nop_tail", "submit rc %ld failed %d", rc, f);
    done = t5_wait(kq, labels, 4, 2);
    ps4abi_record("nop_tail", "result progress %u sentinel %x next %u/%u done %d",
        labels[0], labels[2], labels[4], labels[5], done);
    for (i = 0; i < 4; ++i) info[i] = 0;
    rc = s01_ioctl(fd, S01_GC_INFO16, info, &f);
    ps4abi_record("nop_tail", "own info rc %ld failed %d words %x/%x/%x/%x",
        rc, f, info[0], info[1], info[2], info[3]);
    /* Never reuse submitted command storage, even after a fault. */
    t5_ib(&ibs[0], base + 384, 6);
    submit.count = 1;
    rc = s01_ioctl(fd, S01_GC_SUBMIT, &submit, &f);
    ps4abi_record("nop_tail", "recovery submit rc %ld failed %d", rc, f);
    done = t5_wait(kq, labels, 6, 3);
    ps4abi_record("nop_tail", "recovery label %u/%u done %d", labels[6], labels[7], done);
    if (!done) {
        ps4abi_note("OPEN: no recovery completion; retain owned mappings until process teardown");
        return;
    }
close_queue:
    s01_sys6(S01_SYS_CLOSE, kq, 0, 0, 0, 0, 0, &f);
close_gc:
    s01_sys6(S01_SYS_CLOSE, fd, 0, 0, 0, 0, 0, &f);
release_memory:
    r = unmap(va, 0x10000);
    ps4abi_record("nop_tail", "unmap rc %x", r);
    if (!r) {
        r = release(phys, 0x10000);
        ps4abi_record("nop_tail", "release rc %x", r);
    }
}
