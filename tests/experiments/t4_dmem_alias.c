/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Question: Are aliases coherent across 643, partial release and cross-type reuse?
 * Context: op-gf6.7.2; retail result 2026-11-02 (owner console, PS4 11.00, title TMPS10054): t4_dmem_alias.expected.
 * Owner runs this probe alone, with separate consent. Build only here.
 * SAFETY LIMIT: 64 KiB direct plus one 16 KiB reuse; no access to released VAs; query before CPU access.
 * exp-host budget-us 20000000
 */

#include "s01_common.h"
#define TAG "t4_dmem_alias"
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
    ps4abi_record(TAG, "572 %s va %lx flags %u size %u rc %ld cf %d guards %d",
                  stage, va, flags, size, r.rc, r.cf, guards);
    for (unsigned i = 0; i < 16; i += 4)
        ps4abi_record(TAG, "572 bytes %s flags %u size %u offset %u words %lx %lx %lx %lx",
                      stage, flags, size, i * 8, word(b.bytes + i * 8), word(b.bytes + (i+1)*8),
                      word(b.bytes + (i+2)*8), word(b.bytes + (i+3)*8));
    ps4abi_record(TAG, "572 tail %s pre %lx post %lx", stage, b.pre, b.post);
    Q start = word(b.bytes), end = word(b.bytes + 8), attrs = word(b.bytes + 24);
    return !r.cf && !r.rc && guards && start <= va && va < end &&
           end - va >= PAGE && (attrs & 3) == 3 && (attrs >> 32) == required_type;
}

static void cross_read(Q a, Q b, const char *stage)
{
    int safe_a = vquery("alias-a-live", a, 0, 72, 3);
    int safe_b = vquery("alias-b-live", b, 0, 72, 3);
    int safe = a != b && safe_a && safe_b;
    if (!safe) { ps4abi_record(TAG, "skip cross-read %s not-live-rw", stage); return; }
    *(volatile unsigned char *)a = 0x5a;
    unsigned from_a = *(volatile unsigned char *)b;
    *(volatile unsigned char *)b = 0xc3;
    unsigned from_b = *(volatile unsigned char *)a;
    ps4abi_record(TAG, "cross-read %s a-to-b %x b-to-a %x", stage, from_a, from_b);
}
void ps4abi_main(void)
{
    Q cap = 0, phys = 0, va[2] = {0}, reuse = 0, fresh = 0;
    int fd = open_direct(&cap), clean = 1, owned = 0, partial = 0, reused = 0;
    if (fd < 0) goto done;
    owned = allocate(fd, "alias", 0, cap, 0x10000, 0x200000, 3, &phys);
    if (owned <= 0) goto cleanup;
    va[0] = map_direct(fd, phys, 0x10000, "a");
    va[1] = map_direct(fd, phys, 0x10000, "b");
    if (va[0] && va[1]) {
        cross_read(va[0], va[1], "initial");
        const unsigned modes[] = {1, 2, 4, 0, 3};
        for (unsigned i = 0; i < 5; ++i) {
            struct result r = raw(643, modes[i], 0, 0, 0, 0, 0);
            ps4abi_record(TAG, "643 mode %u rc %ld errno %ld cf %d", modes[i], r.cf ? -1L:r.rc,
                          r.cf ? r.rc:0L, r.cf);
            cross_read(va[0], va[1], "after-643");
        }
    } else ps4abi_record(TAG, "skip cross-read alias-map-refused");
    /* Seed the actual page to be released, rather than an unrelated page.
     * Both offsets stay inside that page; no old-VA access follows Release. */
    int seeded = 0;
    if (va[0] && va[1] && va[0] != va[1]) {
        int live_a = vquery("release-page-a-live", va[0]+PAGE, 0, 72, 3);
        int live_b = vquery("release-page-b-live", va[1]+PAGE, 0, 72, 3);
        if (live_a && live_b) {
            *(volatile unsigned char *)(va[0]+PAGE) = 0x6d;
            *(volatile unsigned char *)(va[0]+2*PAGE-1) = 0xb2;
            unsigned first = *(volatile unsigned char *)(va[1]+PAGE);
            unsigned last = *(volatile unsigned char *)(va[1]+2*PAGE-1);
            seeded = first == 0x6d && last == 0xb2;
            ps4abi_record(TAG, "release-page seeded %d offsets 0 %lx pattern 6d b2 read %x %x",
                          seeded, PAGE-1, first, last);
        }
    }
    if (!seeded) ps4abi_record(TAG, "skip release-page-seed no-verified-coherent-page");
    partial = release(fd, "partial-middle", phys+PAGE, PAGE, 0);
    for (unsigned i = 0; i < 2; ++i) if (va[i]) {
        vquery("after-release-start", va[i], 0, 72, 3);
        vquery("after-release-middle", va[i]+PAGE, 0, 72, 3);
        vquery("after-release-end", va[i]+3*PAGE, 0, 72, 3);
    }
    /* No dereference of either old alias occurs after the release call. */
    if (partial) {
        release(fd, "ordinary-hole", phys+PAGE, PAGE, 0);
        release(fd, "ordinary-already-released", phys+PAGE, PAGE, 0);
        reused = allocate(fd, "reuse-type0", phys+PAGE, phys+2*PAGE, PAGE, PAGE, 0, &reuse);
        /* Search offsets may differ from returned physical tokens (S02 D3/D5).
         * A full-range retry can reuse the hole without inventing a translation. */
        if (!reused) reused = allocate(fd, "reuse-type0-full-bounds", 0, cap, PAGE, PAGE, 0, &reuse);
        if (reused > 0) {
            ps4abi_record(TAG, "reuse requested %lx returned %lx same %d", phys+PAGE, reuse, reuse == phys+PAGE);
            fresh = map_direct(fd, reuse, PAGE, "fresh-type0");
            if (fresh && vquery("fresh-live", fresh, 0, 72, 0)) {
                unsigned first = *(volatile unsigned char *)fresh;
                unsigned last = *(volatile unsigned char *)(fresh+PAGE-1);
                ps4abi_record(TAG, "reuse samples offsets 0 %lx bytes %x %x same %d seeded %d",
                              PAGE-1, first, last, reuse == phys+PAGE, seeded);
            } else ps4abi_record(TAG, "skip reuse-read no-live-rw-fresh-map");
        }
    }
cleanup:
    if (fresh) clean &= unmap(fresh, PAGE, "fresh-unmap");
    if (reused) clean &= release(fd, "reuse-release", reuse, PAGE, 0);
    /* munmap the entire owned VA even if Release already revoked its middle. */
    for (unsigned i = 0; i < 2; ++i) if (va[i]) clean &= unmap(va[i], 0x10000, "alias-unmap");
    if (owned) {
        if (partial) {
            clean &= release(fd, "prefix-release", phys, PAGE, 0);
            clean &= release(fd, "suffix-release", phys+2*PAGE, 2*PAGE, 0);
        } else clean &= release(fd, "whole-release", phys, 0x10000, 0);
    }
    clean &= report("close", raw(6, fd, 0, 0, 0, 0, 0));
done:
    ps4abi_record(TAG, "done cleanup-ok %d", clean);
}
