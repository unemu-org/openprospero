/* SPDX-License-Identifier: BSD-2-Clause
 * ps4-abi table
 */
#include "snapshot.h"
#include "host.h"
#include <orbis/Sysmodule.h>
#include <unistd.h>

static struct d599_snapshot at_main, before_load, after_load;
static const char *presence(unsigned p)
{
    return p == D599_YES ? "yes" : p == D599_NO ? "no" : "unknown";
}
static const char *binding(unsigned b)
{
    return b == D599_PROVIDER ? "provider" : b == D599_RESOLVER ? "resolver" :
           b == D599_OTHER ? "other" : "unavailable";
}
static void emit(const char *phase, const struct d599_snapshot *s)
{
    ps4abi_record("dyn599_summary", "phase %s capture %s", phase, s->complete ? "complete" : "incomplete");
    ps4abi_record("dyn599_private", "phase %s list 592 rc %ld failed %d count %lu",
                  phase, s->list.rc, s->list.failed, s->count);
    for (unsigned k = 0; k < D599_TARGETS; k++) {
        const struct d599_target *t = &s->target[k];
        const char *name = k == D599_RANDOM ? "random" : k == D599_RTC ? "rtc" : "kernel";
        ps4abi_record("dyn599_summary", "phase %s target %s loaded %s slot %s",
                      phase, name, presence(t->loaded), binding(t->binding));
        ps4abi_record("dyn599_private", "phase %s target %s matches %u handle %d plt %lx slot %lx value %lx initial %lx index %u valid %u dlsym_rc %ld dlsym_failed %d export %lx exact %u",
                      phase, name, t->matches, t->handle, t->plt, t->slot, t->value, t->initial, t->index,
                      t->slot_valid, t->symbol.rc, t->symbol.failed, t->symbol.value,
                      (unsigned)(!t->symbol.failed && t->slot_valid && t->value == t->symbol.value));
        if (t->matches != 1) continue;
        for (unsigned j = 0; j < 2; j++) {
            const struct s04_info_ex *ie = &t->info[j];
            ps4abi_record("dyn599_private", "phase %s target %s flags %u rc %ld failed %d segments %u refs %u tls %x init %lx init_null %u",
                          phase, name, j+1, t->info_result[j].rc, t->info_result[j].failed,
                          ie->segment_count, ie->ref_count, ie->tls_index, ie->init_proc, (unsigned)(!ie->init_proc));
            for (unsigned n = 0; n < ie->segment_count && n < 4; n++)
                ps4abi_record("dyn599_private", "phase %s target %s flags %u segment %u base %lx size %x prot %x",
                              phase, name, j+1, n, ie->segments[n].addr, ie->segments[n].size, ie->segments[n].prot);
            ps4abi_record("dyn599_private", "phase %s target %s member %u rc %ld failed %d value %lx",
                          phase, name, j ? 8 : 1, t->member[j].rc, t->member[j].failed, t->member[j].value);
        }
    }
}
static void experiment(void)
{
    int rc = 0, attempted = 0;
    emit("main", &at_main);
    d599_capture(&before_load);
    /* Exactly one public, argument-free request, only on proven absence.
     * No retries, unloads, service operations or invocation of tested imports. */
    if (at_main.target[D599_RANDOM].loaded == D599_NO &&
        before_load.target[D599_RANDOM].loaded == D599_NO) {
        attempted = 1;
        rc = sceSysmoduleLoadModule(ORBIS_SYSMODULE_RANDOM);
    }
    d599_capture(&after_load);
    emit("before", &before_load); emit("after", &after_load);
    ps4abi_record("dyn599_summary", "load random outcome %s",
                  attempted ? (rc == 0 ? "success" : "error") :
                  at_main.target[D599_RANDOM].loaded == D599_YES ? "skipped_present" : "skipped_inconclusive");
    ps4abi_record("dyn599_private", "load sceSysmoduleLoadModule id ba attempted %d rc %x", attempted, (unsigned)rc);
    ps4abi_record("dyn599_summary", "completed; tested imports never called");
}
int main(void)
{
    d599_capture(&at_main);
    const struct experiment e = { "t2_dynlib599", experiment, 0 };
    int publish = 0;
    if (ps4abi_host_open() && ps4abi_host_log_ok()) publish = ps4abi_host_run(&e);
    ps4abi_note("host: done; close the title with the PS button");
    ps4abi_host_finish(publish);
    for (;;) sleep(1);
}
