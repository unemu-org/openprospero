/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Question: What bytes, name capacity, flags and size rules does 572 expose?
 * Context: op-gf6.7.2; retail result 2026-11-02 (owner console, PS4 11.00, title TMPS10054): t4_vq_bytes.expected.
 * Owner runs this probe alone, with separate consent. Build only here.
 * SAFETY LIMIT: 16 KiB direct/two views, two flexible pages and three reserved pages;
 * write only one byte per owned flexible page; no access to holes or released VAs.
 * exp-host budget-us 20000000
 */

#include "s01_common.h"
#define TAG "t4_vq_bytes"
typedef ps4abi_u64 Q;
#define PAGE 0x4000UL
#define STEP (16UL << 20)
#define POISON 0xa5a5a5a5a5a5a5a5UL
struct result { long rc; int cf; };
static struct result raw(long n, long a, long b, long c, long d, long e, long f)
{
    struct result r;
    r.rc = s01_sys6(n, a, b, c, d, e, f, &r.cf);
    return r;
}
static int report(const char *stage, struct result r)
{
    ps4abi_record(TAG, "%s rc %ld errno %ld raw %lx cf %d", stage,
                  r.cf ? -1L : r.rc, r.cf ? r.rc : 0L, r.rc, r.cf);
    return !r.cf && r.rc == 0;
}
static Q word(const unsigned char *p)
{
    Q v = 0;
    for (unsigned i = 0; i < 8; ++i) v |= (Q)p[i] << (8 * i);
    return v;
}

/* LP64 ioctl layouts: m3-dmem-design.md, libkernel 11.00
 * +0x175d0 allocate, +0x17800 release, +0x17c50 type, +0x18b20 query,
 * +0x18fa0 available. Returned tokens are never assumed to be search offsets. */
struct allocation { Q start, end, len, align; unsigned type, pad; };
struct range { Q start, len; };
struct dtype { Q offset, start, end; unsigned type, pad; };
struct query { unsigned container, flags, zero, pad; Q offset, info, size; };
struct available { Q start, end, align, size; };
_Static_assert(sizeof(struct allocation) == 40, "allocate ABI");
_Static_assert(sizeof(struct dtype) == 32, "type ABI");
_Static_assert(sizeof(struct query) == 40, "query ABI");
static struct result ioctl_raw(long fd, Q command, void *p)
{
    return raw(54, fd, command, (long)p, 0, 0, 0);
}
static unsigned selected_container;
static int open_direct(Q *cap)
{
    struct result r = raw(586, -1, 0, 0, 0, 0, 0);
    ps4abi_record(TAG, "586(-1) rc %ld cf %d", r.rc, r.cf);
    /* Use the container 586(-1) selects; never change containers. A packaged
     * title measured 1 (/dev/dmem1, 4.5 GiB) on 2026-11-02, a payload 0. */
    if (r.cf || r.rc < 0 || r.rc > 2) { ps4abi_record(TAG, "skip container-out-of-range"); return -1; }
    selected_container = (unsigned)r.rc;
    static char path[] = "/dev/dmem0";
    path[sizeof path - 2] = (char)('0' + selected_container);
    r = raw(5, (long)path, 2, 0, 0, 0, 0);
    ps4abi_record(TAG, "open %s rc %ld cf %d", path + 5, r.rc, r.cf);
    if (r.cf || r.rc < 0) return -1;
    int fd = (int)r.rc;
    struct { Q pre, value, post; } size = {POISON, POISON, POISON};
    r = ioctl_raw(fd, 0x4008800aUL, &size.value);
    ps4abi_record(TAG, "size rc %ld cf %d value %lx guards %d", r.rc, r.cf, size.value,
                  size.pre == POISON && size.post == POISON);
    if (r.cf || r.rc || size.pre != POISON || size.post != POISON ||
        size.value < 0x100000 || size.value > (64UL << 30)) {
        report("close", raw(6, fd, 0, 0, 0, 0, 0)); return -1;
    }
    *cap = size.value;
    return fd;
}
static int allocate(int fd, const char *stage, Q start, Q end, Q len, Q align, unsigned type, Q *phys)
{
    struct { Q pre; struct allocation a; Q post; } b =
        {POISON, {start, end, len, align, type, 0}, POISON};
    ps4abi_record(TAG, "armed alloc %s start %lx end %lx len %lx align %lx type %u",
                  stage, start, end, len, align, type);
    struct result r = ioctl_raw(fd, 0xc0288001UL, &b.a);
    int guards = b.pre == POISON && b.post == POISON;
    ps4abi_record(TAG, "alloc %s rc %ld cf %d phys %lx guards %d", stage, r.rc, r.cf, b.a.start, guards);
    if (r.cf || r.rc) return 0;
    /* Keep a successful returned token for cleanup even if guards disagree. */
    *phys = b.a.start;
    return guards ? 1 : -1;
}
static int release(int fd, const char *stage, Q phys, Q len, int checked)
{
    struct range a = {phys, len};
    ps4abi_record(TAG, "armed release %s token %lx len %lx checked %d", stage, phys, len, checked);
    return report(stage, ioctl_raw(fd, checked ? 0x80108015UL : 0x80108002UL, &a));
}
static Q map_direct(int fd, Q phys, Q len, const char *stage)
{
    /* S02 D3/D4: SHARED with ALIGNED(21), CPU/GPU RW, dmem fd. */
    struct result r = raw(477, 0, len, 0x33, 1 | (21UL << 24), fd, phys);
    ps4abi_record(TAG, "map %s phys %lx len %lx rc %ld cf %d", stage, phys, len, r.rc, r.cf);
    return !r.cf && r.rc > 0 ? (Q)r.rc : 0;
}
static int unmap(Q va, Q len, const char *stage)
{
    return report(stage, raw(73, va, len, 0, 0, 0, 0));
}

/* 572 S02 byte layout is evidence, not a C struct. Also log all error buffers. */
static int vquery(const char *stage, Q va, unsigned flags, unsigned size, unsigned required_type)
{
    struct { Q pre; unsigned char bytes[128]; Q post; } b;
    s01_fill(&b, 0xa5, sizeof b);
    struct result r = raw(572, va, flags, (long)b.bytes, size, 0, 0);
    int guards = b.pre == POISON && b.post == POISON;
    for (unsigned i = size; i < sizeof b.bytes; ++i) guards &= b.bytes[i] == 0xa5;
    ps4abi_record(TAG, "572 %s va %lx flags %u size %u rc %ld errno %ld cf %d guards %d",
                  stage, va, flags, size, r.rc, r.cf ? r.rc : 0L, r.cf, guards);
    for (unsigned i = 0; i < 8; i += 4)
        ps4abi_record(TAG, "572 bytes %s flags %u size %u offset %u words %lx %lx %lx %lx",
                      stage, flags, size, i * 8, word(b.bytes + i * 8), word(b.bytes + (i+1)*8),
                      word(b.bytes + (i+2)*8), word(b.bytes + (i+3)*8));
    ps4abi_record(TAG, "572 bytes %s flags %u size %u offset 64 words %lx",
                  stage, flags, size, word(b.bytes + 64));
    unsigned changed = 0;
    int first = -1;
    for (unsigned i = 72; i < sizeof b.bytes; ++i) if (b.bytes[i] != 0xa5) {
        if (!changed) first = (int)i;
        ++changed;
    }
    /* Owner decision 2026-11-02: never disclose tail or outer-canary values. */
    ps4abi_record(TAG, "572 tail %s flags %u size %u from 72 count 56 intact %d changed %u first %d",
                  stage, flags, size, changed == 0, changed, first);
    Q start = word(b.bytes), end = word(b.bytes + 8), attrs = word(b.bytes + 24);
    return !r.cf && !r.rc && guards && start <= va && va < end &&
           end - va >= PAGE && (attrs & 3) == 3 && (attrs >> 32) == required_type;
}

typedef int (*map_fn)(void **, ps4abi_size, int, int);
typedef int (*direct_map_fn)(void **, long, int, int, long, long);
typedef int (*system_fn)(void **, ps4abi_size, int, int, const char *);
typedef int (*reserve_fn)(void **, ps4abi_size, int, ps4abi_size);
static void matrix(const char *stage, Q va)
{
    const unsigned sizes[] = {72, 64, 80, 128};
    for (unsigned i = 0; i < 4; ++i)
        for (unsigned flags = 0; flags < 2; ++flags) vquery(stage, va, flags, sizes[i], 3);
}
/* Keep the existing 80/128-byte cases unchanged in this review pass. */
static void short_matrix(const char *stage, Q va)
{
    const unsigned sizes[] = {72, 64};
    for (unsigned i = 0; i < 2; ++i)
        for (unsigned flags = 0; flags < 2; ++flags) vquery(stage, va, flags, sizes[i], 3);
}
void ps4abi_main(void)
{
    Q cap = 0, phys = 0, direct_va = 0, local = 0;
    void *flex = 0, *system = 0, *reserved = 0, *wrapper_va = 0;
    int fd = open_direct(&cap), clean = 1, owned = 0, va_hole = 0;
    map_fn map = (map_fn)ps4abi_call(TAG, "sceKernelMapFlexibleMemory");
    system_fn mapsys = (system_fn)ps4abi_call(TAG, "sceKernelMapNamedSystemFlexibleMemory");
    reserve_fn reserve = (reserve_fn)ps4abi_call(TAG, "sceKernelReserveVirtualRange");
    direct_map_fn wrapper_map = (direct_map_fn)ps4abi_call(TAG, "sceKernelMapDirectMemory");
    if (fd >= 0) {
        owned = allocate(fd, "vq-direct", 0, cap, PAGE, PAGE, 3, &phys);
        if (owned > 0) direct_va = map_direct(fd, phys, PAGE, "vq-direct");
        if (direct_va) matrix("direct-default", direct_va);
        /* Match S02 D3's wrapper call before naming either direct view.
         * A raw-map refusal does not prevent this independent comparison. */
        if (owned > 0 && wrapper_map) {
            int r = wrapper_map(&wrapper_va, PAGE, 0x33, 0, phys, 0);
            ps4abi_record(TAG, "wrapper-direct-map rc %x va %lx", r, (Q)wrapper_va);
            if (r) wrapper_va = 0;
            if (wrapper_va) short_matrix("wrapper-direct-default", (Q)wrapper_va);
        }
        if (direct_va) {
            const char *names[] = {
                "abcdefghijklmno",
                "1234567890123456789012345678901",
                "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdef",
                "0123456789012345678901234567890123456789",
            };
            const unsigned lengths[] = {15, 31, 32, 40};
            const char *stages[] = {"direct-name15", "direct-name31", "direct-name32", "direct-name40"};
            for (unsigned i = 0; i < 4; ++i) {
                ps4abi_record(TAG, "588 name-length %u", lengths[i]);
                int accepted = report(stages[i], raw(588, direct_va, PAGE, (long)names[i], 0, 0, 0));
                /* On refusal, dump the preserved name as well as the error. */
                if (lengths[i] == 31 && accepted) matrix(stages[i], direct_va);
                else short_matrix(stages[i], direct_va);
            }
        }
    }
    if (map) {
        int r = map(&flex, PAGE, 3, 0);
        ps4abi_record(TAG, "map flexible rc %x va %lx", r, (Q)flex);
        if (r) flex = 0;
        if (flex) {
            matrix("flexible", (Q)flex);
            for (Q offset = 0; offset < PAGE; offset += PAGE)
                *(volatile unsigned char *)((Q)flex+offset) = 0x5a;
            short_matrix("flexible-written", (Q)flex);
        }
    }
    if (mapsys) {
        int r = mapsys(&system, PAGE, 3, 0, "t4-system-vq");
        ps4abi_record(TAG, "map system rc %x va %lx", r, (Q)system);
        if (r) system = 0;
        if (system) {
            matrix("system-flexible", (Q)system);
            for (Q offset = 0; offset < PAGE; offset += PAGE)
                *(volatile unsigned char *)((Q)system+offset) = 0x5a;
            short_matrix("system-flexible-written", (Q)system);
        }
    }
    if (reserve) {
        int r = reserve(&reserved, 3*PAGE, 0, 0);
        ps4abi_record(TAG, "reserve rc %x va %lx", r, (Q)reserved);
        if (r) reserved = 0;
        if (reserved) {
            matrix("reserved", (Q)reserved);
            va_hole = unmap((Q)reserved+PAGE, PAGE, "make-va-hole");
            if (va_hole)
                matrix("hole", (Q)reserved+PAGE);
            else ps4abi_record(TAG, "skip hole munmap-refused");
        }
    }
    matrix("stack", (Q)&local);
    if (reserved) {
        if (va_hole) {
            clean &= unmap((Q)reserved, PAGE, "reserved-prefix-unmap");
            clean &= unmap((Q)reserved+2*PAGE, PAGE, "reserved-suffix-unmap");
        } else clean &= unmap((Q)reserved, 3*PAGE, "reserved-unmap");
    }
    if (system) clean &= unmap((Q)system, PAGE, "system-unmap");
    if (flex) clean &= unmap((Q)flex, PAGE, "flexible-unmap");
    if (wrapper_va) clean &= unmap((Q)wrapper_va, PAGE, "wrapper-direct-unmap");
    if (direct_va) clean &= unmap(direct_va, PAGE, "direct-unmap");
    if (owned) clean &= release(fd, "direct-release", phys, PAGE, 0);
    if (fd >= 0) clean &= report("close", raw(6, fd, 0, 0, 0, 0, 0));
    ps4abi_record(TAG, "done cleanup-ok %d", clean);
}
