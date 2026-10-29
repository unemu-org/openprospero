/* SPDX-License-Identifier: BSD-2-Clause
 * S27.1 / op-hdt.3. INSTALLED TITLE ONLY. Never send this as a payload.
 *
 * Source table (linked SDK calls, not payload-runner ingestion):
 * s27_pad_queries: scePadInit/Open/Close/GetControllerInformation
 * s27_pad_buttons: scePadReadState/Read (count 1, SDK report stride)
 * s27_user_events: sceUserServiceInitialize/GetInitialUser/GetLoginUserIdList/
 *                  GetEvent/Terminate (this title's initialized client only)
 * s27_hid_queries: own O_RDONLY fd, battery 0x8010480c, id 0 subtype 1
 * s27_usb_queries: readdir /dev, stat permitted paths; no USB library or ioctl
 * s27_mbus_queries: availability lookup only; calls/subscriptions SKIPPED
 * UI: VideoOut/direct memory, HideSplashScreen. Evidence: shared host logger.
 * Full provenance, exclusions and signature review: README.md source table.
 */
#include "host.h"
#include "screen.h"
#include "evidence.h"
#include "raw.h"
#include "platform.h"
#include <orbis/Pad.h>
#include <orbis/UserService.h>
#include <orbis/SystemService.h>
#include <orbis/libkernel.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

_Static_assert(sizeof(OrbisPadData) == 120, "SDK report stride changed: review before running");
_Static_assert(sizeof(OrbisPadInformation) == 28, "SDK controller info changed");
_Static_assert(sizeof(OrbisUserServiceEvent) == 8, "SDK user event changed");
_Static_assert(sizeof(OrbisUserServiceLoginUserIdList) == 16, "SDK user list changed");
static const char *phase = "setup", *stage = "setup";
static unsigned long sequence, generation;
static int pad = -1, hid = -1, users_ready, failed;
static int32_t user = -1;

static unsigned long now_us(void)
{
    struct timespec t;
    if (clock_gettime(CLOCK_MONOTONIC, &t)) { ps4abi_host_incomplete("monotonic clock"); _Exit(1); }
    return (unsigned long)t.tv_sec * 1000000UL + (unsigned long)t.tv_nsec / 1000;
}
static void mark(const char *event, const char *detail)
{
    ps4abi_record("s27", "t_us %lu phase %s stage %s event %s detail %s",
                  now_us(), phase, stage, event, detail);
}
static void stop(const char *reason)
{
    failed = 1;
    mark("abort", reason);
    ps4abi_host_incomplete(reason);
}
static void ui(const char *action, const char *detail)
{
    if (screen_show(phase, action, detail) < 0) stop("screen_failed");
}
/* rc is the untouched library return, e is captured immediately after it.
 * Library calls do not expose CF; errno 0 is not an assertion of success. */
static void result(const char *op, unsigned long started, long rc, int e)
{
    ps4abi_record("s27", "t_us %lu start_us %lu phase %s stage %s seq %lu op %s rc %ld errno %d cf na generation %u",
        now_us(), started, phase, stage, ++sequence, op, rc, e, generation);
}
static void output(const char *op, unsigned long started, long rc, int e,
                   const struct guarded *g, size_t n, unsigned fill)
{
    char hex[S27_CAP * 2 + 1];
    static const char digits[] = "0123456789abcdef";
    unsigned changed = 0, first = (unsigned)n, last = 0;
    for (size_t i = 0; i < n; ++i) {
        hex[2*i] = digits[g->data[i] >> 4]; hex[2*i+1] = digits[g->data[i] & 15];
        if (g->data[i] != fill) { if (first == n) first = (unsigned)i; last = (unsigned)i+1; changed++; }
    }
    hex[2*n] = 0;
    int ok = guard_ok(g, n, fill);
    /* n <= 120 for all current calls; line fits the host's 1024-byte cap. */
    ps4abi_record("s27", "t_us %lu start_us %lu phase %s stage %s seq %lu op %s rc %ld errno %d cf na generation %u fill %u size %u changed %u first %u end %u guard %u data %s",
        now_us(), started, phase, stage, ++sequence, op, rc, e, generation, fill,
        (unsigned)n, changed, first, last, ok, hex);
    if (!ok) stop("guard_corruption");
}
/* Record a before-call checkpoint too: if a synchronous API blocks/crashes,
 * the final enter identifies it. The shared watchdog covers the whole title. */
static unsigned long enter(const char *op)
{
    mark("enter", op);
    return now_us();
}
static void close_pad(void)
{
    if (pad < 0) return;
    unsigned long t = enter("scePadClose"); errno = 0;
    int rc = scePadClose(pad), e = errno;
    result("scePadClose", t, rc, e);
    pad = -1;
    if (rc < 0) stop("pad_close_failed");
}
static void open_pad(void)
{
    if (pad >= 0 || user < 0 || failed) return;
    unsigned long t = enter("scePadOpen"); errno = 0;
    int rc = scePadOpen(user, ORBIS_PAD_PORT_TYPE_STANDARD, 0, 0), e = errno;
    result("scePadOpen", t, rc, e);
    if (rc >= 0) { pad = rc; generation++; mark("handle_open", "owned_handle_new_generation"); }
}
static void user_getters(void)
{
    if (!users_ready) { mark("skip", "user_client_not_owned"); return; }
    for (unsigned f = 0; f < 2 && !failed; ++f) {
        unsigned fill = f ? 90 : 165;
        struct guarded g; guard_fill(&g, fill);
        unsigned long t = enter("sceUserServiceGetLoginUserIdList"); errno = 0;
        int rc = sceUserServiceGetLoginUserIdList((void *)g.data), e = errno;
        output("sceUserServiceGetLoginUserIdList", t, rc, e, &g, 16, fill);
    }
}
static void user_event(void)
{
    if (!users_ready || failed) return;
    /* One nonblocking dequeue per tick of this process-local service client.
     * Consecutive fills may consume DIFFERENT events, never an extent pair. */
    unsigned fill = sequence & 1 ? 90 : 165;
    struct guarded g; guard_fill(&g, fill);
    unsigned long t = enter("sceUserServiceGetEvent"); errno = 0;
    int rc = sceUserServiceGetEvent((void *)g.data), e = errno;
    output("sceUserServiceGetEvent", t, rc, e, &g, 8, fill);
}
static void pad_information(void)
{
    if (failed) return;
    if (pad < 0) { mark("skip", "pad_handle_unavailable"); return; }
    for (unsigned f = 0; f < 2 && !failed; ++f) {
        unsigned fill = f ? 90 : 165;
        struct guarded g; guard_fill(&g, fill);
        unsigned long t = enter("scePadGetControllerInformation"); errno = 0;
        int rc = scePadGetControllerInformation(pad, (void *)g.data), e = errno;
        output("scePadGetControllerInformation", t, rc, e, &g, sizeof(OrbisPadInformation), fill);
    }
}
static uint32_t read_state(int history)
{
    uint32_t buttons = 0;
    if (pad < 0 || failed) return 0;
    for (unsigned f = 0; f < 2 && !failed; ++f) {
        unsigned fill = f ? 90 : 165;
        struct guarded g; guard_fill(&g, fill);
        const char *op = history ? "scePadRead" : "scePadReadState";
        unsigned long t = enter(op); errno = 0;
        int rc = history ? scePadRead(pad, (void *)g.data, 1) : scePadReadState(pad, (void *)g.data);
        int e = errno;
        output(op, t, rc, e, &g, sizeof(OrbisPadData), fill);
        if ((!history && rc == 0) || (history && rc == 1)) {
            OrbisPadData report; memcpy(&report, g.data, sizeof report);
            /* Used ONLY for the OPTIONS UI shortcut. Parser labels all field
             * interpretations as SDK hypotheses; bytes remain authoritative. */
            buttons |= report.buttons;
        }
        if (history && rc > 1) stop("read_count_exceeded_capacity");
    }
    return buttons;
}
static void raw_result(const char *op, unsigned long t, struct raw r)
{
    ps4abi_record("s27", "t_us %lu start_us %lu phase %s stage %s seq %lu op %s rc %ld errno %d cf %u generation %u",
        now_us(), t, phase, stage, ++sequence, op, r.rc, r.cf ? (int)r.rc : 0, (unsigned)r.cf, generation);
}
static void hid_getters(void)
{
    if (hid < 0) { mark("skip", "hid_fd_unavailable"); return; }
    for (unsigned f = 0; f < 2 && !failed; ++f) {
        unsigned fill = f ? 90 : 165;
        struct guarded g; guard_fill(&g, fill);
        /* Exact established baseline from ../t2_hid_readonly.c. Key 0 is an
         * absence/candidate query, NEVER asserted to be the opened pad's key. */
        struct { uint32_t id, subtype; uintptr_t address; } q = { 0, 1, (uintptr_t)g.data };
        unsigned long t = enter("hid_battery_id0");
        struct raw r = raw3(54, hid, 0x8010480c, (long)&q);
        raw_result("hid_battery_id0", t, r);
        /* Separate raw status and nested buffer observation share start_us. */
        output("hid_battery_id0_buffer", t, r.rc, r.cf ? (int)r.rc : 0, &g, 64, fill);
        if (q.id || q.subtype != 1 || q.address != (uintptr_t)g.data) stop("hid_outer_changed");
    }
}
static int permitted_usb(const char *n)
{
    if (!strcmp(n, "usb") || !strcmp(n, "usbctl")) return 1;
    if (strncmp(n, "ugen", 4)) return 0;
    unsigned a, b; char tail;
    return sscanf(n + 4, "%u.%u%c", &a, &b, &tail) == 2;
}
static void usb_metadata(void)
{
    unsigned long t = enter("opendir_dev"); errno = 0;
    DIR *d = opendir("/dev"); int e = errno;
    result("opendir_dev", t, d ? 0 : -1, e);
    if (!d) return;
    unsigned count = 0, entries = 0;
    while (!failed && entries++ < 4096) {
        errno = 0; struct dirent *de = readdir(d); e = errno;
        if (!de) { result("readdir_dev_end", now_us(), e ? -1 : 0, e); break; }
        if (!permitted_usb(de->d_name)) continue;
        char path[300]; unsigned mode;
        snprintf(path, sizeof path, "/dev/%s", de->d_name);
        t = enter("stat_usb_path"); errno = 0; int rc = s27_stat_mode(path, &mode); e = errno;
        result("stat_usb_path", t, rc, e);
        ps4abi_record("s27", "t_us %lu phase %s stage %s event usb_path path %s rc %d errno %d mode %u",
            now_us(), phase, stage, path, rc, e, mode);
        count++;
    }
    if (entries > 4096) mark("skip", "dev_directory_cap_reached");
    t = enter("closedir_dev"); errno = 0; int rc = closedir(d); e = errno;
    result("closedir_dev", t, rc, e);
    ps4abi_record("s27", "t_us %lu phase %s stage %s event usb_count count %u", now_us(), phase, stage, count);
}
static void snapshot(void)
{
    pad_information();
    if (!failed) hid_getters();
    if (!failed) user_getters();
    if (!failed) usb_metadata();
    if (!ps4abi_host_log_ok() || !ps4abi_host_flush()) stop("evidence_io_failed");
}
static int file_arm(void)
{
    /* Read-only optional owner control. Tokens are phase names, so a stale
     * token cannot arm the next phase. App never deletes or writes this file. */
    char b[80]; int fd = open("/data/s27-pad-probe.next", O_RDONLY | O_NONBLOCK);
    if (fd < 0) return 0;
    ssize_t n = read(fd, b, sizeof b - 1); close(fd);
    if (n <= 0) return 0;
    b[n] = 0;
    if (b[n-1] == '\n') b[--n] = 0;
    return !strcmp(b, phase);
}
static int arm(const char *instruction)
{
    stage = "arm";
    ui(instruction, "PRESS AND RELEASE OPTIONS TO ARM\nOR UPLOAD THIS PHASE NAME TO THE NEXT FILE\nFIVE SECOND PREPARATION THEN OBSERVATION");
    if (failed) return 0;
    mark("phase_ready", "await_owner_action");
    unsigned long end = now_us() + 120000000UL, next_file = 0;
    int down = 0;
    while (!failed && now_us() < end) {
        uint32_t b = read_state(0);
        if (failed) break;
        if (b & ORBIS_PAD_BUTTON_OPTIONS) down = 1;
        else if (down) { mark("armed", "options_release"); return 1; }
        if (now_us() >= next_file) {
            if (file_arm()) { mark("armed", "owner_file"); return 1; }
            next_file = now_us() + 1000000;
            user_event();
        }
        usleep(100000);
        if (!ps4abi_host_log_ok()) stop("evidence_io_failed");
    }
    if (!failed) stop("owner_arm_timeout");
    return 0;
}
struct phase_plan { const char *name, *instruction; int button, late; };
static const struct phase_plan plan[] = {
    { "initial_neutral", "PAD CONNECTED   HANDS OFF", 0, 0 },
    { "unplug", "UNPLUG USB DURING PREPARATION\nLEAVE CABLE OUT DURING OBSERVATION", 0, 0 },
    { "wired_neutral", "PLUG USB DURING PREPARATION\nLEAVE BUTTONS RELEASED", 0, 0 },
    { "cross", "PRESS AND HOLD CROSS AT HOLD\nRELEASE AT RELEASE", 1, 0 },
    { "circle", "PRESS AND HOLD CIRCLE AT HOLD\nRELEASE AT RELEASE", 1, 0 },
    { "dpad_up", "PRESS AND HOLD DPAD UP AT HOLD\nRELEASE AT RELEASE", 1, 0 },
    { "dpad_right", "PRESS AND HOLD DPAD RIGHT AT HOLD\nRELEASE AT RELEASE", 1, 0 },
    { "dpad_down", "PRESS AND HOLD DPAD DOWN AT HOLD\nRELEASE AT RELEASE", 1, 0 },
    { "dpad_left", "PRESS AND HOLD DPAD LEFT AT HOLD\nRELEASE AT RELEASE", 1, 0 },
    { "ps", "PRESS PS ONCE AT HOLD THEN RELEASE\nRETURN TO THIS TITLE IF SHELL OPENS", 1, 0 },
    { "reconnect", "UNPLUG THEN REPLUG USB IN PREPARATION\nLEAVE BUTTONS RELEASED", 0, 0 },
    { "idle", "WAIT WITH ALL BUTTONS RELEASED", 0, 0 },
    { "late_reader", "WAIT DURING READER PAUSE\nPRESS AND RELEASE CROSS DURING PAUSE", 0, 1 }
};
static void run_phase(const struct phase_plan *p)
{
    phase = p->name;
    if (!arm(p->instruction)) return;
    stage = "prepare"; mark("window_begin", "prepare_5_seconds");
    for (int i = 5; i > 0 && !failed; --i) {
        char detail[200]; snprintf(detail, sizeof detail, "PREPARE %d SECONDS\n%s", i, p->instruction);
        ui("PREPARATION", detail);
        user_event(); usleep(1000000);
    }
    if (failed) return;
    stage = "before";
    /* Reopen only our own handle at connection boundaries; do not reinitialize
     * Pad or change focus to force recovery. Errors remain evidence. */
    if (!strcmp(phase, "wired_neutral") || !strcmp(phase, "reconnect")) close_pad();
    open_pad();
    snapshot();
    if (p->late && !failed) {
        stage = "reader_pause"; mark("window_begin", "no_pad_reads_3_seconds");
        ui("READER PAUSED FOR THREE SECONDS", p->instruction);
        /* No UI pad polling here: Read/ReadState would destroy the late case. */
        for (unsigned i = 0; i < 3 && !failed; ++i) { user_event(); usleep(1000000); }
        stage = "late_first";
        mark("window_begin", "read_before_readstate_after_pause");
        read_state(1);
        if (pad < 0) mark("skip", "pad_handle_unavailable");
    }
    for (unsigned half = 0; half < 2 && !failed; ++half) {
        stage = half ? "release" : p->button ? "hold" : "observe";
        ui(half ? "RELEASE ALL BUTTONS AND WAIT" : p->button ? "HOLD NOW" : "OBSERVE AND WAIT", p->instruction);
        if (failed) break;
        mark("window_begin", "4_seconds");
        if (pad < 0) mark("skip", "pad_handle_unavailable");
        unsigned long end = now_us() + 4000000, next_event = 0, next_history = 0;
        while (!failed && now_us() < end) {
            unsigned long tick = now_us();
            read_state(0);
            if (tick >= next_history) { read_state(1); next_history = tick + 200000; }
            if (tick >= next_event) { user_event(); next_event = tick + 1000000; }
            usleep(50000);
            if (!ps4abi_host_log_ok()) stop("evidence_io_failed");
        }
        mark("window_end", "observation_finished");
    }
    if (!failed) { stage = "after"; snapshot(); mark("phase_end", "observed_not_owner_verified"); }
}
static void availability(void)
{
    /* Resolve names only. Do not call unprototyped SDK void() declarations,
     * load private modules, or infer a safe subscription from an export name. */
    static const char *names[] = { "scePadGetDeviceInfo", "scePadGetCapability", "scePadGetVersionInfo",
        "scePadGetIdleCount", "scePadGetDeviceId", "sceMbusInit", "sceMbusGetDeviceInfo",
        "sceMbusGetDeviceDescription", "sceMbusCreateEvent", "sceMbusReceiveEvent" };
    for (unsigned i = 0; i < sizeof names / sizeof *names; ++i) {
        ps4abi_fn f = ps4abi_resolve(names[i]);
        ps4abi_record("s27", "t_us %lu phase %s stage %s event availability name %s present %u",
            now_us(), phase, stage, names[i], f != 0);
    }
    mark("skip", "pad_extra_getters_signature_unestablished");
    mark("skip", "hid_observed_key_and_private_selector_unestablished_id0_only");
    mark("skip", "mbus_signatures_and_local_subscription_unestablished_no_calls");
    mark("skip", "systemservice_status_event_signatures_unestablished");
    mark("skip", "usb_descriptors_backend_readonly_setup_unestablished_metadata_only");
    mark("skip", "owned_syscall_trace_unavailable_public_to_raw_mapping_open");
}
static void experiment(void)
{
    mark("schema", "2_installed_title_private_raw_capture");
    ps4abi_record("s27", "t_us %lu phase %s stage %s event sdk_layout buttons %u connected %u timestamp %u count %u info_connection %u info_connected %u",
        now_us(), phase, stage, (unsigned)offsetof(OrbisPadData, buttons),
        (unsigned)offsetof(OrbisPadData, connected), (unsigned)offsetof(OrbisPadData, timestamp),
        (unsigned)offsetof(OrbisPadData, count), (unsigned)offsetof(OrbisPadInformation, connectionType),
        (unsigned)offsetof(OrbisPadInformation, connected));
    struct timespec wall;
    if (!clock_gettime(CLOCK_REALTIME, &wall))
        ps4abi_record("s27", "t_us %lu phase %s stage %s event wallclock seconds %ld nanoseconds %ld",
                      now_us(), phase, stage, (long)wall.tv_sec, wall.tv_nsec);
    /* Authorize only the requested firmware. Shared host already stamps it. */
    struct guarded g; guard_fill(&g, 0);
    uint64_t size = 40; memcpy(g.data, &size, 8);
    ps4abi_fn fw = ps4abi_call("s27_firmware", "sceKernelGetSystemSwVersion");
    if (!fw) { stop("firmware_unresolved"); return; }
    unsigned long t = enter("sceKernelGetSystemSwVersion"); errno = 0;
    int rc = ((int (*)(void *))fw)(g.data), e = errno;
    output("sceKernelGetSystemSwVersion", t, rc, e, &g, 40, 0);
    uint32_t version; memcpy(&version, g.data + 36, 4);
    if (failed || rc || version >> 16 != 0x1100) { stop("firmware_requires_11_00"); return; }
    t = enter("screen_open"); errno = 0; rc = screen_open(); e = errno;
    result("screen_open", t, rc, e);
    if (rc < 0) { stop("screen_open_failed"); return; }
    t = enter("sceSystemServiceHideSplashScreen"); errno = 0;
    rc = sceSystemServiceHideSplashScreen(); e = errno;
    result("sceSystemServiceHideSplashScreen", t, rc, e);
    if (rc < 0) { stop("hide_splash_failed"); return; }
    ui("PS4 11 00 INSTALLED TITLE ONLY", "START WITH THE PAD CONNECTED\nNO FOCUS OR PRIVILEGE CHANGES\nEACH PHASE WAITS FOR YOUR OPTIONS PRESS");
    if (failed) return;
    OrbisUserServiceInitializeParams params = { ORBIS_KERNEL_PRIO_FIFO_NORMAL };
    t = enter("sceUserServiceInitialize"); errno = 0;
    rc = sceUserServiceInitialize(&params); e = errno;
    result("sceUserServiceInitialize", t, rc, e);
    /* Even ALREADY_INITIALIZED is not ownership of a fresh local event client. */
    if (rc != 0) { stop("user_initialize_not_owned"); return; }
    users_ready = 1;
    for (unsigned f = 0; f < 2 && !failed; ++f) {
        unsigned fill = f ? 90 : 165; guard_fill(&g, fill);
        t = enter("sceUserServiceGetInitialUser"); errno = 0;
        rc = sceUserServiceGetInitialUser((void *)g.data); e = errno;
        output("sceUserServiceGetInitialUser", t, rc, e, &g, 4, fill);
        if (rc == 0 && !failed) { int32_t id; memcpy(&id, g.data, 4); if (f && user != id) stop("initial_user_changed"); user = id; }
        else stop("initial_user_failed");
    }
    if (user < 0 && !failed) stop("initial_user_invalid");
    if (!failed) {
        t = enter("scePadInit"); errno = 0; rc = scePadInit(); e = errno; result("scePadInit", t, rc, e);
        if (rc != 0) stop("pad_init_failed_no_ownership_changes");
    }
    if (!failed) {
        open_pad();
        t = enter("hid_open"); struct raw r = raw3(5, (long)"/dev/hid", O_RDONLY, 0);
        raw_result("hid_open", t, r); if (!r.cf) hid = (int)r.rc;
        availability();
        for (unsigned i = 0; i < sizeof plan / sizeof *plan && !failed; ++i) run_phase(&plan[i]);
    }
    phase = "cleanup"; stage = "cleanup";
    close_pad();
    if (hid >= 0) {
        t = enter("hid_close"); struct raw r = raw3(6, hid, 0, 0);
        raw_result("hid_close", t, r); hid = -1;
        if (r.cf) stop("hid_close_failed");
    }
    if (users_ready) {
        t = enter("sceUserServiceTerminate"); errno = 0; rc = sceUserServiceTerminate(); e = errno;
        result("sceUserServiceTerminate", t, rc, e); users_ready = 0;
        if (rc) stop("user_terminate_failed");
    }
    if (!failed) ps4abi_record("s27",
        "t_us %lu phase cleanup stage cleanup event complete detail measurements_finished final_seq %lu operation_count %lu",
        now_us(), sequence, sequence);
}
int main(void)
{
    const struct experiment exp = { "s27_pad_probe", experiment, 1800000000UL };
    int publish = 0;
    if (ps4abi_host_arm(exp.budget_us) && ps4abi_host_open() && ps4abi_host_log_ok())
        publish = ps4abi_host_run(&exp);
    publish = ps4abi_host_finish(publish);
    /* finish() flushes/closes before publishing run.end, then disarms watchdog.
     * Do not use exit on this console; owner closes through the normal Shell. */
    if (screen_show("FINISHED", publish ? "DONE   COPY THE PRIVATE RESULT FILE" : "INCOMPLETE   COPY FILE AND KLOG", "CLOSE THIS TITLE THROUGH THE NORMAL SHELL") < 0) { /* klog remains */ }
    for (;;) sleep(1);
}
