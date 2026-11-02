/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Question: How do bounds, alignment, type, fragmentation and checked release behave?
 * Context: op-gf6.7.2; retail result 2026-11-02 (owner console, PS4 11.00, title TMPS10054): t4_dmem_alloc.expected.
 * Owner runs this probe alone, with separate consent. Build only here.
 * SAFETY LIMIT: No mappings/writes. At most 256 KiB live; destructive holes are owned released tokens.
 * exp-host budget-us 30000000
 */

#include "s01_common.h"
#define TAG "t4_dmem_alloc"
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
    ps4abi_record(TAG, "alloc %s rc %ld errno %ld cf %d phys %lx guards %d",
                  stage, r.rc, r.cf ? r.rc : 0L, r.cf, b.a.start, guards);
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
static void get_type(int fd, const char *stage, Q token)
{
    struct { Q pre; struct dtype t; Q post; } b;
    s01_fill(&b, 0xa5, sizeof b);
    b.t.offset = token; b.t.pad = 0;
    struct result r = ioctl_raw(fd, 0xc0208004UL, &b.t);
    ps4abi_record(TAG, "type %s token %lx rc %ld cf %d start %lx end %lx type %x pad %x guards %d",
                  stage, token, r.rc, r.cf, b.t.start, b.t.end, b.t.type, b.t.pad,
                  b.pre == POISON && b.post == POISON);
}
static void direct_query(int fd, const char *stage, Q token)
{
    for (unsigned flags = 0; flags < 2; ++flags) {
        struct { Q pre; unsigned char bytes[24]; Q post; } info;
        s01_fill(&info, 0xa5, sizeof info);
        struct query q = {selected_container, flags, 0, 0, token, (Q)info.bytes, sizeof info.bytes};
        struct result r = ioctl_raw(fd, 0x80288012UL, &q);
        ps4abi_record(TAG, "query %s token %lx flags %u rc %ld cf %d start %lx end %lx type-pad %lx guards %d",
                      stage, token, flags, r.rc, r.cf, word(info.bytes), word(info.bytes + 8),
                      word(info.bytes + 16), info.pre == POISON && info.post == POISON);
    }
}
static struct available available(int fd, const char *stage, Q start, Q end, Q align)
{
    struct { Q pre; struct available a; Q post; } b =
        {POISON, {start, end, align, POISON}, POISON};
    struct result r = ioctl_raw(fd, 0xc0208016UL, &b.a);
    ps4abi_record(TAG, "available %s bounds %lx %lx align %lx rc %ld cf %d start %lx size %lx guards %d",
                  stage, start, end, align, r.rc, r.cf, b.a.start, b.a.size,
                  b.pre == POISON && b.post == POISON);
    if (r.cf || r.rc || b.pre != POISON || b.post != POISON) b.a.size = 0;
    return b.a;
}

static void inspect(int fd, const char *stage, Q phys, Q hole, int have_hole)
{
    get_type(fd, stage, phys);
    direct_query(fd, stage, phys);
    if (have_hole) { get_type(fd, "hole", hole); direct_query(fd, "hole", hole); }
    else ps4abi_record(TAG, "hole %s deferred-until-owned-hole-exists", stage);
}
static int trial(int fd, const char *stage, Q start, Q end, Q len, Q align,
                 unsigned type, Q hole)
{
    Q phys = 0;
    available(fd, "before", start, end, align);
    int ok = allocate(fd, stage, start, end, len, align, type, &phys);
    if (ok) inspect(fd, stage, phys, hole, !(phys <= hole && hole - phys < len));
    available(fd, "after-alloc", start, end, align);
    int clean = !ok || release(fd, "trial-release", phys, len, 0);
    available(fd, "after-release", start, end, align);
    return clean && ok >= 0;
}
static int binding_trial(int fd, const char *stage, Q origin, Q start, Q end,
                         Q len, Q hole, int *accepted)
{
    Q phys = 0;
    available(fd, "binding-before", start, end, PAGE);
    int ok = allocate(fd, stage, start, end, len, PAGE, 3, &phys);
    *accepted = ok > 0;
    int fits = ok > 0 ? phys >= start && phys <= end && len <= end-phys : -1;
    ps4abi_record(TAG, "binding %s S %lx token-valid %d token-minus-S %ld end-exclusive-fit %d",
                  stage, origin, ok > 0, ok > 0 ? (long)phys-(long)origin : 0L, fits);
    if (ok) inspect(fd, stage, phys, hole, !(phys <= hole && hole-phys < len));
    available(fd, "binding-after-alloc", start, end, PAGE);
    int clean = !ok || release(fd, "binding-release", phys, len, 0);
    available(fd, "binding-after-release", start, end, PAGE);
    return clean && ok >= 0;
}
static int observed_bounds(int fd, Q cap, Q hole)
{
    const Q len = 2*PAGE;
    struct available gap = available(fd, "binding-observed-gap", 0, cap, PAGE);
    int clean = 1, exact = 0, short_end = 0, shifted = 0, reused = 0;
    if (gap.size >= 2*len && gap.start <= ~0UL-2*len) {
        Q s = gap.start;
        clean &= binding_trial(fd, "binding-exact", s, s, s+len, len, hole, &exact);
        clean &= binding_trial(fd, "binding-short", s, s, s+len-PAGE, len, hole, &short_end);
        clean &= binding_trial(fd, "binding-shifted", s, s+PAGE, s+2*len, len, hole, &shifted);
        /* Refusal alone cannot establish end semantics or token coordinates. */
        ps4abi_record(TAG, "binding end-exclusive-look %d exact %d short %d shifted %d inference-only 1",
                      exact && !short_end && shifted, exact, short_end, shifted);
    } else ps4abi_record(TAG, "skip binding-gap no-trusted-sufficient-gap");
    Q phys = 0;
    available(fd, "binding-token-before", 0, cap, PAGE);
    int got = allocate(fd, "binding-token-source", 0, cap, len, PAGE, 3, &phys);
    if (got) inspect(fd, "binding-token-source", phys, hole, 1);
    available(fd, "binding-token-after", 0, cap, PAGE);
    if (got) {
        int freed = release(fd, "binding-token-source-release", phys, len, 0);
        clean &= freed && got > 0;
        if (freed && got > 0 && phys <= ~0UL-len)
            clean &= binding_trial(fd, "binding-just-released-token", phys, phys, phys+len, len, hole, &reused);
    }
    return clean;
}
void ps4abi_main(void)
{
    Q cap = 0, anchor = 0, hole = 0, p[3] = {0}, in_hole = 0;
    int fd = open_direct(&cap), clean = 1, have[3] = {0}, anchor_ok = 0, split = 0;
    int partial_attempted = 0;
    if (fd < 0) goto done;
    available(fd, "anchor-before", 0, cap, PAGE);
    anchor_ok = allocate(fd, "hole-anchor", 0, cap, 3*PAGE, PAGE, 3, &anchor);
    available(fd, "anchor-after", 0, cap, PAGE);
    if (!anchor_ok) goto close;
    inspect(fd, "hole-anchor", anchor, 0, 0);
    if (anchor_ok < 0 || anchor > ~0UL - 3*PAGE) goto anchor_cleanup;
    hole = anchor + PAGE;
    split = release(fd, "make-owned-hole", hole, PAGE, 0);
    if (!split) goto anchor_cleanup;
    inspect(fd, "anchor-split", anchor, hole, 1);
    /* Length 32 KiB cannot fit into our pinned 16 KiB hole. */
    clean &= trial(fd, "zero-start", 0, cap, 2*PAGE, 0, 3, hole);
    clean &= trial(fd, "page-start", PAGE, cap, 2*PAGE, PAGE, 3, hole);
    clean &= trial(fd, "unaligned-start", PAGE+0x1000, cap, 2*PAGE, PAGE, 3, hole);
    clean &= trial(fd, "bounded-end", 0, cap/2, 2*PAGE, PAGE, 3, hole);
    clean &= trial(fd, "align-2MiB", 0, cap, 2*PAGE, 0x200000, 3, hole);
    for (unsigned type = 0; type <= 10; ++type)
        clean &= trial(fd, "memory-type", 0, cap, 2*PAGE, PAGE, type, hole);
    clean &= observed_bounds(fd, cap, hole);
    for (unsigned i = 0; i < 3; ++i) {
        available(fd, "fragment-before", 0, cap, PAGE);
        have[i] = allocate(fd, "fragment", 0, cap, 0x10000, PAGE, 3, &p[i]);
        if (have[i]) inspect(fd, "fragment", p[i], hole, 1);
        available(fd, "fragment-after", 0, cap, PAGE);
        if (have[i] <= 0) goto fragments_cleanup;
    }
    if (!release(fd, "fragment-middle", p[1], 0x10000, 0)) { clean = 0; goto fragments_cleanup; }
    have[1] = 0;
    get_type(fd, "fragment-hole", p[1]); direct_query(fd, "fragment-hole", p[1]);
    release(fd, "checked-hole", p[1], PAGE, 1);
    /* A partial-coverage attempt names only our first block and its freed neighbour. */
    if (p[0] <= ~0UL - 0x20000 && p[1] == p[0] + 0x10000 && p[2] == p[1] + 0x10000) {
        partial_attempted = 1;
        release(fd, "checked-partly-covered", p[0] + 0xc000, 2*PAGE, 1);
        get_type(fd, "after-checked-partial", p[0] + 0xc000);
    } else {
        /* The anchor also supplies an owned page followed by a known hole. */
        ps4abi_record(TAG, "checked-partly-covered use-anchor noncontiguous-fragments");
        release(fd, "checked-partly-covered", anchor, 2*PAGE, 1);
        get_type(fd, "after-checked-partial-anchor", anchor);
    }
    if (release(fd, "checked-fully-covered", p[2], 0x10000, 1)) have[2] = 0;
    available(fd, "hole-before", p[1], p[1] + 0x10000, PAGE);
    int got = allocate(fd, "exact-hole", p[1], p[1]+0x10000, 0x10000, PAGE, 3, &in_hole);
    if (got) inspect(fd, "exact-hole", in_hole, hole, 1);
    available(fd, "hole-after", p[1], p[1] + 0x10000, PAGE);
    if (got) clean &= release(fd, "exact-hole-release", in_hole, 0x10000, 0);
fragments_cleanup:
    /* A checked partial call may consume the covered page. Release the first
     * block page by page so a hole cannot prevent cleanup of its other pages.
     * A refusal is logged and keeps cleanup-ok false; never hide a failed call. */
    for (unsigned i = 0; i < 3; ++i) if (have[i]) {
        if (i == 0 && partial_attempted) {
            for (unsigned page = 0; page < 4; ++page)
                clean &= release(fd, "fragment-page-cleanup", p[i]+page*PAGE, PAGE, 0);
        } else clean &= release(fd, "fragment-cleanup", p[i], 0x10000, 0);
    }
anchor_cleanup:
    if (split) {
        clean &= release(fd, "anchor-prefix", anchor, PAGE, 0);
        clean &= release(fd, "anchor-suffix", anchor+2*PAGE, PAGE, 0);
    } else clean &= release(fd, "anchor-cleanup", anchor, 3*PAGE, 0);
close:
    available(fd, "exit", 0, cap, PAGE);
    clean &= report("close", raw(6, fd, 0, 0, 0, 0, 0));
done:
    ps4abi_record(TAG, "done cleanup-ok %d", clean);
}
