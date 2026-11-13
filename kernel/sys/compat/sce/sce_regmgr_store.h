/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * OpenProspero format, not a Sony disk ABI. See s28-regmgr-persist.md.
 * Include after the generated immutable policy. No native-endian disk fields.
 */
#ifndef _SCE_REGMGR_STORE_H_
#define _SCE_REGMGR_STORE_H_
struct regmgr_record {
	unsigned char header[32];
	unsigned char present[(SCE_REGMGR_NPOLICIES + 7) / 8];
	unsigned char current[SCE_REGMGR_POLICY_BYTES];
};
/* Version 1 had two exact layouts: pre-round-3, then the SSID extension.
 * Version 2 retains the round-3 prefix and appends all other policy currents. */
#define SCE_REGMGR_V1_BASE_SIZE \
	(__offsetof(struct regmgr_record, current) + \
	 SCE_REGMGR_LEGACY_BYTES + SCE_REGMGR_USER_BYTES)
#define SCE_REGMGR_V1_SSID_SIZE \
	(SCE_REGMGR_V1_BASE_SIZE + SCE_REGMGR_SETTING_BYTES)
_Static_assert(sizeof(struct regmgr_record) < 96 * 1024, "bounded registry file");

static inline bool
regmgr_record_size(uint64_t size)
{
	return (size == sizeof(struct regmgr_record) ||
	    size == SCE_REGMGR_V1_BASE_SIZE || size == SCE_REGMGR_V1_SSID_SIZE);
}

/* All callers read shared currents. Admission is separate from storage:
 * title writes still require sce_regmgr_overlay_offset() membership. */
static inline int
regmgr_current_offset(const struct sce_regmgr_policy *key)
{
	unsigned int offset = SCE_REGMGR_FIXED_BYTES + SCE_REGMGR_USER_BYTES;
	int old = sce_regmgr_overlay_offset(key);

	if (old >= 0)
		return (old);
	for (const struct sce_regmgr_policy *p = sce_regmgr_policies; p < key; p++)
		if (sce_regmgr_overlay_offset(p) < 0)
			offset += p->size;
	return ((int)offset);
}

static inline uint32_t
regmgr_crc_byte(uint32_t crc, unsigned char byte)
{
	crc ^= byte;
	for (unsigned int i = 0; i < 8; i++)
		crc = (crc >> 1) ^ (0xedb88320U & (0U - (crc & 1)));
	return (crc);
}

/* Bind bitmap positions, types, capacities and offsets to this policy. A
 * changed layout requires an explicit migration, never fresh defaults. */
static inline int
regmgr_previous_offset(const struct sce_regmgr_policy *p)
{
	if (p->user_offset != SCE_REGMGR_NO_OVERLAY)
		return ((int)(SCE_REGMGR_LEGACY_BYTES + p->user_offset));
	return (sce_regmgr_overlay_index(p->id) < 0 ? -1 :
	    sce_regmgr_overlay_index(p->id) * 4);
}

static inline uint32_t
regmgr_layout_schema(unsigned int size)
{
	uint32_t crc = ~0U, fields[4];
	const struct sce_regmgr_policy *p;

	for (unsigned int i = 0; i < SCE_REGMGR_NPOLICIES; i++) {
		p = &sce_regmgr_policies[i];
		fields[0] = p->id;
		fields[1] = p->type;
		fields[2] = p->size;
		fields[3] = (uint32_t)(size == SCE_REGMGR_V1_BASE_SIZE ?
		    regmgr_previous_offset(p) : size == SCE_REGMGR_V1_SSID_SIZE ?
		    sce_regmgr_overlay_offset(p) : regmgr_current_offset(p));
		for (unsigned int j = 0; j < 4; j++)
			for (unsigned int k = 0; k < 4; k++)
				crc = regmgr_crc_byte(crc, fields[j] >> (8 * k));
	}
	return (~crc);
}

static inline uint32_t
regmgr_schema(void)
{
	return (regmgr_layout_schema(sizeof(struct regmgr_record)));
}

static inline uint32_t
regmgr_crc_size(const struct regmgr_record *r, unsigned int size)
{
	const unsigned char *bytes = (const unsigned char *)r;
	uint32_t crc = ~0U;

	for (unsigned int i = 0; i < size; i++)
		crc = regmgr_crc_byte(crc, i >= 20 && i < 24 ? 0 : bytes[i]);
	return (~crc);
}

static inline uint32_t
regmgr_crc(const struct regmgr_record *r)
{
	return (regmgr_crc_size(r, sizeof(*r)));
}

static inline void
regmgr_seal(struct regmgr_record *r, uint64_t sequence, uint32_t schema)
{
	memcpy(r->header, "OPREG001", 8);
	le32enc(r->header + 8, 2);
	le32enc(r->header + 12, sizeof(*r));
	le32enc(r->header + 16, schema);
	le64enc(r->header + 24, sequence);
	le32enc(r->header + 20, regmgr_crc(r));
}

static inline bool
regmgr_valid(const struct regmgr_record *r, uint32_t schema)
{
	const struct sce_regmgr_policy *p;
	const unsigned char *s, *end;
	unsigned int size = le32dec(r->header + 12);
	bool previous = size == SCE_REGMGR_V1_BASE_SIZE ||
	    size == SCE_REGMGR_V1_SSID_SIZE;
	int offset;

	if (memcmp(r->header, "OPREG001", 8) != 0 ||
	    le32dec(r->header + 8) != (previous ? 1U : 2U) ||
	    !regmgr_record_size(size) ||
	    le32dec(r->header + 16) != (previous ?
	    regmgr_layout_schema(size) : schema) ||
	    le64dec(r->header + 24) == 0 ||
	    le32dec(r->header + 20) != regmgr_crc_size(r, size))
		return (false);
	for (unsigned int i = 0; i < sizeof(r->present) * 8; i++) {
		if ((r->present[i / 8] & (1U << (i % 8))) == 0)
			continue;
		if (i >= SCE_REGMGR_NPOLICIES)
			return (false);
		p = &sce_regmgr_policies[i];
		offset = size == SCE_REGMGR_V1_BASE_SIZE ? regmgr_previous_offset(p) :
		    previous ? sce_regmgr_overlay_offset(p) : regmgr_current_offset(p);
		if (offset < 0 || (unsigned int)offset > size -
		    __offsetof(struct regmgr_record, current) ||
		    p->size > size - __offsetof(struct regmgr_record, current) - offset)
			return (false);
		if (p->type != 1)
			continue;
		s = r->current + offset;
		end = memchr(s, 0, p->size);
		if (end == NULL)
			return (false);
		while (end < s + p->size)
			if (*end++ != 0)
				return (false);
	}
	return (true);
}

/* Validate the old record first. Preserve all presence bits and currents,
 * clear new storage, then normalize for equal-sequence comparison. No I/O:
 * the next normal commit publishes v2 through temp/fsync/rename. */
static inline void
regmgr_upgrade(struct regmgr_record *r, uint32_t schema)
{
	unsigned int size = le32dec(r->header + 12);
	unsigned int old_bytes = SCE_REGMGR_FIXED_BYTES + SCE_REGMGR_USER_BYTES;

	if (size == sizeof(*r))
		return;
	if (size == SCE_REGMGR_V1_BASE_SIZE) {
		memmove(r->current + SCE_REGMGR_FIXED_BYTES,
		    r->current + SCE_REGMGR_LEGACY_BYTES, SCE_REGMGR_USER_BYTES);
		memset(r->current + SCE_REGMGR_LEGACY_BYTES, 0, SCE_REGMGR_SETTING_BYTES);
	}
	memset(r->current + old_bytes, 0, sizeof(r->current) - old_bytes);
	regmgr_seal(r, le64dec(r->header + 24), schema);
}

struct thread;
struct vnode;
int sce_regmgr_store_open(struct thread *, struct vnode **);
void sce_regmgr_store_close(struct vnode *);
/* ENOENT means missing; EFTYPE means invalid type/length, not an I/O fault. */
int sce_regmgr_store_read(struct vnode *, unsigned int, struct regmgr_record *);
/* renamed means rename may have changed namespace/durability, even if rename
 * or directory sync returns an error. ERELOOKUP retries do not set it. */
int sce_regmgr_store_write(struct vnode *, unsigned int,
    const struct regmgr_record *, bool *renamed);
#endif
