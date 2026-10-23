/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-mol.26, Plan A: original RegMgr getters versus the earlier raw reads.
 * Only RegMgr getters: no set/control/reset/init/backup/event/log operations.
 * Normal module loading is required; never patch/hook Sony code or change identity.
 * Private output is restricted to the 25 numeric IDs in t2_regmgr_read.c.
 * Keep the entire capture outside the repo in the owner's private logs.
 *
 * ABI references (orbdata@194369bc600a; chapter 11):
 * external/ps4libdoc/system/common/lib/libSceRegMgr.sprx.json#libraries
 * measured/ps4/images/libSceRegMgr.sprx/identity.json#identity.functions
 * measured/ps4/images/libSceRegMgr.sprx/kernel.json#kernel.imports
 * measured/ps4/libkernel/core.json#functions[7NwggrWJ5cA]
 * measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x17f0]
 * Names below are the six exports in those records; compute their NIDs instead
 * of maintaining another ABI catalog. Call prototypes are this probe's claims:
 * int getter(u32, int *), int byte_getter(u32, void *, size_t).
 * Identity reads follow t2_proc_type_info.c (587, 610, 20).
 * Interpretation and owner commands: docs/research/t2-regmgr.md.
 *
 * ps4-abi table
 */
#include "dynlib_common.h"

#define SENTINEL 0xa5
#define STATUS_SENTINEL 0x5a5aa55au
#define HEADER_WORD 0x01100001u
#define MAX_MODULES 128

typedef int (*dlsym_fn)(int, const char *, void **);
typedef int *(*error_fn)(void);

struct observation {
    unsigned char before[16];
    union { int integer; unsigned char bytes[256]; } value;
    unsigned char after[16];
    int ok;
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
    ps4abi_record("reginit", "modules rc %ld cf %d count %lu", rc, cf, count);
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
    const char *name = getter_name(index);
    char nid[12];
    void *address = 0;
    int rc;
    ps4abi_nid(name, nid);
    rc = sym(handle, nid, &address);
    ps4abi_record("reginit", "resolve %s nid %s form nid rc %x found %d",
                  name, nid, (unsigned)rc, address != 0);
    if (rc || !address) {
        address = 0;
        rc = sym(handle, name, &address);
        ps4abi_record("reginit", "resolve %s form name rc %x found %d",
                      name, (unsigned)rc, address != 0);
    }
    return rc == 0 ? address : 0;
}

/* The exact five arguments of the earlier numeric-ID read. No inferred sixth
 * argument, envelope or pointer substitution. Only initial read ops allowed. */
static long raw_initial(unsigned op, unsigned id, unsigned *status, void *buf,
                        unsigned long size, int *failed)
{
    register long nr __asm__("rax") = 532;
    register long fourth __asm__("r10") = (long)buf;
    register long fifth __asm__("r8") = (long)size;
    unsigned char carry;
    if (op != 7 && op != 8 && op != 9) {
        *failed = 1;
        return -1;
    }
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=qm"(carry), "+r"(fourth), "+r"(fifth)
                     : "D"((long)op), "S"((long)id), "d"(status)
                     : "rcx", "r9", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

/* Full bounded output, including unchanged sentinel bytes, only in private
 * records. No checksums or value fragments leak into the summary records. */
static void private_bytes(unsigned id, const char *call,
                          const struct observation *o, unsigned size)
{
    const char *digits = "0123456789abcdef";
    char hex[33];
    unsigned offset, i, n;
    for (offset = 0; offset < size; offset += n) {
        n = size - offset < 16 ? size - offset : 16;
        for (i = 0; i < n; i++) {
            unsigned b = o->value.bytes[offset + i];
            hex[i * 2] = digits[b >> 4];
            hex[i * 2 + 1] = digits[b & 15];
        }
        hex[n * 2] = 0;
        ps4abi_record("reginit_private", "id %08x call %s offset %u hex %s", id, call, offset, hex);
    }
}

static void library_read(unsigned id, unsigned kind, unsigned size, void *fn,
                         error_fn error, const char *call, struct observation *o)
{
    int *errp = 0, rc, saved_errno = -1;
    unsigned guards;
    fill(o, sizeof *o);
    o->ok = 0;
    if (!fn) {
        ps4abi_record("reginit", "id %08x call %s attempted 0 unresolved", id, call);
        return;
    }
    if (error) {
        errp = error();
        if (errp)
            *errp = 0;
    }
    if (kind == 0)
        rc = ((int (*)(unsigned, int *))fn)(id, &o->value.integer);
    else
        rc = ((int (*)(unsigned, void *, ps4abi_size))fn)(id, o->value.bytes, size);
    if (errp)
        saved_errno = *errp;
    guards = outside(o, size);
    o->ok = rc == 0 && guards == 0;
    ps4abi_record("reginit", "id %08x call %s attempted 1 len %u rc %x errno %d "
                  "cf na result na outside %u ok %d", id, call, size, (unsigned)rc,
                  saved_errno, guards, o->ok);
    private_bytes(id, call, o, size);
}

static void raw_read(unsigned id, unsigned kind, unsigned size, struct observation *o)
{
    struct { unsigned before, result, after; } status;
    unsigned guards, op = 7 + kind;
    long rc;
    int cf;
    fill(o, sizeof *o);
    status.before = 0x13579bdf;
    status.result = STATUS_SENTINEL;
    status.after = 0x2468ace0;
    rc = raw_initial(op, id, &status.result, o->value.bytes, size, &cf);
    guards = outside(o, size);
    o->ok = !cf && rc == 0 && status.result == 0 && guards == 0 &&
        status.before == 0x13579bdf && status.after == 0x2468ace0;
    ps4abi_record("reginit", "id %08x call raw-initial attempted 1 op %u len %u "
                  "rax %ld cf %d errno %ld result %x guards %x/%x outside %u ok %d",
                  id, op, size, rc, cf, cf ? rc : 0, status.result,
                  status.before, status.after, guards, o->ok);
    private_bytes(id, "raw-initial", o, size);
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

static void compare(unsigned id, unsigned kind, unsigned size, void *current,
                    void *initial, error_fn error)
{
    struct observation c, i, r;
    library_read(id, kind, size, current, error, "current", &c);
    library_read(id, kind, size, initial, error, "initial", &i);
    raw_read(id, kind, size, &r);
    ps4abi_record("reginit_summary", "id %08x kind %u current_ok %d initial_ok %d raw_ok %d "
                  "initial_eq_current %d initial_eq_raw %d initial_eq_01100001 %d raw_eq_01100001 %d",
                  id, kind, c.ok, i.ok, r.ok, equal_bytes(&i, &c, size), equal_bytes(&i, &r, size),
                  kind == 0 && i.ok ? (unsigned)i.value.integer == HEADER_WORD : -1,
                  kind == 0 && r.ok ? (unsigned)r.value.integer == HEADER_WORD : -1);
}

static void identity(void)
{
    ps4abi_u64 auth[19]; /* 0x88-byte authinfo plus two guard words. */
    long pid, rc;
    int cf;
    unsigned i;
    pid = s04_sys4(20, 0, 0, 0, 0, &cf);
    ps4abi_record("reginit_identity", "getpid rax %ld cf %d", pid, cf);
    if (cf)
        return;
    fill(auth, sizeof auth);
    rc = s04_sys4(587, pid, (long)auth, 0, 0, &cf);
    ps4abi_record("reginit_identity", "authinfo rax %ld cf %d guards %lx/%lx", rc, cf, auth[17], auth[18]);
    for (i = 0; i < 17; i++)
        ps4abi_record("reginit_identity", "authinfo offset %u word %016lx", i * 8, auth[i]);
    rc = s04_sys4(610, pid, 0, 0, 0, &cf);
    ps4abi_record("reginit_identity", "ptype rax %ld cf %d", rc, cf);
}

void ps4abi_main(void)
{
    static const unsigned ids[] = {
        0x7802a200, 0x0b030000, 0x05070000, 0x7802c801, 0x02410000,
        0x7802c804, 0x14790000, 0x02020000, 0x02860100, 0x02820200,
        0x02820100, 0x02820800, 0x02828000, 0x02820500, 0x02820600,
        0x02040000, 0x0a080000, 0x5a020000, 0x6e010000, 0x6e040000,
        0x6e080000, 0x7802ba00
    };
    int (*load)(const char *, ps4abi_size, const void *, unsigned, const void *, int *);
    dlsym_fn sym;
    error_fn error;
    void *getters[6] = { 0 };
    int handle, start_result = (int)STATUS_SENTINEL, loaded;
    unsigned i;

    ps4abi_record("reginit", "read-only; GoldHEN payload host, not a system process; "
                  "host app runs must be labelled separately; no identity changes");
    ps4abi_record("reginit", "private values: owner logs only; no expected file; "
                  "library internal carry/result and syscall packet unobserved; no hooks or inline trace");
    identity();
    load = (int (*)(const char *, ps4abi_size, const void *, unsigned, const void *, int *))
        ps4abi_resolve("sceKernelLoadStartModule");
    sym = (dlsym_fn)ps4abi_resolve("sceKernelDlsym");
    error = (error_fn)ps4abi_resolve("__error"); /* libkernel errno used by RegMgr */
    if (load) {
        loaded = load("/system/common/lib/libSceRegMgr.sprx", 0, 0, 0, 0, &start_result);
        ps4abi_record("reginit", "LoadStartModule rc %x start-result %x", (unsigned)loaded,
                      (unsigned)start_result);
    } else {
        ps4abi_record("reginit", "LoadStartModule unresolved");
    }
    /* A title may deny a path load; use only the exact named module if already
     * loaded in this process. Do not invent a Sysmodule ID or a privileged path. */
    handle = find_module();
    ps4abi_record("reginit", "libSceRegMgr.sprx present %d errno_available %d", handle >= 0, error != 0);
    if (handle >= 0 && sym)
        for (i = 0; i < 6; i++)
            getters[i] = resolve_getter(sym, handle, i);
    for (i = 0; i < sizeof ids / sizeof ids[0]; i++)
        compare(ids[i], 0, 4, getters[0], getters[1], error);
    compare(0x7802c802, 1, 256, getters[2], getters[3], error);
    compare(0x19800000, 1, 17, getters[2], getters[3], error);
    compare(0x02820900, 2, 8, getters[4], getters[5], error);
}
