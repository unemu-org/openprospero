/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-mol.26: original NP consumer, original NonSys getter, and paired raw reads.
 * Read-only: no RegMgr set/control/reset/init/backup/event/log/lifecycle calls.
 * Normal module loading only; no hooks, cache resets, unloads or identity changes.
 * Values and authinfo belong only in *_private records in the owner's local log.
 * No .expected file. See docs/research/t2-regmgr.md for interpretation and runs.
 *
 * READ: libSceNpCommon.sprx@11.00#0x26700 (consumer buffer/capacity),
 * #0x26740..0x26755 (token, selector, output, 17);
 * libSceRegMgr.sprx@11.00#0x1640 (four-argument getter/envelope).
 * Names: orbdata@f35563c2bf5ff4bf8baf0e474a01c445674bab7f,
 * external/ps4libdoc/system/common/lib/libSce{NpCommon,RegMgr}.sprx.json.
 * Raw packet repeats t2_regmgr_read.c's NP case, including zero padding.
 * Identity reads follow t2_regmgr_initval.c (20, 587, 610).
 * ps4-abi table
 */
#include "dynlib_common.h"

#define SENTINEL 0xa5
#define STATUS_SENTINEL 0x5a5aa55au
#define MAX_MODULES 128
#define NP_CAPACITY 17
#define NP_TOKEN 0x6b976df7f847ea43ULL
#define NP_ID 0x19800000u
#define PACKET_SIZE (24 + NP_CAPACITY)

typedef int (*dlsym_fn)(int, const char *, void **);
typedef int *(*error_fn)(void);
typedef int (*load_fn)(const char *, ps4abi_size, const void *, unsigned, const void *, int *);
typedef int (*env_fn)(char *, ps4abi_size);
typedef int (*nonsys_fn)(ps4abi_u64, unsigned, void *, ps4abi_size);

struct observation {
    unsigned char before[16];
    unsigned char bytes[280];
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
    for (i = size; i < sizeof o->bytes; i++)
        changed += o->bytes[i] != SENTINEL;
    for (i = 0; i < sizeof o->after; i++)
        changed += o->after[i] != SENTINEL;
    return changed;
}

static void private_bytes(const char *call, const void *data, unsigned size)
{
    const unsigned char *bytes = data;
    const char *digits = "0123456789abcdef";
    char hex[33];
    unsigned offset, i, n;
    for (offset = 0; offset < size; offset += n) {
        n = size - offset < 16 ? size - offset : 16;
        for (i = 0; i < n; i++) {
            unsigned b = bytes[offset + i];
            hex[i * 2] = digits[b >> 4];
            hex[i * 2 + 1] = digits[b & 15];
        }
        hex[n * 2] = 0;
        ps4abi_record("regnonsys_private", "call %s offset %u hex %s", call, offset, hex);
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

static int find_module(const char *name)
{
    struct s04_info_ex info;
    int handles[MAX_MODULES], cf;
    ps4abi_u64 count = 0, i;
    long rc = s04_sys4(592, (long)handles, MAX_MODULES, (long)&count, 0, &cf);
    ps4abi_record("regnonsys_summary", "modules for %s rax %ld cf %d count %lu", name, rc, cf, count);
    if (cf || rc || count > MAX_MODULES)
        return -1;
    for (i = 0; i < count; i++) {
        s04_zero(&info, sizeof info);
        info.size = sizeof info;
        rc = s04_sys4(608, handles[i], 1, (long)&info, 0, &cf);
        if (!cf && !rc && same_name(info.name, name, sizeof info.name))
            return handles[i];
    }
    return -1;
}

static int ensure_module(load_fn load, const char *name, const char *path)
{
    int handle = find_module(name), rc, start_result = (int)STATUS_SENTINEL;
    ps4abi_record("regnonsys_summary", "module %s already_present %d", name, handle >= 0);
    if (handle < 0 && load) {
        rc = load(path, 0, 0, 0, 0, &start_result);
        ps4abi_record("regnonsys_summary", "load %s rc %x start_result %x", name,
                      (unsigned)rc, (unsigned)start_result);
        handle = find_module(name);
    }
    ps4abi_record("regnonsys_summary", "module %s present %d load_available %d",
                  name, handle >= 0, load != 0);
    return handle;
}

static void *resolve(dlsym_fn sym, int handle, const char *name)
{
    void *address = 0;
    int rc;
    if (!sym || handle < 0) {
        ps4abi_record("regnonsys_summary", "resolve %s attempted 0", name);
        return 0;
    }
    /* Name resolution worked in Plan A; computed NIDs did not in this harness. */
    rc = sym(handle, name, &address);
    ps4abi_record("regnonsys_summary", "resolve %s form name rc %x found %d",
                  name, (unsigned)rc, address != 0);
    return rc == 0 ? address : 0;
}

static void library_read(void *fn, int consumer, error_fn error, struct observation *o)
{
    const char *call = consumer ? "np-env" : "nonsys-getstr";
    int *errp = 0, rc, saved_errno = -1;
    unsigned guards;
    fill(o, sizeof *o);
    o->ok = 0;
    ps4abi_record("regnonsys_summary", "call %s begin available %d capacity %u", call, fn != 0, NP_CAPACITY);
    if (!fn) {
        ps4abi_record("regnonsys_summary", "call %s attempted 0 unresolved", call);
        return;
    }
    if (error) {
        errp = error();
        if (errp)
            *errp = 0;
    }
    if (consumer)
        rc = ((env_fn)fn)((char *)o->bytes, NP_CAPACITY);
    else
        rc = ((nonsys_fn)fn)(NP_TOKEN, 0, o->bytes, NP_CAPACITY);
    if (errp)
        saved_errno = *errp;
    guards = outside(o, NP_CAPACITY);
    o->ok = rc == 0 && guards == 0;
    ps4abi_record("regnonsys_summary", "call %s attempted 1 rc %x errno %d cf na result na outside %u ok %d",
                  call, (unsigned)rc, saved_errno, guards, o->ok);
    private_bytes(call, o->bytes, NP_CAPACITY);
}

/* Only the two requested raw getters, with the original five-argument ABI. */
static long regread(unsigned op, unsigned id, unsigned *status, void *buf,
                    unsigned long size, int *failed)
{
    register long nr __asm__("rax") = 532;
    register long fourth __asm__("r10") = (long)buf;
    register long fifth __asm__("r8") = (long)size;
    unsigned char carry;
    if (!((op == 0x1b && id == 0 && size == PACKET_SIZE) ||
          (op == 4 && id == NP_ID && size == NP_CAPACITY))) {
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

static void put(unsigned char *p, ps4abi_u64 value, unsigned size)
{
    unsigned i;
    for (i = 0; i < size; i++)
        p[i] = (unsigned char)(value >> (i * 8));
}

static void raw_read(int token, struct observation *o)
{
    struct observation packet;
    struct { unsigned before, result, after; } status;
    unsigned char original[PACKET_SIZE];
    const char *call = token ? "raw-token" : "raw-id";
    unsigned size = token ? PACKET_SIZE : NP_CAPACITY;
    unsigned op = token ? 0x1b : 4, id = token ? 0 : NP_ID;
    unsigned guards, i, changed = 0, header_changed = 0;
    long rc;
    int cf;
    fill(&packet, sizeof packet);
    fill(o, sizeof *o);
    o->ok = 0;
    status.before = 0x13579bdf;
    status.result = STATUS_SENTINEL;
    status.after = 0x2468ace0;
    if (token) {
        put(packet.bytes, NP_TOKEN, 8);
        put(packet.bytes + 8, 0, 4);  /* NpCommon's selector. */
        put(packet.bytes + 12, 0, 4); /* Exactly the earlier raw probe. */
        put(packet.bytes + 16, NP_CAPACITY, 8);
    }
    for (i = 0; i < size; i++)
        original[i] = packet.bytes[i];
    ps4abi_record("regnonsys_summary", "call %s begin op %x id %08x len %u", call, op, id, size);
    rc = regread(op, id, &status.result, packet.bytes, size, &cf);
    guards = outside(&packet, size);
    for (i = 0; i < size; i++) {
        changed += packet.bytes[i] != original[i];
        if (token && i < 24)
            header_changed += packet.bytes[i] != original[i];
    }
    for (i = 0; i < NP_CAPACITY; i++)
        o->bytes[i] = packet.bytes[(token ? 24 : 0) + i];
    o->ok = !cf && rc == 0 && status.result == 0 && guards == 0 &&
        status.before == 0x13579bdf && status.after == 0x2468ace0;
    ps4abi_record("regnonsys_summary", "call %s rax %ld cf %d errno %ld result %x "
                  "result_guards_ok %d outside %u unchanged %d header_unchanged %d ok %d",
                  call, rc, cf, cf ? rc : 0, status.result,
                  status.before == 0x13579bdf && status.after == 0x2468ace0,
                  guards, changed == 0, token ? header_changed == 0 : -1, o->ok);
    private_bytes(call, packet.bytes, size); /* Token output begins at offset 24. */
}

static int string_length(const struct observation *o)
{
    unsigned i;
    if (!o->ok)
        return -1;
    for (i = 0; i < NP_CAPACITY; i++)
        if (o->bytes[i] == 0)
            return (int)i;
    return -1;
}

static void compare(const char *pair, const struct observation *a, const struct observation *b)
{
    int alen = string_length(a), blen = string_length(b);
    int bytes_equal = -1, string_equal = -1;
    unsigned i;
    if (a->ok && b->ok) {
        bytes_equal = 1;
        for (i = 0; i < NP_CAPACITY; i++)
            if (a->bytes[i] != b->bytes[i])
                bytes_equal = 0;
    }
    if (alen >= 0 && blen >= 0) {
        string_equal = alen == blen;
        for (i = 0; string_equal && i < (unsigned)alen; i++)
            if (a->bytes[i] != b->bytes[i])
                string_equal = 0;
    }
    ps4abi_record("regnonsys_summary", "pair %s string_equal %d bytes_equal %d", pair, string_equal, bytes_equal);
}

static void identity(void)
{
    struct { ps4abi_u64 before[2], words[17], after[2]; } auth;
    long pid, rc;
    int cf;
    fill(&auth, sizeof auth);
    pid = s04_sys4(20, 0, 0, 0, 0, &cf);
    ps4abi_record("regnonsys_summary", "getpid rax %ld cf %d", pid, cf);
    if (cf)
        return;
    rc = s04_sys4(587, pid, (long)auth.words, 0, 0, &cf);
    ps4abi_record("regnonsys_summary", "authinfo rax %ld cf %d guards_ok %d",
                  rc, cf, auth.before[0] == 0xa5a5a5a5a5a5a5a5ULL &&
                  auth.before[1] == 0xa5a5a5a5a5a5a5a5ULL &&
                  auth.after[0] == 0xa5a5a5a5a5a5a5a5ULL &&
                  auth.after[1] == 0xa5a5a5a5a5a5a5a5ULL);
    private_bytes("authinfo", auth.words, sizeof auth.words);
    rc = s04_sys4(610, pid, 0, 0, 0, &cf);
    ps4abi_record("regnonsys_summary", "ptype rax %ld cf %d", rc, cf);
}

void ps4abi_main(void)
{
    struct observation np, library, raw, id;
    load_fn load = (load_fn)ps4abi_resolve("sceKernelLoadStartModule");
    dlsym_fn sym = (dlsym_fn)ps4abi_resolve("sceKernelDlsym");
    error_fn error = (error_fn)ps4abi_resolve("__error");
    void *getenv, *getstr;
    int regmgr, npcommon;

    ps4abi_record("regnonsys_summary", "read-only; intended GoldHEN payload host, not system process; "
                  "label title-host identity separately; no access escalation");
    ps4abi_record("regnonsys_summary", "token %016lx selector 0 capacity %u numeric_id %08x; "
                  "private values/authinfo owner logs only; existing NpCommon cache may bypass getter",
                  (ps4abi_u64)NP_TOKEN, NP_CAPACITY, NP_ID);
    identity();
    regmgr = ensure_module(load, "libSceRegMgr.sprx", "/system/common/lib/libSceRegMgr.sprx");
    npcommon = ensure_module(load, "libSceNpCommon.sprx", "/system/common/lib/libSceNpCommon.sprx");
    getenv = resolve(sym, npcommon, "sceNpUtilGetEnv");
    getstr = resolve(sym, regmgr, "sceRegMgrNonSysGetStr");
    ps4abi_record("regnonsys_summary", "errno_available %d library packet/carry/result unobserved", error != 0);
    library_read(getenv, 1, error, &np);
    library_read(getstr, 0, error, &library);
    raw_read(1, &raw);
    raw_read(0, &id);
    compare("np/nonsys", &np, &library);
    compare("nonsys/raw-token", &library, &raw);
    compare("nonsys/raw-id", &library, &id);
    compare("raw-token/raw-id", &raw, &id);
    compare("np/raw-id", &np, &id);
}
