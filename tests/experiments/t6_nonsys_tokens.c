/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Question: Which of the ten reached NonSys integer reads succeed in a title?
 * Context: op-q8o.6 blocker 6, PS4 11.00, experiment title TMPS10054.
 * See docs/research/t6-celeste-boot.md, Blocker 6.
 * SAFETY LIMIT: Ten read-only sceRegMgrNonSysGetInt calls, exactly the
 * listed tokens, once each with selector 0 (READ at their userspace readers).
 * Resolve only that getter from the already loaded libSceRegMgr; no loads,
 * setters, resets, raw RegMgr requests, numeric getters, enumeration of
 * settings, authinfo reads, identity changes, foreign PIDs or service calls.
 * Guarded four-byte outputs; failed outputs are never reported as values.
 * Stop on guard damage. Ordinary runner logging and module lookup only.
 * Retail result 2026-11-03 (owner console, PS4 11.00, title TMPS10054):
 * t6_nonsys_tokens.expected.
 * exp-host budget-us 10000000
 */

#include "dynlib_common.h"
#include "stamp.h"

#define TAG "t6_nonsys_tokens"
#define MAX_MODULES 128
#define SENTINEL 0xa5a5a5a5u

typedef int (*nonsys_fn)(ps4abi_u64, unsigned, int *);
/* Capture the linked libkernel slot before logging, as in t6_papc_regmgr. */
extern int *__error(void);

struct guarded_int {
    unsigned before[4];
    int value;
    unsigned after[4];
};
_Static_assert(sizeof(int) == 4, "RegMgr integer output is four bytes");
_Static_assert(sizeof(struct guarded_int) == 36, "guards directly surround output");

static const ps4abi_u64 tokens[] = {
    0x0c82671adf0eeb34UL,
    0x1ac46343411b3f40UL,
    0x503f69bde385a6acUL,
    0x2d946f62aef8f878UL,
    0x68436eecf1cfd447UL,
    0x1be26343c3d71f40UL,
    0x32ab6083911038b2UL,
    0x1867623ad98d3b92UL,
    0x12356328ecf5617bUL,
    0x29b56169422aa3ddUL
};
_Static_assert(sizeof tokens / sizeof tokens[0] == 10, "ten allowed tokens");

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

/* Both forms name the single allowed getter, scoped to the loaded module. */
static void *resolve_getter(int handle)
{
    const char *name = "sceRegMgrNonSysGetInt";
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

static int observe(unsigned index, nonsys_fn getter, int *errp)
{
    struct guarded_int g;
    int guards = 1;
    for (unsigned i = 0; i < 4; ++i) g.before[i] = g.after[i] = SENTINEL;
    g.value = (int)SENTINEL;
    *errp = 0;
    int rc = getter(tokens[index], 0, &g.value);
    int saved_errno = *errp;
    for (unsigned i = 0; i < 4; ++i)
        guards &= g.before[i] == SENTINEL && g.after[i] == SENTINEL;
    int valid = rc == 0 && guards;
    ps4abi_record(TAG, "result index %u token %016lx selector 0 rc %08x errno %d "
                  "guards %d valid %d output_unchanged %d", index, tokens[index],
                  (unsigned)rc, saved_errno, guards, valid, (unsigned)g.value == SENTINEL);
    if (valid)
        ps4abi_record(TAG, "value index %u token %016lx selector 0 value %d hex %08x",
                      index, tokens[index], g.value, (unsigned)g.value);
    return guards;
}

void ps4abi_main(void)
{
    unsigned calls = 0;
    int cf;
    ps4abi_record(TAG, "context title TMPS10054 commit %s package %s own-process auth unchanged ordinary-title",
                  PS4ABI_COMMIT, PS4ABI_PACKAGE);
    long rc = s04_sys4(610, -1, 0, 0, 0, &cf);
    ps4abi_record(TAG, "610(-1) process-type rc %ld cf %d", rc, cf);
    int handle = find_module();
    ps4abi_record(TAG, "module libSceRegMgr.sprx present %d handle %d", handle >= 0, handle);
    if (handle < 0) { ps4abi_record(TAG, "done calls 0 setup_error module_missing"); return; }
    nonsys_fn getter = (nonsys_fn)resolve_getter(handle);
    if (!getter) { ps4abi_record(TAG, "done calls 0 setup_error getter_missing"); return; }
    int *errp = __error();
    if (!errp) { ps4abi_record(TAG, "done calls 0 setup_error errno_unavailable"); return; }
    for (unsigned i = 0; i < sizeof tokens / sizeof tokens[0]; ++i) {
        ++calls;
        if (!observe(i, getter, errp)) {
            ps4abi_record(TAG, "done calls %u guard_error 1 stopped", calls);
            return;
        }
    }
    ps4abi_record(TAG, "done calls %u guard_error 0", calls);
}
