/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Gnm compute queues on /dev/gc (S35 batch 10): map, unmap and the doorbell
 * ioctl. The kernel only admits a queue and announces it to the runtime
 * (QUEUE_MAP/QUEUE_UNMAP, graphics/protocol/SPEC.md); the runtime reads the
 * ring, executes it and stores the read pointer. Ring, read pointer and
 * doorbell page reach the runtime as ordinary exported GPU memory with every
 * submit/kick (gc_exec.c), using the existing export/admission path.
 * Layouts and evidence: docs/research/s35-compute-queues.md.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/lock.h>
#include <sys/proc.h>
#include <sys/refcount.h>
#include <sys/sx.h>
#include <vm/vm.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <machine/atomic.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/dev/gc/graphics.h>
#include <compat/orbis/dev/gc/gc_queue.h>

#define GC_QUEUE_MAP_MESSAGE 0x32
#define GC_QUEUE_UNMAP_MESSAGE 0x34

/* The doorbell word must lie in this file's doorbell page as the caller
 * mapped it (Gnm passes the VA of its mmapped /dev/gc page, READ +0x5a87),
 * and the page must carry the GPU-W attribute that exports it. */
static int
gc_queue_doorbell_page(struct thread *td, struct orbis_graphics_file *file,
    uint64_t va)
{
	vm_map_t map = &td->td_proc->p_vmspace->vm_map;
	vm_map_entry_t entry;
	int error = EINVAL;

	vm_map_lock_read(map);
	if (vm_map_lookup_entry(map, va, &entry) &&
	    (entry->eflags & (MAP_ENTRY_GUARD | MAP_ENTRY_IS_SUB_MAP)) == 0 &&
	    entry->object.vm_object == file->ram &&
	    entry->offset + (va - entry->start) + 4 <= ORBIS_GPU_PAGE)
		error = 0;
	vm_map_unlock_read(map);
	if (error == 0)
		error = orbis_graphics_range(td, va, 4, 0x20, true);
	return (error);
}

/* Graphics sx held on entry and on return; dropped across the transport like
 * the other synchronous controls. The caller marked its slot busy first. */
static int
gc_queue_send(struct sce_proc *sp, uint64_t epoch, uint16_t type,
    const void *body, size_t size, uint32_t ctx)
{
	int error;

	orbis_graphics_leave();
	error = orbis_gpu_send_owned(sp, epoch, ctx, type, body, size, 0, NULL, NULL);
	orbis_graphics_enter();
	return (error);
}

static int
gc_queue_map(struct orbis_graphics_file *file, bool priority,
    const struct orbis_gc_map_queue *m, struct thread *td)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct orbis_gc_queue *q;
	struct {
		uint32_t ctx, queue, pipe, slot, priority, ring_log2;
		uint64_t ring, rptr, doorbell;
	} body;
	uint64_t doorbell, words[8] = {0};
	unsigned id;
	int error;

	_Static_assert(sizeof(body) == 48, "QUEUE_MAP body");
	error = orbis_gc_queue_map_check(m, priority, &id);
	if (error != 0)
		return (error);
	q = &file->queue[id - 1];
	/* One hardware queue serves one ring until it is unmapped. ASSUMED
	 * EBUSY for a second map of a mapped identity. */
	if (q->state != ORBIS_GC_QUEUE_FREE)
		return (EBUSY);
	doorbell = orbis_gc_queue_doorbell(m->doorbell, id);
	error = gc_queue_doorbell_page(td, file, doorbell);
	/* The command processor fetches the ring and stores the read pointer. */
	if (error == 0)
		error = orbis_graphics_range(td, m->ring, 4ULL << m->ring_log2, 0x10, true);
	if (error == 0)
		error = orbis_graphics_range(td, m->rptr, 4, 0x20, true);
	if (error != 0)
		return (error);
	/* A newly mapped hardware queue starts with read and write pointers at
	 * zero. The page keeps the word of an earlier mapping of this identity:
	 * reset it, so the runtime never acquires stale work. ASSUMED: on
	 * hardware this word is a doorbell register, not memory. */
	if (suword32((void *)(uintptr_t)doorbell, 0) != 0)
		return (EFAULT);
	q->state = ORBIS_GC_QUEUE_BUSY;
	q->dwords = 1U << m->ring_log2;
	q->doorbell = doorbell;
	q->ctx = 0;
	q->epoch = 0;
	/* Without a runtime there is no execution at all; admission still holds
	 * the identity, like the submit path admits without one. */
	if (orbis_gpu_attached()) {
		error = orbis_gpu_context(td);
		/* Export the queue memory even when no graphics IB is submitted. */
		if (error == 0)
			error = orbis_gc_forward(td, NULL, 0, 0);
		if (error == 0) {
			body.ctx = sp->gpu_context;
			body.queue = id;
			body.pipe = (m->me - 1) * 4 + m->pipe;
			body.slot = m->queue;
			body.priority = priority ? m->priority : 0;
			body.ring_log2 = m->ring_log2 + 2;
			body.ring = m->ring;
			body.rptr = m->rptr;
			body.doorbell = doorbell;
			q->ctx = sp->gpu_context;
			q->epoch = sp->gpu_epoch;
			orbis_gpu_control_begin(sp);
			error = gc_queue_send(sp, q->epoch, GC_QUEUE_MAP_MESSAGE, &body,
			    sizeof(body), q->ctx);
			orbis_gpu_control_end(sp);
			if (error == 0) {
				q->image = sp; refcount_acquire(&sp->refs);
				orbis_gc_queue_watch(sp, id, doorbell);
			}
		}
	}
	if (error != 0) {
		memset(q, 0, sizeof(*q));
		return (error);
	}
	q->state = ORBIS_GC_QUEUE_MAPPED;
	words[0] = id; words[1] = m->ring; words[2] = q->dwords;
	words[3] = m->rptr; words[4] = doorbell; words[5] = q->ctx;
	orbis_graphics_trace(ORBIS_GC, "queue-map", priority ?
	    ORBIS_GC_MAP_QUEUE_PRIORITY : ORBIS_GC_MAP_QUEUE, words);
	return (0);
}

/* Graphics sx held. Drain accepted work before withdrawing a queue, using
 * its retained image rather than curproc (last close may be in another process).
 * Controls also prevent the direct-store poll from acquiring younger work. */
static int
gc_queue_release(struct orbis_gc_queue *q, unsigned id)
{
	struct sce_proc *sp = q->image;
	struct { uint32_t ctx, queue; } body = {q->ctx, id};
	int error = 0;

	q->state = ORBIS_GC_QUEUE_BUSY;
	if (sp != NULL) {
		orbis_gpu_control_begin(sp);
		orbis_gc_queue_watch(sp, id, 0);
		if (sp->gpu_context == q->ctx && sp->gpu_epoch == q->epoch &&
		    !atomic_load_acq_int(&sp->gpu_retired))
			error = gc_queue_send(sp, q->epoch, GC_QUEUE_UNMAP_MESSAGE,
			    &body, sizeof(body), q->ctx);
		orbis_gpu_control_end(sp);
	}
	memset(q, 0, sizeof(*q));
	if (sp != NULL) sce_proc_release(sp);
	return (error);
}

void
orbis_gc_queue_destroy(struct orbis_graphics_file *file)
{
	unsigned i;

	for (i = 0; i < ORBIS_GC_QUEUES; i++)
		if (file->queue[i].state == ORBIS_GC_QUEUE_MAPPED)
			(void)gc_queue_release(&file->queue[i], i + 1);
}

static int
gc_queue_unmap(struct orbis_graphics_file *file,
    const struct orbis_gc_unmap_queue *u)
{
	struct orbis_gc_queue *q;
	uint64_t words[8] = {0};
	unsigned id;
	int error;

	error = orbis_gc_queue_id(u->me, u->pipe, u->queue, &id);
	if (error != 0) return (error);
	q = &file->queue[id - 1];
	if (q->state != ORBIS_GC_QUEUE_MAPPED) return (EINVAL);
	error = gc_queue_release(q, id);
	words[0] = id; words[1] = error;
	orbis_graphics_trace(ORBIS_GC, "queue-unmap", ORBIS_GC_UNMAP_QUEUE, words);
	return (error);
}

/* READ sceGnmDingDong (+0x3f60): the first call after each sceGnmSubmitDone
 * passes the write pointer through this ioctl instead of storing it, and
 * stores nothing when the ioctl fails. So the kernel performs that store.
 * Forward an empty SUBMIT through the existing FIFO to service compute-only
 * work. Direct stores are serviced by the mapped-queue watch (gc_exec.c). */
static int
gc_queue_ding_dong(struct orbis_graphics_file *file,
    const struct orbis_gc_ding_dong *d, struct thread *td)
{
	struct orbis_gc_queue *q;
	unsigned id;
	int error;

	error = orbis_gc_queue_id(d->me, d->pipe, d->queue, &id);
	if (error != 0)
		return (error);
	q = &file->queue[id - 1];
	if (q->state != ORBIS_GC_QUEUE_MAPPED || d->offset >= q->dwords)
		return (EINVAL);
	/* Admission may drop graphics sx. Keep this identity busy until the
	 * kick is accepted and the pointer published. A capacity/gate failure
	 * must not publish work behind a failed DingDong ioctl. */
	q->state = ORBIS_GC_QUEUE_BUSY;
	/* Admission stores the shared word after preparation succeeds and before
	 * committing the acquired pointer. A failed store must admit no new work. */
	error = orbis_gc_kick(td, id, d->offset, q->doorbell);
	q->state = ORBIS_GC_QUEUE_MAPPED;
	return (error);
}

int
orbis_gc_queue_ioctl(struct orbis_graphics_file *file, u_long command,
    void *data, struct thread *td)
{
	switch (command) {
	case ORBIS_GC_MAP_QUEUE:
	case ORBIS_GC_MAP_QUEUE_PRIORITY:
		return (gc_queue_map(file, command == ORBIS_GC_MAP_QUEUE_PRIORITY,
		    data, td));
	case ORBIS_GC_UNMAP_QUEUE:
		return (gc_queue_unmap(file, data));
	case ORBIS_GC_DING_DONG:
		return (gc_queue_ding_dong(file, data, td));
	default:
		return (ENOTTY);
	}
}
