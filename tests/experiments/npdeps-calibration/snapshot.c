/* SPDX-License-Identifier: BSD-2-Clause
 * Derived from dynlib599/snapshot.c's own-slot reader. Only raw self queries
 * and own PLT/GOT reads; no output, allocation, dlsym, loads or target calls.
 */
#include "snapshot.h"
#include "params.h"
/* One absolute import in our own slot, never invoked or dereferenced.
 * ShellUI uses this same function address through an R_X86_64_64 relocation. */
extern void sceNpTitleMetadataIntCreateRequest(void);
__attribute__((visibility("hidden"), used, aligned(8)))
void (*const volatile op_np_data_slot)(void) = sceNpTitleMetadataIntCreateRequest;
const char *const pp_targets[PP_TARGETS] = {
    "net", "netctl", "http", "ssl", "rtc", "kernel", "libcinternal", "sysmodule"
};
static const char *const modules[PP_TARGETS] = {
    "libSceNet.sprx", "libSceNetCtl.sprx", "libSceHttp.sprx",
    "libSceSsl2.sprx", "libSceRtc.sprx", "libkernel.sprx", "libSceLibcInternal.sprx", "libSceSysmodule.sprx"
};
static int same(const char *a, const char *b)
{
    for (unsigned i = 0; i < 256; i++) {
        if (a[i] != b[i]) return 0;
        if (!a[i]) return 1;
    }
    return 0;
}
/* Summary accepts basenames only: reject controls, paths and unterminated data. */
int pp_name(const char *name)
{
    if (!((name[0] >= 'A' && name[0] <= 'Z') || (name[0] >= 'a' && name[0] <= 'z'))) return 0;
    for (unsigned i = 1; i < 256; i++) {
        char c = name[i];
        if (!c) return 1;
        if (!((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') ||
              (c >= '0' && c <= '9') || c == '.' || c == '_' || c == '+' || c == '-')) return 0;
    }
    return 0;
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
static ps4abi_u64 plt(unsigned k)
{
    ps4abi_u64 out;
#define SITE(n) __asm__("lea " #n "@PLT(%%rip), %0" : "=r"(out))
    switch (k) {
    case 0: SITE(sceNetInit); break;
    case 1: SITE(sceNetCtlInit); break;
    case 2: SITE(sceHttpInit); break;
    case 3: SITE(sceSslInit); break;
    case 4: SITE(sceRtcGetTickResolution); break;
    case 5: SITE(sceKernelGetCompiledSdkVersion); break;
    case 6: SITE(malloc); break;
    default: SITE(sceSysmoduleLoadModule); break;
    }
#undef SITE
    return out;
}
static int got_range(ps4abi_u64 at)
{
    extern const unsigned char op_d599_got_start[], op_d599_got_end[];
    ps4abi_u64 base = (ps4abi_u64)op_d599_got_start, end = (ps4abi_u64)op_d599_got_end;
    return at >= base && at <= end && end - at >= 8;
}
static unsigned binding(unsigned k, const struct pp_target *t, const struct s04_info_ex *own)
{
    ps4abi_u64 at = plt(k), slot, value;
    if (!range(own, at, 16, 1)) return PP_UNAVAILABLE;
    const unsigned char *p = (const unsigned char *)at;
    if (p[0] != 0xff || p[1] != 0x25 || p[6] != 0x68 || p[11] != 0xe9) return PP_UNAVAILABLE;
    int disp;
    unsigned char *d = (unsigned char *)&disp;
    for (unsigned j = 0; j < 4; j++) d[j] = p[2+j];
    slot = at + 6 + (long)disp;
    unsigned index = (unsigned)p[7] | (unsigned)p[8]<<8 | (unsigned)p[9]<<16 | (unsigned)p[10]<<24;
    if ((slot & 7) || !got_range(slot)) return PP_UNAVAILABLE;
    value = *(volatile const ps4abi_u64 *)slot;
    if (t->loaded == PP_YES && range(&t->info, value, 1, 4)) return PP_PROVIDER;
    if (value == at + 6 || value == (0xeffffffe00000000ULL | index)) return PP_RESOLVER;
    return PP_OTHER;
}
void pp_capture(struct pp_snapshot *s)
{
    int handles[PP_CAP], failed, own_valid = 0;
    ps4abi_u64 count = 0;
    struct s04_info_ex own;
    s04_zero(s, sizeof *s); s04_zero(&own, sizeof own);
    s->census_complete = 1;
    (void)s04_sys4(592, (long)handles, PP_CAP, (long)&count, 0, &failed);
    if (failed || !count || count > PP_CAP) s->census_complete = 0;
    else {
        s->count = (unsigned)count;
        for (unsigned i = 0; i < count; i++) {
            struct s04_info_ex ie;
            s04_zero(&ie, sizeof ie); ie.size = sizeof ie;
            (void)s04_sys4(608, handles[i], 1, (long)&ie, 0, &failed);
            for (unsigned j = 0; j < i; j++)
                if (handles[i] == handles[j]) s->census_complete = 0;
            if (failed || !pp_name(ie.name) || ie.segment_count > 4) {
                s->census_complete = 0; continue;
            }
            for (unsigned j = 0; j < 256; j++) s->names[i][j] = ie.name[j];
            if (handles[i] == 0) { own = ie; own_valid = 1; }
            if (same(ie.name, "libSceNpUtility.sprx")) {
                if (++s->nputility.matches == 1) s->nputility.info = ie;
                else s->census_complete = 0;
            }
            for (unsigned k = 0; k < PP_TARGETS; k++) {
                if (!same(ie.name, modules[k])) continue;
                struct pp_target *t = &s->targets[k];
                if (++t->matches == 1) t->info = ie;
                else s->census_complete = 0;
            }
        }
    }
    s->complete = s->census_complete;
    for (unsigned k = 0; k < PP_TARGETS; k++) {
        struct pp_target *t = &s->targets[k];
        t->loaded = t->matches == 1 ? PP_YES : !t->matches && s->census_complete ? PP_NO : PP_UNKNOWN;
        t->binding = own_valid ? binding(k, t, &own) : PP_UNAVAILABLE;
        if (t->loaded == PP_UNKNOWN || t->binding == PP_UNAVAILABLE) s->complete = 0;
    }
    /* Read only our own absolute slot after the entire census. The pointed-to
     * function's memory is never read and the function is never called. */
    struct pp_target *np = &s->nputility;
    np->loaded = np->matches == 1 ? PP_YES : !np->matches && s->census_complete ? PP_NO : PP_UNKNOWN;
    ps4abi_u64 value = (ps4abi_u64)op_np_data_slot;
    np->binding = np->loaded == PP_YES && range(&np->info, value, 1, 1) ? PP_PROVIDER : PP_OTHER;
    if (np->loaded == PP_UNKNOWN) s->complete = 0;
    /* This query is observation only. A failure is a complete, meaningful
     * result: it would invalidate the SPC gate's success prerequisite. */
    struct { ps4abi_u64 size; unsigned type, flags; } proc = { 0x10, 0, 0 };
    (void)s04_sys4(612, (long)&proc, 0, 0, 0, &s->proc_failed);
    ps4abi_u64 param = 0, size = 0;
    (void)s04_sys4(598, (long)&param, (long)&size, 0, 0, &failed);
    /* Do not dereference kernel-provided pointers: compare to our own block. */
    s->proc_ok = !failed && param == (ps4abi_u64)&op_preload_param && size >= 0x50;
    s->name_ok = s->proc_ok && op_preload_param.size == 0x50 &&
        op_preload_param.sdk == 0x01000051 && op_preload_param.name == op_preload_name &&
        same(op_preload_name, "SceSpcPlayerCore");
}
