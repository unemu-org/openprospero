/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Prospero native amd64 skeleton, S12 / op-3p0.1. The shared exec, stack,
 * register, signal and teardown hooks provisionally use the Orbis mechanics;
 * these are implementation choices pending S13, not measured PS5 contracts.
 * Built into orbis.ko to keep one owner of the common SCE state/activator.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/sysent.h>
#include <sys/syslog.h>
#include <bsm/audit_kevents.h>
#include <machine/frame.h>
#include <machine/md_var.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/prospero/prospero.h>

static struct sysentvec prospero_sysvec;

int
prospero_nosys(struct thread *td, void *args __unused)
{
	struct proc *p = td->td_proc;
	struct sce_proc *sp = sce_proc_get(p);
	unsigned code = td->td_sa.original_code;
	unsigned slot = code < PROSPERO_SYS_MAXSYSCALL ? code :
	    PROSPERO_SYS_MAXSYSCALL;
	uint64_t bit = UINT64_C(1) << (slot % 64);
	bool first;

	PROC_LOCK(p);
	first = (sp->prospero_nosys[slot / 64] & bit) == 0;
	sp->prospero_nosys[slot / 64] |= bit;
	PROC_UNLOCK(p);
	if (first)
		log(LOG_WARNING,
		    "prospero: pid %d (%s): unknown syscall %u, rip 0x%jx\n",
		    p->p_pid, p->p_comm, code, (uintmax_t)td->td_frame->tf_rip);
	return (ENOSYS);
}

static struct sysent prospero_nosys_sysent = {
	.sy_call = prospero_nosys,
	.sy_auevent = AUE_NULL,
	.sy_thrcnt = SY_THR_STATIC,
};

static int
prospero_fetch_syscall_args(struct thread *td)
{
	unsigned code = td->td_frame->tf_rax;

	/* Normalize the amd64 fast-entry frame before shared hooks inspect it. */
	td->td_frame->tf_r10 = td->td_frame->tf_rcx;
	td->td_frame->tf_r11 = td->td_frame->tf_rflags;
	td->td_frame->tf_trapno = 0;
	td->td_frame->tf_addr = 0;
	/* Reject unknown numbers BEFORE native fetch: FreeBSD interprets 0/198
	 * as indirect calls. Prospero has no measured indirect-call contract.
	 * No arity or argument memory is read for an unknown number. */
	if (code >= PROSPERO_SYS_MAXSYSCALL ||
	    prospero_sysent[code].sy_call == prospero_nosys) {
		td->td_sa.code = td->td_sa.original_code = code;
		td->td_sa.callp = &prospero_nosys_sysent;
		memset(td->td_sa.args, 0, sizeof(td->td_sa.args));
		td->td_retval[0] = 0;
		td->td_retval[1] = td->td_frame->tf_rdx;
		return (0);
	}
	return (cpu_fetch_syscall_args(td));
}

void
prospero_sysvec_install(const struct sysentvec *shared)
{
	prospero_sysent_init();
	prospero_sysvec = *shared;
	prospero_sysvec.sv_size = PROSPERO_SYS_MAXSYSCALL;
	prospero_sysvec.sv_table = prospero_sysent;
	prospero_sysvec.sv_syscallnames = prospero_syscallnames;
	prospero_sysvec.sv_fetch_syscall_args = prospero_fetch_syscall_args;
	prospero_sysvec.sv_set_syscall_retval = cpu_set_syscall_retval;
	prospero_sysvec.sv_name = "Prospero ELF64";
	/* Unknown syscalls return ENOSYS, never SIGSYS. */
	prospero_sysvec.sv_flags &= ~SV_SIGSYS;
	sce_prospero_sysvec = &prospero_sysvec;
}
