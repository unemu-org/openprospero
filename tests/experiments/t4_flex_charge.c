/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Question: Do untouched maps, read faults, writes, mlock and SYSTEM charge flexible budget?
 * Context: op-gf6.7.2; retail result 2026-11-02 (owner console, PS4 11.00, title TMPS10054): t4_flex_charge.expected.
 * Owner runs this probe alone, with separate consent. Build only here.
 * SAFETY LIMIT: 512 MiB game reservation, 16 MiB separate stages; writes/mlock require Available >=64 MiB and 32 MiB spare.
 * exp-host budget-us 60000000
 */

#include "s01_common.h"
#define TAG "t4_flex_charge"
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

/* Read-only 202: newp is used solely for the {0,3} name2oid input name.
 * libkernel 11.00 +0x1915c/+0x1916e uses an eight-byte mlock_total result;
 * width here is observed, not inferred from the wrapper's rounded MiB output. */
static int budget_raw(const char *name, Q *value)
{
    int meta[2] = {0, 3};
    struct { Q pre; int oid[24]; Q post; } o;
    struct { Q pre; unsigned char bytes[16]; Q post; } v;
    struct { Q pre; ps4abi_size n; Q post; } size = {POISON, sizeof o.oid, POISON};
    Q len = 0;
    while (name[len]) ++len;
    s01_fill(&o, 0xa5, sizeof o);
    struct result r = raw(202, (long)meta, 2, (long)o.oid, (long)&size.n, (long)name, len);
    int guards = o.pre == POISON && o.post == POISON &&
                 size.pre == POISON && size.post == POISON;
    ps4abi_record(TAG, "sysctl %s name2oid rc %ld cf %d width %lu guards %d",
                  name, r.rc, r.cf, size.n, guards);
    if (r.cf || r.rc || !guards || !size.n || size.n > sizeof o.oid || size.n % 4) return 0;
    unsigned count = size.n / 4;
    s01_fill(&v, 0xa5, sizeof v);
    size.n = sizeof v.bytes;
    r = raw(202, (long)o.oid, count, (long)v.bytes, (long)&size.n, 0, 0);
    guards = v.pre == POISON && v.post == POISON &&
             size.pre == POISON && size.post == POISON;
    Q decoded = 0;
    if (!r.cf && guards && size.n <= 8)
        for (unsigned i = 0; i < size.n; ++i) decoded |= (Q)v.bytes[i] << (8 * i);
    ps4abi_record(TAG, "sysctl %s read rc %ld cf %d width %lu value %lu hex %lx bytes %lx %lx guards %d",
                  name, r.rc, r.cf, size.n, decoded, decoded,
                  word(v.bytes), word(v.bytes + 8), guards);
    if (r.cf || r.rc || !guards || (size.n != 4 && size.n != 8)) return 0;
    *value = decoded;
    return 1;
}

/* Same own-budget 609/570, eleven {kind,limit,used} rows as t2_dmem_share.
 * Guard the four-byte count's alignment padding as well as both buffers. */
static void budget_used(const char *stage, long id)
{
    struct { Q pre; struct { Q kind, limit, used; } rows[11]; Q post; } t;
    struct { Q pre; int value; unsigned pad; Q post; } count;
    s01_fill(&t, 0xa5, sizeof t);
    s01_fill(t.rows, 0, sizeof t.rows);
    s01_fill(&count, 0xa5, sizeof count);
    count.value = 11;
    struct result r = {-1, -1};
    if (id >= 0) r = raw(570, id, (long)t.rows, (long)&count.value, 0, 0, 0);
    int guards = t.pre == POISON && t.post == POISON &&
        count.pre == POISON && count.post == POISON && count.pad == 0xa5a5a5a5U;
    int valid = !r.cf && !r.rc && guards && count.value >= 0 && count.value <= 11;
    ps4abi_record(TAG, "570 %s own-budget-id %ld rc %ld cf %d count %d guards %d valid %d",
                  stage, id, r.rc, r.cf, count.value, guards, valid);
    if (valid) for (int i = 0; i < count.value; ++i)
        ps4abi_record(TAG, "570 row %s index %d kind %lx limit %lx used %lx",
                      stage, i, t.rows[i].kind, t.rows[i].limit, t.rows[i].used);
}
/* Retail m2_s07_mincore.expected: one vector byte per 16 KiB page.
 * Querying residency does not read/fault the sampled mapping's data. */
static void residency(const char *stage, Q va)
{
    if (!va) { ps4abi_record(TAG, "mincore %s skip no-observed-step", stage); return; }
    struct { Q pre; unsigned char bytes[STEP/PAGE]; Q post; } b;
    s01_fill(&b, 0xa5, sizeof b);
    struct result r = raw(78, va, STEP, (long)b.bytes, 0, 0, 0);
    int nonzero = 0, unchanged = 0;
    for (unsigned i = 0; i < sizeof b.bytes; ++i) {
        nonzero += b.bytes[i] != 0;
        unchanged += b.bytes[i] == 0xa5;
    }
    int guards = b.pre == POISON && b.post == POISON;
    int valid = !r.cf && !r.rc && guards && !unchanged;
    ps4abi_record(TAG, "mincore %s va %lx len %lx entries %lu rc %ld cf %d nonzero %d unchanged %d guards %d valid %d",
                  stage, va, STEP, STEP/PAGE, r.rc, r.cf,
                  valid ? nonzero : -1, unchanged, guards, valid);
}

typedef int (*size_fn)(ps4abi_size *);
typedef int (*map_fn)(void **, ps4abi_size, int, int);
typedef int (*system_fn)(void **, ps4abi_size, int, int, const char *);
typedef int (*free_fn)(void *, ps4abi_size);
struct flex_api {
    size_fn configured, available;
    map_fn map;
    system_fn system;
    free_fn release;
    long budget_id;
    Q observed_va;
};
static int resolve_flex(struct flex_api *f)
{
    f->observed_va = 0;
    struct result identity = raw(609, 0, 0, 0, 0, 0, 0);
    f->budget_id = !identity.cf && identity.rc >= 0 ? identity.rc : -1;
    ps4abi_record(TAG, "609 own-budget-id rc %ld cf %d", identity.rc, identity.cf);
    f->configured = (size_fn)ps4abi_call(TAG, "sceKernelConfiguredFlexibleMemorySize");
    f->available = (size_fn)ps4abi_call(TAG, "sceKernelAvailableFlexibleMemorySize");
    f->map = (map_fn)ps4abi_call(TAG, "sceKernelMapFlexibleMemory");
    f->system = (system_fn)ps4abi_call(TAG, "sceKernelMapNamedSystemFlexibleMemory");
    f->release = (free_fn)ps4abi_call(TAG, "sceKernelReleaseFlexibleMemory");
    return f->configured && f->available && f->map && f->system && f->release;
}
static int snapshot(struct flex_api *f, const char *stage, Q *avail)
{
    struct { Q pre; ps4abi_size value; Q post; } b = {POISON, 0, POISON};
    int r = f->available(&b.value);
    int guards = b.pre == POISON && b.post == POISON;
    ps4abi_record(TAG, "available %s rc %x bytes %lu MiB %lu guards %d", stage, r, b.value, b.value >> 20, guards);
    Q unused = 0;
    budget_raw("vm.budgets.mlock_avail", &unused);
    residency(stage, f->observed_va);
    budget_used(stage, f->budget_id);
    if (r || !guards) return 0;
    *avail = b.value;
    return 1;
}
static int headroom(struct flex_api *f, const char *stage, Q len)
{
    Q a = 0;
    if (!snapshot(f, stage, &a) || a < (64UL << 20) ||
        a < (32UL << 20) || len > a - (32UL << 20)) {
        ps4abi_record(TAG, "stop %s need %lu last-available %lu reserve %lu", stage, len, a, 32UL << 20);
        return 0;
    }
    return 1;
}
static Q flex_map(struct flex_api *f, const char *stage, Q len, int system)
{
    void *p = 0;
    int r = system ? f->system(&p, len, 3, 0, "t4-system") : f->map(&p, len, 3, 0);
    ps4abi_record(TAG, "map %s system %d len %lx rc %x va %lx", stage, system, len, r, (Q)p);
    if (!r && p) f->observed_va = (Q)p;
    return r == 0 && p ? (Q)p : 0;
}
static void write_pages(Q va, Q len)
{
    for (Q offset = 0; offset < len; offset += PAGE)
        *(volatile unsigned char *)(va + offset) = 0x5a;
}
static int flex_cleanup(struct flex_api *f, const char *stage, Q va, Q len)
{
    if (!va) return 1;
    f->observed_va = va;
    int r = f->release((void *)va, len);
    ps4abi_record(TAG, "ReleaseFlexibleMemory %s va %lx len %lx rc %x", stage, va, len, r);
    Q a = 0;
    snapshot(f, "after-release", &a);
    int ok = report("munmap", raw(73, va, len, 0, 0, 0, 0));
    snapshot(f, "after-munmap", &a);
    return !r && ok;
}

void ps4abi_main(void)
{
    struct flex_api f;
    Q maps[32] = {0}, a = 0, configured = 0, written = 0;
    int clean = 1;
    if (!resolve_flex(&f)) { ps4abi_record(TAG, "stop unresolved-wrapper"); goto done; }
    int r = f.configured(&configured);
    ps4abi_record(TAG, "configured entry rc %x bytes %lu MiB %lu", r, configured, configured >> 20);
    snapshot(&f, "entry", &a);
    for (unsigned i = 0; i < 32; ++i) {
        maps[i] = flex_map(&f, "untouched", STEP, 0);
        if (!maps[i]) break;
        ps4abi_record(TAG, "reserved total-MiB %u", (i+1)*16);
        snapshot(&f, "untouched", &a);
    }
    for (unsigned i = 0; i < 32 && maps[i]; ++i) {
        f.observed_va = maps[i];
        if (!headroom(&f, "before-write-step", STEP)) break;
        write_pages(maps[i], STEP);
        written += STEP;
        ps4abi_record(TAG, "written total-MiB %lu pages %lu", written >> 20, STEP/PAGE);
        if (!snapshot(&f, "after-write-step", &a) || a < (64UL << 20)) {
            ps4abi_record(TAG, "stop after-write-step available %lu", a); break;
        }
    }
    /* Restore baseline before independent read/mlock/SYSTEM observations. */
    for (unsigned i = 0; i < 32; ++i) if (maps[i]) {
        clean &= flex_cleanup(&f, "game-step", maps[i], STEP);
    }
    if (headroom(&f, "before-read-only", STEP)) {
        Q separate = flex_map(&f, "read-only-touch", STEP, 0);
        if (separate) {
            unsigned checksum = 0;
            for (Q i = 0; i < STEP; i += PAGE) checksum ^= *(volatile unsigned char *)(separate+i);
            ps4abi_record(TAG, "read-only pages %lu checksum %x", STEP/PAGE, checksum);
            snapshot(&f, "after-read-only", &a);
            clean &= flex_cleanup(&f, "read-only", separate, STEP);
        }
    }
    if (headroom(&f, "before-mlock", STEP)) {
        Q separate = flex_map(&f, "mlock", STEP, 0);
        if (separate) {
            if (headroom(&f, "mlock", STEP)) {
                int locked = report("mlock-16MiB", raw(203, separate, STEP, 0, 0, 0, 0));
                snapshot(&f, "after-mlock", &a);
                if (locked) {
                    clean &= report("munlock", raw(204, separate, STEP, 0, 0, 0, 0));
                    snapshot(&f, "after-munlock", &a);
                }
            }
            clean &= flex_cleanup(&f, "mlock", separate, STEP);
        }
    }
    if (headroom(&f, "before-system-write", STEP)) {
        Q separate = flex_map(&f, "system", STEP, 1);
        if (separate) {
            if (headroom(&f, "system-write", STEP)) {
                s01_fill((void *)separate, 0x5a, STEP);
                ps4abi_record(TAG, "system written-bytes %lu", STEP);
                snapshot(&f, "after-system-write", &a);
            }
            clean &= flex_cleanup(&f, "system", separate, STEP);
        }
    }
    snapshot(&f, "exit", &a);
done:
    ps4abi_record(TAG, "done cleanup-ok %d written-MiB %lu", clean, written >> 20);
}
