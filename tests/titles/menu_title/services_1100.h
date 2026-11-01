/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef S28_SERVICES_1100_H
#define S28_SERVICES_1100_H
#include <stdint.h>

/* Derived from decrypted PS4 11.00 userspace, module-relative virtual offsets.
 * See README.md for writes, reply layouts, prerequisites and return paths.
 * Keep these separate from the SDK's void placeholders. */

/* libSceSystemService.sprx+0xe40: clears 0x88 bytes, then writes offsets 0..8. */
typedef struct { uint8_t reserved[136]; } MenuSystemStatus;
/* libSceSystemService.sprx+0x46d0: copies three words from a 12-byte reply. */
typedef struct { uint8_t reserved[12]; } MenuAppStatus;
/* libSceNpManager.sprx+0x18720: copies exactly 20 bytes, not the 36-byte IPC reply.
 * No subdivision of this representation is needed by this probe. */
typedef struct { char bytes[20]; } MenuNpOnlineId;

/* libSceSaveData.sprx+0x1a5b7 picks the mode normaliser by compiled SDK. Only
 * the SDK >= 0x04500000 one (+0x1f220) adds CREATE (0x4) to CREATE2; this
 * title's older SDK keeps CREATE2 alone, and ShellCore (+0x6cd27) then answers
 * a missing save with 0x809f8022, which +0x35430 maps to 0x809f0008. */
#define MENU_SAVE_DATA_MOUNT_MODE_CREATE 0x4
#define MENU_SAVE_DATA_ERROR_NOT_FOUND ((int32_t)0x809f0008)

/* libSceSystemService.sprx+0xe40; nonnull output, 136 bytes; returns zero. */
int32_t sceSystemServiceGetStatus(MenuSystemStatus *status);
/* libSceSystemService.sprx+0x46d0; output, 12 bytes; negative errors preserve it. */
int32_t sceSystemServiceGetAppStatus(MenuAppStatus *status);
/* libSceNpManager.sprx+0x17550; user ID, output word (4 bytes). */
int32_t sceNpGetState(int32_t user, int32_t *state);
/* libSceNpManager.sprx+0x18720; user ID, output (20 bytes). */
int32_t sceNpGetOnlineId(int32_t user, MenuNpOnlineId *online_id);

_Static_assert(sizeof(MenuSystemStatus) == 136, "11.00 system status size");
_Static_assert(sizeof(MenuAppStatus) == 12, "11.00 app status size");
_Static_assert(sizeof(MenuNpOnlineId) == 20, "11.00 online ID size");
_Static_assert(sizeof(int32_t) == 4, "11.00 NP state size");
#endif
