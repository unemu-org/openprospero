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
#include <sys/refcount.h>
#include <sys/taskqueue.h>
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
SDT_PROBE_DEFINE6(sce, , , gpu__queue, "uint32_t", "uint64_t", "uint64_t",
    "uint32_t", "uint32_t", "uint32_t");

static void
gc_phase(const char *phase, uint64_t id, sbintime_t start)
{
	SDT_PROBE3(sce, , , gpu__phase, phase, id,
	    (uint64_t)((sbinuptime() - start) * 1000000 / SBT_1S));
}

/* Quarantine is a terminal failure: held pages are deliberately never freed. */
static u_int quarantined, held_exports, held_pages, gc_requests;
bool
orbis_gc_pinned(void)
{
	return (atomic_load_acq_int(&quarantined) != 0 ||
	    atomic_load_acq_int(&held_exports) != 0 ||
	    atomic_load_acq_int(&gc_requests) != 0);
}
struct gc_target {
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
	/* The durable request holds this exact image, including through exec.
	 * Detach drains all callbacks before clearing its event table. */
	if (atomic_load_acq_int(&target->state->gpu_retired)) return;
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
	(void)sce_event_post_table(target->state, -14, target->eop_ident,
	    ((us & 0x0000ffffffffffffULL) << 16) | target->eop_ident);
}

static int
gc_send(uint64_t epoch, uint32_t ctx, uint16_t type, const void *body, size_t size,
    uint64_t submit_id, struct gc_target *target)
{
	SDT_PROBE3(sce, , , gpu__wire, ctx, type, submit_id);
	return (orbis_gpu_send_owned(target != NULL ? target->state : NULL,
	    epoch, ctx, type, body, size, submit_id,
	    target != NULL ? gc_event : NULL, target));
}

/* Only an explicitly unpublished capacity refusal can be retried. Keep the
 * same retained plan/frame and execution identity; no execution budget has
 * started and no host side effect can be duplicated. Detach cancels this wait;
 * a VM revoker closes new admission while the accepted prefix keeps draining. */
static int
gc_transfer_owned(struct sce_proc *sp, struct opgpu_transfer *x)
{
	int error;

	x->published = false;
	for (;;) {
		if (sp != NULL && atomic_load_acq_int(&sp->gpu_retired)) return (ECANCELED);
		error = opgpu_transfer(x);
		if (sp == NULL || error != EBUSY || x->published) return (error);
		/* C0 normally waited for a capacity deadline already. Also bound
		 * polling when its outstanding-waiter table was immediately full. */
		pause("gcpcredit", MAX(1, hz / 100));
	}
}

int
orbis_gpu_send(uint64_t epoch, uint32_t ctx, uint16_t type, const void *body,
    size_t size, uint64_t submit_id,
    void (*receive)(void *, const void *, size_t), void *arg)
{
	return (orbis_gpu_send_owned(NULL, epoch, ctx, type, body, size,
	    submit_id, receive, arg));
}

int
orbis_gpu_send_owned(struct sce_proc *sp, uint64_t epoch, uint32_t ctx,
    uint16_t type, const void *body, size_t size, uint64_t submit_id,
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
	error = gc_transfer_owned(sp, &x);
	free(frame, M_GC_EXEC);
	return (error);
}

/* GPU-W and CPU-writable GPU-R aliases must fault the same private pages
 * that later CPU writes will see, including private mappings after fork.
 * Mirror vm_map_lookup's NEEDS_COPY/object materialization under the map lock,
 * without broadening the user's CPU protection (not even transiently). */
static int
gc_object(vm_map_t map, struct ucred *fault_cred, uint64_t va,
    uint64_t *end, bool write, vm_object_t *object, vm_ooffset_t *offset,
    uint32_t *cpu)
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
			cred = fault_cred; crhold(cred);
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
		atomic_subtract_int(&held_pages, list->count);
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
gc_pin_vm(struct sce_proc *sp, struct vmspace *vm, struct ucred *cred,
    struct gc_export **list, uint64_t first, uint64_t last)
{
	struct sce_aspace *sa = sp->aspace;
	struct sce_mmap_attr *attr;
	struct gc_export *r, *cached;
	vm_map_t map = &vm->vm_map;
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
			if (atomic_load_acq_int(&held_exports) >= 16384) return (E2BIG);
			r = malloc(sizeof(*r), M_GC_EXEC, M_WAITOK | M_ZERO);
			error = gc_object(map, cred, va, &end, (attr->gpu_prot & 0x20) != 0,
			    &r->object, &offset, &cpu);
			if (error != 0) { free(r, M_GC_EXEC); return (error); }
			if (last != UINT64_MAX && (cpu & VM_PROT_READ) == 0 &&
			    (attr->gpu_prot & 0x10) == 0) {
				vm_object_deallocate(r->object); free(r, M_GC_EXEC); return (EACCES);
			}
			r->offset = offset;
			r->ctx = sp->gpu_context; r->epoch = sp->gpu_epoch;
			r->va = va; r->size = end - va; r->attr = (cpu & 7) | ((attr->gpu_prot & 0x30) | (last != UINT64_MAX ? 0x10 : 0)) |
			    orbis_dce_label_map(sp, va, end - va);
			n = atop(r->size);
			if (n == 0 || pages + n > gc_page_limit(sa)) {
				vm_object_deallocate(r->object); free(r, M_GC_EXEC); return (E2BIG);
			}
			/* Conservative global charge counts aliases too. Cache sharing
			 * means queued requests never charge these pages again. */
			if (atomic_fetchadd_int(&held_pages, n) + (unsigned)n > vm_cnt.v_page_count / 2) {
				atomic_subtract_int(&held_pages, n);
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
				atomic_subtract_int(&held_pages, atop(r->size));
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

/* Syscall adapters and the timer use exactly the same VM/permission checks. */
static int
gc_pin(struct thread *td, struct gc_export **list, uint64_t first, uint64_t last)
{
	return (gc_pin_vm(sce_proc_get(td->td_proc), td->td_proc->p_vmspace,
	    td->td_ucred, list, first, last));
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
	if (sp->gpu_retired) return (ENXIO);
	if (sp->gpu_context != 0)
		return (sp->gpu_epoch == probe.epoch ? 0 : ENXIO);
	orbis_gpu_control_begin(sp);
	/* Another creator may have finished while the barrier dropped sx. */
	if (sp->gpu_retired) error = ENXIO;
	else if (sp->gpu_context != 0) error = sp->gpu_epoch == probe.epoch ? 0 : ENXIO;
	else if (++next_context > UINT32_MAX) error = EOVERFLOW;
	else {
		create.ctx = next_context; create.pid = td->td_proc->p_pid; create.platform = 0;
		/* Uninterruptible reacquisition is fork-safe: graphics sx holders
		 * never wait for a copying fork (orbis_graphics_aspace_xlock). */
		orbis_graphics_leave();
		error = gc_send(probe.epoch, create.ctx, 0x10, &create, sizeof(create), 0, NULL);
		orbis_graphics_enter();
		if (error == 0) {
			sp->gpu_context = create.ctx; sp->gpu_epoch = probe.epoch; sp->gpu_submit = 0;
		}
	}
	orbis_gpu_control_end(sp);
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
	KASSERT(sa->gpu_busy != 0, ("GPU ownership underflow"));
	sa->gpu_busy--; wakeup(sa);
	if (result != 0 && sa->gpu_busy == 0 && sa->gpu_changing == NULL) {
		orbis_graphics_leave();
		cleanup = gc_revoke(sa, 0, UINT64_MAX, ctx, NULL);
		if (cleanup != 0) result = cleanup;
		sx_xunlock(&sa->lock);
		orbis_graphics_enter();
	} else sx_xunlock(&sa->lock);
	return (result);
}

/* gpu_busy reserves the shared cache through MAP publication. No aspace
 * lock spans the transport; attempted MAPs are included in failure revocation. */
static int
gc_publish_plan(struct sce_proc *sp, struct gc_export **plan, unsigned nplan)
{
	struct gc_export *r, *owners[OPGPU_MAP_BATCH];
	struct gc_map_frame {
		struct opgpu_header h;
		uint32_t ctx; uint64_t va, size; uint32_t attr, backing; uint64_t offset;
	} __packed *maps = NULL, *m;
	struct opgpu_transfer batch = {0};
	uint64_t gpa;
	unsigned i, j, k, nmaps = 0;
	int error = 0;
	batch.size = sizeof(*maps); batch.epoch = sp->gpu_epoch;
	batch.ctx = sp->gpu_context;
	/* gpu_busy prevents mutations of these ranges until confirmed completion.
	 * New/unrelated mappings can proceed; they are exported next submit. */
	for (k = 0; k < nplan; k++) {
		r = plan[k];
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
				batch.count = nmaps; error = gc_transfer_owned(sp, &batch);
				if (error != 0) goto mapped;
				nmaps = 0;
			}
		}
	}
	if (nmaps != 0) { batch.count = nmaps; error = gc_transfer_owned(sp, &batch); }
mapped:
	/* No descriptor reached the ring: undo only this unsent batch. Earlier
	 * confirmed batches and uncertain/partial publication still need UNMAP. */
	if (error != 0 && !batch.published)
		for (i = 0; i < nmaps; i++) owners[i]->exported -= maps[i].size;
	free(maps, M_GC_EXEC);
	return (error);
}

/* Build only under aspace sx. Accepted ownership prevents splitting/freeing
 * referenced extents, while younger admissions may prepend cache entries.
 * Ordinary flips select only their surface/label extents from the cache. */
#define GC_PLAN_MAX 4096
static int
gc_plan(struct sce_proc *sp, struct gc_export ***out, unsigned *count,
    uint64_t first, uint64_t last, uint64_t label_first, uint64_t label_last)
{
	struct gc_export *r, **plan;
	unsigned n = 0, i = 0;
	for (r = sp->aspace->gpu_exports; r != NULL; r = r->next)
		if (r->ctx == sp->gpu_context &&
		    ((first < last && first < r->va + r->size && r->va < last) ||
		    (label_first < label_last && label_first < r->va + r->size && r->va < label_last)) &&
		    ++n > GC_PLAN_MAX) return (E2BIG);
	plan = malloc(MAX(n, 1) * sizeof(*plan), M_GC_EXEC, M_WAITOK);
	for (r = sp->aspace->gpu_exports; r != NULL; r = r->next)
		if (r->ctx == sp->gpu_context &&
		    ((first < last && first < r->va + r->size && r->va < last) ||
		    (label_first < label_last && label_first < r->va + r->size && r->va < label_last)))
			plan[i++] = r;
	*out = plan; *count = n;
	return (0);
}

static int
gc_publish(struct sce_proc *sp)
{
	struct gc_export **plan = NULL;
	unsigned n = 0;
	int error;
	sx_xlock(&sp->aspace->lock);
	error = gc_plan(sp, &plan, &n, 0, UINT64_MAX, 0, 0);
	sx_xunlock(&sp->aspace->lock);
	if (error == 0) error = gc_publish_plan(sp, plan, n);
	free(plan, M_GC_EXEC);
	return (error);
}

/* Called without graphics sx or a preparation reservation. Revocation drains
 * the accepted prefix, including other contexts sharing this aspace. A copying
 * fork can close its gate while the revoke drops the lock: then restart
 * (ERESTART) rather than sleep on the gate, since a caller may hold an image
 * control (scanout registration). graphics_ioctl() awaits the gate. */
static int
gc_scanout_upgrade(struct sce_aspace *sa, uint32_t ctx, uint64_t va, uint64_t size)
{
	struct gc_export *r;
	int error;

	for (;;) {
		if (sa->fork_copies != 0) return (ERESTART);
		if (sa->gpu_failed) return (EIO);
		if (sa->gpu_changing != NULL) {
			error = sx_sleep(sa, &sa->lock, PCATCH, "gcsubmit", 0);
			if (error != 0) return (error);
			continue;
		}
		if (size == 0) return (0);
		for (r = sa->gpu_exports; r != NULL; r = r->next)
			if (r->ctx == ctx && (r->attr & 0x10) == 0 &&
			    trunc_page(va) < r->va + r->size && r->va < round_page(va + size)) break;
		if (r == NULL) return (0);
		error = gc_revoke(sa, trunc_page(va), round_page(va + size), ctx, NULL);
		if (error != 0) return (error);
	}
}

/* Return with graphics and aspace sx held and a preparation owner. The
 * sleeping upgrade must release graphics sx. Recheck after reacquiring both
 * locks: another admission may have cached write-only authority in that gap.
 * Pinning follows without dropping either lock, so that check and pin are
 * atomic with respect to admissions. Never revoke behind our own owner.
 * Graphics sx is reacquired before gpu_busy is reserved, so a copying fork can
 * close its gate in that gap. Never sleep on the gate here: a closed gate
 * returns ERESTART (the scanout caller holds an image control) and
 * graphics_ioctl() awaits it owning nothing. The reacquisition need not be
 * interruptible: nothing holding graphics sx or a reservation waits for a fork
 * (orbis_graphics_aspace_xlock). */
static int
gc_prepare_lock(struct sce_proc *sp, uint64_t va, uint64_t size)
{
	struct sce_aspace *sa = sp->aspace;
	struct gc_export *r;
	uint32_t ctx = sp->gpu_context;
	int error;

	for (;;) {
		orbis_graphics_leave();
		error = sce_aspace_xlock_nowait(sa);
		if (error == 0) {
			error = gc_scanout_upgrade(sa, ctx, va, size);
			sx_xunlock(&sa->lock);
		}
		orbis_graphics_enter();
		if (error != 0) return (error == EWOULDBLOCK ? ERESTART : error);
		if (sp->gpu_retired || sp->gpu_context != ctx) return (ENXIO);
		sx_xlock(&sa->lock);
		if (sa->gpu_failed) { sx_xunlock(&sa->lock); return (EIO); }
		for (r = sa->gpu_exports; size != 0 && r != NULL; r = r->next)
			if (r->ctx == sp->gpu_context && (r->attr & 0x10) == 0 &&
			    trunc_page(va) < r->va + r->size && r->va < round_page(va + size)) break;
		if (sa->fork_copies == 0 && sa->gpu_changing == NULL && (size == 0 || r == NULL)) {
			sa->gpu_busy++;
			return (0);
		}
		sx_xunlock(&sa->lock);
	}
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
	int error;

	if (size == 0 || size > 128ULL * 1024 * 1024 || va >= (1ULL << 40) ||
	    size > (1ULL << 40) - va) return (EINVAL);
	error = orbis_graphics_aspace_xlock(sa);
	if (error != 0) return (error);
	if (sa->gpu_failed || sa->gpu_busy || sa->gpu_changing != NULL) {
		error = sa->gpu_failed ? EIO : EBUSY;
		sx_xunlock(&sa->lock); return (error);
	}
	sx_xunlock(&sa->lock);
	error = gc_prepare_lock(sp, va, size);
	if (error != 0) return (error);
	error = gc_pin(td, &sa->gpu_exports, trunc_page(va), round_page(va + size));
	sx_xunlock(&sa->lock);
	if (error == 0) {
		orbis_graphics_leave();
		error = gc_publish(sp);
		orbis_graphics_enter();
	}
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

/* Guest ownership is independent of the synchronous C0 wire waiter. All queue
 * fields are protected by graphics sx; the worker drops it across transport.
 * A fixed pool permits other contexts to run while a head waits for display. */
#define GC_CONTEXT_REQUESTS 64
#define GC_GLOBAL_REQUESTS 256
struct gc_submit {
	uint32_t ctx, queue;
	uint64_t id, flip;
	uint32_t flags, count;
	struct { uint64_t va; uint32_t words, kind; } ib[128];
};
struct gc_doorbell {
	unsigned queue;
	uint32_t wptr;
	uint64_t va;
};
struct gc_request {
	struct gc_request *next;
	struct sce_proc *image;
	struct gc_target target;
	struct gc_submit submit;
	struct gc_export **plan;
	unsigned nplan;
	uint32_t wptr[ORBIS_GC_QUEUES];
	uint64_t bells, bell_generation;
	bool done, wait;
	int error;
	sbintime_t admitted;
};
struct gc_queue {
	struct task task;
	struct timeout_task poll;
	struct vmspace *vm;
	struct ucred *cred;
	unsigned compute_queues;
	/* Only the wire SUBMIT wait permits a concurrent timer publication. */
	bool awaiting, polling;
	uint64_t bell_generation;
	int poll_error;
	uint64_t doorbell[ORBIS_GC_QUEUES];
	struct gc_request *head, *tail;
	unsigned count;
};
static struct taskqueue *gc_tasks;
/* SUBMIT waiters may occupy every worker. Reserve a timer worker for their
 * producers so they cannot strand the work needed to release those waiters. */
static struct taskqueue *gc_poll_tasks;

static int
gc_store_bell(const struct gc_doorbell *kick)
{
	atomic_thread_fence_rel();
	return (suword32((void *)(uintptr_t)kick->va, kick->wptr) != 0 ? EFAULT : 0);
}

/* Acquire work BEFORE freezing its mapping plan, like graphics descriptors.
 * Queue-map exported these words already. Use held pages, not curproc's VM;
 * revocation is excluded by aspace sx and the preparation owner. No user
 * pointer access or taskqueue-process fault is permitted here. */
static int
gc_snapshot_bells(struct sce_proc *sp, uint32_t *wptr, uint64_t *bells,
    unsigned kick, uint32_t offset)
{
	struct gc_queue *q = sp->gpu_queue;
	struct gc_export *r;
	vm_offset_t alias;
	uint64_t va;
	unsigned i;
	int error;

	*bells = 0;
	if (q == NULL) return (0);
	for (i = 0; i < ORBIS_GC_QUEUES; i++) {
		va = q->doorbell[i];
		if (va == 0) continue;
		if (i + 1 == kick) wptr[i] = offset;
		else {
			for (r = sp->aspace->gpu_exports; r != NULL; r = r->next)
				if (r->ctx == sp->gpu_context && (r->attr & 0x20) != 0 &&
				    r->va <= va && va + 4 <= r->va + r->size) break;
			if (r == NULL) {
				/* A revoked/restored doorbell may have lost its cached
				 * pages. Pin it again; the caller scans once more AFTER
				 * acquiring the pointer, before freezing the plan. */
				error = gc_pin_vm(sp, q->vm, q->cred,
				    &sp->aspace->gpu_exports, 0, UINT64_MAX);
				if (error != 0) return (error);
				for (r = sp->aspace->gpu_exports; r != NULL; r = r->next)
					if (r->ctx == sp->gpu_context && (r->attr & 0x20) != 0 &&
					    r->va <= va && va + 4 <= r->va + r->size) break;
				if (r == NULL) return (EFAULT);
			}
			alias = pmap_quick_enter_page(r->pages[atop(va - r->va)]);
			wptr[i] = atomic_load_acq_32((volatile uint32_t *)(alias + (va & PAGE_MASK)));
			pmap_quick_remove_page(alias);
		}
		*bells |= 1ULL << i;
	}
	return (0);
}

int
orbis_gc_service_load(void)
{
	int error;
	gc_tasks = taskqueue_create("orbis_gpu", M_WAITOK,
	    taskqueue_thread_enqueue, &gc_tasks);
	error = taskqueue_start_threads(&gc_tasks, 8, PWAIT, "orbis gpu");
	if (error == 0) {
		gc_poll_tasks = taskqueue_create("orbis_gpu_poll", M_WAITOK,
		    taskqueue_thread_enqueue, &gc_poll_tasks);
		error = taskqueue_start_threads(&gc_poll_tasks, 1, PWAIT, "orbis gpu poll");
	}
	if (error != 0) {
		if (gc_poll_tasks != NULL) taskqueue_free(gc_poll_tasks);
		taskqueue_free(gc_tasks);
		gc_poll_tasks = gc_tasks = NULL;
	}
	return (error);
}

void
orbis_gc_service_unload(void)
{
	if (gc_poll_tasks != NULL) taskqueue_free(gc_poll_tasks);
	if (gc_tasks != NULL) taskqueue_free(gc_tasks);
	gc_poll_tasks = gc_tasks = NULL;
}

void
orbis_gpu_control_begin(struct sce_proc *sp)
{
	while (sp->gpu_controls != 0) orbis_graphics_wait(sp);
	sp->gpu_controls++;
	if (sp->gpu_queue != NULL) {
		orbis_graphics_leave();
		taskqueue_drain(gc_tasks, &sp->gpu_queue->task);
		orbis_graphics_enter();
	}
}

void
orbis_gpu_control_end(struct sce_proc *sp)
{
	KASSERT(sp->gpu_controls == 1, ("GPU control ownership"));
	sp->gpu_controls = 0; wakeup(sp);
}

static int
gc_execute(struct gc_request *r)
{
	struct sce_proc *sp = r->image;
	sbintime_t start = sbinuptime();
	unsigned i;
	int error, cleanup;

	gc_phase("queue", r->submit.id, r->admitted);
	/* A timer acquisition supersedes older queued snapshots. Its MAPs have
	 * already been published; replaying an older bell would rewind the ring. */
	if (r->bell_generation != sp->gpu_queue->bell_generation) r->bells = 0;
	orbis_graphics_leave();
	error = atomic_load_acq_int(&sp->gpu_retired) ? ECANCELED : sp->gpu_faulted ? EIO :
	    gc_publish_plan(sp, r->plan, r->nplan);
	gc_phase("transport", r->submit.id, start);
	if (error == 0 && r->submit.id != 0) {
		/* MAPs and bounded write pointers precede execution on the same
		 * FIFO. Never let a later shared-memory store widen this work. */
		for (i = 0; i < ORBIS_GC_QUEUES && error == 0; i++) {
			struct { uint32_t ctx, queue, wptr; } bell = {
			    sp->gpu_context, i + 1, r->wptr[i]};
			if ((r->bells & (1ULL << i)) != 0)
				error = gc_send(sp->gpu_epoch, sp->gpu_context, 0x33,
				    &bell, sizeof(bell), 0, &r->target);
		}
	}
	if (error == 0 && r->submit.id != 0) {
		orbis_graphics_enter();
		sp->gpu_queue->awaiting = true;
		orbis_graphics_leave();
		start = sbinuptime();
		error = gc_send(sp->gpu_epoch, sp->gpu_context, 0x30,
		    &r->submit, 32 + r->submit.count * 16, r->submit.id, &r->target);
		gc_phase("execute", r->submit.id, start);
	}
	orbis_graphics_enter();
	sp->gpu_queue->awaiting = false;
	while (sp->gpu_queue->polling) orbis_graphics_wait(sp->gpu_queue);
	if (sp->gpu_queue->poll_error != 0) {
		error = sp->gpu_queue->poll_error;
		r->target.execution_fault = 0;
		sp->gpu_queue->poll_error = 0;
	}
	start = sbinuptime();
	if (r->submit.flip != 0) {
		cleanup = orbis_dce_finish_image(sp, r->submit.flip, r->submit.id, error == 0);
		if (cleanup != 0) { error = cleanup; r->target.execution_fault = 0; }
	}
	/* ASSUMED asynchronous failure policy. BAD_PACKET preserves its
	 * completed prefix and leaves the context available. Other deferred
	 * failures poison only this image and use the provisional GPU exception
	 * convention; wire error numbers are diagnostic, not Sony payloads. */
	if (gc_submit_result(error, r->target.execution_fault) != 0 &&
	    !atomic_load_acq_int(&sp->gpu_retired)) {
		sp->gpu_faulted = true;
		/* Tokens reserved while this head executed can no longer be
		 * submitted. Release their pending/quota ownership immediately. */
		orbis_dce_cancel_unclaimed(sp);
		printf("opgpu: deferred failure ctx=%u submit=%ju token=%ju error=%d fault=%u\n",
		    sp->gpu_context, (uintmax_t)r->submit.id,
		    (uintmax_t)r->submit.flip, error, r->target.execution_fault);
		(void)sce_event_post_table(sp, -20, 0, 0);
	}
	error = gc_retire_submit(sp->aspace, sp->gpu_context, error, r->target.execution_fault);
	gc_phase("complete", r->submit.id, start);
	return (error);
}

static void
gc_worker(void *arg, int pending __unused)
{
	struct sce_proc *sp = arg;
	struct gc_queue *q = sp->gpu_queue;
	struct gc_request *r;

	orbis_graphics_enter();
	if ((r = q->head) != NULL) {
		r->error = gc_execute(r);
		q->head = r->next;
		if (q->head == NULL) q->tail = NULL;
		q->count--; atomic_subtract_int(&gc_requests, 1);
		SDT_PROBE6(sce, , , gpu__queue, sp->gpu_context, r->submit.id, r->submit.flip,
		    q->count, atomic_load_acq_int(&gc_requests), atomic_load_acq_int(&held_pages));
		r->done = true; wakeup(r); wakeup(q);
		free(r->plan, M_GC_EXEC); r->plan = NULL;
		sce_proc_release(r->image);
		if (!r->wait) free(r, M_GC_EXEC);
	}
	/* Yield the pool between queue heads; admissions never re-enqueue a
	 * running head. Native taskqueues do not serialize a task for us. */
	if (q->head != NULL) taskqueue_enqueue(gc_tasks, &q->task);
	orbis_graphics_leave();
}

/* Validate roots against the held plan, not the earlier unlocked ioctl
 * snapshot. A VM mutation may have won before preparation reserved the cache. */
static int
gc_check_roots(const struct orbis_gc_ib *ibs, unsigned count,
    struct gc_export **plan, unsigned nplan)
{
	uint64_t va, end, next;
	unsigned i, j;
	for (i = 0; i < count; i++) {
		va = ((uint64_t)ibs[i].high << 32) | ibs[i].low;
		end = va + (uint64_t)ibs[i].words * 4;
		while (va < end) {
			next = va;
			for (j = 0; j < nplan; j++)
				if (plan[j]->va <= va && va < plan[j]->va + plan[j]->size &&
				    (plan[j]->attr & 0x10) != 0)
					next = MAX(next, MIN(end, plan[j]->va + plan[j]->size));
			if (next == va) return (EFAULT);
			va = next;
		}
	}
	return (0);
}

static int
gc_admission_error(struct sce_proc *sp)
{
	if (sp->gpu_retired) return (ENXIO);
	if (sp->gpu_controls != 0) return (EBUSY);
	if (sp->gpu_faulted) return (EIO);
	if (gc_requests >= GC_GLOBAL_REQUESTS ||
	    (sp->gpu_queue != NULL && sp->gpu_queue->count >= GC_CONTEXT_REQUESTS))
		return (EAGAIN);
	return (0);
}

/* Direct doorbell stores cannot trap on the shared RAM page. While compute
 * queues are mapped, periodically service them through the same bounded FIFO,
 * acquire/pin/plan/SUBMIT path as graphics. A later direct store can reference memory
 * mapped since the last ioctl: refresh GPU-visible extents from the retained
 * owning VM, never the taskqueue thread's process or credentials. Pinning holds
 * graphics/aspace sx and a preparation owner just like syscall admission.
 * Work is acquired BEFORE that scan and carried with the plan; later stores
 * cannot widen the runtime's acquired range until another synchronized kick.
 * While the head waits on SUBMIT, the timer may publish MAP/bell updates
 * beside that waiter so late compute producers can resume graphics. Earlier
 * queued snapshots are superseded; no second SUBMIT or completion is invented.
 * Initial publication and VM/fork gates retry next tick without waiting on
 * a gate. Controls draining the accepted head still allow producer updates.
 * No timer or extra requests exist for graphics-only titles. */
static void
gc_poll(void *arg, int pending __unused)
{
	struct sce_proc *sp = arg;
	struct sce_aspace *sa = sp->aspace;
	struct gc_queue *q;
	struct gc_request *r;
	struct gc_export **plan = NULL;
	unsigned nplan = 0;
	uint32_t wptr[ORBIS_GC_QUEUES] = {0};
	uint64_t bells;
	bool servicing;
	int error;

	orbis_graphics_enter();
	q = sp->gpu_queue;
	if (q->compute_queues == 0 || sp->gpu_retired) goto out;
	servicing = q->count != 0;
	if ((servicing ? sp->gpu_faulted : gc_admission_error(sp) != 0) ||
	    (servicing && !q->awaiting) ||
	    q->polling || q->poll_error != 0 || q->bell_generation == UINT64_MAX ||
	    sp->gpu_submit == UINT64_MAX || !sx_try_xlock(&sa->lock)) goto again;
	if (sa->fork_copies != 0 || sa->gpu_changing != NULL || sa->gpu_failed) {
		sx_xunlock(&sa->lock);
		goto again;
	}
	sa->gpu_busy++;
	error = gc_snapshot_bells(sp, wptr, &bells, 0, 0);
	if (error == 0) error = gc_pin_vm(sp, q->vm, q->cred, &sa->gpu_exports, 0, UINT64_MAX);
	if (error == 0) error = gc_plan(sp, &plan, &nplan, 0, UINT64_MAX, 0, 0);
	if (error != 0) {
		/* No request/MAP was sent. Keep cached pins for a retry; VM
		 * mutations revoke them normally, including a partial pin. */
		sa->gpu_busy--; wakeup(sa);
	}
	sx_xunlock(&sa->lock);
	if (error != 0) goto again;
	if (servicing) {
		/* The original worker owns its SUBMIT waiter. Publish a fresh plan
		 * and bounded bells on this timer task, never another SUBMIT behind
		 * that waiter. awaiting excludes its MAP/bell publication phase;
		 * polling prevents its retirement/next head from overtaking us. */
		struct gc_target target = {.state = sp, .eop_ident = 0x40};
		unsigned i;
		q->polling = true; q->bell_generation++;
		orbis_graphics_leave();
		error = gc_publish_plan(sp, plan, nplan);
		for (i = 0; i < ORBIS_GC_QUEUES && error == 0; i++) {
			struct { uint32_t ctx, queue, wptr; } bell = {
			    sp->gpu_context, i + 1, wptr[i]};
			if ((bells & (1ULL << i)) != 0)
				error = gc_send(sp->gpu_epoch, sp->gpu_context, 0x33,
				    &bell, sizeof(bell), 0, &target);
		}
		orbis_graphics_enter();
		q->poll_error = error;
		sx_xlock(&sa->lock);
		sa->gpu_busy--; wakeup(sa);
		sx_xunlock(&sa->lock);
		free(plan, M_GC_EXEC);
		q->polling = false; wakeup(q);
		goto again;
	}
	r = malloc(sizeof(*r), M_GC_EXEC, M_WAITOK | M_ZERO);
	r->image = sp; refcount_acquire(&sp->refs);
	r->plan = plan; r->nplan = nplan;
	memcpy(r->wptr, wptr, sizeof(wptr)); r->bells = bells;
	r->bell_generation = q->bell_generation;
	r->target.state = sp; r->target.eop_ident = 0x40;
	r->submit.ctx = sp->gpu_context; r->submit.id = ++sp->gpu_submit;
	r->admitted = sbinuptime();
	q->head = q->tail = r; q->count = 1;
	atomic_add_int(&gc_requests, 1);
	taskqueue_enqueue(gc_tasks, &q->task);
again:
	taskqueue_enqueue_timeout(gc_poll_tasks, &q->poll, MAX(1, (hz + 99) / 100));
out:
	orbis_graphics_leave();
}

/* Graphics sx held. One watch per runtime-mapped queue. The image owns its
 * task storage through detach, which drains the timer before freeing it. */
void
orbis_gc_queue_watch(struct sce_proc *sp, unsigned id, uint64_t doorbell)
{
	struct gc_queue *q = sp->gpu_queue;

	if (q == NULL || sp->gpu_retired) return;
	KASSERT(id >= 1 && id <= ORBIS_GC_QUEUES, ("compute watch identity"));
	if (doorbell != 0) {
		KASSERT(q->doorbell[id - 1] == 0, ("duplicate compute watch"));
		q->doorbell[id - 1] = doorbell;
		if (q->compute_queues++ == 0)
			taskqueue_enqueue_timeout(gc_poll_tasks, &q->poll, MAX(1, (hz + 99) / 100));
	} else {
		KASSERT(q->doorbell[id - 1] != 0, ("missing compute watch"));
		q->doorbell[id - 1] = 0;
		KASSERT(q->compute_queues != 0, ("compute watch underflow"));
		if (--q->compute_queues == 0)
			(void)taskqueue_cancel_timeout(gc_poll_tasks, &q->poll, NULL);
	}
}

static int
gc_admit(struct thread *td, const struct orbis_gc_ib *ibs, unsigned count,
    unsigned queue, uint64_t token, bool ordinary, bool wait,
    const struct gc_doorbell *kick)
{
	struct opgpu_transfer probe = {0};
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_aspace *sa = sp->aspace;
	struct gc_request *r;
	struct gc_queue *q;
	struct gc_export **plan = NULL;
	unsigned nplan = 0;
	uint32_t wptr[ORBIS_GC_QUEUES] = {0};
	uint64_t bells = 0;
	uint64_t va = 0, size = 0, label = 0, label_size = 0;
	sbintime_t start = sbinuptime(), pin_start;
	unsigned i;
	int error;

	error = opgpu_transfer(&probe);
	if (!probe.present) return (token != 0 ? ENXIO : kick != NULL ? gc_store_bell(kick) : 0);
	if (error != 0) return (error);
	if (count == 0 && !ordinary && token != 0) return (EINVAL);
	if (count > 128) return (E2BIG);
	if (gc_tasks == NULL) return (ENXIO);
	error = gc_admission_error(sp);
	if (error != 0) return (error);
	/* Query unclaimed authority before a possible upgrade drain. Pending
	 * metadata is immutable; take below revalidates token lifetime after waits. */
	if (token != 0) {
		error = orbis_dce_surface(td, token, &va, &size, &label, &label_size);
		if (error != 0) return (error);
	}
	/* Cold context creation can drop graphics sx. Finish it before taking
	 * the joint preparation locks; no later drop may separate check/pin. */
	error = orbis_gpu_context(td);
	if (error != 0) return (error);
	error = gc_prepare_lock(sp, va, size);
	if (error != 0) return (error);
	/* Recheck all admission gates after the interruptible reservation wait. */
	error = gc_admission_error(sp);
	if (error != 0) goto unlock_failed;
	if (token != 0) {
		error = ordinary ? orbis_dce_take_flip(td, token) : orbis_dce_take(td, token);
		if (error != 0) goto unlock_failed;
		error = orbis_dce_surface(td, token, &va, &size, &label, &label_size);
		if (error != 0) goto unlock_cancel;
	}
	/* No further graphics lock drop until commitment: capacity is now
	 * reserved against all other admissions, including cold context creates. */
	pin_start = sbinuptime();
	error = ordinary ? 0 : gc_snapshot_bells(sp, wptr, &bells,
	    kick != NULL ? kick->queue : 0, kick != NULL ? kick->wptr : 0);
	if (error == 0 && size != 0) error = gc_pin(td, &sa->gpu_exports,
	    trunc_page(va), round_page(va + size));
	if (error == 0 && ordinary && label_size != 0)
		error = gc_pin(td, &sa->gpu_exports, trunc_page(label), round_page(label + label_size));
	if (error == 0 && !ordinary) error = gc_pin(td, &sa->gpu_exports, 0, UINT64_MAX);
	if (error == 0) error = gc_plan(sp, &plan, &nplan,
	    ordinary && size != 0 ? trunc_page(va) : 0,
	    ordinary ? (size != 0 ? round_page(va + size) : 0) : UINT64_MAX,
	    trunc_page(label), round_page(label + label_size));
	if (error == 0) error = gc_check_roots(ibs, count, plan, nplan);
	sx_xunlock(&sa->lock);
	gc_phase("export", sp->gpu_submit + !ordinary, pin_start);
	if (error != 0) goto cancel;
	if (!ordinary && sp->gpu_submit == UINT64_MAX) { error = EOVERFLOW; goto cancel; }
	/* No later failure or lock drop before FIFO commitment. If the ioctl's
	 * shared-word store fails, its supplied write pointer must not execute. */
	if (kick != NULL && (error = gc_store_bell(kick)) != 0) goto cancel;
	r = malloc(sizeof(*r), M_GC_EXEC, M_WAITOK | M_ZERO);
	r->wait = wait;
	r->image = sp; refcount_acquire(&sp->refs);
	r->plan = plan; r->nplan = nplan;
	memcpy(r->wptr, wptr, sizeof(wptr)); r->bells = bells;
	r->target.state = sp; r->target.eop_ident = queue == 0 ? 0x40 : 0x41;
	r->submit.ctx = sp->gpu_context;
	r->submit.id = ordinary ? 0 : ++sp->gpu_submit;
	r->submit.flip = token; r->submit.count = count;
	for (i = 0; i < count; i++) {
		r->submit.ib[i].va = ((uint64_t)ibs[i].high << 32) | ibs[i].low;
		r->submit.ib[i].words = ibs[i].words;
		r->submit.ib[i].kind = ibs[i].header == 0xc0023300;
	}
	if (sp->gpu_queue == NULL) {
		sp->gpu_queue = malloc(sizeof(*q), M_GC_EXEC, M_WAITOK | M_ZERO);
		/* The image's timer outlives the admitting syscall. Detach drains
		 * both tasks before releasing this VM and credential authority. */
		sp->gpu_queue->vm = vmspace_acquire_ref(td->td_proc);
		KASSERT(sp->gpu_queue->vm != NULL, ("live GPU admission VM"));
		sp->gpu_queue->cred = td->td_ucred; crhold(sp->gpu_queue->cred);
		TASK_INIT(&sp->gpu_queue->task, 0, gc_worker, sp);
		TIMEOUT_TASK_INIT(gc_poll_tasks, &sp->gpu_queue->poll, 0, gc_poll, sp);
	}
	q = sp->gpu_queue; r->admitted = sbinuptime();
	r->bell_generation = q->bell_generation;
	if (q->tail != NULL) q->tail->next = r; else q->head = r;
	q->tail = r; q->count++; atomic_add_int(&gc_requests, 1);
	gc_phase("admission", r->submit.id, start);
	SDT_PROBE6(sce, , , gpu__queue, sp->gpu_context, r->submit.id, token,
	    q->count, atomic_load_acq_int(&gc_requests), atomic_load_acq_int(&held_pages));
	if (q->count == 1) taskqueue_enqueue(gc_tasks, &q->task);
	if (!wait) return (0);
	/* Synchronous adapter for validation: commitment cannot be interrupted. */
	while (!r->done) {
		orbis_graphics_leave();
		taskqueue_drain(gc_tasks, &q->task);
		orbis_graphics_enter();
	}
	error = r->error; free(r, M_GC_EXEC);
	return (error);
unlock_cancel:
	sx_xunlock(&sa->lock);
	goto cancel;
unlock_failed:
	sx_xunlock(&sa->lock);
	goto failed;
cancel:
	free(plan, M_GC_EXEC);
	if (token != 0) (void)orbis_dce_finish_image(sp, token, 0, false);
failed:
	return (gc_retire_submit(sa, sp->gpu_context, error, 0));
}

int
orbis_gc_forward_flip(struct thread *td, const struct orbis_gc_ib *ibs, unsigned count,
    unsigned queue, uint64_t token)
{
	return (gc_admit(td, ibs, count, queue, token, false, false, NULL));
}

int
orbis_gc_kick(struct thread *td, unsigned queue, uint32_t wptr, uint64_t va)
{
	const struct gc_doorbell kick = {queue, wptr, va};
	return (gc_admit(td, NULL, 0, 0, 0, false, false, &kick));
}

int
orbis_gpu_flip(struct thread *td, uint64_t token)
{
	return (gc_admit(td, NULL, 0, 0, token, true, false, NULL));
}

void
orbis_gc_detach(struct sce_proc *sp)
{
	struct opgpu_transfer probe = {0};
	struct sce_aspace *sa = sp->aspace;
	struct vmspace *vm = NULL;
	struct ucred *cred = NULL;
	uint32_t ctx;

	orbis_graphics_enter();
	atomic_store_rel_int(&sp->gpu_retired, 1);
	orbis_dce_detach(sp);
	orbis_gpu_control_begin(sp);
	ctx = sp->gpu_context;
	if (sp->gpu_queue != NULL) {
		orbis_graphics_leave();
		taskqueue_drain_timeout(gc_poll_tasks, &sp->gpu_queue->poll);
		orbis_graphics_enter();
		vm = sp->gpu_queue->vm; cred = sp->gpu_queue->cred;
		free(sp->gpu_queue, M_GC_EXEC); sp->gpu_queue = NULL;
	}
	orbis_graphics_leave();
	if (ctx == 0) goto out;
	sx_xlock(&sa->lock);
	while (sa->gpu_changing != NULL)
		(void)sx_sleep(sa, &sa->lock, 0, "gcdetach", 0);
	(void)gc_revoke(sa, 0, UINT64_MAX, ctx, NULL);
	sx_xunlock(&sa->lock);
	if (opgpu_transfer(&probe) == 0 && probe.epoch == sp->gpu_epoch)
		(void)gc_send(probe.epoch, ctx, 0x11, &ctx, sizeof(ctx), 0, NULL);
out:
	orbis_graphics_enter();
	sp->gpu_context = 0;
	orbis_gpu_control_end(sp);
	orbis_graphics_leave();
	if (vm != NULL) vmspace_free(vm);
	if (cred != NULL) crfree(cred);
}
