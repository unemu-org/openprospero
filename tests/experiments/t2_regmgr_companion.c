/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-mol.69 part 1: COMPANION slots 01..16, original getters only.
 * Metadata: model string[17], mac_address binary[6], reg_date binary[8].
 * No integer fields. Never log string contents or binary bytes, even on error.
 * No module loading, lifecycle, writes, raw RegMgr syscall or identity queries.
 * At most 96 getter calls/records, one setup record and one completion record.
 * exp-host budget-us 60000000
 * ps4-abi table
 */
#include "dynlib_common.h"

#define MAX_MODULES 128
#define CAPACITY 17
#define SENTINEL 0xa5

typedef int (*dlsym_fn)(int, const char *, void **);
typedef int *(*error_fn)(void);
typedef int (*get_fn)(unsigned, void *, ps4abi_size);

static const struct { unsigned offset, size; } fields[] = {
    { 0x100, 17 }, { 0x200, 6 }, { 0x300, 8 }
};

static int same_name(const char *name, const char *want, unsigned cap)
{
    unsigned i;
    for (i = 0; i < cap; i++) {
        if (name[i] != want[i])
            return 0;
        if (!name[i])
            return 1;
    }
    return 0;
}

static int find_module(void)
{
    struct s04_info_ex info;
    int handles[MAX_MODULES], cf;
    ps4abi_u64 count = 0, i;
    long rc = s04_sys4(592, (long)handles, MAX_MODULES, (long)&count, 0, &cf);
    if (cf || rc || count > MAX_MODULES)
        return -1;
    for (i = 0; i < count; i++) {
        s04_zero(&info, sizeof info);
        info.size = sizeof info;
        rc = s04_sys4(608, handles[i], 1, (long)&info, 0, &cf);
        if (!cf && !rc && same_name(info.name, "libSceRegMgr.sprx", sizeof info.name))
            return handles[i];
    }
    return -1;
}

static const char *getter_name(unsigned index)
{
    switch (index) {
    case 0: return "sceRegMgrGetStr";
    case 1: return "sceRegMgrGetStrInitVal";
    case 2: return "sceRegMgrGetBin";
    default: return "sceRegMgrGetBinInitVal";
    }
}

static int read_key(unsigned id, unsigned field, unsigned initial, get_fn get, int *errp)
{
    unsigned char buffer[16 + CAPACITY + 16];
    unsigned char *value = buffer + 16;
    unsigned i, size = fields[field].size;
    int rc, saved_errno, guard_error = 0;
    int length = -1, marker = -1, empty = -1;
    for (i = 0; i < sizeof buffer; i++)
        buffer[i] = SENTINEL;
    *errp = 0;
    rc = get(id, value, size);
    saved_errno = *errp;
    for (i = 0; i < sizeof buffer; i++)
        if ((i < 16 || i >= 16 + size) && buffer[i] != SENTINEL)
            guard_error = 1;
    if (field == 0) {
        if (rc == 0 && !guard_error) {
            for (length = 0; length < (int)size && value[length]; length++)
                ;
            empty = length == 0;
            marker = length == 1 && value[0] == 1;
        }
        /* length == size means no NUL within the declared capacity. */
        ps4abi_record("companion", "id %08x initial %u rc %x errno %d length %d marker %d empty %d",
                      id, initial, (unsigned)rc, saved_errno, length, marker, empty);
    } else {
        ps4abi_record("companion", "id %08x initial %u rc %x errno %d",
                      id, initial, (unsigned)rc, saved_errno);
    }
    return guard_error;
}

void ps4abi_main(void)
{
    dlsym_fn sym = (dlsym_fn)ps4abi_resolve("sceKernelDlsym");
    error_fn error = (error_fn)ps4abi_resolve("__error");
    get_fn getters[4];
    int handle = find_module(), *errp = error ? error() : 0;
    unsigned i, slot, field, initial, completed = 0;
    ps4abi_record("companion_setup", "slots 16 keys 48 calls 96");
    if (handle < 0 || !sym || !errp) {
        ps4abi_record("companion_done", "calls 0 setup_error module_dlsym_or_errno");
        return;
    }
    for (i = 0; i < 4; i++) {
        void *address = 0;
        int rc = sym(handle, getter_name(i), &address);
        if (rc || !address) {
            ps4abi_record("companion_done", "calls 0 setup_error getter");
            return;
        }
        getters[i] = (get_fn)address;
    }
    for (slot = 0; slot < 16; slot++) {
        for (field = 0; field < 3; field++) {
            unsigned id = 0x64800000u + slot * 0x10000u + fields[field].offset;
            for (initial = 0; initial < 2; initial++) {
                int guard_error = read_key(id, field, initial,
                    getters[(field == 0 ? 0 : 2) + initial], errp);
                completed++;
                if (guard_error) {
                    ps4abi_record("companion_done", "calls %u guard_error 1", completed);
                    return;
                }
            }
        }
    }
    ps4abi_record("companion_done", "calls %u guard_error 0", completed);
}
