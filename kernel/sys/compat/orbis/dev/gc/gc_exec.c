/*- SPDX-License-Identifier: BSD-2-Clause */
/* Runtime admission/export only. This file never fetches PM4 or stores labels.
 * A synchronous, bounded single submit keeps aspace mutation/fork serialized.
 * Export all GPU-visible mappings, wire their physical pages, then revoke every
 * MAP before dropping a page/object reference. CPU PROT_NONE is not GPU denial.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mman.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/time.h>
#include <sys/ucred.h>
#include <vm/vm.h>
#include <vm/vm_kern.h>
#include <vm/vm_param.h>
#include <vm/pmap.h>
#include <vm/vm_extern.h>
#include <vm/vm_map.h>
#include <vm/vm_object.h>
#include <vm/vm_page.h>
#include <dev/virtio/opgpu/opgpu.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_event.h>
#include <compat/orbis/dev/gc/graphics.h>

static MALLOC_DEFINE(M_GC_EXEC, "gc exec", "held GPU exports");
static uint64_t next_context;
#define GC_MAX_PAGES (262144) /* bounded 1 GiB export on amd64 */
struct gc_export {
	struct gc_export *next;
	vm_object_t object;
	vm_page_t *pages;
	unsigned count;
	uint64_t va, size, exported;
	uint32_t attr;
};
static struct gc_export *quarantine;
static u_int quarantined;
bool
orbis_gc_pinned(void)
{
	return (atomic_load_acq_int(&quarantined) != 0);
}
struct gc_target { struct proc *process; struct sce_proc *state; };

static int
gc_send(uint64_t epoch, uint32_t ctx, uint16_t type, const void *body, size_t size,
    uint64_t submit_id, struct gc_target *target);

static void
gc_event(void *arg, const void *frame, size_t size)
{
	struct gc_target *target = arg;
	struct timeval tv;
	uint32_t width, selector;
	uint64_t us;

	if (size != 44) return;
	memcpy(&width, (const char *)frame + 36, 4);
	memcpy(&selector, (const char *)frame + 40, 4);
	if (selector != 2 || (width != 4 && width != 8)) return;
	/* The calling syscall owns the process and pins this image's sce_proc.
	 * Never use the transport/interrupt thread's curproc or a PID lookup. */
	if (target->process->p_sysent != sce_exec_sysvec ||
	    target->process->p_emuldata != target->state) return;
	atomic_thread_fence_acq();
	microuptime(&tv);
	us = (uint64_t)tv.tv_sec * 1000000 + tv.tv_usec;
	(void)sce_event_post(target->process, -14, 0x41,
	    ((us & 0x0000ffffffffffffULL) << 16) | 0x41);
}

static int
gc_send(uint64_t epoch, uint32_t ctx, uint16_t type, const void *body, size_t size,
    uint64_t submit_id, struct gc_target *target)
{
	return (orbis_gpu_send(epoch, ctx, type, body, size, submit_id,
	    target != NULL ? gc_event : NULL, target));
}

int
orbis_gpu_send(uint64_t epoch, uint32_t ctx, uint16_t type, const void *body,
    size_t size, uint64_t submit_id,
    void (*receive)(void *, const void *, size_t), void *arg)
{
	struct opgpu_transfer x = {0};
	struct opgpu_header *h;
	char *frame;
	int error;

	frame = malloc(sizeof(*h) + size, M_GC_EXEC, M_WAITOK | M_ZERO);
	h = (struct opgpu_header *)frame;
	h->type = type;
	memcpy(frame + sizeof(*h), body, size);
	x.frame = frame; x.size = sizeof(*h) + size; x.epoch = epoch;
	x.ctx = ctx; x.submit_id = submit_id;
	x.receive = receive; x.arg = arg;
	if (type == 0x31 && size == 32) {
		x.wait_flip = true;
		memcpy(&x.videoout, (const char *)body + 4, 4);
		memcpy(&x.buffer_index, (const char *)body + 8, 4);
		memcpy(&x.flip_arg, (const char *)body + 16, 8);
	}
	error = opgpu_transfer(&x);
	free(frame, M_GC_EXEC);
	return (error);
}

/* A GPU-W alias must fault the same private object that the CPU will see.
 * Mirror vm_map_lookup's NEEDS_COPY/object materialization under the map lock,
 * without broadening the user's CPU protection (not even transiently). */
static int
gc_object(vm_map_t map, uint64_t va, uint64_t *end, bool write,
    vm_object_t *object, vm_ooffset_t *offset, uint32_t *cpu)
{
	vm_map_entry_t entry;
	vm_object_t old;
	vm_size_t size;
	struct ucred *cred;

	vm_map_lock(map);
	if (!vm_map_lookup_entry(map, va, &entry) ||
	    (entry->eflags & (MAP_ENTRY_GUARD | MAP_ENTRY_IS_SUB_MAP)) != 0) {
		vm_map_unlock(map); return (EFAULT);
	}
	size = entry->end - entry->start;
	if (write && (entry->eflags & MAP_ENTRY_NEEDS_COPY) != 0) {
		if (entry->cred == NULL) {
			cred = curthread->td_ucred; crhold(cred);
			if (!swap_reserve_by_cred(size, cred)) {
				crfree(cred); vm_map_unlock(map); return (ENOMEM);
			}
			entry->cred = cred;
		}
		old = entry->object.vm_object;
		vm_object_shadow(&entry->object.vm_object, &entry->offset, size, entry->cred, false);
		if (old == entry->object.vm_object) {
			swap_release_by_cred(size, entry->cred); crfree(entry->cred);
		}
		entry->cred = NULL;
		entry->eflags &= ~MAP_ENTRY_NEEDS_COPY;
	}
	if (entry->object.vm_object == NULL) {
		entry->object.vm_object = vm_object_allocate_anon(atop(size), NULL, entry->cred);
		entry->offset = 0; entry->cred = NULL;
	}
	*object = entry->object.vm_object;
	vm_object_reference(*object);
	*offset = entry->offset + va - entry->start;
	*end = MIN(*end, entry->end);
	*cpu = entry->protection;
	vm_map_unlock(map);
	return (0);
}

static void
gc_unpin(struct gc_export *list)
{
	struct gc_export *next;
	while (list != NULL) {
		next = list->next;
		vm_page_unhold_pages(list->pages, list->count);
		vm_object_deallocate(list->object);
		free(list->pages, M_GC_EXEC); free(list, M_GC_EXEC);
		list = next;
	}
}

static int
gc_pin(struct thread *td, struct gc_export **list)
{
	struct sce_aspace *sa = sce_proc_get(td->td_proc)->aspace;
	struct sce_mmap_attr *attr;
	struct gc_export *r;
	vm_map_t map = &td->td_proc->p_vmspace->vm_map;
	vm_offset_t alias;
	vm_ooffset_t offset;
	uint64_t va, end;
	uint32_t cpu;
	unsigned pages = 0;
	int error, n;

	TAILQ_FOREACH(attr, &sa->mmap_attrs, link) {
		if ((attr->gpu_prot & 0x30) == 0 || attr->kind == SCE_MMAP_RESERVATION ||
		    (attr->kind == SCE_MMAP_POOL && !attr->committed)) continue;
		if (attr->start >= (1ULL << 40) || attr->end > (1ULL << 40)) return (EFAULT);
		for (va = attr->start; va < attr->end; va = end) {
			end = attr->end;
			r = malloc(sizeof(*r), M_GC_EXEC, M_WAITOK | M_ZERO);
			error = gc_object(map, va, &end, (attr->gpu_prot & 0x20) != 0,
			    &r->object, &offset, &cpu);
			if (error != 0) { free(r, M_GC_EXEC); return (error); }
			r->va = va; r->size = end - va; r->attr = (cpu & 7) | (attr->gpu_prot & 0x30) |
			    orbis_dce_label_map(sce_proc_get(td->td_proc), va, end - va);
			n = atop(r->size);
			if (n == 0 || pages + n > GC_MAX_PAGES) {
				vm_object_deallocate(r->object); free(r, M_GC_EXEC); return (E2BIG);
			}
			pages += n;
			r->pages = malloc(sizeof(vm_page_t) * n, M_GC_EXEC, M_WAITOK | M_ZERO);
			/* The kernel alias has GPU rights independently of CPU PROT_NONE.
			 * Faults traverse the object's backing chain and resolve COW. */
			alias = 0;
			vm_object_reference(r->object);
			error = vm_map_find(kernel_map, r->object, offset, &alias, r->size, 0,
			    VMFS_ANY_SPACE, VM_PROT_READ | ((r->attr & 0x20) ? VM_PROT_WRITE : 0),
			    VM_PROT_ALL, 0);
			if (error == KERN_SUCCESS) {
				n = vm_fault_quick_hold_pages(kernel_map, alias, r->size,
				    VM_PROT_READ | ((r->attr & 0x20) ? VM_PROT_WRITE : 0), r->pages, n);
				vm_map_remove(kernel_map, alias, alias + r->size);
			} else { vm_object_deallocate(r->object); n = -1; }
			if (n < 0) {
				vm_object_deallocate(r->object); free(r->pages, M_GC_EXEC);
				free(r, M_GC_EXEC); return (EFAULT);
			}
			r->count = n;
			if ((r->attr & 0x20) != 0) pmap_remove(map->pmap, va, end);
			r->next = *list; *list = r;
		}
	}
	return (0);
}

bool
orbis_gpu_attached(void)
{
	struct opgpu_transfer probe = {0};
	(void)opgpu_transfer(&probe);
	return (probe.present);
}

int
orbis_gpu_context(struct thread *td)
{
	struct opgpu_transfer probe = {0};
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct { uint32_t ctx, pid, platform; } create;
	int error = opgpu_transfer(&probe);
	if (error != 0) return (error);
	if (sp->gpu_context != 0 && sp->gpu_epoch == probe.epoch) return (0);
	if (++next_context > UINT32_MAX) return (EOVERFLOW);
	create.ctx = next_context; create.pid = td->td_proc->p_pid; create.platform = 0;
	error = gc_send(probe.epoch, create.ctx, 0x10, &create, sizeof(create), 0, NULL);
	if (error == 0) {
		sp->gpu_context = create.ctx; sp->gpu_epoch = probe.epoch; sp->gpu_submit = 0;
	}
	return (error);
}

int
orbis_gc_forward(struct thread *td, const struct orbis_gc_ib *ibs, unsigned count)
{
	return (orbis_gc_forward_flip(td, ibs, count, 0));
}

int
orbis_gc_forward_flip(struct thread *td, const struct orbis_gc_ib *ibs, unsigned count,
    uint64_t token)
{
	struct opgpu_transfer probe = {0};
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct gc_target target = { td->td_proc, sp };
	struct gc_export *list = NULL, *r, *last;
	struct { uint32_t ctx; uint64_t va, size; uint32_t attr, backing; uint64_t offset; } __packed m;
	struct { uint32_t ctx; uint64_t va, size; } __packed u;
	struct { uint32_t ctx, queue; uint64_t id, flip; uint32_t flags, count;
	    struct { uint64_t va; uint32_t words, kind; } ib[128]; } *submit;
	uint64_t gpa;
	unsigned i, j;
	int error, cleanup;
	bool unconfirmed = false;

	error = opgpu_transfer(&probe);
	if (!probe.present) return (token != 0 ? ENXIO : 0); /* Exact historical inert contract. */
	if (error != 0) return (error);
	if (count == 0) return (token != 0 ? EINVAL : 0); /* Never emit a malformed zero-count SUBMIT. */
	if (count > 128) return (E2BIG);
	if (token != 0 && (error = orbis_dce_take(td, token)) != 0) return (error);
	error = sce_aspace_xlock(sp->aspace);
	if (error != 0) {
		if (token != 0) (void)orbis_dce_finish(td, token, 0, false);
		return (error);
	}
	error = orbis_gpu_context(td);
	if (error != 0) goto out;
	error = gc_pin(td, &list);
	if (error != 0) goto revoke;
	for (r = list; r != NULL; r = r->next) {
		for (i = 0; i < r->count; i = j) {
			gpa = VM_PAGE_TO_PHYS(r->pages[i]);
			for (j = i + 1; j < r->count && VM_PAGE_TO_PHYS(r->pages[j]) ==
			    gpa + (uint64_t)(j-i) * PAGE_SIZE; j++) ;
			m.ctx = sp->gpu_context; m.va = r->va + (uint64_t)i * PAGE_SIZE;
			m.size = (uint64_t)(j-i) * PAGE_SIZE; m.attr = r->attr;
			m.backing = 0; m.offset = gpa;
			error = gc_send(probe.epoch, m.ctx, 0x20, &m, sizeof(m), 0, &target);
			if (error != 0) goto revoke;
			r->exported += m.size;
		}
	}
	submit = malloc(sizeof(*submit), M_GC_EXEC, M_WAITOK | M_ZERO);
	submit->ctx = sp->gpu_context; submit->id = ++sp->gpu_submit; submit->count = count;
	submit->flip = token;
	for (i = 0; i < count; i++) {
		submit->ib[i].va = ((uint64_t)ibs[i].high << 32) | ibs[i].low;
		submit->ib[i].words = ibs[i].words;
		submit->ib[i].kind = ibs[i].header == 0xc0023300;
	}
	error = gc_send(probe.epoch, submit->ctx, 0x30, submit, 32 + count * 16,
	    submit->id, &target);
	free(submit, M_GC_EXEC);
revoke:
	unconfirmed = error == ETIMEDOUT || error == ENXIO;
	/* No unmap/protect can pass the aspace sx until revocation completes. */
	for (r = list; r != NULL; r = r->next) if (r->exported != 0) {
		u.ctx = sp->gpu_context; u.va = r->va; u.size = r->exported;
		cleanup = gc_send(probe.epoch, u.ctx, 0x21, &u, sizeof(u), 0, &target);
		if (cleanup != 0) { error = cleanup; unconfirmed = true; }
	}
	if (unconfirmed) {
		/* Unconfirmed revocation: never recycle pages a backend might access.
		 * A dead transport requires VM restart, per the v1 failure contract. */
		if (list != NULL) {
			for (last = list; last->next != NULL; last = last->next) ;
			last->next = quarantine; quarantine = list; list = NULL;
			atomic_store_rel_int(&quarantined, 1);
			printf("opgpu: quarantined GPU pages after unconfirmed revocation\n");
		}
		(void)sce_event_post(td->td_proc, -20, 0, 0);
	}
	gc_unpin(list);
out:
	if (token != 0) {
		cleanup = orbis_dce_finish(td, token, sp->gpu_submit, error == 0);
		if (error == 0) error = cleanup;
	}
	sx_xunlock(&sp->aspace->lock);
	return (error);
}

void
orbis_gc_detach(struct sce_proc *sp)
{
	struct opgpu_transfer probe = {0};
	uint32_t ctx = sp->gpu_context;
	orbis_dce_detach(sp);
	if (ctx != 0 && opgpu_transfer(&probe) == 0 && probe.epoch == sp->gpu_epoch)
		(void)gc_send(probe.epoch, ctx, 0x11, &ctx, sizeof(ctx), 0, NULL);
	sp->gpu_context = 0;
}
