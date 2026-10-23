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

struct sce_regmgr_policy {
	uint32_t id;
	uint16_t type, size;
	uint32_t marker;
	const unsigned char *initial, *current;
};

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
