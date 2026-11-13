/*-
 * SPDX-License-Identifier: BSD-2-Clause
 */
#ifndef _COMPAT_SCE_SCE_REGMGR_H_
#define _COMPAT_SCE_SCE_REGMGR_H_

/* READ names; measured mappings and provisional choices: t2-regmgr.md. */
#define SCE_REGMGR_PARAM          0x800d0202U
#define SCE_REGMGR_PRM_REGID      0x800d0203U
#define SCE_REGMGR_PRM_HASH       0x800d0204U
#define SCE_REGMGR_PRM_TYPE       0x800d0207U
#define SCE_REGMGR_PRM_SIZE       0x800d0208U
#define SCE_REGMGR_COPYIN         0x800d020fU
#define SCE_REGMGR_COPYOUT        0x800d0210U
#define SCE_REGMGR_NOTSUPPORTED   0x800d0219U
#define SCE_REGMGR_NO_OVERLAY     0xffffffffU

struct sce_regmgr_policy {
	uint32_t id;
	uint16_t type, size;
	uint32_t marker, user_offset;
	const unsigned char *initial, *current;
};

/* Owner decision 2026-10-30: current-value admission (durable since 2026-10-31). IDs reached
 * by eula2 setup (s27-home.md); type/size/defaults remain in the policy.
 * Measured USER templates additionally carry compiler-bounded offsets. */
static const uint32_t sce_regmgr_overlay_ids[] = {
	0x02040000U, /* SYSTEM_initialize */
	0x23010000U, 0x23020000U, 0x23030000U, /* BD menu/sound/caption */
	0x230a0000U, 0x230b0000U, 0x230c0000U  /* DVD menu/sound/caption */
};
#define SCE_REGMGR_OVERLAY_KEYS \
	(sizeof(sce_regmgr_overlay_ids) / sizeof(sce_regmgr_overlay_ids[0]))

static inline int
sce_regmgr_overlay_index(uint32_t id)
{
	unsigned int i;

	for (i = 0; i < SCE_REGMGR_OVERLAY_KEYS; i++)
		if (sce_regmgr_overlay_ids[i] == id)
			return ((int)i);
	return (-1);
}

#define SCE_REGMGR_LEGACY_BYTES (SCE_REGMGR_OVERLAY_KEYS * 4)

/* Title write allowlist and version-1 storage offsets. SYSTEM admission
 * covers every known policy key (supervisor decision 2026-11-13).
 * r189 observes original userspace setting NET_AP_ssid;
 * provenance/access limits: docs/research/rpd-regmgr.md. The store migrates
 * the original layout before publishing a loaded generation. */
static const struct {
	uint32_t id;
	uint16_t type, size;
} sce_regmgr_byte_settings[] = {
	{ 0x142d0200U, 1, 33 } /* NET_AP_ssid */
};
#define SCE_REGMGR_SETTING_BYTES 33
#define SCE_REGMGR_FIXED_BYTES \
	(SCE_REGMGR_LEGACY_BYTES + SCE_REGMGR_SETTING_BYTES)

static inline int
sce_regmgr_setting_offset(const struct sce_regmgr_policy *key)
{
	unsigned int i, offset = 0;

	for (i = 0; i < sizeof(sce_regmgr_byte_settings) /
	    sizeof(sce_regmgr_byte_settings[0]); i++) {
		if (key->id == sce_regmgr_byte_settings[i].id &&
		    key->type == sce_regmgr_byte_settings[i].type &&
		    key->size == sce_regmgr_byte_settings[i].size)
			return ((int)offset);
		offset += sce_regmgr_byte_settings[i].size;
	}
	return (-1);
}

static inline int
sce_regmgr_overlay_offset(const struct sce_regmgr_policy *key)
{
	int index;

	if (key->user_offset != SCE_REGMGR_NO_OVERLAY)
		return ((int)(SCE_REGMGR_FIXED_BYTES + key->user_offset));
	index = sce_regmgr_overlay_index(key->id);
	if (index >= 0)
		return (index * 4);
	index = sce_regmgr_setting_offset(key);
	return (index < 0 ? -1 : (int)SCE_REGMGR_LEGACY_BYTES + index);
}

/* READ: libSceRegMgr@11.00#0x14c5..0x14eb; output is inline at +12. */
struct sce_regmgr_int_packet {
	uint64_t token;
	uint32_t selector, value;
};
_Static_assert(sizeof(struct sce_regmgr_int_packet) == 16,
    "RegMgr NonSys integer packet");
_Static_assert(__offsetof(struct sce_regmgr_int_packet, value) == 12,
    "RegMgr NonSys integer output offset");

/* READ: libSceRegMgr@11.00#0x16a7..0x16c8; padding is not initialized.
 * Payload is inline at +24, not a pointer. Never copy padding back out.
 */
struct sce_regmgr_bytes_packet {
	uint64_t token;
	uint32_t selector, padding;
	uint64_t capacity;
};
_Static_assert(sizeof(struct sce_regmgr_bytes_packet) == 24,
    "RegMgr NonSys byte header");
_Static_assert(__offsetof(struct sce_regmgr_bytes_packet, capacity) == 16,
    "RegMgr NonSys capacity offset");

#endif
