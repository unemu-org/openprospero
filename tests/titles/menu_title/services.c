/* SPDX-License-Identifier: BSD-2-Clause
 * Kit declarations plus the local, userspace-read 11.00 ABI. No libc startup.
 */
#include "menu.h"
#include "services_1100.h"
#include <orbis/SaveData.h>
#include <orbis/UserService.h>
#include <orbis/libkernel.h>

static char answers[SERVICE_LINES][SERVICE_LINE_SIZE];
static unsigned count, used;
static int ran;

unsigned services_count(void) { return count; }
const char *services_line(unsigned index) { return index < count ? answers[index] : ""; }

static void append(const char *s, unsigned size)
{
    for (unsigned i = 0; i < size && s[i] && used + 1 < SERVICE_LINE_SIZE; ++i) {
        unsigned char c = (unsigned char)s[i];
        answers[count][used++] = c >= 32 && c <= 126 ? (char)c : '?';
    }
    answers[count][used] = 0;
}

static void hex(uint32_t value)
{
    static const char digits[] = "0123456789abcdef";
    char number[11] = "0x00000000";
    for (unsigned i = 0; i < 8; ++i) number[2 + i] = digits[(value >> (28 - 4 * i)) & 15];
    append(number, sizeof(number));
}

static void begin(const char *name, int rc)
{
    used = 0;
    append(name, SERVICE_LINE_SIZE);
    append(" ", 1);
    hex((uint32_t)rc);
    append(" ", 1);
}

static void finish(void)
{
    char logline[SERVICE_LINE_SIZE + 10] = "S28MENU ";
    unsigned at = 8;
    for (unsigned i = 0; i < used; ++i) logline[at++] = answers[count][i];
    logline[at++] = '\n';
    logline[at] = 0;
    /* Match menu_log: DebugOutText receives the completed raw text. */
    sceKernelDebugOutText(0, logline);
    ++count;
}

static void result(const char *name, int rc, const char *answer)
{
    begin(name, rc);
    append(answer, SERVICE_LINE_SIZE);
    finish();
}

static void unavailable(const char *answer)
{
    used = 0;
    append(answer, SERVICE_LINE_SIZE);
    finish();
}

static uint32_t word(const uint8_t *bytes)
{
    return (uint32_t)bytes[0] | (uint32_t)bytes[1] << 8 |
        (uint32_t)bytes[2] << 16 | (uint32_t)bytes[3] << 24;
}

static void app_query(void)
{
    MenuSystemStatus status = {0};
    int rc = sceSystemServiceGetStatus(&status);
    begin("sceSystemServiceGetStatus", rc);
    if (rc == 0) {
        append("RAW0 ", 5); hex(word(status.reserved));
        append(" RAW4 ", 6); hex(word(status.reserved + 4));
        append(" RAW8 ", 6); hex(status.reserved[8]);
    } else append("FAILED", 6);
    finish();

    MenuAppStatus app = {0};
    rc = sceSystemServiceGetAppStatus(&app);
    begin("sceSystemServiceGetAppStatus", rc);
    if (rc >= 0) {
        append("RAW0 ", 5); hex(word(app.reserved));
        append(" RAW4 ", 6); hex(word(app.reserved + 4));
        append(" RAW8 ", 6); hex(word(app.reserved + 8));
    } else append("FAILED", 6);
    finish();
}

static void np_query(int32_t user)
{
    if (user == ORBIS_USER_SERVICE_USER_ID_INVALID) {
        unavailable("sceNpGetState rc NA SKIPPED NO INITIAL USER");
        unavailable("sceNpGetOnlineId rc NA SKIPPED NO INITIAL USER");
        return;
    }
    /* The normal PRX start initializes NP. Neither getter requires a title ID,
     * secret, callback registration or callback pumping. Do not reinitialize. */
    int32_t state = 0;
    int rc = sceNpGetState(user, &state);
    begin("sceNpGetState", rc);
    if (rc >= 0) hex((uint32_t)state);
    else append(rc == (int32_t)0x80550002 ? "NOT INITIALIZED" : "FAILED", SERVICE_LINE_SIZE);
    finish();

    MenuNpOnlineId online_id = {{0}};
    rc = sceNpGetOnlineId(user, &online_id);
    begin("sceNpGetOnlineId", rc);
    if (rc >= 0) append(online_id.bytes, sizeof(online_id.bytes));
    else append(rc == (int32_t)0x80550002 ? "NOT INITIALIZED" : "FAILED", SERVICE_LINE_SIZE);
    finish();
}

static void save_query(int32_t user)
{
    int rc = sceSaveDataInitialize3(0);
    result("sceSaveDataInitialize3", rc, rc ? "FAILED" : "READY");
    if (rc != 0) return;
    if (user == ORBIS_USER_SERVICE_USER_ID_INVALID) {
        unavailable("sceSaveDataMount2 rc NA SKIPPED NO INITIAL USER");
        return;
    }

    OrbisSaveDataDirName directory = { "S28SERVICES" };
    OrbisSaveDataMount2 mount = {0};
    OrbisSaveDataMountResult mounted = {0};
    mount.userId = user;
    mount.dirName = &directory;
    mount.blocks = ORBIS_SAVE_DATA_BLOCKS_MIN2;
    mount.mountMode = ORBIS_SAVE_DATA_MOUNT_MODE_RDWR | ORBIS_SAVE_DATA_MOUNT_MODE_CREATE2;
    rc = sceSaveDataMount2(&mount, &mounted);
    begin("sceSaveDataMount2", rc);
    append(rc ? "FAILED" : mounted.mountPathName, sizeof(mounted.mountPathName));
    finish();
    if (rc == MENU_SAVE_DATA_ERROR_NOT_FOUND) {
        /* This title's SDK predates CREATE2; ask for CREATE explicitly. */
        mount.mountMode = ORBIS_SAVE_DATA_MOUNT_MODE_RDWR | MENU_SAVE_DATA_MOUNT_MODE_CREATE;
        rc = sceSaveDataMount2(&mount, &mounted);
        begin("sceSaveDataMount2 CREATE", rc);
        append(rc ? "FAILED" : mounted.mountPathName, sizeof(mounted.mountPathName));
        finish();
    }
    if (rc != 0) return;

    OrbisSaveDataMountPoint point = {0};
    char path[sizeof(point.data) + sizeof("/probe.txt")] = {0};
    unsigned length = 0;
    while (length < sizeof(point.data) && mounted.mountPathName[length]) {
        point.data[length] = mounted.mountPathName[length];
        path[length] = mounted.mountPathName[length];
        ++length;
    }
    if (length == sizeof(point.data) || !length || path[0] != '/') {
        unavailable("SaveData file rc NA SKIPPED INVALID MOUNT POINT");
        goto unmount;
    }
    const char suffix[] = "/probe.txt";
    for (unsigned i = 0; i < sizeof(suffix); ++i) path[length + i] = suffix[i];

    /* sceKernelOpen takes native Orbis/FreeBSD flags: WRONLY=1, CREAT=0x200,
     * TRUNC=0x400. The SDK's musl <fcntl.h> uses Linux flags and is unsuitable
     * for this direct API (there is no libc open/errno/TLS path here). */
    int fd = sceKernelOpen(path, 0x601, 0600);
    result("sceKernelOpen", fd, "SAVE WRITE");
    if (fd < 0) goto unmount;
    static const char payload[] = "S28MENU";
    size_t written = sceKernelWrite(fd, payload, sizeof(payload) - 1);
    result("sceKernelWrite", (int32_t)written,
        written == sizeof(payload) - 1 ? "7 BYTES" : "FAILED OR SHORT WRITE");
    rc = sceKernelClose(fd);
    result("sceKernelClose", rc, "SAVE WRITE");
    if (rc != 0) goto unmount;

    fd = sceKernelOpen(path, 0, 0); /* Native RDONLY. */
    result("sceKernelOpen", fd, "SAVE READ");
    if (fd < 0) goto unmount;
    char readback[sizeof(payload)] = {0};
    size_t got = sceKernelRead(fd, readback, sizeof(readback));
    int matches = written == sizeof(payload) - 1 && got == sizeof(payload) - 1;
    if (got <= sizeof(readback)) {
        for (unsigned i = 0; i < got; ++i)
            if (readback[i] != payload[i]) matches = 0;
    }
    begin("sceKernelRead", (int32_t)got);
    if (got <= sizeof(readback)) {
        append("BYTES ", 6);
        hex((uint32_t)got);
        append(" ", 1);
        append(readback, (unsigned)got);
        append(matches ? " MATCH" : " MISMATCH", 9);
    } else append("FAILED", 6);
    finish();
    result("sceKernelClose", sceKernelClose(fd), "SAVE READ");

unmount:
    result("sceSaveDataUmount", sceSaveDataUmount(&point), "SAVE END");
}

void services_run(void)
{
    if (ran) return;
    ran = 1;
    app_query();

    int32_t user = ORBIS_USER_SERVICE_USER_ID_INVALID;
    int rc = sceUserServiceGetInitialUser(&user);
    begin("sceUserServiceGetInitialUser", rc);
    if (rc == 0) hex((uint32_t)user);
    else { user = ORBIS_USER_SERVICE_USER_ID_INVALID; append("FAILED", 6); }
    finish();

    np_query(user);

    OrbisUserServiceLoginUserIdList users = {0};
    rc = sceUserServiceGetLoginUserIdList(&users);
    begin("sceUserServiceGetLoginUserIdList", rc);
    if (rc == 0) {
        for (unsigned i = 0; i < ORBIS_USER_SERVICE_MAX_LOGIN_USERS; ++i) {
            if (i) append(" ", 1);
            hex((uint32_t)users.userId[i]);
        }
    } else append("FAILED", 6);
    finish();

    if (user != ORBIS_USER_SERVICE_USER_ID_INVALID) {
        char name[ORBIS_USER_SERVICE_MAX_USER_NAME_LENGTH + 1] = {0};
        rc = sceUserServiceGetUserName(user, name, sizeof(name));
        begin("sceUserServiceGetUserName", rc);
        if (rc == 0) {
            hex((uint32_t)user);
            append(" ", 1);
            append(name, sizeof(name));
        } else append("FAILED", 6);
        finish();
    } else unavailable("sceUserServiceGetUserName rc NA SKIPPED NO INITIAL USER");
    save_query(user);
}
