/* SPDX-License-Identifier: BSD-2-Clause
 * Reads our own PLT/GOT and self-process metadata only. Never calls an import
 * under test, a query-derived pointer, or a resolver. No libc or output here.
 */
#include "snapshot.h"

static int same(const char *a, const char *b)
{
    for (unsigned i = 0; i < 256; i++) {
        if (a[i] != b[i]) return 0;
        if (!a[i]) return 1;
    }
    return 0;
}
static int which(const char *n)
{
    if (same(n, "libSceRandom.sprx")) return D599_RANDOM;
    if (same(n, "libSceRtc.sprx")) return D599_RTC;
    if (same(n, "libkernel.sprx")) return D599_KERNEL;
    return -1;
}
static int range(const struct s04_info_ex *ie, ps4abi_u64 at, unsigned len, unsigned prot)
{
    if (!len || at + len < at || ie->segment_count > 4) return 0;
    for (unsigned i = 0; i < ie->segment_count; i++) {
        ps4abi_u64 base = ie->segments[i].addr, size = ie->segments[i].size;
        if ((ie->segments[i].prot & prot) == prot && at >= base &&
            at - base <= size && len <= size - (at - base)) return 1;
    }
    return 0;
}
static ps4abi_u64 plt(unsigned kind)
{
    ps4abi_u64 out;
    /* Address references force JUMP_SLOT imports, never R_X86_64_64 data
     * imports. The final OELF verifier checks each exact PLT/slot/index. */
    if (kind == D599_RANDOM)
        __asm__("lea sceRandomGetRandomNumber@PLT(%%rip), %0" : "=r"(out));
    else if (kind == D599_RTC)
        __asm__("lea sceRtcGetTickResolution@PLT(%%rip), %0" : "=r"(out));
    else
        __asm__("lea sceKernelGetCompiledSdkVersion@PLT(%%rip), %0" : "=r"(out));
    return out;
}
static int got_range(ps4abi_u64 at)
{
    extern const unsigned char op_d599_got_start[], op_d599_got_end[];
    ps4abi_u64 base = (ps4abi_u64)op_d599_got_start, end = (ps4abi_u64)op_d599_got_end;
    /* These hidden own-linker symbols delimit .got.plt, including its RELRO
     * mapping. The final verifier requires every probe slot in that mapping. */
    return at >= base && at <= end && end - at >= 8;
}
static unsigned classify(const struct d599_target *t)
{
    if (!t->slot_valid) return D599_UNAVAILABLE;
    /* 'provider' means points into the intended provider's executable range.
     * Exact dlsym equality is separately retained privately. */
    if (t->loaded == D599_YES && range(&t->info[0], t->value, 1, 4)) return D599_PROVIDER;
    if (t->value == t->initial || t->value == (0xeffffffe00000000ULL | t->index))
        return D599_RESOLVER;
    return D599_OTHER;
}
void d599_capture(struct d599_snapshot *s)
{
    struct s04_info_ex own;
    int own_valid = 0;
    s04_zero(s, sizeof *s);
    s04_zero(&own, sizeof own);
    s->complete = 1;
    s->list.rc = s04_sys4(592, (long)s->handles, D599_CAP, (long)&s->count, 0, &s->list.failed);
    if (s->list.failed || s->count > D599_CAP) s->complete = 0;
    else for (unsigned i = 0; i < s->count; i++) {
        struct s04_info_ex ie;
        int failed, kind;
        long rc;
        s04_zero(&ie, sizeof ie); ie.size = sizeof ie;
        rc = s04_sys4(608, s->handles[i], 1, (long)&ie, 0, &failed);
        if (failed) { s->complete = 0; continue; }
        if (s->handles[i] == 0) { own = ie; own_valid = 1; }
        kind = which(ie.name);
        if (kind < 0) continue;
        struct d599_target *t = &s->target[kind];
        if (++t->matches != 1) { s->complete = 0; continue; }
        t->handle = s->handles[i]; t->info[0] = ie; t->info_result[0].rc = rc;
        t->info[1].size = sizeof ie;
        t->info_result[1].rc = s04_sys4(608, t->handle, 2, (long)&t->info[1], 0, &t->info_result[1].failed);
        if (t->info_result[1].failed) s->complete = 0;
        for (unsigned j = 0; j < 2; j++) {
            void *out = 0;
            t->member[j].rc = s04_sys4(649, t->handle, j ? 8 : 1, (long)&out, 0, &t->member[j].failed);
            t->member[j].value = (ps4abi_u64)out;
        }
    }
    /* A failed/partial census cannot prove absence. */
    for (unsigned k = 0; k < D599_TARGETS; k++) {
        struct d599_target *t = &s->target[k];
        t->symbol.failed = 1; /* Not queried when the provider is absent. */
        t->loaded = t->matches == 1 ? D599_YES : s->complete && !t->matches ? D599_NO : D599_UNKNOWN;
        t->plt = plt(k);
        if (own_valid && range(&own, t->plt, 16, 1)) {
            const unsigned char *p = (const unsigned char *)t->plt;
            if (p[0] == 0xff && p[1] == 0x25 && p[6] == 0x68 && p[11] == 0xe9) {
                int disp;
                unsigned char *d = (unsigned char *)&disp;
                for (unsigned j = 0; j < 4; j++) d[j] = p[2+j];
                t->slot = t->plt + 6 + (long)disp;
                t->index = (unsigned)p[7] | (unsigned)p[8] << 8 | (unsigned)p[9] << 16 | (unsigned)p[10] << 24;
                t->initial = t->plt + 6;
                if (!(t->slot & 7) && got_range(t->slot)) {
                    t->value = *(volatile const ps4abi_u64 *)t->slot;
                    t->slot_valid = 1;
                }
            }
        }
        t->binding = classify(t);
        if (!t->slot_valid || t->loaded == D599_UNKNOWN) s->complete = 0;
        if (t->loaded == D599_YES) {
            const char *sym = k == D599_RANDOM ? "sceRandomGetRandomNumber" :
                              k == D599_RTC ? "sceRtcGetTickResolution" : "sceKernelGetCompiledSdkVersion";
            void *out = 0;
            /* Sample the slot before this optional export-address query. */
            t->symbol.rc = s04_sys4(591, t->handle, (long)sym, (long)&out, 0, &t->symbol.failed);
            t->symbol.value = (ps4abi_u64)out;
        }
    }
}
