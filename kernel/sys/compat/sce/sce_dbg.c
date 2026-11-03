/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Copyright (c) 2026 Mikołaj Mikołajczyk
 *
 * Module map of a Sony process for debugging tools (S20, op-5ry.25,
 * chapter 10).
 *
 * FreeBSD's libproc learns a process's objects from librtld_db, which needs
 * FreeBSD's rtld (AT_BASE and its r_debug_state symbols), and from
 * kern.proc.vmmap paths; a Sony process has neither (the kernel loads its
 * modules, S04, into anonymous memory). This file publishes the kernel's own
 * module table instead, without touching anything outside sys/compat:
 *
 *   sce:::dynlib-map(pid, handle, path, base, text_start, text_end)
 *	fired when an object is mapped (the executable at exec, modules on
 *	594/599)
 *   sysctl kern.sce.dynlib_maps
 *	one line per object of every Sony process:
 *	"pid handle base text_start text_end size path [vmlib]"
 *
 * tools/diagnostics/sce-ustack turns ustack() addresses into
 * module`symbol+offset with either.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/sbuf.h>
#include <sys/sdt.h>
#include <sys/sx.h>
#include <sys/sysctl.h>
#include <sys/sysent.h>
#include <sys/elf64.h>

#include <vm/vm.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>

SDT_PROVIDER_DECLARE(sce);
/* sce:::dynlib-map(pid, handle, path, base, text_start, text_end) */
SDT_PROBE_DEFINE6(sce, , , dynlib__map, "pid_t", "int", "char *",
    "uintptr_t", "uintptr_t", "uintptr_t");

void
sce_dbg_mapped(struct proc *p, struct sce_obj *obj)
{
	SDT_PROBE6(sce, , , dynlib__map, p->p_pid, obj->handle, obj->path,
	    obj->base, obj->text_start, obj->text_end);
}

static int
sce_sysctl_dynlib_maps(SYSCTL_HANDLER_ARGS)
{
	struct sce_proc *sp;
	struct sce_obj *obj;
	struct proc *p;
	struct sbuf sb;
	int error;

	/* The sbuf drains to user space under allproc_lock: wire it first. */
	error = sysctl_wire_old_buffer(req, 0);
	if (error != 0)
		return (error);
	sbuf_new_for_sysctl(&sb, NULL, 1024, req);
	sx_slock(&allproc_lock);
	FOREACH_PROC_IN_SYSTEM(p) {
		PROC_LOCK(p);
		if (sce_exec_sysvec == NULL || p->p_sysent != sce_exec_sysvec ||
		    (p->p_flag & P_WEXIT) != 0 || p_candebug(curthread, p) != 0 ||
		    (sp = sce_proc_hold(p)) == NULL) {
			PROC_UNLOCK(p);
			continue;
		}
		PROC_UNLOCK(p);
		/*
		 * The reference keeps the table alive across a concurrent
		 * exec, which detaches it (sv_onexec_old) while we read.
		 */
		/*
		 * Never sleep on the table's lock here: allproc_lock is held,
		 * and a 594 can keep the table locked for as long as its file
		 * reads take, which would stall every fork and exit behind
		 * this reader. A process that is loading is left out.
		 */
		if (!sx_try_slock(&sp->aspace->lock)) {
			sce_proc_release(sp);
			continue;
		}
		TAILQ_FOREACH(obj, &sp->aspace->objs, link)
			sbuf_printf(&sb, "%d %d %#jx %#jx %#jx %#jx %s%s\n",
			    p->p_pid, obj->handle, (uintmax_t)obj->base,
			    (uintmax_t)obj->text_start, (uintmax_t)obj->text_end,
			    (uintmax_t)obj->size, obj->path,
			    obj->vmlib ? " vmlib" : "");
		sx_sunlock(&sp->aspace->lock);
		sce_proc_release(sp);
	}
	sx_sunlock(&allproc_lock);
	error = sbuf_finish(&sb);
	sbuf_delete(&sb);
	return (error);
}

SYSCTL_NODE(_kern, OID_AUTO, sce, CTLFLAG_RD | CTLFLAG_MPSAFE, 0,
    "Sony personality");

/*
 * Inspect only the caller; also detects a leaked table on a native process.
 * Bit 1 compares the raw pointer and never dereferences it: on another
 * sysvec the field is not Sony state (sce_dynlib.h), so it is a diagnostic,
 * not proof that a Sony table is attached.
 */
static int
sce_sysctl_proc_state(SYSCTL_HANDLER_ARGS)
{
	struct proc *p = curproc;
	int state;

	PROC_LOCK(p);
	state = (sce_exec_sysvec != NULL && p->p_sysent == sce_exec_sysvec ? 1 : 0) |
	    (p->p_emuldata != NULL ? 2 : 0);
	PROC_UNLOCK(p);
	return (sysctl_handle_int(oidp, &state, 0, req));
}

SYSCTL_PROC(_kern_sce, OID_AUTO, proc_state,
    CTLTYPE_INT | CTLFLAG_RD | CTLFLAG_MPSAFE, NULL, 0,
    sce_sysctl_proc_state, "I",
    "caller state: bit 0 Sony sysvec, bit 1 personality data attached");

SYSCTL_PROC(_kern_sce, OID_AUTO, dynlib_maps,
    CTLTYPE_STRING | CTLFLAG_RD | CTLFLAG_MPSAFE, NULL, 0,
    sce_sysctl_dynlib_maps, "A",
    "loaded objects of every Sony process: "
    "pid handle base text_start text_end size path [vmlib]");
