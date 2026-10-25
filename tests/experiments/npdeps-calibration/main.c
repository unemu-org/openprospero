/* SPDX-License-Identifier: BSD-2-Clause
 * First action captures main. Subsequent work only emits that saved result
 * through the ordinary debug-text/file transport, then idles. No loads.
 * ps4-abi table
 */
#include "snapshot.h"
extern int sceKernelDebugOutText(int, const char *);
extern const char op_preload_name[];
static struct pp_snapshot at_main;
static int log_fd = -1, log_ok = 1;
static void emit(const char *prefix, const char *fmt, ...)
{
    char line[512];
    __builtin_va_list ap;
    __builtin_va_start(ap, fmt);
    ps4abi_size n = ps4abi_vline(line, sizeof line, prefix, fmt, ap);
    __builtin_va_end(ap);
    if (n >= sizeof line - 1) { log_ok = 0; return; }
    (void)sceKernelDebugOutText(0, line);
    for (ps4abi_size at = 0; at < n;) {
        int failed;
        long wrote = s04_sys4(4, log_fd, (long)(line+at), (long)(n-at), 0, &failed);
        if (failed && wrote == 4) continue;
        if (failed || wrote <= 0 || (ps4abi_size)wrote > n-at) { log_ok = 0; break; }
        at += (ps4abi_size)wrote;
    }
}
int main(void)
{
    pp_capture(&at_main);
    int failed;
    log_fd = (int)s04_sys4(5, (long)"/data/opexp.log", 0x609, 0666, 0, &failed);
    if (!failed) {
        emit("", "run.begin t2_npdeps_calibration");
        emit("sce.npdeps_summary ", "name %s", "spc");
        emit("sce.npdeps_summary ", "procparam %s", at_main.name_ok ? "valid" : "invalid");
        emit("sce.npdeps_summary ", "proc612 %s", at_main.proc_failed ? "error" : "success");
        emit("sce.npdeps_summary ", "census begin");
        for (unsigned i = 0; i < at_main.count; i++) {
            if (at_main.names[i][0]) emit("sce.npdeps_summary ", "module %s", at_main.names[i]);
            else emit("sce.npdeps_summary ", "module unavailable");
        }
        emit("sce.npdeps_summary ", "census end %s", at_main.census_complete ? "complete" : "incomplete");
        for (unsigned k = 0; k < PP_TARGETS; k++) {
            const struct pp_target *t = &at_main.targets[k];
            const char *presence = t->loaded == PP_YES ? "yes" : t->loaded == PP_NO ? "no" : "unknown";
            const char *slot = t->binding == PP_PROVIDER ? "provider" : t->binding == PP_RESOLVER ? "resolver" :
                               t->binding == PP_OTHER ? "other" : "unavailable";
            emit("sce.npdeps_summary ", "target %s loaded %s slot %s", pp_targets[k], presence, slot);
        }
        const struct pp_target *np = &at_main.nputility;
        emit("sce.npdeps_summary ", "data nputility loaded %s slot %s",
             np->loaded == PP_YES ? "yes" : np->loaded == PP_NO ? "no" : "unknown",
             np->binding == PP_PROVIDER ? "provider" : "other");
        emit("sce.npdeps_summary ", "capture %s", at_main.complete && at_main.name_ok ? "complete" : "incomplete");
        emit("sce.npdeps_summary ", "completed; no loads or tested import calls");
        emit("ps4-abi: ", "host: done; close the title with the PS button");
        (void)s04_sys4(95, log_fd, 0, 0, 0, &failed);
        if (failed) log_ok = 0;
        if (log_ok) emit("", "run.end t2_npdeps_calibration");
        (void)s04_sys4(95, log_fd, 0, 0, 0, &failed);
        (void)s04_sys4(6, log_fd, 0, 0, 0, &failed);
    }
    for (;;) {
        const long delay[2] = { 1, 0 };
        (void)s04_sys4(240, (long)delay, 0, 0, 0, &failed);
    }
}
