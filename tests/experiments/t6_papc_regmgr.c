/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Question: Do the two parental NonSys integer tokens match numeric currents?
 * Context: op-q8o.6 blocker 1, PS4 11.00, experiment title TMPS10054.
 * See docs/research/t6-celeste-boot.md, console probe design steps 1 to 3.
 * SAFETY LIMIT: Ten integer getter calls on two nonpersonal settings only.
 * Loaded libSceRegMgr only; no loads, setters, resets, raw RegMgr requests,
 * wholesale reads, authinfo reads, identity changes or foreign PIDs.
 * Retail result 2026-11-03 (owner console, PS4 11.00, title TMPS10054): t6_papc_regmgr.expected.
 * exp-host budget-us 10000000
 */

#include "dynlib_common.h"
#include "stamp.h"

#define TAG "t6_papc_regmgr"
#define MAX_MODULES 128
#define SENTINEL 0xa5a5a5a5u

typedef int (*numeric_fn)(unsigned, int *);
typedef int (*nonsys_fn)(ps4abi_u64, unsigned, int *);

/* Linked libkernel errno, as used by the original RegMgr wrappers. SDK libc's
 * errno may be a different slot. This does not resolve another function. */
extern int *__error(void);

struct guarded_int {
    unsigned before[4];
    int value;
    unsigned after[4];
};
_Static_assert(sizeof(int) == 4, "RegMgr integer output is four bytes");
_Static_assert(sizeof(struct guarded_int) == 36, "guards directly surround output");

struct observation {
    int value;
    int valid;
};

static const struct {
    unsigned id;
    ps4abi_u64 token;
} keys[] = {
    { 0x03800a00u, 0x17ac623a5b4a4093UL },
    { 0x03800100u, 0x6b9c6df7f846f043UL }
};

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
        if (!cf && !rc && same_name(info.name, "libSceRegMgr.sprx", sizeof info.name))
            return handles[i];
    }
    return -1;
}

/* Raw 591 is module-scoped: never search another module or load a library.
 * Both forms name the same allowed getter; no other symbols are resolved. */
static void *resolve_getter(int handle, const char *name)
{
    char nid[12];
    void *address = 0;
    int cf;
    long rc = s04_sys4(591, handle, (long)name, (long)&address, 0, &cf);
    ps4abi_record(TAG, "resolve %s form name rc %ld cf %d found %d",
                  name, rc, cf, address != 0);
    if (!cf && !rc && address) return address;
    ps4abi_nid(name, nid);
    address = 0;
    rc = s04_sys4(591, handle, (long)nid, (long)&address, 0, &cf);
    ps4abi_record(TAG, "resolve %s form nid rc %ld cf %d found %d",
                  name, rc, cf, address != 0);
    return !cf && !rc ? address : 0;
}

/* A failed getter's output is never published as a value or used in equality.
 * Capture errno before logging, which can itself change the thread's errno. */
static int observe(const char *phase, unsigned key, unsigned kind, void *getter,
                   int *errp, struct observation *out)
{
    struct guarded_int g;
    int rc, saved_errno, guards = 1;
    for (unsigned i = 0; i < 4; ++i)
        g.before[i] = g.after[i] = SENTINEL;
    g.value = (int)SENTINEL;
    out->valid = 0;
    *errp = 0;
    if (kind == 2)
        rc = ((nonsys_fn)getter)(keys[key].token, 0, &g.value);
    else
        rc = ((numeric_fn)getter)(keys[key].id, &g.value);
    saved_errno = *errp;
    for (unsigned i = 0; i < 4; ++i)
        guards &= g.before[i] == SENTINEL && g.after[i] == SENTINEL;
    out->valid = rc == 0 && guards;
    const char *kind_name = kind == 2 ? "nonsys" : kind ? "initial" : "current";
    ps4abi_record(TAG, "result phase %s kind %s id %08x token %016lx selector 0 "
                  "rc %08x errno %d guards %d valid %d output_unchanged %d",
                  phase, kind_name, keys[key].id, kind == 2 ? keys[key].token : 0UL,
                  (unsigned)rc, saved_errno, guards, out->valid,
                  (unsigned)g.value == SENTINEL);
    if (out->valid) {
        out->value = g.value;
        ps4abi_record(TAG, "value phase %s kind %s id %08x value %d hex %08x",
                      phase, kind_name, keys[key].id, g.value, (unsigned)g.value);
    }
    return guards;
}

static int equal(const struct observation *a, const struct observation *b)
{
    return a->valid && b->valid ? a->value == b->value : -1;
}

void ps4abi_main(void)
{
    struct observation numeric[2][2][2] = {0}, token[2] = {0};
    void *getters[3];
    unsigned calls = 0;
    int cf;
    ps4abi_record(TAG, "context title TMPS10054 commit %s package %s "
                  "own-process auth unchanged ordinary-title",
                  PS4ABI_COMMIT, PS4ABI_PACKAGE);
    long rc = s04_sys4(610, -1, 0, 0, 0, &cf);
    ps4abi_record(TAG, "610(-1) process-type rc %ld cf %d", rc, cf);
    int handle = find_module();
    ps4abi_record(TAG, "module libSceRegMgr.sprx present %d handle %d", handle >= 0, handle);
    if (handle < 0) {
        ps4abi_record(TAG, "done calls 0 setup_error module_missing");
        return;
    }
    getters[0] = resolve_getter(handle, "sceRegMgrGetInt");
    getters[1] = resolve_getter(handle, "sceRegMgrGetIntInitVal");
    getters[2] = resolve_getter(handle, "sceRegMgrNonSysGetInt");
    if (!getters[0] || !getters[1] || !getters[2]) {
        ps4abi_record(TAG, "done calls 0 setup_error getter_missing");
        return;
    }
    int *errp = __error();
    if (!errp) {
        ps4abi_record(TAG, "done calls 0 setup_error errno_unavailable");
        return;
    }
    for (unsigned phase = 0; phase < 2; ++phase) {
        for (unsigned key = 0; key < 2; ++key) {
            for (unsigned kind = 0; kind < 2; ++kind) {
                ++calls;
                if (!observe(phase ? "after" : "before", key, kind, getters[kind],
                             errp, &numeric[phase][key][kind])) goto guard_damage;
            }
        }
        if (phase == 0) {
            for (unsigned key = 0; key < 2; ++key) {
                ++calls;
                if (!observe("between", key, 2, getters[2], errp, &token[key]))
                    goto guard_damage;
            }
        }
    }
    for (unsigned key = 0; key < 2; ++key) {
        int current_stable = equal(&numeric[0][key][0], &numeric[1][key][0]);
        int initial_stable = equal(&numeric[0][key][1], &numeric[1][key][1]);
        int all_ok = numeric[0][key][0].valid && numeric[0][key][1].valid &&
                     token[key].valid && numeric[1][key][0].valid &&
                     numeric[1][key][1].valid;
        int match = all_ok && current_stable == 1 && initial_stable == 1 ?
                    equal(&numeric[0][key][0], &token[key]) : -1;
        ps4abi_record(TAG, "compare id %08x token %016lx all_ok %d "
                      "current_stable %d initial_stable %d token_eq_current %d",
                      keys[key].id, keys[key].token, all_ok,
                      current_stable, initial_stable, match);
    }
    ps4abi_record(TAG, "done calls %u guard_error 0", calls);
    return;

guard_damage:
    ps4abi_record(TAG, "done calls %u guard_error 1 stopped", calls);
}
