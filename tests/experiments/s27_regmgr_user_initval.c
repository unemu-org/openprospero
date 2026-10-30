/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-hdt.10 step 1: original library and raw user-template InitVal reads only.
 * No current-value getter, RegMgr init/reset/set/lifecycle call, user service,
 * identity change, personal record, name, passcode or account data access.
 * Only normal loading of the original library if it is absent, as in
 * t2_regmgr_initval.c; resolve the original getter with ps4abi_resolve.
 * All state is on the stack; the ID table has no pointers or relocations.
 *
 * ABI/prototype and five-argument raw form: t2_regmgr_initval.c and
 * docs/research/t2-regmgr.md, ordinary wrapper table (11.00 GetIntInitVal
 * at libSceRegMgr.sprx+0x470). sce_regmgr.c maps ops 7/8/9 to int/str/bin
 * InitVal; this integer-only probe fixes op 7 and length 4 at the call site.
 * Template IDs/slot stride: docs/research/s27-home.md, missing user-template
 * fact and the owner's op-hdt.10 scope. Control: runtime/policies/regmgr.toml,
 * SYSTEM_initialize, measured initial 0 on the owner's 11.00 console.
 * Interpretation and owner run instructions: s27_regmgr_user_initval.md.
 *
 * ps4-abi table
 */
#include "ps4abi.h"

typedef int (*int_initval_fn)(unsigned, int *);
typedef int *(*error_fn)(void);
typedef int (*load_fn)(const char *, ps4abi_size, const void *, unsigned,
                       const void *, int *);

struct guarded_int {
    unsigned char before[16];
    int value;
    unsigned char after[16];
};

_Static_assert(sizeof(int) == 4, "RegMgr integer/result size");
_Static_assert(__builtin_offsetof(struct guarded_int, value) == 16,
               "guard immediately before output");
_Static_assert(__builtin_offsetof(struct guarded_int, after) == 20,
               "guard immediately after output");
_Static_assert(sizeof(struct guarded_int) == 36, "guarded output size");

static void prepare(struct guarded_int *out, unsigned sentinel)
{
    unsigned i;
    for (i = 0; i < 16; i++) {
        out->before[i] = 0xc3;
        out->after[i] = 0x3c;
    }
    out->value = (int)sentinel;
}

static int guard_ok(const unsigned char *bytes, unsigned char expected)
{
    unsigned i;
    for (i = 0; i < 16; i++)
        if (bytes[i] != expected)
            return 0;
    return 1;
}

/* Exactly (op=7, id, result*, value*, len=4); no caller-selected operation. */
static long raw_int_initval(unsigned id, int *result, int *value, int *failed)
{
    register long nr __asm__("rax") = 532;
    register long fourth __asm__("r10") = (long)value;
    register long fifth __asm__("r8") = 4;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=qm"(carry), "+r"(fourth), "+r"(fifth)
                     : "D"(7L), "S"((long)id), "d"(result)
                     : "rcx", "r9", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

static void library_read(unsigned id, unsigned pass, unsigned sentinel,
                         int_initval_fn getter, error_fn error)
{
    struct guarded_int out;
    int *errp = 0, rc, saved_errno = -1;
    prepare(&out, sentinel);
    if (!getter) {
        ps4abi_record("reguser", "path library id %08x pass %u sentinel %08x "
                      "attempted 0 rc na errno na value %08x changed 0 "
                      "before_ok 1 after_ok 1", id, pass, sentinel, sentinel);
        return;
    }
    ps4abi_record("reguser_begin", "path library id %08x pass %u sentinel %08x",
                  id, pass, sentinel);
    if (error) {
        errp = error();
        if (errp)
            *errp = 0;
    }
    rc = getter(id, &out.value);
    if (errp)
        saved_errno = *errp;
    ps4abi_record("reguser", "path library id %08x pass %u sentinel %08x "
                  "attempted 1 rc %08x errno %d value %08x changed %d "
                  "before_ok %d after_ok %d", id, pass, sentinel, (unsigned)rc,
                  saved_errno, (unsigned)out.value, (unsigned)out.value != sentinel,
                  guard_ok(out.before, 0xc3), guard_ok(out.after, 0x3c));
}

static void raw_read(unsigned id, unsigned pass, unsigned sentinel)
{
    struct guarded_int out, result;
    unsigned result_sentinel = pass == 1 ? 0x13579bdfu : 0x2468ace0u;
    long rc;
    int cf;
    prepare(&out, sentinel);
    prepare(&result, result_sentinel);
    ps4abi_record("reguser_begin", "path raw id %08x pass %u sentinel %08x op 7 len 4",
                  id, pass, sentinel);
    rc = raw_int_initval(id, &result.value, &out.value, &cf);
    ps4abi_record("reguser", "path raw id %08x pass %u sentinel %08x op 7 len 4 "
                  "rax %ld cf %d errno %ld result %08x value %08x changed %d "
                  "before_ok %d after_ok %d result_before_ok %d result_after_ok %d",
                  id, pass, sentinel, rc, cf, cf ? rc : 0, (unsigned)result.value,
                  (unsigned)out.value, (unsigned)out.value != sentinel,
                  guard_ok(out.before, 0xc3), guard_ok(out.after, 0x3c),
                  guard_ok(result.before, 0xc3), guard_ok(result.after, 0x3c));
}

void ps4abi_main(void)
{
    static const unsigned ids[] = {
        0x02040000, /* Measured integer InitVal control: SYSTEM_initialize. */
        0x07800100, 0x07800800, 0x07800f00,
        0x07800400, 0x07800900, 0x07800e00,
        0x078f0100, 0x078f0800, 0x078f0f00,
        0x078f0400, 0x078f0900, 0x078f0e00
    };
    int_initval_fn getter;
    error_fn error;
    unsigned i, pass;

    ps4abi_record("reguser", "scope InitVal-only int ids 13 passes 2 raw_op 7 len 4");
    getter = (int_initval_fn)ps4abi_resolve("sceRegMgrGetIntInitVal");
    if (!getter) {
        load_fn load = (load_fn)ps4abi_resolve("sceKernelLoadStartModule");
        if (load) {
            int start_result = (int)0x5a5aa55au;
            int rc;
            ps4abi_record("reguser", "load begin module libSceRegMgr.sprx");
            rc = load("/system/common/lib/libSceRegMgr.sprx", 0, 0, 0, 0, &start_result);
            ps4abi_record("reguser", "load rc %08x start_result %08x",
                          (unsigned)rc, (unsigned)start_result);
            getter = (int_initval_fn)ps4abi_resolve("sceRegMgrGetIntInitVal");
        } else {
            ps4abi_record("reguser", "load unavailable");
        }
    }
    error = (error_fn)ps4abi_resolve("__error");
    ps4abi_record("reguser", "resolve int_initval %d errno_accessor %d",
                  getter != 0, error != 0);
    for (i = 0; i < sizeof ids / sizeof ids[0]; i++)
        for (pass = 1; pass <= 2; pass++) {
            unsigned sentinel = pass == 1 ? 0xa5a5a5a5u : 0x5a5a5a5au;
            library_read(ids[i], pass, sentinel, getter, error);
            raw_read(ids[i], pass, sentinel);
        }
    ps4abi_record("reguser", "complete ids 13 library_records 26 raw_records 26");
}
