/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-mol.45: read-only PS4 11.00 boot-state observation. Never call a
 * setter, reboot, change identity or send a value to a leaf sysctl.
 * READ: libkernel_sys getters at 0x1e670 / 0x1e8a0 / 0x1ca90 read four bytes;
 * ShellCore/SysCore consumers and provenance: docs/research/t2-bootmode.md.
 * Summary records contain sizes/errors/guards only; OIDs and value bytes
 * are private. Keep the entire capture outside the repository.
 * ps4-abi table
 */
#include "dynlib_common.h"

#define CAP 64
#define MAX_OID 24
#define SENTINEL 0xa5

typedef int (*byname_fn)(const char *, void *, ps4abi_size *, const void *, ps4abi_size);
typedef int *(*error_fn)(void);

struct observation {
    unsigned char before[16];
    unsigned char bytes[CAP];
    unsigned char after[16];
};

static void fill(void *p, ps4abi_size n)
{
    unsigned char *b = p;
    while (n--) *b++ = SENTINEL;
}

static unsigned outside(const struct observation *o, unsigned cap)
{
    unsigned i, changed = 0;
    for (i = 0; i < sizeof o->before; i++) changed += o->before[i] != SENTINEL;
    for (i = cap; i < CAP; i++) changed += o->bytes[i] != SENTINEL;
    for (i = 0; i < sizeof o->after; i++) changed += o->after[i] != SENTINEL;
    return changed;
}

/* The only raw sysctl entry: new is NULL/0 for reads. The sole exception
 * is name2oid {0,3}, whose new argument is a name, never a leaf value. */
static long query(const int *oid, unsigned count, void *old, ps4abi_size *size,
                  const char *lookup, ps4abi_size lookup_size, int *failed)
{
    register long nr __asm__("rax") = 202;
    register long fourth __asm__("r10") = (long)size;
    register long fifth __asm__("r8") = (long)lookup;
    register long sixth __asm__("r9") = (long)lookup_size;
    unsigned char carry;
    if (lookup && (count != 2 || oid[0] != 0 || oid[1] != 3)) {
        *failed = 1;
        return -1;
    }
    if (!lookup && lookup_size) {
        *failed = 1;
        return -1;
    }
    __asm__ volatile("syscall\n\tsetc %1"
        : "+a"(nr), "=qm"(carry), "+r"(fourth), "+r"(fifth), "+r"(sixth)
        : "D"((long)oid), "S"((long)count), "d"((long)old)
        : "rcx", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

static void private_bytes(const char *name, const char *path,
                          const struct observation *o, unsigned n)
{
    const char *digits = "0123456789abcdef";
    char hex[33];
    unsigned offset, i, size;
    for (offset = 0; offset < n; offset += size) {
        size = n - offset < 16 ? n - offset : 16;
        for (i = 0; i < size; i++) {
            unsigned b = o->bytes[offset + i];
            hex[i * 2] = digits[b >> 4];
            hex[i * 2 + 1] = digits[b & 15];
        }
        hex[size * 2] = 0;
        ps4abi_record("bootmode_private", "name %s path %s offset %u hex %s",
                      name, path, offset, hex);
    }
}

static void observe(const char *name, byname_fn byname, error_fn error)
{
    const int name2oid[2] = {0, 3};
    struct { unsigned before; int mib[MAX_OID]; unsigned after; } oid;
    struct observation o;
    ps4abi_size n, name_size = 0;
    unsigned i, cap, mode;
    int cf, resolved, *errp = error ? error() : 0;
    long rc;
    while (name[name_size]) name_size++;
    fill(&oid, sizeof oid);
    n = sizeof oid.mib;
    rc = query(name2oid, 2, oid.mib, &n, name, name_size, &cf);
    resolved = !cf && rc == 0 && n >= 8 && n <= sizeof oid.mib && n % 4 == 0 &&
        oid.before == 0xa5a5a5a5u && oid.after == 0xa5a5a5a5u;
    ps4abi_record("bootmode_summary", "name %s path name2oid rc %ld cf %d errno %ld "
                  "size %lu guards_ok %d resolved %d", name, rc, cf, cf ? rc : 0, n,
                  oid.before == 0xa5a5a5a5u && oid.after == 0xa5a5a5a5u, resolved);
    unsigned count = resolved ? n / 4 : 0;
    for (i = 0; i < count; i++)
        ps4abi_record("bootmode_private", "name %s oid_index %u component %d", name, i, oid.mib[i]);
    /* Size query, exact consumer width, and bounded wider read. No writes. */
    for (mode = 0; mode < 3; mode++) {
        cap = mode == 1 ? 4 : CAP;
        fill(&o, sizeof o);
        n = mode == 0 ? 0 : cap;
        if (byname) {
            if (errp) *errp = 0;
            rc = byname(name, mode == 0 ? 0 : o.bytes, &n, 0, 0);
            int saved_errno = errp ? *errp : -1;
            ps4abi_record("bootmode_summary", "name %s path byname query %d cap %u "
                          "size %lu rc %ld errno %d outside %u", name, mode == 0, cap,
                          n, rc, saved_errno, outside(&o, mode == 0 ? 0 : cap));
            if (mode != 0) private_bytes(name, "byname", &o, cap);
        } else {
            ps4abi_record("bootmode_summary", "name %s path byname attempted 0 unresolved", name);
        }
        if (resolved) {
            fill(&o, sizeof o);
            n = mode == 0 ? 0 : cap;
            rc = query(oid.mib, count, mode == 0 ? 0 : o.bytes, &n, 0, 0, &cf);
            ps4abi_record("bootmode_summary", "name %s path oid query %d cap %u "
                          "size %lu rc %ld cf %d errno %ld outside %u", name, mode == 0,
                          cap, n, rc, cf, cf ? rc : 0, outside(&o, mode == 0 ? 0 : cap));
            if (mode != 0) private_bytes(name, "oid", &o, cap);
        } else {
            ps4abi_record("bootmode_summary", "name %s path oid attempted 0 unresolved", name);
        }
    }
}

void ps4abi_main(void)
{
    byname_fn byname = (byname_fn)ps4abi_resolve("sysctlbyname");
    error_fn error = (error_fn)ps4abi_resolve("__error");
    int cf;
    long pid = s04_sys4(20, 0, 0, 0, 0, &cf);
    ps4abi_record("bootmode_summary", "read-only; GoldHEN payload host; no identity changes; "
                  "host-app observations are not ShellCore authorization evidence; errno_available %d",
                  error != 0);
    ps4abi_record("bootmode_private", "host_pid %ld cf %d", pid, cf);
    observe("kern.backup_restore_mode", byname, error);
    observe("kern.init_safe_mode", byname, error);
    observe("machdep.curr_manumode", byname, error);
}
