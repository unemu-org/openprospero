/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_SBL_SRV_H_
#define _COMPAT_SCE_SBL_SRV_H_

/* READ request identities/envelopes; ASSUMED VM record format (ADR-016).
 * This record is deliberately self-contained, with no Sony key material. */
#define SCE_SBL_SAVE_GENERATE 0x40845303UL
#define SCE_SBL_SAVE_CONVERT 0xc0845302UL
#define SCE_SBL_KEYSTONE_VERIFY 0xc0a84b01UL
#define SCE_SBL_KEYSTONE_VERIFY2 0xc0a84b02UL
#define SCE_SBL_SAVE_TAG "OPSBLSK1"
struct sce_sbl_save_record {
	uint8_t tag[8];
	uint8_t key[32];
	uint8_t reserved[56];
};
struct sce_sbl_save_request {
	struct sce_sbl_save_record record;
	uint8_t key[32];
	int32_t status;
};
struct sce_sbl_keystone_request {
	uint8_t opaque[164];
	int32_t status;
};
_Static_assert(sizeof(struct sce_sbl_save_record) == 96, "sbl save record size");
_Static_assert(__builtin_offsetof(struct sce_sbl_save_record, key) == 0x08,
    "sbl record key offset");
_Static_assert(__builtin_offsetof(struct sce_sbl_save_record, reserved) == 0x28,
    "sbl record reserved offset");
_Static_assert(sizeof(struct sce_sbl_save_request) == 132, "sbl save size");
_Static_assert(__builtin_offsetof(struct sce_sbl_save_request, key) == 0x60,
    "sbl converted key offset");
_Static_assert(__builtin_offsetof(struct sce_sbl_save_request, status) == 0x80,
    "sbl save status offset");
_Static_assert(sizeof(struct sce_sbl_keystone_request) == 168, "sbl keystone size");
_Static_assert(__builtin_offsetof(struct sce_sbl_keystone_request, status) == 0xa4,
    "sbl keystone status offset");

#ifdef _KERNEL
int sce_sbl_srv_load(void);
void sce_sbl_srv_unload(void);
bool sce_sbl_srv_busy(void);
#endif
#endif
