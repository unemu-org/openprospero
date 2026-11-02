/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Question: Which title/container capacities and raw budget widths apply?
 * Context: op-gf6.7.2; retail result 2026-11-02 (owner console, PS4 11.00, title TMPS10054): t4_dmem_ctx.expected.
 * Owner runs this probe alone, with separate consent. Build only here.
 * SAFETY LIMIT: Read only; no allocations, mappings, auth setters or foreign PIDs.
 * exp-host budget-us 10000000
 */

#include "s01_common.h"
#define TAG "t4_dmem_ctx"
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

void ps4abi_main(void)
{
    /* Match the T3 context banner; never dump authinfo/capabilities. */
    ps4abi_record(TAG, "context title TMPS10054 own-process auth unchanged ordinary-title");
    Q value = 0;
    budget_raw("vm.budgets.mlock_total", &value);
    budget_raw("vm.budgets.mlock_avail", &value);
    struct result r = raw(586, -1, 0, 0, 0, 0, 0);
    ps4abi_record(TAG, "586(-1) rc %ld cf %d", r.rc, r.cf);
    r = raw(609, 0, 0, 0, 0, 0, 0);
    ps4abi_record(TAG, "609 budget-id rc %ld cf %d", r.rc, r.cf);
    r = raw(610, -1, 0, 0, 0, 0, 0);
    ps4abi_record(TAG, "610(-1) process-type rc %ld cf %d", r.rc, r.cf);
    const char *paths[] = {"/dev/dmem0", "/dev/dmem1", "/dev/dmem2"};
    int clean = 1;
    for (unsigned i = 0; i < 3; ++i) {
        r = raw(5, (long)paths[i], 2, 0, 0, 0, 0);
        ps4abi_record(TAG, "open %s rc %ld cf %d", paths[i], r.rc, r.cf);
        if (r.cf || r.rc < 0) continue;
        long fd = r.rc;
        struct { Q pre, value, post; } b = {POISON, POISON, POISON};
        r = raw(54, fd, 0x4008800aUL, (long)&b.value, 0, 0, 0);
        ps4abi_record(TAG, "size %s rc %ld cf %d bytes %lx guards %d", paths[i], r.rc, r.cf,
                      b.value, b.pre == POISON && b.post == POISON);
        clean &= report("close", raw(6, fd, 0, 0, 0, 0, 0));
    }
    ps4abi_record(TAG, "done cleanup-ok %d", clean);
}
