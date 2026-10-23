/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-mol.26: bounded current/initial survey, original libSceRegMgr getters only.
 * No module loading, lifecycle, writes, raw RegMgr syscall, or identity changes.
 * Build-only metadata header and owner run instructions: docs/research/t2-regmgr.md.
 * ABI/prototypes and guards follow t2_regmgr_initval.c and its orbdata references.
 * Captures (including failed output) belong in private owner logs only.
 * exp-host budget-us 60000000
 * ps4-abi table
 */
#include "dynlib_common.h"

struct regwide_key { unsigned id, type, size; };
#include "t2_regmgr_keys.generated.h"

#define SENTINEL 0xa5
#define HEADER_WORD 0x01100001u
#define MAX_MODULES 128

typedef int (*dlsym_fn)(int, const char *, void **);
typedef int *(*error_fn)(void);
struct observation {
    unsigned char before[16];
    union { int integer; unsigned char bytes[REGWIDE_MAX_SIZE]; } value;
    unsigned char after[16];
    int rc, saved_errno, ok;
    unsigned outside;
};

static void fill(void *p, ps4abi_size n)
{
    volatile unsigned char *b = p;
    while (n--)
        *b++ = SENTINEL;
}

static unsigned outside(const struct observation *o, unsigned size)
{
    unsigned i, changed = 0;
    for (i = 0; i < sizeof o->before; i++)
        changed += o->before[i] != SENTINEL;
    for (i = size; i < sizeof o->value.bytes; i++)
        changed += o->value.bytes[i] != SENTINEL;
    for (i = 0; i < sizeof o->after; i++)
        changed += o->after[i] != SENTINEL;
    return changed;
}

static const char *getter_name(unsigned index)
{
    switch (index) {
    case 0: return "sceRegMgrGetInt";
    case 1: return "sceRegMgrGetIntInitVal";
    case 2: return "sceRegMgrGetStr";
    case 3: return "sceRegMgrGetStrInitVal";
    case 4: return "sceRegMgrGetBin";
    default: return "sceRegMgrGetBinInitVal";
    }
}

static int same_name(const char *name, const char *want, unsigned cap)
{
    unsigned i;
    for (i = 0; i < cap; i++) {
        if (name[i] != want[i])
            return 0;
        if (name[i] == 0)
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
    ps4abi_record("regwide_setup_summary", "modules_rc %ld cf %d count %lu", rc, cf, count);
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

static void *resolve_getter(dlsym_fn sym, int handle, unsigned index)
{
    /* Plan A measured NID lookup failure and symbol-name success in this host. */
    void *address = 0;
    int rc = sym(handle, getter_name(index), &address);
    ps4abi_record("regwide_setup_summary", "getter %u rc %x found %d", index,
                  (unsigned)rc, address != 0);
    return rc == 0 ? address : 0;
}

static void identity(void)
{
    ps4abi_u64 auth[19];
    long pid, rc;
    int cf;
    unsigned i;
    pid = s04_sys4(20, 0, 0, 0, 0, &cf);
    ps4abi_record("regwide_identity_private", "getpid rc %ld cf %d", pid, cf);
    if (cf)
        return;
    fill(auth, sizeof auth);
    rc = s04_sys4(587, pid, (long)auth, 0, 0, &cf);
    ps4abi_record("regwide_identity_private", "authinfo rc %ld cf %d guards %lx/%lx",
                  rc, cf, auth[17], auth[18]);
    for (i = 0; i < 17; i++)
        ps4abi_record("regwide_identity_private", "authinfo offset %u word %016lx", i * 8, auth[i]);
    rc = s04_sys4(610, pid, 0, 0, 0, &cf);
    ps4abi_record("regwide_identity_private", "ptype rc %ld cf %d", rc, cf);
}

static void library_read(const struct regwide_key *k, void *fn, error_fn error,
                         struct observation *o)
{
    int *errp = error ? error() : 0;
    fill(o, sizeof *o);
    o->saved_errno = -1;
    if (errp)
        *errp = 0;
    if (k->type == 0)
        o->rc = ((int (*)(unsigned, int *))fn)(k->id, &o->value.integer);
    else
        o->rc = ((int (*)(unsigned, void *, ps4abi_size))fn)(k->id, o->value.bytes, k->size);
    if (errp)
        o->saved_errno = *errp;
    o->outside = outside(o, k->size);
    o->ok = o->rc == 0 && o->outside == 0;
}

static void private_bytes(unsigned index, unsigned id, const char *call,
                          const struct observation *o, unsigned size)
{
    const char *digits = "0123456789abcdef";
    char hex[129];
    unsigned offset, i, n;
    for (offset = 0; offset < size; offset += n) {
        n = size - offset < 64 ? size - offset : 64;
        for (i = 0; i < n; i++) {
            unsigned b = o->value.bytes[offset + i];
            hex[i * 2] = digits[b >> 4];
            hex[i * 2 + 1] = digits[b & 15];
        }
        hex[n * 2] = 0;
        ps4abi_record("regwide_private", "index %u id %08x call %s offset %u hex %s",
                      index, id, call, offset, hex);
    }
}

static int equal_bytes(const struct observation *a, const struct observation *b, unsigned size)
{
    unsigned i;
    if (!a->ok || !b->ok)
        return -1;
    for (i = 0; i < size; i++)
        if (a->value.bytes[i] != b->value.bytes[i])
            return 0;
    return 1;
}

void ps4abi_main(void)
{
    dlsym_fn sym = (dlsym_fn)ps4abi_resolve("sceKernelDlsym");
    error_fn error = (error_fn)ps4abi_resolve("__error");
    void *getters[6] = { 0 };
    struct observation c, v;
    unsigned n, completed = 0, count = sizeof regwide_keys / sizeof regwide_keys[0];
    int handle;
    ps4abi_record("regwide_setup_summary", "total %u start %u count %u max_size %u source_sha256 %s",
                  REGWIDE_TOTAL, REGWIDE_START, count, REGWIDE_MAX_SIZE, REGWIDE_SOURCE_SHA256);
    if (count > 128 || REGWIDE_MAX_SIZE > 65536) {
        ps4abi_record("regwide_done_summary", "completed 0 setup_error bounds");
        return;
    }
    identity();
    handle = find_module();
    if (handle < 0 || !sym) {
        ps4abi_record("regwide_done_summary", "completed 0 setup_error module_or_dlsym");
        return;
    }
    for (n = 0; n < 6; n++) {
        getters[n] = resolve_getter(sym, handle, n);
        if (!getters[n]) {
            ps4abi_record("regwide_done_summary", "completed 0 setup_error getter");
            return;
        }
    }
    for (n = 0; n < count; n++) {
        const struct regwide_key *k = &regwide_keys[n];
        if (k->type > 2 || !k->size || k->size > REGWIDE_MAX_SIZE ||
            (k->type == 0 && k->size != 4)) {
            ps4abi_record("regwide_done_summary", "completed %u setup_error key_bounds", completed);
            return;
        }
        library_read(k, getters[k->type * 2], error, &c);
        /* Stop immediately after corruption; never call another getter. */
        if (!c.outside)
            library_read(k, getters[k->type * 2 + 1], error, &v);
        else {
            fill(&v, sizeof v);
            v.rc = -1;
            v.saved_errno = -1;
            v.ok = 0;
            v.outside = 0;
        }
        ps4abi_record("regwide_summary", "index %u id %08x type %u size %u current_ok %d initial_ok %d "
                      "current_rc %x initial_rc %x current_errno %d initial_errno %d "
                      "current_outside %u initial_outside %u initial_attempted %d "
                      "initial_eq_current %d initial_eq_01100001 %d",
                      REGWIDE_START + n, k->id, k->type, k->size, c.ok, v.ok,
                      (unsigned)c.rc, (unsigned)v.rc, c.saved_errno, v.saved_errno,
                      c.outside, v.outside, !c.outside, equal_bytes(&v, &c, k->size),
                      k->type == 0 && v.ok ? (unsigned)v.value.integer == HEADER_WORD : -1);
        private_bytes(REGWIDE_START + n, k->id, "current", &c, k->size);
        private_bytes(REGWIDE_START + n, k->id, "initial", &v, k->size);
        completed++;
        if (c.outside || v.outside) {
            ps4abi_record("regwide_done_summary", "completed %u guard_error 1", completed);
            return;
        }
    }
    ps4abi_record("regwide_done_summary", "completed %u guard_error 0", completed);
}
