/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-s98.6: observe bindings, never call an unresolved function. Run in the
 * experiment HOST (a game), not a shell payload with libkernel_sys. See
 * docs/research/m2-unresolved-imports.md for provenance and interpretation.
 *
 * 11.00 keeps SYMTAB/JMPREL in non-mapped DYNLIBDATA. The manifest below is
 * our interpretation of those tables: names and addresses, not Sony bytes.
 * All mutable state is on the stack; helper functions are static, so this
 * also builds with the freestanding payload rules. No file or module loads.
 */
#include "dynlib_common.h"

#define MAX_MODULES 96
#define COUNT(a) (sizeof(a) / sizeof((a)[0]))

typedef int (*query_fn)(void *, void **, void **, int *);

struct binding {
    char nid[12];
    char name[32];
    ps4abi_u32 slot;
    ps4abi_u32 plt;
};

/* r_offset from JMPREL; plt is the corresponding entry's image VA.
 * Each is STB_GLOBAL/STT_FUNC/SHN_UNDEF, R_X86_64_JMP_SLOT, addend 0.
 * Character arrays avoid absolute string-pointer relocations in a payload.
 */
static const struct binding missing[] = {
    { "Qsxbb+aty0U", "__getcwd", 0x138180, 0x5f8 },
    { "cjt-4ySmYTs", "fork",     0x138150, 0x598 },
    { "t6haf4s-eE0", "fstatat",  0x1381a8, 0x648 },
    { "Pd7KtJ1gybk", "link",     0x138288, 0x808 },
    { "oc98+zOImus", "pathconf", 0x138238, 0x768 },
    { "pd02UI9TbOA", "readlink", 0x138268, 0x7c8 },
    { "8fryvN6BDtY", "setpgid",  0x1381f0, 0x6d8 },
    { "edJoqV2FIWs", "setsid",   0x138158, 0x5a8 },
    { "ngZnQWyUvGI", "statfs",   0x138230, 0x758 },
    { "9jJTRrWCWK0", "vfork",    0x1381d8, 0x6a8 },
};

static const struct binding controls[] = {
    { "HoLVWNanBBc", "getpid",                0x137ee0, 0 },
    { "959qrazPIrg", "sceKernelGetProcParam", 0x137f90, 0 },
    { "aI+OeCz8xrQ", "scePthreadSelf",        0x137ff0, 0 },
};

_Static_assert(sizeof(struct s04_info_ex) == 0x1a8, "608 layout");

static int equal(const char *a, const char *b)
{
    unsigned i;
    for (i = 0; i < 256; i++) {
        if (a[i] != b[i])
            return 0;
        if (a[i] == 0)
            return 1;
    }
    return 0;
}

static int libc_name(const char *s)
{
    return equal(s, "libSceLibcInternal.sprx") || equal(s, "libSceLibcInternal");
}

static ps4abi_u64 lookup(int handle, const char *name)
{
    ps4abi_u64 address = 0;
    int failed;
    long rc = s04_sys4(591, handle, (long)name, (long)&address, 0, &failed);
    return failed || rc != 0 ? 0 : address;
}

/* 608 lists LOADs, which need not include RELRO. Query the actual mapping
 * before EVERY read, including the optional instruction classification.
 * Use the public wrapper: raw 547 takes a different output layout.
 */
static int readable(query_fn query, ps4abi_u64 address, ps4abi_size size, int *prot)
{
    void *start = 0, *end = 0;
    int rc;
    *prot = 0;
    if (!address || !size || address > (~0UL) - size)
        return 0;
    rc = query((void *)address, &start, &end, prot);
    return rc == 0 && (*prot & 1) && (ps4abi_u64)start <= address &&
           (ps4abi_u64)end > address && size <= (ps4abi_u64)end - address;
}

static int read_slot(query_fn query, ps4abi_u64 base, ps4abi_u32 offset,
                     ps4abi_u64 *value)
{
    int prot;
    if (base > (~0UL) - offset || ((base + offset) & 7) ||
        !readable(query, base + offset, sizeof(*value), &prot))
        return 0;
    *value = *(const volatile ps4abi_u64 *)(base + offset);
    return 1;
}

static int owner(const struct s04_info_ex *modules, unsigned count, ps4abi_u64 value,
                 unsigned *segment)
{
    unsigned i, s;
    for (i = 0; i < count; i++) {
        for (s = 0; s < modules[i].segment_count; s++) {
            ps4abi_u64 start = modules[i].segments[s].addr;
            if (value >= start && value - start < modules[i].segments[s].size) {
                *segment = s;
                return (int)i;
            }
        }
    }
    return -1;
}

/* Generic x86 trap recognition, not a disassembly or a code dump. A target
 * with another prologue remains unknown; never execute it to find out.
 */
static const char *target_kind(query_fn query, ps4abi_u64 value,
                               ps4abi_u64 base, ps4abi_u32 plt)
{
    const volatile unsigned char *p;
    int prot;
    if (value == 0)
        return "zero";
    if (value == base + plt)
        return "self-plt";
    if (value == plt)
        return "image-va-plt";
    if (!readable(query, value, 2, &prot))
        return "unreadable-nonzero";
    if (!(prot & 4))
        return "mapped-nonexec";
    p = (const volatile unsigned char *)value;
    /* Architectural INT3 or UD2; no firmware-specific instruction patterns. */
    if (p[0] == 0xcc || (p[0] == 0x0f && p[1] == 0x0b))
        return "direct-trap";
    return "exec-unknown";
}

void ps4abi_main(void)
{
    struct s04_info_ex modules[MAX_MODULES];
    int handles[MAX_MODULES];
    ps4abi_u64 count = 0, base, a, b, values[COUNT(missing)], sw[8] = { 0 };
    ps4abi_fn firmware;
    query_fn query;
    unsigned i, j, s, seg = 0, zeros = 0, exports = 0;
    int failed, libc = -1, valid = 1;
    long rc;

    ps4abi_record("unresolved", "observe-only manifest libc-11.00-f7e625743963; no missing function calls");
    firmware = ps4abi_resolve("sceKernelGetSystemSwVersion");
    query = (query_fn)ps4abi_resolve("sceKernelQueryMemoryProtection");
    if (!firmware || !query) {
        ps4abi_record("unresolved", "inconclusive required read-only helpers unavailable");
        return;
    }
    sw[0] = 0x28;
    failed = ((int (*)(void *))firmware)(sw);
    i = (ps4abi_u32)(sw[4] >> 32); /* u32 at +0x24, little-endian */
    ps4abi_record("unresolved", "firmware rc %d sw 0x%x", failed, i);
    /* 11.00 also reports build components, e.g. 0x11008001. */
    if (failed || (i & 0xffff0000U) != 0x11000000U) {
        ps4abi_record("unresolved", "inconclusive firmware outside 11.00 manifest");
        return;
    }
    rc = s04_sys4(592, (long)handles, MAX_MODULES, (long)&count, 0, &failed);
    ps4abi_record("unresolved", "592 rc %ld failed %d count %lu", rc, failed, count);
    if (failed || rc || count == 0 || count > MAX_MODULES)
        return;
    for (i = 0; i < count; i++) {
        struct s04_info_ex *m = &modules[i];
        s04_zero(m, sizeof(*m));
        m->size = sizeof(*m);
        rc = s04_sys4(608, handles[i], 1, (long)m, 0, &failed);
        for (j = 0; j < sizeof(m->name) && m->name[j]; j++)
            ;
        if (failed || rc || j == sizeof(m->name) ||
            m->segment_count == 0 || m->segment_count > 4) {
            ps4abi_record("unresolved", "inconclusive 608 h %d rc %ld failed %d", handles[i], rc, failed);
            return;
        }
        ps4abi_record("unresolved", "module h %d name %s segments %u", handles[i], m->name, m->segment_count);
        for (s = 0; s < m->segment_count; s++)
            ps4abi_record("unresolved", "segment h %d index %u addr 0x%lx size 0x%x prot 0x%x",
                          handles[i], s, m->segments[s].addr, m->segments[s].size, m->segments[s].prot);
        if (libc_name(m->name)) {
            if (libc != -1) {
                ps4abi_record("unresolved", "inconclusive multiple libc modules");
                return;
            }
            libc = (int)i;
        }
    }
    if (libc < 0) {
        ps4abi_record("unresolved", "inconclusive libc not listed");
        return;
    }
    /* Two independently named exports must give the same load bias. */
    a = lookup(handles[libc], "malloc");
    b = lookup(handles[libc], "memcpy");
    if (a < 0x28d60 || b < 0x26ad0 || a - 0x28d60 != b - 0x26ad0) {
        ps4abi_record("unresolved", "inconclusive libc export anchors mismatch");
        return;
    }
    base = a - 0x28d60;
    if (!base || base > (~0UL) - 0x155538 ||
        owner(modules, (unsigned)count, base, &seg) != libc ||
        !(modules[libc].segments[seg].prot & 4)) {
        ps4abi_record("unresolved", "inconclusive libc base outside its executable segment");
        return;
    }
    ps4abi_record("unresolved", "libc h %d bias 0x%lx anchors match", handles[libc], base);
    /* All three controls must match a real export of a listed provider.
     * Missing/incorrect tables or an unrelocated object cannot look like ten
     * zero bindings simply because readable memory happened to contain zero.
     */
    for (i = 0; i < COUNT(controls); i++) {
        const struct binding *c = &controls[i];
        int match = 0, read_ok;
        a = 0;
        read_ok = read_slot(query, base, c->slot, &a);
        if (read_ok && a)
            for (j = 0; j < count; j++)
                if (lookup(handles[j], c->name) == a)
                    match = 1;
        ps4abi_record("unresolved", "control %s slot +0x%x read %d value 0x%lx export_match %d",
                      c->name, c->slot, read_ok, a, match);
        valid &= match;
    }
    if (!valid) {
        ps4abi_record("unresolved", "inconclusive control binding mismatch; missing slots not read");
        return;
    }
    for (i = 0; i < COUNT(missing); i++) {
        const struct binding *m = &missing[i];
        int target_owner, found = 0;
        unsigned misses = 0, errors = 0;
        if (!read_slot(query, base, m->slot, &values[i])) {
            ps4abi_record("unresolved", "inconclusive unreadable slot %s +0x%x", m->nid, m->slot);
            return;
        }
        a = values[i];
        zeros += a == 0;
        ps4abi_record("unresolved", "binding %s#A#B name %s slot +0x%x value 0x%lx kind %s",
                      m->nid, m->name, m->slot, a, target_kind(query, a, base, m->plt));
        target_owner = owner(modules, (unsigned)count, a, &seg);
        if (a && target_owner >= 0)
            ps4abi_record("unresolved", "target %s module %s h %d segment %u offset 0x%lx",
                          m->nid, modules[target_owner].name, handles[target_owner], seg,
                          a - modules[target_owner].segments[seg].addr);
        /* Query by NAME, not NID text (591 hashes its input on 11.00).
         * A shell with libkernel_sys should produce ten positive controls,
         * not evidence about unresolved game imports.
         */
        for (j = 0; j < count; j++) {
            b = 0;
            rc = s04_sys4(591, handles[j], (long)m->name, (long)&b, 0, &failed);
            if (failed || rc) {
                if (failed && rc == 3) /* ESRCH, measured for absent 591 names */
                    misses++;
                else {
                    errors++;
                    ps4abi_record("unresolved", "lookup-error %s h %d rc %ld failed %d",
                                  m->nid, handles[j], rc, failed);
                }
            } else {
                ps4abi_record("unresolved", "provider %s module %s h %d addr 0x%lx matches %d",
                              m->nid, modules[j].name, handles[j], b, b == a);
                found |= b != 0 && b == a;
                errors += b == 0;
            }
        }
        ps4abi_record("unresolved", "lookup-summary %s absent %u errors %u", m->nid, misses, errors);
        exports += found != 0;
    }
    valid = 1;
    for (i = 0; i < COUNT(missing); i++) {
        int read_ok = read_slot(query, base, missing[i].slot, &a);
        if (!read_ok || a != values[i])
            valid = 0;
    }
    ps4abi_record("unresolved", "summary observed %u zero %u export_matches %u stable %d; other targets require semantic analysis, never call them",
                  (unsigned)COUNT(missing), zeros, exports, valid);
}
