/* SPDX-License-Identifier: BSD-2-Clause
 * Freestanding: no libc, allocation, locks, output or calls through query results.
 * Only our buffers are written. Bounded state reads require matching export
 * anchors of the READ 11.00 userspace images and readable 608 segment ranges.
 */
#include "snapshot.h"

static int same(const char *a, const char *b)
{
    unsigned i;
    for (i = 0; i < 256; i++) {
        if (a[i] != b[i]) return 0;
        if (!a[i]) return 1;
    }
    return 0;
}
static int which(const char *name)
{
    if (same(name, "libSceNpManager.sprx")) return NP_MANAGER;
    if (same(name, "libSceNpCommon.sprx")) return NP_COMMON;
    return -1;
}
static int readable(const struct s04_info_ex *ie, ps4abi_u64 at, unsigned size)
{
    unsigned i;
    if (!size || at + size < at || ie->segment_count > 4) return 0;
    for (i = 0; i < ie->segment_count; i++) {
        ps4abi_u64 base = ie->segments[i].addr, len = ie->segments[i].size;
        if ((ie->segments[i].prot & 1) && at >= base &&
            at - base <= len && size <= len - (at - base)) return 1;
    }
    return 0;
}
static void symbol(struct np_target *t, unsigned n, const char *name)
{
    void *out = 0;
    t->symbol[n].rc = s04_sys4(591, t->handle, (long)name, (long)&out, 0,
                              &t->symbol[n].failed);
    t->symbol[n].value = (ps4abi_u64)out;
}
static void state(struct np_target *t, int kind)
{
    const struct s04_info_ex *ie = &t->info[0];
    ps4abi_u64 base, off, anchor;
    if (t->info_result[0].failed || ie->segment_count == 0 || ie->segment_count > 4) return;
    base = ie->segments[0].addr;
    off = kind == NP_COMMON ? 0x480ac : 0x5ad50;
    anchor = kind == NP_COMMON ? 0x5e10 : 0x19f10;
    if (t->symbol[2].failed || base + anchor < base ||
        t->symbol[2].value != base + anchor || base + off < base ||
        !readable(ie, base + off, kind == NP_COMMON ? 0x24 : 4)) return;
    t->state = *(volatile const ps4abi_u32 *)(base + off);
    if (kind == NP_COMMON) {
        t->backing = *(volatile const ps4abi_u64 *)(base + 0x480c0);
        t->heap = *(volatile const ps4abi_u64 *)(base + 0x480c8);
    }
    t->state_valid = 1;
}
void np_capture(struct np_snapshot *s, unsigned phase)
{
    unsigned pass, i, f;
    s04_zero(s, sizeof *s);
    s->phase = phase;
    s->complete = 1;
    for (pass = 0; pass < 2; pass++) {
        struct np_list *l = &s->list[pass];
        l->result.rc = s04_sys4(pass ? 659 : 592, (long)l->handles, NP_CAP,
                                (long)&l->count, 0, &l->result.failed);
        if (l->result.failed || l->count > NP_CAP) { s->complete = 0; continue; }
        for (i = 0; i < l->count; i++) {
            struct s04_info_ex ie;
            int failed, kind;
            long rc;
            s04_zero(&ie, sizeof ie); ie.size = sizeof ie;
            rc = s04_sys4(608, l->handles[i], 1, (long)&ie, 0, &failed);
            if (failed) { s->complete = 0; continue; }
            kind = which(ie.name);
            if (kind < 0) continue;
            struct np_target *t = &l->target[kind];
            if (++t->matches != 1) { s->complete = 0; continue; }
            t->handle = l->handles[i]; t->ordinal = (int)i;
            t->info[0] = ie; t->info_result[0].rc = rc;
            t->info[1].size = sizeof ie;
            t->info_result[1].rc = s04_sys4(608, t->handle, 2, (long)&t->info[1], 0,
                                           &t->info_result[1].failed);
            if (t->info_result[1].failed) s->complete = 0;
            for (f = 0; f < 2; f++) {
                void *out = 0;
                t->member[f].rc = s04_sys4(649, t->handle, f ? 8 : 1, (long)&out, 0,
                                          &t->member[f].failed);
                t->member[f].value = (ps4abi_u64)out;
            }
            symbol(t, 0, "module_start"); symbol(t, 1, "BaOKcng8g88");
            symbol(t, 2, kind == NP_COMMON ? "sceNpArchInit" : "sceNpCheckNpAvailability");
            state(t, kind);
        }
    }
}
