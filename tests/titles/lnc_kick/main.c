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

int main(void)
{
    char title[10];
    void *address = 0;
    kick_log("main entered", 0);
    if (title_id(title)) { kick_log("invalid config", 0); return 2; }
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
