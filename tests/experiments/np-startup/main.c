/* SPDX-License-Identifier: BSD-2-Clause
 * ps4-abi table
 */
#include "snapshot.h"
#include "host.h"
#include <unistd.h>

/* SDK-exported argument-free load. No public uint16_t module ID names
 * NpManager: its SDK enum ID belongs to LoadModuleInternal's uint32_t ABI.
 * We do not call ShellCore's WithArg export or supply its mode-1 argument. */
extern int sceSysmoduleLoadModuleInternal(unsigned int);
extern int sceNpArchInit(void);
extern int sceNpCheckNpAvailability(void);
/* PLT references only: never call these, and do not introduce an eager DATA
 * import by putting function addresses in an initialized pointer array. */
static void np_import_references(void)
{
    unsigned long address;
    __asm__ volatile("lea sceNpCheckNpAvailability@PLT(%%rip), %0" : "=r"(address));
    __asm__ volatile("lea sceNpArchInit@PLT(%%rip), %0" : "=r"(address));
}
static struct np_snapshot at_main, before_load, after_load;

static const char *name(unsigned k)
{
    return k == NP_MANAGER ? "manager" : "common";
}
static void emit(const struct np_snapshot *s)
{
    unsigned p, k, f, j;
    ps4abi_record("npstart_summary", "phase %u capture %s", s->phase,
                  s->complete ? "complete" : "incomplete");
    for (p = 0; p < 2; p++) {
        const struct np_list *l = &s->list[p];
        ps4abi_record("npstart_private", "phase %u list %u rc %ld failed %d count %lu",
                      s->phase, p ? 659 : 592, l->result.rc, l->result.failed, l->count);
        if (!l->result.failed && l->count <= NP_CAP)
            for (j = 0; j < l->count; j++)
                ps4abi_record("npstart_private", "phase %u list %u ordinal %u handle %d",
                              s->phase, p ? 659 : 592, j, l->handles[j]);
        for (k = 0; k < NP_TARGETS; k++) {
            const struct np_target *t = &l->target[k];
            ps4abi_record("npstart_summary", "phase %u list %u target %s presence %s",
                          s->phase, p ? 659 : 592, name(k),
                          t->matches == 1 ? "unique" : t->matches ? "ambiguous" : "absent");
            if (t->matches != 1) continue;
            for (f = 0; f < 2; f++) {
                const struct s04_info_ex *ie = &t->info[f];
                ps4abi_record("npstart_private", "phase %u list %u target %s ordinal %d h %d flags %u rc %ld failed %d base %lx segs %u tlsword %x refs %u init %lx init_null %u fini %lx",
                              s->phase, p ? 659 : 592, name(k), t->ordinal, t->handle, f + 1,
                              t->info_result[f].rc, t->info_result[f].failed,
                              ie->segments[0].addr, ie->segment_count, ie->tls_index,
                              ie->ref_count, ie->init_proc, (unsigned)(ie->init_proc == 0), ie->fini_proc);
            }
            for (j = 0; j < 2; j++)
                ps4abi_record("npstart_private", "phase %u list %u target %s member %u rc %ld failed %d value %lx",
                              s->phase, p ? 659 : 592, name(k), j ? 8 : 1,
                              t->member[j].rc, t->member[j].failed, t->member[j].value);
            for (j = 0; j < 3; j++)
                ps4abi_record("npstart_private", "phase %u list %u target %s symbol %u rc %ld failed %d value %lx",
                              s->phase, p ? 659 : 592, name(k), j,
                              t->symbol[j].rc, t->symbol[j].failed, t->symbol[j].value);
            ps4abi_record("npstart_summary", "phase %u list %u target %s state %s",
                          s->phase, p ? 659 : 592, name(k), t->state_valid ? "readable" : "unavailable");
            ps4abi_record("npstart_private", "phase %u list %u target %s valid %u state %x backing %lx heap %lx",
                          s->phase, p ? 659 : 592, name(k), t->state_valid, t->state, t->backing, t->heap);
            if (k == NP_COMMON) {
                ps4abi_record("npstart_summary", "phase %u list %u target common heap %s",
                              s->phase, p ? 659 : 592,
                              !t->state_valid ? "unavailable" :
                              t->backing && t->heap ? "present" :
                              t->backing || t->heap ? "partial" : "absent");
                ps4abi_record("npstart_summary", "phase %u list %u target common lifecycle %s",
                              s->phase, p ? 659 : 592,
                              !t->state_valid ? "unavailable" :
                              t->state == 0xffffffffU && !t->backing && !t->heap ?
                              "failed_cleanup" : "other");
            }
        }
    }
}
static void experiment(void)
{
    int rc;
    ps4abi_record("npstart_summary", "capture main_entry; phases main_before_after");
    emit(&at_main);
    ps4abi_record("npstart_summary", "call LoadModuleInternal entering");
    /* Additional phase 4 removes logger setup/output from the load comparison.
     * No diagnostic output between this baseline, the load and phase 3. */
    np_capture(&before_load, 4);
    rc = sceSysmoduleLoadModuleInternal(0x8000000dU);
    np_capture(&after_load, 3);
    emit(&before_load); emit(&after_load);
    ps4abi_record("npstart_summary", "call LoadModuleInternal outcome %s", rc == 0 ? "success" : "error");
    ps4abi_record("npstart_private", "call sceSysmoduleLoadModuleInternal id 8000000d args_size 0 argp_null 1 rc %x",
                  (unsigned)rc);
    for (unsigned k = 0; k < NP_TARGETS; k++) {
        const struct np_target *a = &before_load.list[0].target[k], *b = &after_load.list[0].target[k];
        const char *transition = "inconclusive";
        if (before_load.complete && after_load.complete && a->matches == 1 && b->matches == 1)
            transition = a->handle != b->handle || a->info[0].segments[0].addr != b->info[0].segments[0].addr ?
                         "instance_changed" : a->info[0].ref_count != b->info[0].ref_count ||
                         a->info[0].tls_index != b->info[0].tls_index ? "state_changed" :
                         !a->state_valid || !b->state_valid ? "inconclusive" :
                         a->state != b->state || a->heap != b->heap || a->backing != b->backing ?
                         "state_changed" : "unchanged";
        ps4abi_record("npstart_summary", "load target %s transition %s initializer_invocation indirect_only",
                      name(k), transition);
    }
    ps4abi_record("npstart_summary", "completed; no queried address called");
}
int main(void)
{
    /* First main action: capture before logger setup or a Sysmodule call. */
    np_capture(&at_main, 2);
    np_import_references();
    const struct experiment e = { "t2_np_startup", experiment, 0 };
    int publish = 0;
    if (ps4abi_host_open() && ps4abi_host_log_ok()) publish = ps4abi_host_run(&e);
    ps4abi_note("host: done; close the title with the PS button");
    ps4abi_host_finish(publish);
    for (;;) sleep(1);
}
