/*- SPDX-License-Identifier: BSD-2-Clause */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/proc.h>
#include <sys/malloc.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/sx.h>
#include <vm/vm.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/dev/gc/graphics.h>

static MALLOC_DEFINE(M_ORBIS_GC, "orbis gc", "IB snapshots");

static uint64_t
gc_add(uint64_t current, uint64_t amount)
{
	return (amount > UINT64_MAX - current ? UINT64_MAX : current + amount);
}

int
orbis_gc_ioctl(struct orbis_graphics_file *file, u_long command, void *data,
    struct thread *td)
{
	const struct orbis_gc_submit *submit = data;
	struct orbis_gc_ib *snapshot;
	uint64_t words[8] = {0}, address, bytes = 0;
	unsigned i;
	int error;

	switch (command) {
	case ORBIS_GC_IS_GAME_CLOSED:
		/* READ: sceGnmSysIsGameClosed copies this u32 on ioctl success.
		 * The virtual client remains open after a recoverable packet fault;
		 * only a quarantined address space has lost its execution authority.
		 * Cross-title closure notifications are outside this client model. */
		error = sce_aspace_xlock(file->owner);
		if (error != 0) return (error);
		*(uint32_t *)data = file->owner->gpu_failed ? 1 : 0;
		sx_xunlock(&file->owner->lock);
		return (0);
	case ORBIS_GC_CLIENT:
		*(uint32_t *)data = 1; /* ASSUMED virtual client identity. */
		return (0);
	case ORBIS_GC_PREPARE:
	case ORBIS_GC_EXCEPTION:
		/* ASSUMED inert admission; input unchanged, no fence/event. */
		return (0);
	case ORBIS_GC_SUBMIT_FLIP:
		if (!orbis_gpu_attached()) return (ENOTTY);
		if (((const struct orbis_gc_submit_flip *)data)->zero != 0) return (EINVAL);
		/* S01 accepts token zero: ordinary submit, no display association. */
		/* FALLTHROUGH */
	case ORBIS_GC_SUBMIT:
		break;
	default:
		return (ENOTTY);
	}
	/* MEASURED r71/r72: queue 3. Other queues are outside this contract.
	 * ASSUMED bounded descriptor snapshot, following chapter 09. */
	if (submit->queue != 3 || submit->count > ORBIS_GPU_IB_MAX)
		return (EINVAL);
	snapshot = malloc(ORBIS_GPU_IB_MAX * sizeof(*snapshot), M_ORBIS_GC, M_WAITOK);
	error = 0;
	if (submit->count != 0) {
		error = copyin((const void *)(uintptr_t)submit->descriptors, snapshot,
		    submit->count * sizeof(snapshot[0]));
		if (error != 0)
			goto out;
	}
	for (i = 0; i < submit->count; i++) {
		/* MEASURED S01: undefined bits contain caller stack garbage. */
		snapshot[i].high &= 0xff;
		snapshot[i].words &= 0xfffff;
		address = ((uint64_t)snapshot[i].high << 32) | snapshot[i].low;
		if ((snapshot[i].header != 0xc0023f00 && snapshot[i].header != 0xc0023300) ||
		    (address & 3) != 0 || snapshot[i].words == 0) {
			error = EINVAL;
			goto out;
		}
		error = orbis_graphics_range(td, address, (uint64_t)snapshot[i].words * 4,
		    0x10, true);
		if (error != 0)
			goto out;
		bytes += (uint64_t)snapshot[i].words * 4;
	}
	for (i = 0; i < submit->count; i++) {
		words[0] = i; words[1] = snapshot[i].header;
		words[2] = ((uint64_t)snapshot[i].high << 32) | snapshot[i].low;
		words[3] = (uint64_t)snapshot[i].words * 4;
		words[4] = file->submits + 1; words[5] = submit->queue;
		orbis_graphics_trace(ORBIS_GC, "ib-admit", command, words);
	}
	if (command == ORBIS_GC_SUBMIT_FLIP)
		error = orbis_gc_forward_flip(td, snapshot, submit->count,
		    ((const struct orbis_gc_submit_flip *)data)->token);
	else
		error = orbis_gc_forward(td, snapshot, submit->count);
	if (error != 0)
		goto out;
	/* Latest sanitized snapshot plus saturating totals; failed batches change
	 * nothing. No pointers or DCB/CCB content are retained or dereferenced. */
	memcpy(file->last, snapshot, submit->count * sizeof(snapshot[0]));
	file->last_count = submit->count;
	file->submits = gc_add(file->submits, 1);
	file->ibs = gc_add(file->ibs, submit->count);
	file->bytes = gc_add(file->bytes, bytes);
	words[0] = submit->queue;
	words[1] = submit->count;
	words[3] = file->submits;
	words[4] = file->ibs;
	words[5] = file->bytes;
	orbis_graphics_trace(ORBIS_GC, "submit", command, words);
	for (i = 0; i < submit->count; i++) {
		words[0] = i;
		words[1] = snapshot[i].header;
		words[2] = ((uint64_t)snapshot[i].high << 32) | snapshot[i].low;
		words[3] = (uint64_t)snapshot[i].words * 4;
		words[4] = file->submits;
		words[5] = 0;
		orbis_graphics_trace(ORBIS_GC, "ib", command, words);
	}
out:
	free(snapshot, M_ORBIS_GC);
	return (error);
}
