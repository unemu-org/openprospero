/*- SPDX-License-Identifier: BSD-2-Clause */
/* Runtime admission/export only; no PM4 fetching or label stores.
 * Cache held MAPs per context. GPU mutations revoke before changing the VM;
 * their waits and every transport call run without the aspace sx. */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mman.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/sdt.h>
#include <sys/time.h>
#include <sys/ucred.h>
#include <sys/vmmeter.h>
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
struct gc_export {
	struct gc_export *next;
	vm_object_t object;
	vm_page_t *pages;
	unsigned count;
	uint64_t va, size, exported, offset;
	uint32_t attr, ctx;
	uint64_t epoch;
};
SDT_PROVIDER_DECLARE(sce);
SDT_PROBE_DEFINE3(sce, , , gpu__wire, "uint32_t", "uint16_t", "uint64_t");
SDT_PROBE_DEFINE3(sce, , , gpu__phase, "char *", "uint64_t", "uint64_t");

static void
gc_phase(const char *phase, uint64_t id, sbintime_t start)
{
	SDT_PROBE3(sce, , , gpu__phase, phase, id,
	    (uint64_t)((sbinuptime() - start) * 1000000 / SBT_1S));
}

/* Quarantine is a terminal failure: held pages are deliberately never freed. */
static u_int quarantined, held_exports;
bool
orbis_gc_pinned(void)
{
	return (atomic_load_acq_int(&quarantined) != 0 ||
	    atomic_load_acq_int(&held_exports) != 0);
}
struct gc_target {
	struct proc *process;
	struct sce_proc *state;
	uint32_t execution_fault;
	uint32_t eop_ident; /* ioctl queue's EOP id; independent of wire queue 0 */
};

/* S01 admits a submit whose execution subsequently faults. Keep the runtime
 * ERROR distinct from ioctl admission/transport errors. Recovery of a malformed
 * stream is an emulator policy: report it, withhold its fences, keep the context.
 * A timeout, lost reply, invalid request or failed MAP is never admission success.
 */
static int
gc_submit_result(int error, uint32_t execution_fault)
{
	if (execution_fault == OPGPU_E_BAD_PACKET && error == EINVAL)
		return (0);
	return (error);
}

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
	struct opgpu_header h;
	uint32_t code, ctx;
	uint64_t submit;

	if (size < sizeof(h)) return;
	memcpy(&h, frame, sizeof(h));
	/* The calling syscall owns the process and pins this image's sce_proc.
	 * Never use the transport/interrupt thread's curproc or a PID lookup. */
	if (target->process->p_sysent != sce_exec_sysvec ||
	    target->process->p_emuldata != target->state) return;
	if (h.type == 0x5f && size >= 32) {
		/* RX has matched epoch, request sequence, context and submit ID. */
		memcpy(&ctx, (const char *)frame + 16, 4);
		memcpy(&submit, (const char *)frame + 20, 8);
		memcpy(&code, (const char *)frame + 28, 4);
		if (code == OPGPU_E_BAD_ADDRESS || code == OPGPU_E_BAD_PACKET) {
			target->execution_fault = code;
			printf("opgpu: execution fault ctx=%u submit=%ju code=%u; "
			    "no completion, context retained\n", ctx, (uintmax_t)submit, code);
		}
		return;
	}
	if (size != 44) return;
	memcpy(&width, (const char *)frame + 36, 4);
	memcpy(&selector, (const char *)frame + 40, 4);
	if (selector != 2 || (width != 4 && width != 8)) return;
	atomic_thread_fence_acq();
	microuptime(&tv);
	us = (uint64_t)tv.tv_sec * 1000000 + tv.tv_usec;
	(void)sce_event_post(target->process, -14, target->eop_ident,
	    ((us & 0x0000ffffffffffffULL) << 16) | target->eop_ident);
}

static int
gc_send(uint64_t epoch, uint32_t ctx, uint16_t type, const void *body, size_t size,
    uint64_t submit_id, struct gc_target *target)
{
	SDT_PROBE3(sce, , , gpu__wire, ctx, type, submit_id);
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
	/* The optional label binding extends only the FLIP request. Both layouts
	 * retain the same tuple and must wait for the 36-byte FLIP_DONE event. */
	if (type == 0x31 && (size == 32 || size == 48)) {
		x.wait_flip = true;
		memcpy(&x.videoout, (const char *)body + 4, 4);
		memcpy(&x.buffer_index, (const char *)body + 8, 4);
		memcpy(&x.flip_arg, (const char *)body + 16, 8);
	}
	error = opgpu_transfer(&x);
	free(frame, M_GC_EXEC);
	return (error);
}

/* GPU-W and CPU-writable GPU-R aliases must fault the same private pages
 * that later CPU writes will see, including private mappings after fork.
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
	if ((write || (entry->protection & VM_PROT_WRITE) != 0) &&
	    (entry->eflags & MAP_ENTRY_NEEDS_COPY) != 0) {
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
		atomic_subtract_int(&held_exports, 1);
		vm_page_unhold_pages(list->pages, list->count);
		vm_object_deallocate(list->object);
		free(list->pages, M_GC_EXEC); free(list, M_GC_EXEC);
		list = next;
	}
}

static uint64_t
gc_page_limit(const struct sce_aspace *sa)
{
	uint64_t budget = sa->mem->flex_total;
	unsigned i;

	/* READ sce_dmem.c: immutable profile capacities plus flexible total.
	 * MEASURED title: 4608 + 448 = 5056 MiB. ASSUMED service/compositor:
	 * 768 + 768 = 1536 MiB; the same rule raises its former 1 GiB cap too.
	 * ASSUMED VM policy, not retail: limit this context's held pages to half
	 * the guest's managed physical pages, leaving the other half for the VM
	 * and other users. Read at each check; this is not a global reservation. */
	for (i = 0; i < SCE_DMEM_UNITS; i++)
		budget += sa->mem->capacity[i];
	return (MIN(atop(budget), vm_cnt.v_page_count / 2));
}

/* last == UINT64_MAX retains the ordinary GPU-protection-driven snapshot.
 * A finite extent admits CPU-readable direct/flexible scanout as well. */
static int
gc_pin(struct thread *td, struct gc_export **list, uint64_t first, uint64_t last)
{
	struct sce_aspace *sa = sce_proc_get(td->td_proc)->aspace;
	struct sce_mmap_attr *attr;
	struct gc_export *r, *cached;
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	vm_map_t map = &td->td_proc->p_vmspace->vm_map;
	vm_offset_t alias;
	vm_ooffset_t offset;
	uint64_t va, end, covered = first;
	uint32_t cpu;
	vm_prot_t fault_prot;
	unsigned pages = 0;
	int error, n;

	for (cached = *list; cached != NULL; cached = cached->next)
		if (cached->ctx == sp->gpu_context) pages += cached->count;
	if (pages > gc_page_limit(sa)) return (E2BIG);

	TAILQ_FOREACH(attr, &sa->mmap_attrs, link) {
		if (attr->end <= first || attr->start >= last) continue;
		if (last != UINT64_MAX && (attr->gpu_prot & 0x10) == 0 &&
		    (attr->kind != SCE_MMAP_DIRECT &&
		    attr->kind != SCE_MMAP_FLEXIBLE)) return (EFAULT);
		if ((last == UINT64_MAX && (attr->gpu_prot & 0x30) == 0) || attr->kind == SCE_MMAP_RESERVATION ||
		    (attr->kind == SCE_MMAP_POOL && !attr->committed)) continue;
		if (attr->start >= (1ULL << 40) || attr->end > (1ULL << 40)) return (EFAULT);
		if (last != UINT64_MAX && MAX(first, attr->start) != covered) return (EFAULT);
		for (va = MAX(first, attr->start); va < MIN(last, attr->end); va = end) {
			end = MIN(last, attr->end);
			for (cached = *list; cached != NULL; cached = cached->next)
				if (cached->ctx == sp->gpu_context && cached->va <= va &&
				    va < cached->va + cached->size) break;
			if (cached != NULL) {
				if (last != UINT64_MAX && (cached->attr & 0x10) == 0) return (EACCES);
				end = MIN(end, cached->va + cached->size); covered = end; continue;
			}
			/* Stop a new extent before an existing export (metadata may split). */
			for (cached = *list; cached != NULL; cached = cached->next)
				if (cached->ctx == sp->gpu_context && cached->va > va)
					end = MIN(end, cached->va);
			r = malloc(sizeof(*r), M_GC_EXEC, M_WAITOK | M_ZERO);
			error = gc_object(map, va, &end, (attr->gpu_prot & 0x20) != 0,
			    &r->object, &offset, &cpu);
			if (error != 0) { free(r, M_GC_EXEC); return (error); }
			if (last != UINT64_MAX && (cpu & VM_PROT_READ) == 0 &&
			    (attr->gpu_prot & 0x10) == 0) {
				vm_object_deallocate(r->object); free(r, M_GC_EXEC); return (EACCES);
			}
			r->offset = offset;
			r->ctx = sp->gpu_context; r->epoch = sp->gpu_epoch;
			r->va = va; r->size = end - va; r->attr = (cpu & 7) | ((attr->gpu_prot & 0x30) | (last != UINT64_MAX ? 0x10 : 0)) |
			    orbis_dce_label_map(sce_proc_get(td->td_proc), va, end - va);
			n = atop(r->size);
			if (n == 0 || pages + n > gc_page_limit(sa)) {
				vm_object_deallocate(r->object); free(r, M_GC_EXEC); return (E2BIG);
			}
			pages += n;
			r->pages = malloc(sizeof(vm_page_t) * n, M_GC_EXEC, M_WAITOK | M_ZERO);
			/* The kernel alias has GPU rights independently of CPU PROT_NONE.
			 * Faults traverse the object's backing chain and resolve COW. */
			/* Resolve private CPU COW now even for a GPU-read-only MAP.
			 * Otherwise its cached GPA could precede a later CPU write fault. */
			fault_prot = VM_PROT_READ | ((r->attr & (0x20 | VM_PROT_WRITE)) ? VM_PROT_WRITE : 0);
			alias = 0;
			vm_object_reference(r->object);
			error = vm_map_find(kernel_map, r->object, offset, &alias, r->size, 0,
			    VMFS_ANY_SPACE, fault_prot,
			    VM_PROT_ALL, 0);
			if (error == KERN_SUCCESS) {
				n = vm_fault_quick_hold_pages(kernel_map, alias, r->size,
				    fault_prot, r->pages, n);
				vm_map_remove(kernel_map, alias, alias + r->size);
			} else { vm_object_deallocate(r->object); n = -1; }
			if (n < 0) {
				vm_object_deallocate(r->object); free(r->pages, M_GC_EXEC);
				free(r, M_GC_EXEC); return (EFAULT);
			}
			r->count = n;
			if ((fault_prot & VM_PROT_WRITE) != 0) pmap_remove(map->pmap, va, end);
			atomic_add_int(&held_exports, 1);
			r->next = *list; *list = r; covered = end;
		}
	}
	return (last != UINT64_MAX && covered != last ? EFAULT : 0);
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
	if (sp->gpu_context != 0)
		return (sp->gpu_epoch == probe.epoch ? 0 : ENXIO);
	if (++next_context > UINT32_MAX) return (EOVERFLOW);
	create.ctx = next_context; create.pid = td->td_proc->p_pid; create.platform = 0;
	error = gc_send(probe.epoch, create.ctx, 0x10, &create, sizeof(create), 0, NULL);
	if (error == 0) {
		sp->gpu_context = create.ctx; sp->gpu_epoch = probe.epoch; sp->gpu_submit = 0;
	}
	return (error);
}

int
orbis_gc_forward(struct thread *td, const struct orbis_gc_ib *ibs, unsigned count,
    unsigned queue)
{
	return (orbis_gc_forward_flip(td, ibs, count, queue, 0));
}

/* Split ownership of existing page holds, without refaulting/rewiring them.
 * A partial munmap/protect must leave the unchanged prefix/suffix exported. */
static struct gc_export *
gc_split(struct gc_export *r, uint64_t at)
{
	struct gc_export *tail;
	unsigned n;
	uint64_t size;

	KASSERT(at > r->va && at < r->va + r->size && (at & PAGE_MASK) == 0,
	    ("unaligned GPU export split"));
	n = atop(at - r->va); size = r->size - (at - r->va);
	tail = malloc(sizeof(*tail), M_GC_EXEC, M_WAITOK);
	*tail = *r;
	tail->va = at; tail->offset += at - r->va; tail->size = size;
	tail->count = r->count - n;
	tail->exported = r->exported > at - r->va ? r->exported - (at - r->va) : 0;
	tail->pages = malloc(sizeof(vm_page_t) * tail->count, M_GC_EXEC, M_WAITOK);
	memcpy(tail->pages, r->pages + n, sizeof(vm_page_t) * tail->count);
	vm_object_reference(tail->object);
	r->size = at - r->va; r->count = n;
	r->exported = MIN(r->exported, r->size); r->next = tail;
	atomic_add_int(&held_exports, 1);
	return (tail);
}

static bool
gc_matches(struct gc_export *r, uint64_t start, uint64_t end,
    uint32_t ctx, vm_object_t object)
{
	if (ctx != 0 && r->ctx != ctx) return (false);
	if (object != NULL)
		return (r->object == object && start < r->offset + r->size && r->offset < end);
	return (start < r->va + r->size && r->va < end);
}

/* All callers enter with sa xlocked. gpu_changing closes admission while the
 * lock is dropped, and waiters recheck under that lock. Unrelated CPU mmap
 * need not wait for gpu_busy. A changed subrange invalidates its cached extent.
 * Count every lock drop so multi-object/range callers can restart their sweep.
 * On any unconfirmed revoke keep the pages and fail closed for this aspace. */
static int
gc_revoke(struct sce_aspace *sa, uint64_t start, uint64_t end, uint32_t ctx,
    vm_object_t object)
{
	struct gc_export **link, *r, *list = NULL;
	struct { uint32_t ctx; uint64_t va, size; } __packed u;
	int error = 0, e;
	uint64_t lo, hi, base;

	sx_assert(&sa->lock, SA_XLOCKED);
retry:
	if (sa->gpu_failed) return (EIO);
	for (r = sa->gpu_exports; r != NULL; r = r->next)
		if (gc_matches(r, start, end, ctx, object)) break;
	if (r == NULL) {
		for (r = sa->gpu_revoking; r != NULL; r = r->next)
			if (gc_matches(r, start, end, ctx, object)) break;
	}
	if (r == NULL && !(start == 0 && end == UINT64_MAX && sa->gpu_busy))
		return (0); /* unrelated mmap/protect can pass an in-flight revoke */
	if (sa->gpu_changing != NULL) {
		sa->gpu_revoke_drops++;
		(void)sx_sleep(sa, &sa->lock, 0, "gcchange", 0);
		goto retry;
	}
	sa->gpu_changing = curthread;
	while (sa->gpu_busy) {
		sa->gpu_revoke_drops++;
		(void)sx_sleep(sa, &sa->lock, 0, "gcrevoke", 0);
	}
	for (link = &sa->gpu_exports; (r = *link) != NULL;) {
		if (!gc_matches(r, start, end, ctx, object)) {
			link = &r->next; continue;
		}
		base = object != NULL ? r->offset : r->va;
		lo = r->va + MAX(start, base) - base;
		hi = r->va + MIN(end, base + r->size) - base;
		if (lo > r->va) {
			link = &r->next;
			r = gc_split(r, lo);
		}
		if (hi < r->va + r->size) (void)gc_split(r, hi);
		*link = r->next; r->next = list; list = r;
	}
	sa->gpu_revoking = list;
	sa->gpu_revoke_drops++;
	sx_xunlock(&sa->lock);
	for (r = list; r != NULL; r = r->next) if (r->exported != 0) {
		u.ctx = r->ctx; u.va = r->va; u.size = r->exported;
		e = gc_send(r->epoch, r->ctx, 0x21, &u, sizeof(u), 0, NULL);
		if (e != 0) error = e;
	}
	sx_xlock(&sa->lock);
	sa->gpu_revoking = NULL;
	if (error == 0) gc_unpin(list);
	/* Otherwise deliberately retain every page, including uncertain MAPs. */
	if (error != 0) {
		sa->gpu_failed = true;
		atomic_store_rel_int(&quarantined, 1);
		printf("opgpu: quarantined GPU pages after unconfirmed revocation\n");
	}
	sa->gpu_changing = NULL; wakeup(sa);
	return (error);
}

int
sce_gpu_revoke(struct sce_aspace *sa, uint64_t start, uint64_t end)
{
	return (gc_revoke(sa, start, end, 0, NULL));
}

int
sce_gpu_revoke_object(struct sce_aspace *sa, vm_object_t object,
    uint64_t start, uint64_t end)
{
	return (gc_revoke(sa, start, end, 0, object));
}

/* A confirmed recoverable execution ERROR retires GPU use of the submit, not
 * the client's mappings. Keep its exports/pins exactly as on normal retirement.
 * Unconfirmed transport/admission failures still revoke before VM reuse. */
static int
gc_retire_submit(struct sce_aspace *sa, uint32_t ctx, int error,
    uint32_t execution_fault)
{
	int result = gc_submit_result(error, execution_fault), cleanup;

	sx_xlock(&sa->lock);
	sa->gpu_busy = false; wakeup(sa);
	if (result != 0 && sa->gpu_changing == NULL) {
		orbis_graphics_leave();
		cleanup = gc_revoke(sa, 0, UINT64_MAX, ctx, NULL);
		if (cleanup != 0) result = cleanup;
		sx_xunlock(&sa->lock);
		orbis_graphics_enter();
	} else {
		/* A pending VM revoker retains its independent reservation. */
		sx_xunlock(&sa->lock);
	}
	return (result);
}

/* gpu_busy reserves the shared cache through MAP publication. No aspace
 * lock spans the transport; attempted MAPs are included in failure revocation. */
static int
gc_publish(struct sce_proc *sp)
{
	struct sce_aspace *sa = sp->aspace;
	struct gc_export *r, *owners[OPGPU_MAP_BATCH];
	struct gc_map_frame {
		struct opgpu_header h;
		uint32_t ctx; uint64_t va, size; uint32_t attr, backing; uint64_t offset;
	} __packed *maps = NULL, *m;
	struct opgpu_transfer batch = {0};
	uint64_t gpa;
	unsigned i, j, nmaps = 0;
	int error = 0;
	batch.size = sizeof(*maps); batch.epoch = sp->gpu_epoch;
	batch.ctx = sp->gpu_context;
	/* gpu_busy prevents mutations of these ranges until confirmed completion.
	 * New/unrelated mappings can proceed; they are exported next submit. */
	for (r = sa->gpu_exports; r != NULL; r = r->next) {
		if (r->ctx != sp->gpu_context) continue;
		for (i = atop(r->exported); i < r->count; i = j) {
			gpa = VM_PAGE_TO_PHYS(r->pages[i]);
			for (j = i + 1; j < r->count && VM_PAGE_TO_PHYS(r->pages[j]) ==
			    gpa + (uint64_t)(j-i) * PAGE_SIZE; j++) ;
			if (maps == NULL) {
				maps = malloc(sizeof(*maps) * OPGPU_MAP_BATCH, M_GC_EXEC, M_WAITOK | M_ZERO);
				batch.frame = maps;
			}
			owners[nmaps] = r;
			m = &maps[nmaps++]; m->h.type = 0x20;
			m->ctx = r->ctx; m->va = r->va + (uint64_t)i * PAGE_SIZE;
			m->size = (uint64_t)(j-i) * PAGE_SIZE; m->attr = r->attr;
			m->backing = 0; m->offset = gpa;
			/* Include the attempted MAP in revocation even on a lost reply. */
			r->exported += m->size;
			SDT_PROBE3(sce, , , gpu__wire, m->ctx, 0x20, 0);
			if (nmaps == OPGPU_MAP_BATCH) {
				batch.count = nmaps; error = opgpu_transfer(&batch);
				if (error != 0) goto mapped;
				nmaps = 0;
			}
		}
	}
	if (nmaps != 0) { batch.count = nmaps; error = opgpu_transfer(&batch); }
mapped:
	/* No descriptor reached the ring: undo only this unsent batch. Earlier
	 * confirmed batches and uncertain/partial publication still need UNMAP. */
	if (error != 0 && !batch.published)
		for (i = 0; i < nmaps; i++) owners[i]->exported -= maps[i].size;
	free(maps, M_GC_EXEC);
	return (error);
}

/* Bounded CPU scanout joins the existing cache, COW resolution, VM mutation
 * gate, quarantine and process-image retirement. Do not export an entire heap.
 * DCE retains graphics sx: refuse contention instead of waiting for a GC that
 * needs that lock to retire. The caller can retry without changing port state. */
int
orbis_gpu_scanout(struct thread *td, uint64_t va, uint64_t size)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_aspace *sa = sp->aspace;
	struct gc_export *r;
	int error;

	if (size == 0 || size > 128ULL * 1024 * 1024 || va >= (1ULL << 40) ||
	    size > (1ULL << 40) - va) return (EINVAL);
	error = sce_aspace_xlock(sa);
	if (error != 0) return (error);
	if (sa->gpu_failed || sa->gpu_busy || sa->gpu_changing != NULL) {
		error = sa->gpu_failed ? EIO : EBUSY;
		sx_xunlock(&sa->lock); return (error);
	}
	/* A prior GC snapshot can contain GPU-write-only MAPs over CPU-readable
	 * memory. Retire just the overlapping range before adding scanout read
	 * access; never widen an entire cached heap with ATTR. */
	for (r = sa->gpu_exports; r != NULL; r = r->next)
		if (r->ctx == sp->gpu_context && (r->attr & 0x10) == 0 &&
		    trunc_page(va) < r->va + r->size && r->va < round_page(va + size)) break;
	if (r != NULL) {
		for (;;) {
			error = gc_revoke(sa, trunc_page(va), round_page(va + size), sp->gpu_context, NULL);
			if (error != 0 || sa->fork_copies == 0)
				break;
			error = sce_aspace_fork_wait(sa);
			if (error != 0)
				break;
		}
		if (error != 0) { sx_xunlock(&sa->lock); return (error); }
	}
	sa->gpu_busy = true;
	error = gc_pin(td, &sa->gpu_exports, trunc_page(va), round_page(va + size));
	sx_xunlock(&sa->lock);
	if (error == 0) error = gc_publish(sp);
	return (gc_retire_submit(sa, sp->gpu_context, error, 0));
}

/* The caller has retired its port metadata before dropping graphics sx. Other
 * ports/GC may share pages; they re-export on their next flip/submit. */
int
orbis_gpu_scanout_revoke(struct sce_proc *sp, uint64_t va, uint64_t size)
{
	int error;
	if (sp->gpu_context == 0) return (0); /* image detach already retired it */
	orbis_graphics_leave();
	sx_xlock(&sp->aspace->lock);
	error = gc_revoke(sp->aspace, trunc_page(va), round_page(va + size),
	    sp->gpu_context, NULL);
	sx_xunlock(&sp->aspace->lock);
	orbis_graphics_enter();
	return (error);
}

int
orbis_gc_forward_flip(struct thread *td, const struct orbis_gc_ib *ibs, unsigned count,
    unsigned queue, uint64_t token)
{
	struct opgpu_transfer probe = {0};
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_aspace *sa = sp->aspace;
	/* READ S03 G2: title EOP 0x40; compositor +ad1c subscribes to 0x41
	 * (t5-nodraw-executor.md). Wire SUBMIT still uses graphics queue 0. */
	struct gc_target target = { .process = td->td_proc, .state = sp,
	    .eop_ident = queue == 0 ? 0x40 : 0x41 };
	struct gc_export *r;
	struct { uint32_t ctx, queue; uint64_t id, flip; uint32_t flags, count;
	    struct { uint64_t va; uint32_t words, kind; } ib[128]; } *submit;
	uint64_t id, scanout_va = 0, scanout_size = 0;
	sbintime_t start;
	unsigned i;
	int error, cleanup;

	error = opgpu_transfer(&probe);
	if (!probe.present) return (token != 0 ? ENXIO : 0);
	if (error != 0) return (error);
	if (count == 0) return (token != 0 ? EINVAL : 0);
	if (count > 128) return (E2BIG);
	/* Drop the global graphics lock before waiting on another submit/revoke.
	 * No mutable graphics file state is used until it is reacquired. */
	orbis_graphics_leave();
	error = sce_aspace_xlock(sa);
	if (error != 0) { orbis_graphics_enter(); return (error); }
	for (;;) {
		/* Either wait can drop the lock: recheck both gates before pinning. */
		error = sce_aspace_fork_wait(sa);
		if (error != 0) { sx_xunlock(&sa->lock); orbis_graphics_enter(); return (error); }
		if (!sa->gpu_busy && sa->gpu_changing == NULL)
			break;
		error = sx_sleep(sa, &sa->lock, PCATCH, "gcsubmit", 0);
		if (error != 0) { sx_xunlock(&sa->lock); orbis_graphics_enter(); return (error); }
	}
	if (sa->gpu_failed) { sx_xunlock(&sa->lock); orbis_graphics_enter(); return (EIO); }
	sa->gpu_busy = true;
	sx_xunlock(&sa->lock);
	orbis_graphics_enter();
	if (token != 0) {
		error = orbis_dce_take(td, token);
		if (error == 0) error = orbis_dce_surface(td, token, &scanout_va, &scanout_size);
		if (error != 0) goto finish;
	}
	/* Context creation also runs outside the aspace lock. */
	error = orbis_gpu_context(td);
	if (error != 0) goto finish;
	id = sp->gpu_submit + 1;
	start = sbinuptime();
	sx_xlock(&sa->lock);
	error = scanout_size == 0 ? 0 : gc_pin(td, &sa->gpu_exports,
	    trunc_page(scanout_va), round_page(scanout_va + scanout_size));
	if (error == 0) error = gc_pin(td, &sa->gpu_exports, 0, UINT64_MAX);
	sx_xunlock(&sa->lock);
	gc_phase("export", id, start);
	orbis_graphics_leave();
	if (error != 0) goto done;
	start = sbinuptime();
	error = gc_publish(sp);
	gc_phase("transport", id, start);
	if (error != 0) goto done;
	/* Revalidate the confirmed snapshot under the same gate used by VM
	 * mutations. gpu_busy reserves exported ranges until this submit retires;
	 * unrelated new mappings will be considered on the next snapshot. */
	sx_xlock(&sa->lock);
	KASSERT(sa->gpu_busy, ("GPU snapshot lost its reservation"));
	if (sa->gpu_failed || sp->gpu_epoch != probe.epoch) error = EIO;
	for (r = sa->gpu_exports; error == 0 && r != NULL; r = r->next)
		if (r->ctx == sp->gpu_context && r->exported != r->size) error = EFAULT;
	sx_xunlock(&sa->lock);
	if (error != 0) goto done;
	submit = malloc(sizeof(*submit), M_GC_EXEC, M_WAITOK | M_ZERO);
	submit->ctx = sp->gpu_context; submit->id = ++sp->gpu_submit; submit->count = count;
	submit->flip = token;
	for (i = 0; i < count; i++) {
		submit->ib[i].va = ((uint64_t)ibs[i].high << 32) | ibs[i].low;
		submit->ib[i].words = ibs[i].words;
		submit->ib[i].kind = ibs[i].header == 0xc0023300;
	}
	start = sbinuptime();
	error = gc_send(probe.epoch, submit->ctx, 0x30, submit, 32 + count * 16,
	    submit->id, &target);
	gc_phase("execute", id, start); /* guest-observed execute/completion RTT */
	free(submit, M_GC_EXEC);
done:
	orbis_graphics_enter();
finish:
	start = sbinuptime();
	if (token != 0) {
		cleanup = orbis_dce_finish(td, token, sp->gpu_submit, error == 0);
		if (cleanup != 0) {
			error = cleanup;
			target.execution_fault = 0;
		}
	}
	error = gc_retire_submit(sa, sp->gpu_context, error, target.execution_fault);
	gc_phase("complete", sp->gpu_submit, start);
	return (error);
}

void
orbis_gc_detach(struct sce_proc *sp)
{
	struct opgpu_transfer probe = {0};
	struct sce_aspace *sa = sp->aspace;
	uint32_t ctx = sp->gpu_context;

	orbis_dce_detach(sp);
	if (ctx == 0) return;
	sx_xlock(&sa->lock);
	while (sa->gpu_changing != NULL)
		(void)sx_sleep(sa, &sa->lock, 0, "gcdetach", 0);
	(void)gc_revoke(sa, 0, UINT64_MAX, ctx, NULL);
	sx_xunlock(&sa->lock);
	if (opgpu_transfer(&probe) == 0 && probe.epoch == sp->gpu_epoch)
		(void)gc_send(probe.epoch, ctx, 0x11, &ctx, sizeof(ctx), 0, NULL);
	sp->gpu_context = 0;
}
