/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Title-facing VM trophy ABI, ADR-017. READ evidence and error constants:
 * docs/research/t6-vm-trophy-library.md. Payloads we do not interpret stay opaque.
 */
#ifndef OP_VMLIB_TROPHY_H
#define OP_VMLIB_TROPHY_H

#include <stddef.h>
#include <stdint.h>

#define TROPHY_API __attribute__((visibility("default")))
#define TROPHY_ERROR(name, value) enum { name = (int32_t)(value) }
TROPHY_ERROR(SCE_NP_TROPHY_ERROR_NOT_INITIALIZED, 0x80551601u);
TROPHY_ERROR(SCE_NP_TROPHY_ERROR_INVALID_ARGUMENT, 0x80551604u);
TROPHY_ERROR(SCE_NP_TROPHY_ERROR_EXCEEDS_MAX, 0x80551606u);
TROPHY_ERROR(SCE_NP_TROPHY_ERROR_INVALID_HANDLE, 0x80551608u);
TROPHY_ERROR(SCE_NP_TROPHY_ERROR_INVALID_CONTEXT, 0x80551609u);
TROPHY_ERROR(SCE_NP_TROPHY_ERROR_INVALID_TROPHY_ID, 0x8055160au);
TROPHY_ERROR(SCE_NP_TROPHY_ERROR_INVALID_GROUP_ID, 0x8055160bu);
TROPHY_ERROR(SCE_NP_TROPHY_ERROR_NOT_REGISTERED, 0x8055160fu);
TROPHY_ERROR(SCE_NP_TROPHY_ERROR_ALREADY_REGISTERED, 0x80551610u);
TROPHY_ERROR(SCE_NP_TROPHY_ERROR_CONTEXT_ALREADY_EXISTS, 0x80551613u);
TROPHY_ERROR(SCE_NP_TROPHY_ERROR_ICON_FILE_NOT_FOUND, 0x80551614u);
TROPHY_ERROR(SCE_NP_TROPHY_ERROR_INVALID_NP_SERVICE_LABEL, 0x80551621u);
TROPHY_ERROR(SCE_NP_TROPHY_ERROR_CONTEXT_EXCEEDS_MAX, 0x80551623u);
TROPHY_ERROR(SCE_NP_TROPHY_ERROR_HANDLE_EXCEEDS_MAX, 0x80551624u);
TROPHY_ERROR(SCE_NP_TROPHY_ERROR_INVALID_USER_ID, 0x80551625u);
#undef TROPHY_ERROR

struct trophy_game_details {
	uint64_t size;
	uint8_t payload[1176];
};
struct trophy_game_data {
	uint64_t size;
	uint8_t payload[24];
};
struct trophy_group_details {
	uint64_t size;
	int32_t group_id;
	uint8_t payload[1172];
};
struct trophy_group_data {
	uint64_t size;
	int32_t group_id;
	uint8_t payload[28];
};
struct trophy_details {
	uint64_t size;
	int32_t trophy_id;
	uint8_t payload[1164];
};
struct trophy_data {
	uint64_t size;
	int32_t trophy_id;
	uint8_t payload[12];
};
struct trophy_screenshot_target {
	int32_t context;
	int32_t trophy_id;
};
struct trophy_unlock_flags {
	uint32_t words[4];
};
struct trophy_module_param {
	uint64_t size;
	uint32_t magic;
	uint32_t version;
	uint32_t sdk_version;
	uint32_t reserved14;
	uint64_t reserved18;
};

TROPHY_API int sceNpTrophyCreateContext(int32_t *, int32_t, uint32_t, uint64_t);
TROPHY_API int sceNpTrophyDestroyContext(int32_t);
TROPHY_API int sceNpTrophyCreateHandle(int32_t *);
TROPHY_API int sceNpTrophyDestroyHandle(int32_t);
TROPHY_API int sceNpTrophyAbortHandle(int32_t);
TROPHY_API int sceNpTrophyGetGameIcon(int32_t, int32_t, void *, size_t *);
TROPHY_API int sceNpTrophyGetGroupIcon(int32_t, int32_t, int32_t, void *, size_t *);
TROPHY_API int sceNpTrophyGetTrophyIcon(int32_t, int32_t, int32_t, void *, size_t *);
TROPHY_API int sceNpTrophyGetGameInfo(int32_t, int32_t,
    struct trophy_game_details *, struct trophy_game_data *);
TROPHY_API int sceNpTrophyGetGroupInfo(int32_t, int32_t, int32_t,
    struct trophy_group_details *, struct trophy_group_data *);
TROPHY_API int sceNpTrophyGetTrophyInfo(int32_t, int32_t, int32_t,
    struct trophy_details *, struct trophy_data *);
TROPHY_API int sceNpTrophyRegisterContext(int32_t, int32_t, uint64_t);
TROPHY_API int sceNpTrophyCaptureScreenshot(int32_t,
    const struct trophy_screenshot_target *, uint32_t);
TROPHY_API int sceNpTrophyShowTrophyList(int32_t, int32_t);
TROPHY_API int sceNpTrophyUnlockTrophy(int32_t, int32_t, int32_t, int32_t *);
TROPHY_API int sceNpTrophyGetTrophyUnlockState(int32_t, int32_t,
    struct trophy_unlock_flags *, uint32_t *);

/* DT_INIT/DT_FINI entry points, excluded from the export contract. */
int trophy_init(size_t, const void *, void *);
int trophy_fini(size_t, const void *, void *);

#include "trophy_layout.h"
#endif
