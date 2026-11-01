/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Retail result 2026-11-01 (owner console, title TMPS10054): t3_dynlib_649_660.expected. Intended context: experiment
 * host title TMPS10054, own loaded objects only (t3-dynlib-audit.md).
 * Questions: what do 649 indexes 0..9 return in a title, and does the libkernel
 * 660(handle, buffer) forwarding shape succeed? No 660 layout/size is known.
 * Sample the first three handles, as dynlib_list does; no load/start/unload.
 * 649 has an eight-byte output slot. 660 has 0x400 bytes, once all 0xa5 (wrapper
 * supplies no size) and once with the old probe's 0x1a8 seed, explicitly a
 * comparison rather than an asserted ABI. All unused syscall arguments are zero.
 * Compare against the actual input, including the seed; print every output word
 * and both guards. Recognized addresses become own-module base offsets; never
 * dereference returned pointers. Enumeration/metadata is capped at 96 modules.
 * At most 768 660 word records; the total budget includes record I/O.
 * exp-host budget-us 30000000
 */
#include "dynlib_common.h"
#include "s01_common.h"

#define T3_SENTINEL 0xa5a5a5a5a5a5a5a5UL
#define T3_MODULES 96

struct t3_module {
    int handle, valid;
    struct s04_info_ex info;
};

static int t3_guards(const ps4abi_u64 before[2], const ps4abi_u64 after[2])
{
    return before[0] == T3_SENTINEL && before[1] == T3_SENTINEL &&
           after[0] == T3_SENTINEL && after[1] == T3_SENTINEL;
}

static void t3_word(const char *call, int h, int selector, unsigned int offset,
                    ps4abi_u64 value, int changed, const struct t3_module *mods,
                    unsigned int count)
{
    unsigned int i, j;
    for (i = 0; i < count; i++) {
        if (!mods[i].valid)
            continue;
        for (j = 0; j < mods[i].info.segment_count && j < 4; j++) {
            ps4abi_u64 addr = mods[i].info.segments[j].addr;
            if (value && value >= addr && value - addr < mods[i].info.segments[j].size) {
                ps4abi_record("dynlibt3", "%s h %d selector %d off 0x%x changed %d "
                              "module %d base+0x%lx", call, h, selector, offset,
                              changed, mods[i].handle, value - mods[i].info.segments[0].addr);
                return;
            }
        }
    }
    ps4abi_record("dynlibt3", "%s h %d selector %d off 0x%x changed %d "
                  "word 0x%016lx null %d", call, h, selector, offset, changed,
                  value, value == 0);
}

void ps4abi_main(void)
{
    struct {
        ps4abi_u64 before[2];
        int handles[T3_MODULES];
        ps4abi_u64 after[2];
    } list;
    struct { ps4abi_u64 before[2], value, after[2]; } n;
    struct t3_module mods[T3_MODULES];
    unsigned int count, i, k, pass, j;
    int f, guards;
    long rc;

    ps4abi_record("dynlibt3", "context title TMPS10054 own-process; sample first 3; cap 96");
    s01_fill(&list, 0xa5, sizeof list);
    s01_fill(&n, 0xa5, sizeof n);
    n.value = 0;
    rc = s01_sys6(592, (long)list.handles, T3_MODULES, (long)&n.value, 0, 0, 0, &f);
    guards = t3_guards(list.before, list.after) && t3_guards(n.before, n.after);
    ps4abi_record("dynlibt3", "592 rc %ld errno %ld count %lu guards-ok %d",
                  f ? -1L : rc, f ? rc : 0L, n.value, guards);
    if (f || !guards || n.value > T3_MODULES)
        return;
    count = (unsigned int)n.value;
    s04_zero(mods, sizeof mods);
    for (i = 0; i < count; i++) {
        struct {
            ps4abi_u64 before[2];
            struct s04_info_ex out;
            ps4abi_u64 after[2];
        } b;
        s01_fill(&b, 0xa5, sizeof b);
        s04_zero(&b.out, sizeof b.out);
        b.out.size = sizeof b.out;
        mods[i].handle = list.handles[i];
        rc = s01_sys6(608, mods[i].handle, 1, (long)&b.out, 0, 0, 0, &f);
        guards = t3_guards(b.before, b.after);
        b.out.name[sizeof b.out.name - 1] = 0;
        ps4abi_record("dynlibt3", "608 h %d rc %ld errno %ld guards-ok %d",
                      mods[i].handle, f ? -1L : rc, f ? rc : 0L, guards);
        if (!guards)
            return;
        if (f || b.out.segment_count == 0 || b.out.segment_count > 4)
            continue;
        mods[i].info = b.out;
        mods[i].valid = 1;
        ps4abi_record("dynlibt3", "module h %d name %s segments %u base segment0",
                      mods[i].handle, b.out.name, b.out.segment_count);
    }
    for (i = 0; i < count && i < 3; i++) {
        int h = mods[i].handle;
        for (k = 0; k < 10; k++) {
            struct { ps4abi_u64 before[2], out, after[2]; } b;
            s01_fill(&b, 0xa5, sizeof b);
            rc = s01_sys6(649, h, k, (long)&b.out, 0, 0, 0, &f);
            guards = t3_guards(b.before, b.after);
            ps4abi_record("dynlibt3", "649 h %d index %u rc %ld errno %ld raw 0x%lx "
                          "carry %d before %016lx %016lx after %016lx %016lx guards-ok %d",
                          h, k, f ? -1L : rc, f ? rc : 0L, (unsigned long)rc, f,
                          b.before[0], b.before[1], b.after[0], b.after[1], guards);
            t3_word("649", h, (int)k, 0, b.out, b.out != T3_SENTINEL, mods, count);
            if (!guards)
                return;
        }
        for (pass = 0; pass < 2; pass++) {
            struct { ps4abi_u64 before[2], out[0x400 / 8], after[2]; } b;
            unsigned int changed = 0;
            s01_fill(&b, 0xa5, sizeof b);
            if (pass)
                b.out[0] = 0x1a8;
            rc = s01_sys6(660, h, (long)b.out, 0, 0, 0, 0, &f);
            guards = t3_guards(b.before, b.after);
            for (j = 0; j < sizeof b.out; j++) {
                unsigned char expected = 0xa5;
                if (pass && j < 8)
                    expected = (unsigned char)(0x1a8UL >> (8 * j));
                changed += ((unsigned char *)b.out)[j] != expected;
            }
            ps4abi_record("dynlibt3", "660 h %d pass %u seed %s bytes 0x400 "
                          "rc %ld errno %ld raw 0x%lx carry %d changed-bytes %u "
                          "before %016lx %016lx after %016lx %016lx guards-ok %d",
                          h, pass, pass ? "legacy-0x1a8" : "all-a5-no-size",
                          f ? -1L : rc, f ? rc : 0L, (unsigned long)rc, f, changed,
                          b.before[0], b.before[1], b.after[0], b.after[1], guards);
            for (j = 0; j < sizeof b.out / sizeof b.out[0]; j++) {
                ps4abi_u64 expected = pass && j == 0 ? 0x1a8 : T3_SENTINEL;
                t3_word("660", h, (int)pass, j * 8, b.out[j], b.out[j] != expected, mods, count);
            }
            if (!guards)
                return;
        }
    }
}
