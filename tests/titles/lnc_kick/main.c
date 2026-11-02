/* SPDX-License-Identifier: BSD-2-Clause
 * ADR-014 development requester. Only the original LNC IPC launches the title.
 */
#include "launch.h"
#include <orbis/UserService.h>
#include <orbis/libkernel.h>

/* READ 11.00 Sysmodule +0x5d0/+0x800; the SDK declares the getter void. */
extern int sceSysmoduleLoadModuleInternal(uint32_t);
extern int sceSysmoduleGetModuleHandleInternal(uint32_t, int *);
#define SYSTEM_SERVICE 0x80000010U
#define USER_SERVICE 0x80000011U

#ifndef LNC_TITLE_ID
#define LNC_TITLE_ID "TMPS10070"
#endif
_Static_assert(sizeof(LNC_TITLE_ID) == 10, "TITLE_ID must contain nine characters");

void kick_log(const char *event, uint64_t value)
{
    static const char hex[] = "0123456789abcdef";
    char line[160] = "LNCKICK ";
    unsigned at = 8;
    for (unsigned i = 0; i < 120 && event[i]; ++i) line[at++] = event[i];
    line[at++] = ' '; line[at++] = '0'; line[at++] = 'x';
    for (unsigned i = 0; i < 16; ++i)
        line[at++] = hex[(value >> (60 - 4 * i)) & 15];
    line[at++] = '\n'; line[at] = '\0';
    sceKernelDebugOutText(0, line);
    /* Keep the same diagnostics on the harness's redirected stdout. */
    (void)sceKernelWrite(1, line, at);
}

static int title_id(char title[10])
{
    const char fallback[] = LNC_TITLE_ID;
    for (unsigned i = 0; i < sizeof(fallback); ++i) title[i] = fallback[i];
    int fd = sceKernelOpen("/lnc_kick/title_id", 0, 0);
    kick_log("config open", (uint32_t)fd);
    if (fd < 0) {
        /* ENOENT alone permits the compile-time default. */
        if ((uint32_t)fd != 0x80020002U) return -1;
        kick_log("using compile-time TITLE_ID", 0);
    } else {
        char bytes[11];
        size_t count = 0;
        while (count < sizeof(bytes)) {
            size_t n = sceKernelRead(fd, bytes + count, sizeof(bytes) - count);
            kick_log("config read", n);
            if (n > sizeof(bytes) - count) { (void)sceKernelClose(fd); return -1; }
            if (!n) break;
            count += n;
        }
        int rc = sceKernelClose(fd);
        kick_log("config close", (uint32_t)rc);
        if (rc || (count != 9 && (count != 10 || bytes[9] != '\n'))) return -1;
        for (unsigned i = 0; i < 9; ++i) title[i] = bytes[i];
        title[9] = '\0';
    }
    for (unsigned i = 0; i < 9; ++i)
        if (i < 4 ? (title[i] < 'A' || title[i] > 'Z') :
            (title[i] < '0' || title[i] > '9')) return -1;
    kick_log(title, 0);
    return 0;
}

/* Optional dev action. Old one-shot invocations have no action file. */
static int action(void)
{
    int fd = sceKernelOpen("/lnc_kick/action", 0, 0);
    if ((uint32_t)fd == 0x80020002U) return 0;
    if (fd < 0) return -1;
    char bytes[8];
    size_t count = 0;
    while (count < sizeof(bytes)) {
        size_t n = sceKernelRead(fd, bytes + count, sizeof(bytes) - count);
        if (n > sizeof(bytes) - count) { (void)sceKernelClose(fd); return -1; }
        if (!n) break;
        count += n;
    }
    if (sceKernelClose(fd)) return -1;
    if (count == 5 && bytes[0]=='s' && bytes[1]=='t' && bytes[2]=='o' &&
        bytes[3]=='p' && bytes[4]=='\n') return 1;
    if (count == 7 && bytes[0]=='l' && bytes[1]=='a' && bytes[2]=='u' &&
        bytes[3]=='n' && bytes[4]=='c' && bytes[5]=='h' && bytes[6]=='\n') return 0;
    if (count == 6 && bytes[0]=='p' && bytes[1]=='r' && bytes[2]=='o' &&
        bytes[3]=='b' && bytes[4]=='e' && bytes[5]=='\n') return 2;
    if (count == 7 && bytes[0]=='a' && bytes[1]=='b' && bytes[2]=='s' &&
        bytes[3]=='e' && bytes[4]=='n' && bytes[5]=='t' && bytes[6]=='\n') return 3;
    return -1;
}

/* Dev-tool identity probe, never a replacement for service termination.
 * Prison0 supplies eboot PIDs from an exact Sony jail ps snapshot. Read the
 * existing 72-byte appinfo contract and accept exactly one matching app ID.
 * No process is signalled by this Sony requester. */
static int probe_title(int32_t (*get_id)(const char *), const char *title, int32_t app)
{
    kick_log("dev fallback probe v1", (uint32_t)app);
    if (app == -1) { kick_log("dev probe absent", 0); return 0; }
    if (app <= 0) return 6;
    int fd = sceKernelOpen("/lnc_kick/pids", 0, 0);
    if (fd < 0) return 6;
    uint32_t pid = 0, found = 0;
    unsigned digits = 0, records = 0, matches = 0;
    int failure = 0;
    for (;;) {
        char byte;
        size_t n = sceKernelRead(fd, &byte, 1);
        if (n > 1 || (!n && digits)) { failure = 1; break; }
        if (!n) break;
        if (byte >= '0' && byte <= '9') {
            if (++digits > 10 || pid > (2147483647U - (unsigned)(byte - '0')) / 10) {
                failure = 1; break;
            }
            pid = pid * 10 + (unsigned)(byte - '0');
        } else if (byte == '\n' && digits && pid && ++records <= 4096) {
            uint32_t info[18] = {0};
            int rc = sceKernelGetAppInfo(pid, (void *)info); /* 72-byte OrbisAppInfo */
            /* Native drains / a process that exited since ps are not targets.
             * Other errors must not turn a partial scan into a unique match. */
            if (rc && (uint32_t)rc != 0x80020003U && (uint32_t)rc != 0x80020016U) {
                kick_log("dev probe appinfo failed", (uint32_t)rc);
                failure = 1; break;
            }
            if (!rc && info[0] == (uint32_t)app) { found = pid; ++matches; }
            digits = 0; pid = 0;
        } else { failure = 1; break; }
    }
    if (sceKernelClose(fd)) failure = 1;
    if (failure || matches != 1) {
        kick_log("dev probe matching pid count", matches);
        return 6;
    }
    if (get_id(title) != app) { kick_log("dev probe app changed", 0); return 6; }
    kick_log("dev fallback app id", (uint32_t)app);
    kick_log("dev fallback target pid", found);
    kick_log("dev probe complete", 0);
    return 0;
}

static int await_absence(int32_t (*get_id)(const char *), const char *title, int32_t app)
{
    for (unsigned poll = 0; poll <= 30; ++poll) {
        kick_log("dev wait-absent app id", (uint32_t)app);
        if (app == -1) { kick_log("dev wait-absent complete", 0); return 0; }
        if (app < 0) { kick_log("dev wait-absent lookup failed", (uint32_t)app); return 6; }
        if (poll == 30) break;
        if (sceKernelUsleep(1000000)) return 6;
        int32_t next = get_id(title);
        if (next < -1) { kick_log("dev wait-absent lookup failed", (uint32_t)next); return 6; }
        if (next != -1 && next != app) { kick_log("dev wait-absent app changed", (uint32_t)next); return 6; }
        app = next;
    }
    kick_log("dev wait-absent deadline", 30);
    return 6;
}

static void log_app_status(int handle)
{
    /* READ SystemService +0xcaa0: no input, exactly three output words.
     * Peer-selected status is diagnostic only, never a signal authorization. */
    void *address = 0;
    int rc = sceKernelDlsym(handle, "sceLncUtilGetAppStatus", &address);
    if (rc || !address) { kick_log("resolve app status failed", (uint32_t)rc); return; }
    uint32_t status[3] = {0};
    rc = ((int32_t (*)(void *))address)(status);
    kick_log("sceLncUtilGetAppStatus return", (uint32_t)rc);
    if (!rc) {
        kick_log("LNC caller status word0", status[0]);
        kick_log("LNC caller status word1", status[1]);
        kick_log("LNC caller status word2", status[2]);
    }
}

static int stop_title(int handle, const char *title)
{
    /* READ 11.00 SystemService +0x5da0: ForceKillApp(i32) sets force=1
     * on the ordinary synchronous kill IPC. SysCore +0x27087..+0x27198
     * rejects a non-forced kill in an unsuitable app state (0x80aa0003).
     * Keep ShellCore/SysCore responsible for teardown and verify completion.
     * See docs/research/t4-dev-stop.md for the userspace-only READ chain. */
    void *address = 0;
    int rc = sceKernelDlsym(handle, "sceLncUtilGetAppId", &address);
    kick_log("resolve sceLncUtilGetAppId return", (uint32_t)rc);
    if (rc || !address) return 6;
    int32_t (*get_id)(const char *) = (int32_t (*)(const char *))address;
    int32_t app = get_id(title);
    kick_log("sceLncUtilGetAppId return", (uint32_t)app);
    /* -1 is the no-current-instance sentinel; other errors fail closed. */
    if (app != -1) {
        if (app < 0) return 6;
        log_app_status(handle);
        address = 0;
        rc = sceKernelDlsym(handle, "sceLncUtilForceKillApp", &address);
        kick_log("resolve sceLncUtilForceKillApp return", (uint32_t)rc);
        if (rc || !address) return 6;
        int32_t (*kill_app)(int32_t) = (int32_t (*)(int32_t))address;
        /* This can also fail for steadily running titles: force still reaches
         * the missing 652 termination boundary. See the dev-tool fallback in
         * syscore_dev_guest.sh; no signal/permission shortcut belongs here.
         * Retry only this state error, inside the guest's single 60s step.
         * Re-resolve the title after each delay; never kill a stale app ID. */
        for (unsigned attempt = 0; ; ++attempt) {
            rc = kill_app(app);
            kick_log("sceLncUtilForceKillApp return", (uint32_t)rc);
            if (!rc) break;
            if ((uint32_t)rc != 0x80aa0003U) return 6;
            if (attempt == 4) {
                kick_log("dev stop state retries exhausted", attempt + 1);
                return 6;
            }
            kick_log("dev stop state retry", attempt + 1);
            rc = sceKernelUsleep(1000000);
            if (rc) { kick_log("dev stop retry sleep failed", (uint32_t)rc); return 6; }
            app = get_id(title);
            kick_log("sceLncUtilGetAppId before retry", (uint32_t)app);
            if (app == -1) break;
            if (app < 0) return 6;
        }
        app = get_id(title);
        kick_log("sceLncUtilGetAppId after stop", (uint32_t)app);
        if (app != -1) return 6;
    }
    kick_log("dev stop complete", 0);
    return 0;
}

int main(void)
{
    char title[10];
    void *address = 0;
    kick_log("main entered", 0);
    if (title_id(title)) { kick_log("invalid config", 0); return 2; }
    int stopping = action();
    if (stopping < 0) { kick_log("invalid action", 0); return 2; }
    /* Sysmodule loads Ipmi and RegMgr before SystemService's initializer.
     * Direct LoadStartModule skips that dependency walk (kick1 OPLT fault).
     * libSceLncUtil is an export library here, not a separate PRX. */
    kick_log("Sysmodule load SystemService entering", SYSTEM_SERVICE);
    int rc = sceSysmoduleLoadModuleInternal(SYSTEM_SERVICE);
    kick_log("Sysmodule load SystemService return", (uint32_t)rc);
    if (rc) return 3;
    int handle = -1;
    rc = sceSysmoduleGetModuleHandleInternal(SYSTEM_SERVICE, &handle);
    kick_log("Sysmodule SystemService handle return", (uint32_t)rc);
    kick_log("SystemService handle", (uint32_t)handle);
    if (rc || handle < 0) return 3;
    if (stopping == 1) return stop_title(handle, title);
    if (stopping == 2 || stopping == 3) {
        rc = sceKernelDlsym(handle, "sceLncUtilGetAppId", &address);
        if (rc || !address) return 6;
        int32_t (*get_id)(const char *) = (int32_t (*)(const char *))address;
        int32_t app = get_id(title);
        kick_log("sceLncUtilGetAppId return", (uint32_t)app);
        return stopping == 2 ? probe_title(get_id, title, app) : await_absence(get_id, title, app);
    }
    rc = sceKernelDlsym(handle, "sceLncUtilLaunchApp", &address);
    kick_log("resolve sceLncUtilLaunchApp return", (uint32_t)rc);
    kick_log("resolved sceLncUtilLaunchApp", (uintptr_t)address);
    if (rc || !address) return 3;
    launch_app_fn launch = (launch_app_fn)address;

    /* System-process startup can suppress the ordinary preload walk. */
    kick_log("Sysmodule load UserService entering", USER_SERVICE);
    rc = sceSysmoduleLoadModuleInternal(USER_SERVICE);
    kick_log("Sysmodule load UserService return", (uint32_t)rc);
    if (rc) return 4;
    OrbisUserServiceInitializeParams init = { ORBIS_KERNEL_PRIO_FIFO_NORMAL };
    rc = sceUserServiceInitialize(&init);
    kick_log("UserService initialize", (uint32_t)rc);
    if (rc) return 4;
    int32_t user = -1;
    rc = sceUserServiceGetForegroundUser(&user);
    kick_log("foreground user return", (uint32_t)rc);
    if (rc || user < 0) {
        rc = sceUserServiceGetInitialUser(&user);
        kick_log("initial user return", (uint32_t)rc);
    }
    kick_log("user id", (uint32_t)user);
    if (rc || user < 0) return 4;
    struct launch_param param = { sizeof(param), user, 0, 1, 0 };
    kick_log("param size", param.size);
    kick_log("param appAttr (normal)", (uint32_t)param.app_attr);
    kick_log("param enableCrashReport", (uint32_t)param.enable_crash_report);
    kick_log("param checkFlag", param.check_flag);
    kick_log("calling sceLncUtilLaunchApp (argv NULL)", 0);
    rc = launch(title, 0, &param);
    kick_log("sceLncUtilLaunchApp return", (uint32_t)rc);
    /* A nonnegative result is the app ID, not necessarily zero. Never retry. */
    return rc < 0 ? 5 : 0;
}
