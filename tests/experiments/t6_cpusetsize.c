/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Question: What does retail PS4 11.00 answer for kern.sched.cpusetsize, and
 * which affinity masks does libkernel's pthread attribute setter accept?
 * Context: op-q8o.24, docs/research/t6-celeste-boot.md (Blocker 8 result).
 * READ: libkernel caches kern.sched.cpusetsize at +0x583d8; its affinity
 * setter (+0x14500 -> +0x3e00) builds a 16-byte set and returns ERANGE
 * without a syscall when the cached size is above 16. FreeBSD 15's native
 * answer is 128. Retail result: t6_cpusetsize.expected.
 * MEASURED-CONSOLE t2_cpusets: syscall 487 accepts 16-byte sets.
 * The sysctl value is kernel-wide, so a ps4-abi host process measures the
 * same answer a title gets.
 * SAFETY LIMIT: read-only sysctl 202 (name2oid, size query, 4-byte read) for
 * two names; scePthreadAttrInit/Setaffinity/Getaffinity/Destroy on attributes
 * this probe owns. No thread creation, no live affinity change, no writes.
 * exp-host budget-us 10000000
 *
 * ps4-abi table
 */
#include "ps4abi.h"

#define TAG "t6_cpusetsize"
#define POISON 0xa5a5a5a5a5a5a5a5UL

typedef unsigned long u64;

static long sys6(long nr, long a, long b, long c, long d, long e, long f, int *failed)
{
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    register long r9 __asm__("r9") = f;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=r"(carry), "+r"(r10), "+r"(r8), "+r"(r9)
                     : "D"(a), "S"(b), "d"(c)
                     : "rcx", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

static unsigned length(const char *s)
{
    unsigned n = 0;
    while (s[n] != 0) n++;
    return n;
}

/* name2oid, a size query and a guarded 4-byte read, all through 202. */
static int query(const char *name)
{
    struct { int before; int oid[24]; int after; } o;
    struct { unsigned before; int value; unsigned after; } v;
    u64 len;
    long rc;
    int name2oid[2];
    int failed;
    unsigned i, n;

    name2oid[0] = 0;
    name2oid[1] = 3;
    o.before = o.after = (int)0xa5a5a5a5;
    for (i = 0; i < 24; i++) o.oid[i] = -1;
    len = sizeof(o.oid);
    rc = sys6(202, (long)name2oid, 2, (long)o.oid, (long)&len, (long)name,
              length(name), &failed);
    ps4abi_record(TAG, "name2oid %s rc %ld failed %d len %lu", name,
                  failed ? -1L : rc, failed, len);
    if (o.before != (int)0xa5a5a5a5 || o.after != (int)0xa5a5a5a5) return 0;
    if (failed || len < 8 || len > sizeof(o.oid)) return 1;
    n = (unsigned)(len / sizeof(int));
    for (i = 0; i < n; i++)
        ps4abi_record(TAG, "oid %s index %u value %d", name, i, o.oid[i]);

    len = 0;
    rc = sys6(202, (long)o.oid, n, 0, (long)&len, 0, 0, &failed);
    ps4abi_record(TAG, "size %s rc %ld failed %d len %lu", name,
                  failed ? -1L : rc, failed, len);

    v.before = v.after = 0xa5a5a5a5u;
    v.value = -1;
    len = sizeof(v.value);
    rc = sys6(202, (long)o.oid, n, (long)&v.value, (long)&len, 0, 0, &failed);
    ps4abi_record(TAG, "read %s rc %ld failed %d len %lu value %d guards %d", name,
                  failed ? -1L : rc, failed, len, v.value,
                  v.before == 0xa5a5a5a5u && v.after == 0xa5a5a5a5u);
    return v.before == 0xa5a5a5a5u && v.after == 0xa5a5a5a5u;
}

typedef int (*attr_fn)(void **);
typedef int (*set_fn)(void **, u64);
typedef int (*get_fn)(void **, u64 *);

static int affinity(attr_fn init, attr_fn destroy, set_fn set, get_fn get, u64 mask)
{
    struct { u64 before; void *value; u64 after; } attr;
    struct { u64 before, value, after; } out;
    int rc;

    attr.before = attr.after = POISON;
    attr.value = 0;
    rc = init(&attr.value);
    ps4abi_record(TAG, "attr init mask %lx rc %08x", mask, (unsigned)rc);
    if (attr.before != POISON || attr.after != POISON) return 0;
    if (rc != 0 || attr.value == 0) return 1;
    rc = set(&attr.value, mask);
    ps4abi_record(TAG, "attr setaffinity mask %lx rc %08x", mask, (unsigned)rc);
    if (get != 0) {
        out.before = out.after = POISON;
        out.value = POISON;
        rc = get(&attr.value, &out.value);
        ps4abi_record(TAG, "attr getaffinity mask %lx rc %08x value %016lx guards %d",
                      mask, (unsigned)rc, out.value,
                      out.before == POISON && out.after == POISON);
        if (out.before != POISON || out.after != POISON) return 0;
    }
    rc = destroy(&attr.value);
    ps4abi_record(TAG, "attr destroy mask %lx rc %08x", mask, (unsigned)rc);
    return attr.before == POISON && attr.after == POISON;
}

void ps4abi_main(void)
{
    attr_fn init, destroy;
    set_fn set;
    get_fn get;

    ps4abi_record(TAG, "begin read_only 1");
    if (!query("kern.sched.cpusetsize") || !query("kern.smp.cpus"))
        goto guard_damage;
    init = (attr_fn)ps4abi_resolve("scePthreadAttrInit");
    destroy = (attr_fn)ps4abi_resolve("scePthreadAttrDestroy");
    set = (set_fn)ps4abi_resolve("scePthreadAttrSetaffinity");
    get = (get_fn)ps4abi_resolve("scePthreadAttrGetaffinity");
    ps4abi_record(TAG, "resolved init %d destroy %d set %d get %d",
                  init != 0, destroy != 0, set != 0, get != 0);
    if (init == 0 || destroy == 0 || set == 0) {
        ps4abi_record(TAG, "done setup_error 1");
        return;
    }
    if (!affinity(init, destroy, set, get, 0x3f) ||
        !affinity(init, destroy, set, get, 0x7f) ||
        !affinity(init, destroy, set, get, 0xff) ||
        !affinity(init, destroy, set, get, 0x1))
        goto guard_damage;
    ps4abi_record(TAG, "done guard_error 0");
    return;
guard_damage:
    ps4abi_record(TAG, "done guard_error 1 stopped");
}
