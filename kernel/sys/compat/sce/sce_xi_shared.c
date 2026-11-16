/* SPDX-License-Identifier: BSD-2-Clause
 * Included by sce_xi.c. Shared VM children never return on an inherited stack.
 * CREATE's stack-owned request exists only through synchronous fork1, without
 * a parent wait. The process_fork hook runs after cpu_fork and before publication.
 */
struct xi_child_pending {
	struct xi_child value;
	struct thread *owner;
};

static bool
xi_child_band(uint64_t lo, uint64_t size)
{
	return (size != 0 && lo >= XI_HOST_BAND_LO && lo < XI_HOST_BAND_HI &&
	    size <= XI_HOST_BAND_HI - lo);
}

static int
xi_child_create(struct thread *td, void *args)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	syscallarg_t *a = args;
	struct xi_child_pending pending = { .owner = td };
	struct xi_child *v = &pending.value;
	struct xi_ctx ctx;
	int error;

	if (a[0] != XI_VERSION || a[2] != sizeof(*v) ||
	    !sp->xi.registered || sce_thread_xi_ctx(td) == 0)
		return (EINVAL);
	error = copyin((void *)a[1], v, sizeof(*v));
	if (error != 0)
		return (error);
	if (v->xch_size != sizeof(*v) || v->xch_version != XI_VERSION ||
	    (v->xch_flags != (RFPROC | RFMEM) &&
	    v->xch_flags != (RFPROC | RFMEM | RFFDG) &&
	    v->xch_flags != (RFPROC | RFMEM | RFCFDG)) ||
	    !xi_child_band(v->xch_stack, v->xch_stack_size) ||
	    v->xch_stack_size < 65536 || (v->xch_stack & 15) != 0 ||
	    !xi_child_band(v->xch_tls, 64) ||
	    !xi_child_band(v->xch_arg, 1) ||
	    !sce_xi_host_code(td, v->xch_entry))
		return (EINVAL);
	error = sce_xi_snapshot(td, &ctx, XI_STATE_SYSCALL);
	if (error != 0)
		return (error);
	if (ctx.xc_gpr[0] != 251 || ctx.xc_gpr[7] != v->xch_flags)
		return (EPROTO);
	PROC_LOCK(td->td_proc);
	if (sp->xi_child_pending != NULL ||
	    sce_xi_lifecycle_gated_locked(td->td_proc)) {
		PROC_UNLOCK(td->td_proc);
		return (EBUSY);
	}
	sp->xi_child_pending = &pending;
	PROC_UNLOCK(td->td_proc);
	error = sce_xi_fork_shared(td, (int)v->xch_flags);
	PROC_LOCK(td->td_proc);
	sp->xi_child_pending = NULL;
	PROC_UNLOCK(td->td_proc);
	/* Never let a native ERESTART repeat CREATE after consuming the child. */
	return (error == ERESTART ? EINTR : error);
}

bool
sce_xi_shared_fork(struct thread *td, struct proc *child, struct sce_proc *copy)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	struct xi_child_pending *pending;
	struct thread *ctd = FIRST_THREAD_IN_PROC(child);
	struct sce_xi_sigstate *ss = NULL, *parent_signal, *other;
	struct xi_child v;
	stack_t stack;
	uint64_t tid = ctd->td_tid;
	bool guest_signals;
	int error;

	PROC_LOCK(td->td_proc);
	pending = sp->xi_child_pending;
	if (pending == NULL || pending->owner != td) {
		PROC_UNLOCK(td->td_proc);
		return (false);
	}
	v = pending->value;
	parent_signal = sce_thread_xi_signal_locked(td);
	guest_signals = parent_signal != NULL && parent_signal->guest_signals;
	copy->xi = sp->xi;
	copy->xi.registered = false;
	copy->xi_image_epoch = xi_lc_image();
	PROC_UNLOCK(td->td_proc);
	stack = (stack_t){ .ss_sp = (void *)v.xch_stack,
	    .ss_size = v.xch_stack_size };
	error = cpu_set_upcall(ctd, (void *)v.xch_entry, (void *)v.xch_arg, &stack);
	if (error == 0)
		error = cpu_set_user_tls(ctd, (void *)v.xch_tls, THR_C_RUNTIME);
	if (error == 0)
		error = sce_xi_signal_reserve_child(ctd, v.xch_registration, v.xch_start_out,
		    guest_signals, &ss);
	if (error == 0) {
		/* RFMEM shares user addresses, not XI resource ownership. The
		 * ordinary validator checks only the child's fresh process list.
		 * Also exclude every parent registration before publishing a TID
		 * or permitting either owner to write the other's service word. */
		PROC_LOCK(td->td_proc);
		for (other = sp->xi_signals; other != NULL; other = other->next) {
			if (sce_xi_signal_resources_overlap(ss, other)) {
				error = EBUSY;
				break;
			}
		}
		PROC_UNLOCK(td->td_proc);
	}
	if (error == 0) {
		copy->xi.start.xs_tid = (uint32_t)tid;
		error = copyout(&copy->xi.start, (void *)v.xch_start_out, sizeof(struct xi_start));
	}
	if (error == 0)
		error = copyout(&tid, (void *)(ss->reg.xr_slot + 24), sizeof(tid));
	PROC_LOCK(child);
	if (error == 0)
		error = sce_thread_xi_signal_set_locked(ctd, ss);
	if (error == 0) {
		ss->dispatcher = ss->ready = true;
		copy->xi.registered = true;
	} else {
		if (ss != NULL)
			sce_xi_signal_release_locked(ss);
		/* Real post-creation failure: kill the actual child, never return it
		 * through the parent's host continuation or fabricate fork errno. */
		kern_psignal(child, SIGKILL);
		log(LOG_WARNING, "sce: xi: XI_CHILD_BOOTSTRAP pid=%d error=%d\n",
		    child->p_pid, error);
	}
	PROC_UNLOCK(child);
	return (true);
}

/* PID reuse is harmless: only a child still sharing this actual VM can retain
 * our capsule. A zombie cannot execute or use its XI user buffers again. A
 * failed exec keeps the VM and returns zero; no child-written done flag exists. */
static int
xi_child_poll(struct thread *td, void *args)
{
	syscallarg_t *a = args;
	struct proc *p;

	if (!sce_xi_translated(td->td_proc) || a[0] > PID_MAX)
		return (EINVAL);
	p = pfind_any((pid_t)a[0]);
	td->td_retval[0] = p == NULL || p->p_state == PRS_ZOMBIE ||
	    p->p_vmspace != td->td_proc->p_vmspace;
	if (p != NULL)
		PROC_UNLOCK(p);
	return (0);
}

/* Sparse metadata only; never reads guest bytes. Runtime serializes guest VM
 * mutation against snapshot construction and refuses it while a child lives. */
static int
xi_child_map(struct thread *td, void *args)
{
	syscallarg_t *a = args;
	vm_map_t map = &td->td_proc->p_vmspace->vm_map;
	vm_map_entry_t e;
	vm_object_t object;
	uint64_t out[3] = { 0 };

	if (!sce_xi_translated(td->td_proc) || !sce_thread_xi_ctx(td))
		return (EPROTO);
	vm_map_lock_read(map);
	for (e = vm_map_entry_first(map); e != &map->header;
	    e = vm_map_entry_succ(e)) {
		if (e->end <= a[0] || e->start >= XI_GUEST_LIMIT(td->td_proc->p_sysent) ||
		    sce_xi_va_conflict(e->start, e->end) ||
		    (e->eflags & (MAP_ENTRY_IS_SUB_MAP | MAP_ENTRY_GUARD)) != 0)
			continue;
		out[0] = MAX(e->start, a[0]);
		out[1] = MIN(e->end, XI_GUEST_LIMIT(td->td_proc->p_sysent));
		out[2] = e->protection;
		object = e->object.vm_object;
		if (object != NULL) {
			VM_OBJECT_RLOCK(object);
			if (object->type != OBJT_SWAP && object->type != OBJT_VNODE)
				out[2] |= XI_CHILD_MAP_TRAP;
			VM_OBJECT_RUNLOCK(object);
		}
		break;
	}
	vm_map_unlock_read(map);
	return (copyout(out, (void *)a[1], sizeof(out)));
}
