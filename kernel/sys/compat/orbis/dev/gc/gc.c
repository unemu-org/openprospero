/*- SPDX-License-Identifier: BSD-2-Clause */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/proc.h>
#include <sys/malloc.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/sx.h>
#include <sys/mman.h>
#include <vm/vm.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <vm/vm_extern.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/dev/gc/graphics.h>

static MALLOC_DEFINE(M_ORBIS_GC, "orbis gc", "IB snapshots");

static uint64_t
gc_add(uint64_t current, uint64_t amount)
{
	return (amount > UINT64_MAX - current ? UINT64_MAX : current + amount);
}

static int
gc_submit_status(struct orbis_graphics_file *file, void *data, struct thread *td)
{
	vm_offset_t address = ORBIS_GC_STATUS_VA;
	int error;

	/* MEASURED t6_gc_title_init.expected: same VA fe0100000 after DT_INIT,
	 * including a second fd; prot R, u32 0. One mapping per address space,
	 * shared across fds, inherited with the VM on fork, fresh on exec.
	 * Native VM reclaims it on exit; no cdev/module callbacks or page holds.
	 * ASSUMED: 16 KiB extent, maximum R, no later submit throttling, and
	 * ENOMEM for an occupied slot before creation. Never replace that slot.
	 * Userspace must retain this process-lifetime mapping, like Gnm does. */
	error = orbis_graphics_aspace_xlock(file->owner);
	if (error != 0)
		return (error);
	if (!file->owner->gc_status_mapped) {
		error = vm_mmap_object(&td->td_proc->p_vmspace->vm_map, &address,
		    ORBIS_GPU_PAGE, VM_PROT_READ, VM_PROT_READ,
		    MAP_ANON | MAP_PRIVATE | MAP_FIXED | MAP_EXCL, NULL, 0, FALSE, td);
		if (error == 0)
			file->owner->gc_status_mapped = true;
	}
	sx_xunlock(&file->owner->lock);
	if (error == 0)
		*(uint64_t *)data = address;
	return (error);
}

int
orbis_gc_ioctl(struct orbis_graphics_file *file, u_long command, void *data,
    struct thread *td)
{
	const struct orbis_gc_submit *submit = data;
	struct orbis_gc_ib *snapshot;
	const struct orbis_gc_ring_sizes *rings = data;
	const struct orbis_gc_mip_stats *mip = data;
	uint64_t words[8] = {0}, address, bytes = 0;
	unsigned i;
	int error;

	switch (command) {
	case ORBIS_GC_SUBMIT_DONE:
		/* MEASURED S01 G9: {u32 0} succeeds. READ G+1720/6090:
		 * a submission/suspension boundary, not a completion request.
		 * ASSUMED no suspension pending in this virtual client. Do not
		 * send work, write fences, consume flip tokens or post events. */
		return (*(const uint32_t *)data == 0 ? 0 : EINVAL);
	case ORBIS_GC_TCA_CONFIG:
		/* MEASURED retail title, t6_gc_title_init.expected: untouched
		 * output, ENODEV. READ G+3919/64a0: initialization tolerates it. */
		return (ENODEV);
	case ORBIS_GC_CU_MASK:
		/* MEASURED S01 and t6_gc_title_init title probes: raw masks. */
		*(struct orbis_gc_cu_mask *)data = (struct orbis_gc_cu_mask){{0x200, 0x200, 0, 0}};
		return (0);
	case ORBIS_GC_SUBMIT_STATUS:
		return (gc_submit_status(file, data, td));
	case ORBIS_GC_RING_SIZES:
		/* READ public wrapper: 4..8 MiB, in 1 MiB steps, divided by 256.
		 * ASSUMED admission only; execution/GS ring backing stays in opgpu. */
		if (rings->reserved != 0 || rings->esgs < 0x4000 || rings->esgs > 0x8000 ||
		    rings->gsvs < 0x4000 || rings->gsvs > 0x8000 ||
		    (rings->esgs & 0xfff) != 0 || (rings->gsvs & 0xfff) != 0)
			return (EINVAL);
		file->ring_sizes = *rings;
		return (0);
	case ORBIS_GC_MIP_STATS:
		/* READ Initialize calls DisableMipStatsReport: 10001 then 128 zero
		 * bytes. No reports exist in this profile. Setup/reset remain errors. */
		if (mip->operation != 0x10001)
			return (ENOTTY);
		if (mip->address != 0 || mip->limit != 0 || mip->control != 0)
			return (ENOTTY);
		for (i = 0; i < nitems(mip->reserved); i++)
			if (mip->reserved[i] != 0)
				return (EINVAL);
		return (0);
	case ORBIS_GC_IS_GAME_CLOSED:
		/* READ: sceGnmSysIsGameClosed copies this u32 on ioctl success.
		 * The virtual client remains open after a recoverable packet fault;
		 * only a quarantined address space has lost its execution authority.
		 * Cross-title closure notifications are outside this client model. */
		error = orbis_graphics_aspace_xlock(file->owner);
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
	case ORBIS_GC_MAP_QUEUE:
	case ORBIS_GC_MAP_QUEUE_PRIORITY:
	case ORBIS_GC_UNMAP_QUEUE:
	case ORBIS_GC_DING_DONG:
		return (orbis_gc_queue_ioctl(file, command, data, td));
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
	/* READ title GnmDriver+3860/8b0: queue 0; MEASURED S01 S2/S4.
	 * MEASURED r71/r72 compositor: queue 3. Both use the existing runtime
	 * graphics queue 0; other ioctl queues remain outside this contract.
	 * ASSUMED bounded descriptor snapshot, following chapter 09. */
	if ((submit->queue != 0 && submit->queue != 3) || submit->count > ORBIS_GPU_IB_MAX)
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
		    submit->queue, ((const struct orbis_gc_submit_flip *)data)->token);
	else
		error = orbis_gc_forward(td, snapshot, submit->count, submit->queue);
	if (error != 0)
		goto out;
	/* Admission counters, not execution/completion counters. The queue owns
	 * descriptors and memory authority before success; it acquires command
	 * bytes only at ordered execution. Failed admission changes no counters. */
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
