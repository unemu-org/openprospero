/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Gnm compute-queue argument checks (S35 batch 10). Plain functions without
 * kernel state, so host tests can include this header directly.
 * Evidence: docs/research/s35-compute-queues.md (READ libSceGnmDriver 11.00).
 */
#ifndef _ORBIS_GC_QUEUE_H_
#define _ORBIS_GC_QUEUE_H_

/* Ring size in dwords, as log2. READ: Gnm passes floor(log2(size in dwords))
 * of a power-of-two size. ASSUMED bounds: at least one four-dword packet, at
 * most 16 MiB, the largest ring the runtime snapshots (SPEC QUEUE_MAP). */
#define ORBIS_GC_QUEUE_LOG2_MIN 2
#define ORBIS_GC_QUEUE_LOG2_MAX 22
#define ORBIS_GC_QUEUE_VA_LIMIT (1ULL << 40)

/*
 * READ sceGnmMapComputeQueue (+0x3cf0) and sceGnmUnmapComputeQueue (+0x3f30):
 * a global pipe 0..6 is split into me = (global >> 2) + 1 and pipe = global & 3;
 * the virtual queue id is 1 + queue + 8 * global, so 1..56. Gnm rejects a
 * global pipe above 6 and a queue above 7 before any ioctl.
 */
static inline int
orbis_gc_queue_id(uint32_t me, uint32_t pipe, uint32_t queue, unsigned *id)
{
	unsigned global;

	if (me < 1 || me > 2 || pipe > 3 || queue > 7)
		return (EINVAL);
	global = (me - 1) * 4 + pipe;
	if (global > 6)
		return (EINVAL);
	*id = 1 + queue + 8 * global;
	return (0);
}

/*
 * The map argument (0xc030810d, 0xc030811a). READ: Gnm checks the ring is
 * 256-byte aligned and the read pointer 4-byte aligned; the priority word is
 * stored only for 0xc030811a (at most 1) and is uninitialised stack for
 * 0xc030810d, so it is ignored there. The doorbell field is the base VA of
 * the caller's /dev/gc page. The read pointer may not alias ring bytes.
 */
static inline int
orbis_gc_queue_map_check(const struct orbis_gc_map_queue *m, bool priority,
    unsigned *id)
{
	uint64_t bytes;
	int error;

	error = orbis_gc_queue_id(m->me, m->pipe, m->queue, id);
	if (error != 0)
		return (error);
	if (m->vqid != *id)
		return (EINVAL);
	if (priority && m->priority > 1)
		return (EINVAL);
	if (m->ring_log2 < ORBIS_GC_QUEUE_LOG2_MIN ||
	    m->ring_log2 > ORBIS_GC_QUEUE_LOG2_MAX)
		return (EINVAL);
	bytes = 4ULL << m->ring_log2;
	if (m->ring == 0 || (m->ring & 0xff) != 0 ||
	    m->ring >= ORBIS_GC_QUEUE_VA_LIMIT ||
	    bytes > ORBIS_GC_QUEUE_VA_LIMIT - m->ring)
		return (EINVAL);
	if (m->rptr == 0 || (m->rptr & 3) != 0 ||
	    m->rptr > ORBIS_GC_QUEUE_VA_LIMIT - 4 ||
	    (m->rptr + 4 > m->ring && m->rptr < m->ring + bytes))
		return (EINVAL);
	if (m->doorbell == 0 || (m->doorbell & 3) != 0 ||
	    m->doorbell > ORBIS_GC_QUEUE_VA_LIMIT - 4 * ORBIS_GC_QUEUES)
		return (EINVAL);
	return (0);
}

/* The doorbell word of queue id. READ +0x5b1d (after a successful map):
 * base + 4 * (queue + 8 * (pipe + 4 * me) - 0x20), that is base + 4 * (id - 1). */
static inline uint64_t
orbis_gc_queue_doorbell(uint64_t base, unsigned id)
{
	return (base + 4ULL * (id - 1));
}

#endif
