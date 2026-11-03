/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Question: Do title sched_get_priority_min/max values match pthread attrs?
 * Context: op-q8o.6 blocker 4, PS4 11.00, experiment title TMPS10054.
 * See docs/research/t6-celeste-boot.md, Blocker 4.
 * SAFETY LIMIT: Twelve read-only 332/333 queries (policies 0..4 and 999),
 * one owned pthread attribute, one setschedparam on that attribute only.
 * No live scheduling changes, thread creation, foreign PIDs, auth changes,
 * module loads, file/device writes or process-external state changes.
 * Attribute allocation/destruction and ordinary runner logging only.
 * Stop on guard damage. Retail result 2026-11-03 (owner console, PS4 11.00,
 * title TMPS10054): t6_sched_priority.expected.
 * exp-host budget-us 10000000
 */

#include "dynlib_common.h"
#include "stamp.h"

#define TAG "t6_sched_priority"
#define MAX_MODULES 128
#define SENTINEL 0xa5a5a5a5u
#define POISON 0xa5a5a5a5a5a5a5a5UL

extern int *__error(void);

struct priority { int sched_priority; };
typedef int (*attr_fn)(void **);
typedef int (*policy_fn)(void **, int *);
typedef int (*param_fn)(void **, struct priority *);
typedef int (*set_fn)(void **, const struct priority *);

struct guarded {
    unsigned before[4];
    union { int policy; struct priority param; } value;
    unsigned after[4];
};
struct guarded_attr {
    ps4abi_u64 before[2];
    void *value;
    ps4abi_u64 after[2];
};
struct result { long raw; int cf; };
_Static_assert(sizeof(struct priority) == 4, "sched_priority output is four bytes");
_Static_assert(sizeof(struct guarded) == 36, "guards directly surround output");
_Static_assert(sizeof(struct guarded_attr) == 40, "guards surround the LP64 attr handle");

static int same_name(const char *name, const char *want, unsigned capacity)
{
    for (unsigned i = 0; i < capacity; ++i) {
        if (name[i] != want[i]) return 0;
        if (!name[i]) return 1;
    }
    return 0;
}

static int find_module(void)
{
    struct s04_info_ex info;
    int handles[MAX_MODULES], cf;
    ps4abi_u64 count = 0;
    long rc = s04_sys4(592, (long)handles, MAX_MODULES, (long)&count, 0, &cf);
    ps4abi_record(TAG, "modules rc %ld cf %d count %lu", rc, cf, count);
    if (cf || rc || count > MAX_MODULES) return -1;
    for (ps4abi_u64 i = 0; i < count; ++i) {
        s04_zero(&info, sizeof info);
        info.size = sizeof info;
        rc = s04_sys4(608, handles[i], 1, (long)&info, 0, &cf);
        if (!cf && !rc &&
            (same_name(info.name, "libkernel.sprx", sizeof info.name) ||
             same_name(info.name, "libkernel_sys.sprx", sizeof info.name) ||
             same_name(info.name, "libkernel_web.sprx", sizeof info.name))) {
            ps4abi_record(TAG, "module %s handle %d", info.name, handles[i]);
            return handles[i];
        }
    }
    return -1;
}

static void *resolve(int handle, const char *name)
{
    char nid[12];
    void *address = 0;
    int cf;
    long rc = s04_sys4(591, handle, (long)name, (long)&address, 0, &cf);
    ps4abi_record(TAG, "resolve %s form name rc %ld cf %d found %d", name, rc, cf, address != 0);
    if (!cf && !rc && address) return address;
    ps4abi_nid(name, nid);
    address = 0;
    rc = s04_sys4(591, handle, (long)nid, (long)&address, 0, &cf);
    ps4abi_record(TAG, "resolve %s form nid rc %ld cf %d found %d", name, rc, cf, address != 0);
    return !cf && !rc ? address : 0;
}

static struct result query(unsigned nr, int policy, const char *phase, int *errp)
{
    struct result r;
    /* Raw syscall errors are returned in RAX with CF; they do not set errno.
     * Record both derived ABI errno and the unchanged linked-libkernel slot. */
    *errp = 0;
    r.raw = s04_sys4(nr, policy, 0, 0, 0, &r.cf);
    int saved_errno = *errp;
    ps4abi_record(TAG, "query phase %s nr %u policy %d raw %ld hex %016lx cf %d "
                  "return %ld errno %ld slot_errno %d", phase, nr, policy, r.raw,
                  (ps4abi_u64)r.raw, r.cf, r.cf ? -1L : r.raw,
                  r.cf ? r.raw : 0L, saved_errno);
    return r;
}

static void prepare(struct guarded *g)
{
    for (unsigned i = 0; i < 4; ++i) g->before[i] = g->after[i] = SENTINEL;
    g->value.policy = (int)SENTINEL;
}

static int guards(const struct guarded *g)
{
    for (unsigned i = 0; i < 4; ++i)
        if (g->before[i] != SENTINEL || g->after[i] != SENTINEL) return 0;
    return 1;
}

static int attr_guards(const struct guarded_attr *g)
{
    return g->before[0] == POISON && g->before[1] == POISON &&
           g->after[0] == POISON && g->after[1] == POISON;
}

static int read_attr(const char *phase, unsigned kind, void *getter,
                     struct guarded_attr *attr, int *errp, int *value, int *valid)
{
    struct guarded g;
    prepare(&g);
    *errp = 0;
    int rc = kind ? ((param_fn)getter)(&attr->value, &g.value.param) :
                    ((policy_fn)getter)(&attr->value, &g.value.policy);
    int saved_errno = *errp;
    int intact = guards(&g) && attr_guards(attr);
    *valid = !rc && intact;
    int result = kind ? g.value.param.sched_priority : g.value.policy;
    ps4abi_record(TAG, "attr phase %s kind %s rc %08x errno %d guards %d valid %d output_unchanged %d",
                  phase, kind ? "priority" : "policy", (unsigned)rc, saved_errno,
                  intact, *valid, (unsigned)result == SENTINEL);
    if (*valid) {
        *value = result;
        ps4abi_record(TAG, "value phase %s kind %s value %d", phase, kind ? "priority" : "policy", result);
    }
    return intact;
}

void ps4abi_main(void)
{
    struct result limits[5][2];
    const int policies[] = {0, 1, 2, 3, 4, 999};
    struct guarded_attr attr = {{POISON, POISON}, 0, {POISON, POISON}};
    int cf, policy = 0, priority = 0, policy_valid = 0, priority_valid = 0;
    ps4abi_record(TAG, "context title TMPS10054 commit %s package %s own-process auth unchanged ordinary-title",
                  PS4ABI_COMMIT, PS4ABI_PACKAGE);
    long rc = s04_sys4(610, -1, 0, 0, 0, &cf);
    ps4abi_record(TAG, "610(-1) process-type rc %ld cf %d", rc, cf);
    int *errp = __error();
    if (!errp) { ps4abi_record(TAG, "done setup_error errno_unavailable"); return; }
    for (unsigned i = 0; i < sizeof policies / sizeof policies[0]; ++i) {
        struct result min = query(333, policies[i], "matrix", errp);
        struct result max = query(332, policies[i], "matrix", errp);
        if (i < 5) { limits[i][0] = min; limits[i][1] = max; }
    }
    int handle = find_module();
    if (handle < 0) { ps4abi_record(TAG, "done setup_error libkernel_missing"); return; }
    attr_fn init = (attr_fn)resolve(handle, "pthread_attr_init");
    attr_fn destroy = (attr_fn)resolve(handle, "pthread_attr_destroy");
    void *get_policy = resolve(handle, "pthread_attr_getschedpolicy");
    void *get_param = resolve(handle, "pthread_attr_getschedparam");
    set_fn set_param = (set_fn)resolve(handle, "pthread_attr_setschedparam");
    if (!init || !destroy || !get_policy || !get_param || !set_param) {
        ps4abi_record(TAG, "done setup_error public_function_missing"); return;
    }
    *errp = 0;
    int attr_rc = init(&attr.value);
    int saved_errno = *errp;
    ps4abi_record(TAG, "attr init rc %08x errno %d guards %d handle_present %d",
                  (unsigned)attr_rc, saved_errno, attr_guards(&attr), attr.value != 0);
    if (!attr_guards(&attr)) goto guard_damage;
    if (attr_rc || !attr.value) { ps4abi_record(TAG, "done setup_error attr_init"); return; }
    if (!read_attr("default", 0, get_policy, &attr, errp, &policy, &policy_valid) ||
        !read_attr("default", 1, get_param, &attr, errp, &priority, &priority_valid))
        goto guard_damage;
    if (policy_valid && priority_valid && policy >= 0 && policy <= 4) {
        struct result min = limits[policy][0], max = limits[policy][1];
        if (!min.cf && !max.cf && min.raw >= (-2147483647L - 1) &&
            max.raw <= 2147483647L && min.raw <= max.raw) {
            struct guarded input;
            prepare(&input);
            int midpoint = (int)(min.raw + (max.raw - min.raw) / 2);
            input.value.param.sched_priority = midpoint;
            ps4abi_record(TAG, "candidate policy %d min %ld max %ld midpoint %d formula min_plus_half_span",
                          policy, min.raw, max.raw, midpoint);
            *errp = 0;
            attr_rc = set_param(&attr.value, &input.value.param);
            saved_errno = *errp;
            int intact = guards(&input) && attr_guards(&attr);
            ps4abi_record(TAG, "attr set_midpoint rc %08x errno %d guards %d input_unchanged %d",
                          (unsigned)attr_rc, saved_errno, intact,
                          input.value.param.sched_priority == midpoint);
            if (!intact) goto guard_damage;
            int after = 0, after_valid = 0;
            if (!read_attr("after", 1, get_param, &attr, errp, &after, &after_valid)) goto guard_damage;
            ps4abi_record(TAG, "compare after_valid %d unchanged %d candidate_match %d",
                          after_valid, after_valid ? after == priority : -1,
                          after_valid ? after == midpoint : -1);
        } else ps4abi_record(TAG, "candidate skipped reason default_policy_range_unavailable");
    } else ps4abi_record(TAG, "candidate skipped reason default_attribute_unavailable");
    *errp = 0;
    attr_rc = destroy(&attr.value);
    saved_errno = *errp;
    ps4abi_record(TAG, "attr destroy rc %08x errno %d guards %d", (unsigned)attr_rc,
                  saved_errno, attr_guards(&attr));
    if (!attr_guards(&attr)) goto guard_damage;
    ps4abi_record(TAG, "done queries 12 guard_error 0");
    return;
guard_damage:
    ps4abi_record(TAG, "done guard_error 1 stopped no_further_calls");
}
