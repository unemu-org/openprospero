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
	unsigned char current[SCE_REGMGR_LEGACY_BYTES + SCE_REGMGR_USER_BYTES];
};
_Static_assert(sizeof(struct regmgr_record) < 64 * 1024, "bounded registry file");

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
static inline uint32_t
regmgr_schema(void)
{
	uint32_t crc = ~0U, fields[4];
	const struct sce_regmgr_policy *p;

	for (unsigned int i = 0; i < SCE_REGMGR_NPOLICIES; i++) {
		p = &sce_regmgr_policies[i];
		fields[0] = p->id;
		fields[1] = p->type;
		fields[2] = p->size;
		fields[3] = (uint32_t)sce_regmgr_overlay_offset(p);
		for (unsigned int j = 0; j < 4; j++)
			for (unsigned int k = 0; k < 4; k++)
				crc = regmgr_crc_byte(crc, fields[j] >> (8 * k));
	}
	return (~crc);
}

static inline uint32_t
regmgr_crc(const struct regmgr_record *r)
{
	const unsigned char *bytes = (const unsigned char *)r;
	uint32_t crc = ~0U;

	for (unsigned int i = 0; i < sizeof(*r); i++)
		crc = regmgr_crc_byte(crc, i >= 20 && i < 24 ? 0 : bytes[i]);
	return (~crc);
}

static inline void
regmgr_seal(struct regmgr_record *r, uint64_t sequence, uint32_t schema)
{
	memcpy(r->header, "OPREG001", 8);
	le32enc(r->header + 8, 1);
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
	int offset;

	if (memcmp(r->header, "OPREG001", 8) != 0 ||
	    le32dec(r->header + 8) != 1 ||
	    le32dec(r->header + 12) != sizeof(*r) ||
	    le32dec(r->header + 16) != schema ||
	    le64dec(r->header + 24) == 0 ||
	    le32dec(r->header + 20) != regmgr_crc(r))
		return (false);
	for (unsigned int i = 0; i < sizeof(r->present) * 8; i++) {
		if ((r->present[i / 8] & (1U << (i % 8))) == 0)
			continue;
		if (i >= SCE_REGMGR_NPOLICIES)
			return (false);
		p = &sce_regmgr_policies[i];
		offset = sce_regmgr_overlay_offset(p);
		if (offset < 0 || (unsigned int)offset > sizeof(r->current) ||
		    p->size > sizeof(r->current) - offset)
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
