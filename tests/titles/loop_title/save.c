/* SPDX-License-Identifier: BSD-2-Clause */
#include "loop.h"
#include "abi.h"
#include <orbis/SaveData.h>
#include <orbis/UserService.h>

int loop_save(int32_t user, uint64_t *old, uint64_t *next)
{
    *old = *next = 0;
    int rc = sceSaveDataInitialize3(0);
    loop_call("sceSaveDataInitialize3", rc);
    if (rc) return rc;
    if (user == ORBIS_USER_SERVICE_USER_ID_INVALID) {
        loop_call("save_skipped_no_user_local", LOOP_LOCAL_ERROR);
        return LOOP_LOCAL_ERROR;
    }
    OrbisSaveDataDirName directory = { "OPLOOP" };
    OrbisSaveDataMount2 mount = {0};
    OrbisSaveDataMountResult mounted = {0};
    mount.userId = user; mount.dirName = &directory;
    mount.blocks = ORBIS_SAVE_DATA_BLOCKS_MIN2;
    mount.mountMode = ORBIS_SAVE_DATA_MOUNT_MODE_RDWR | ORBIS_SAVE_DATA_MOUNT_MODE_CREATE2;
    rc = sceSaveDataMount2(&mount, &mounted);
    loop_call("sceSaveDataMount2", rc);
    if (rc == LOOP_SAVE_NOT_FOUND) {
        mount.mountMode = ORBIS_SAVE_DATA_MOUNT_MODE_RDWR | LOOP_SAVE_CREATE;
        rc = sceSaveDataMount2(&mount, &mounted);
        loop_call("sceSaveDataMount2_CREATE", rc);
    }
    if (rc) return rc;

    OrbisSaveDataMountPoint point = {0};
    char path[sizeof(point.data) + sizeof("/counter.bin")] = {0};
    unsigned length = 0;
    while (length < sizeof(point.data) && mounted.mountPathName[length]) {
        point.data[length] = path[length] = mounted.mountPathName[length]; ++length;
    }
    if (!length || length == sizeof(point.data) || path[0] != '/') {
        rc = LOOP_LOCAL_ERROR;
        loop_call("save_invalid_mount_local", rc);
        goto unmount;
    }
    const char suffix[] = "/counter.bin";
    for (unsigned i = 0; i < sizeof(suffix); ++i) path[length + i] = suffix[i];
    int fd = sceKernelOpen(path, 0, 0); /* Native Orbis RDONLY, no libc errno. */
    loop_call("save_read_open", fd);
    if (fd >= 0) {
        unsigned char bytes[9] = {0}; /* Reject truncated/trailing/corrupt data. */
        size_t got = sceKernelRead(fd, bytes, sizeof(bytes));
        loop_call("save_read_bytes", (int32_t)got);
        rc = sceKernelClose(fd);
        loop_call("save_read_close", rc);
        if (rc) goto unmount;
        if (got != 8) {
            rc = got > sizeof(bytes) ? (int32_t)got : LOOP_LOCAL_ERROR;
            loop_call("save_invalid_read_local_or_error", rc);
            goto unmount;
        }
        for (unsigned i = 0; i < 8; ++i) *old |= (uint64_t)bytes[i] << (8 * i);
    } else if (fd != LOOP_FILE_NOT_FOUND) { rc = fd; goto unmount; }
    if (*old == UINT64_MAX) {
        rc = LOOP_LOCAL_ERROR;
        loop_call("save_counter_overflow_local", rc);
        goto unmount;
    }
    /* menu_title's VM-proven fallback: native RDWR|CREAT and mode 0444.
     * Exactly eight bytes replace an existing valid eight-byte counter. */
    fd = sceKernelOpen(path, 0x202, 0444);
    loop_call("save_write_open", fd);
    if (fd < 0) { rc = fd; goto unmount; }
    unsigned char bytes[8];
    uint64_t candidate = *old + 1;
    for (unsigned i = 0; i < 8; ++i) bytes[i] = (unsigned char)(candidate >> (8 * i));
    size_t wrote = sceKernelWrite(fd, bytes, sizeof(bytes));
    loop_call("save_write_bytes", (int32_t)wrote);
    rc = sceKernelClose(fd);
    loop_call("save_write_close", rc);
    if (wrote != sizeof(bytes)) {
        if (!rc) rc = wrote > sizeof(bytes) ? (int32_t)wrote : LOOP_LOCAL_ERROR;
        loop_call("save_short_write_local_or_error", rc);
    }
    if (!rc) *next = candidate;
unmount:;
    int end = sceSaveDataUmount(&point);
    loop_call("sceSaveDataUmount", end);
    return rc ? rc : end;
}
