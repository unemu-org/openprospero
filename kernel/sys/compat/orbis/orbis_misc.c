/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis entry points whose implementation is shared in sys/compat/sce
 * (VM in sce_vm.c; sysctl in sce_sysctl.c).
 * Records: contracts/orbis/syscalls.toml.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/mman.h>
#include <sys/jail.h>
#include <sys/lock.h>
#include <sys/sx.h>
#include <sys/ucred.h>
#include <sys/proc.h>
#include <sys/syscallsubr.h>
#include <sys/sysent.h>
#include <sys/sysproto.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>
#include <compat/orbis/orbis_start_layout.h>

int	sce_mdbg_service(struct thread *td, int op, const void *arg1,
	    const void *arg2);

/* 601 mdbg_service: Sony's own call, implemented in sys/compat/sce. */
int
sys_orbis_mdbg_service(struct thread *td, struct orbis_mdbg_service_args *uap)
{
	return (sce_mdbg_service(td, uap->op, uap->arg1, uap->arg2));
}

/*
 * Firmware launch word, op-mol.56. READ ABI and ASSUMED admission/length
 * policy: docs/research/t2-sandbox-path.md. A non-NULL first argument is a
 * user string pointer, never an integer selector or a target pid.
 */
int
sys_orbis_is_in_sandbox(struct thread *td,
    struct orbis_is_in_sandbox_args *uap __unused)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);

	sx_slock(&sp->lock);
	td->td_retval[0] = sp->sandbox_word[0] != '\0';
	sx_sunlock(&sp->lock);
	return (0);
}

int
sys_orbis_randomized_path(struct thread *td,
    struct orbis_randomized_path_args *uap)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	char word[SCE_SANDBOX_WORD_LEN + 1] = { 0 };
	size_t len, needed;
	bool allowed;
	int error;

	if (uap->word != NULL) {
		if (uap->buf != NULL || uap->len != NULL)
			return (EINVAL);
		sx_slock(&sp->lock);
		allowed = !sp->title;
		sx_sunlock(&sp->lock);
		/* The observed setter runs in SysCore's child before chroot/exec.
		 * Never grant a title the system caller's state-setting authority. */
		if (!allowed || !jailed(td->td_ucred) ||
		    td->td_ucred->cr_uid != 0)
			return (EPERM);
		error = copyinstr(uap->word, word, sizeof(word), &needed);
		if (error != 0)
			return (error == ENAMETOOLONG ? EINVAL : error);
		if (needed != sizeof(word))
			return (EINVAL);
		/* LNC generates ten ASCII alphanumeric characters. It supplies
		 * entropy and mounts the views; the kernel stores only the word. */
		for (len = 0; len < SCE_SANDBOX_WORD_LEN; len++)
			if (!((word[len] >= 'a' && word[len] <= 'z') ||
			    (word[len] >= 'A' && word[len] <= 'Z') ||
			    (word[len] >= '0' && word[len] <= '9')))
				return (EINVAL);
		sx_xlock(&sp->lock);
		memcpy(sp->sandbox_word, word, sizeof(word));
		sx_xunlock(&sp->lock);
		td->td_retval[0] = 0;
		return (0);
	}
	error = copyin(uap->len, &len, sizeof(len));
	if (error != 0)
		return (error);
	sx_slock(&sp->lock);
	memcpy(word, sp->sandbox_word, sizeof(word));
	sx_sunlock(&sp->lock);
	needed = strlen(word) + 1;
	if (len < needed)
		return (EINVAL);
	/* Preserve the previous empty-word capacity convention for both
	 * profiles. Exact retail writeback/error ordering remains unmeasured. */
	error = copyout(word, uap->buf, needed);
	if (error != 0)
		return (error);
	error = copyout(&len, uap->len, sizeof(len));
	if (error != 0)
		return (error);
	td->td_retval[0] = 0;
	return (0);
}

/* 55 is a known call, but no guest may restart the native host. */
int
sys_orbis_reboot(struct thread *td, struct orbis_reboot_args *uap)
{

	sce_unsupported(td, "reboot", "host reboot refused (opt %#x): EPERM",
	    uap->opt);
	return (EPERM);
}

/*
 * S06 E1 (PS4 11.00): thr_kill(-1, 0) and thr_set_name(-1, "x")
 * succeed. In FreeBSD -1 in thr_kill means every other thread; when
 * there is none it returns ESRCH. Restrict the exception to the measured
 * arguments. Other ids, signals and copyin errors keep FreeBSD's result.
 * Only the Orbis table calls these adapters; native sysent is unchanged.
 */
int
sys_orbis_thr_kill(struct thread *td, struct orbis_thr_kill_args *uap)
{
	struct thr_kill_args ap = { .id = uap->id, .sig = uap->sig };
	int error;

	error = sys_thr_kill(td, &ap);
	if (error == ESRCH && uap->id == -1 && uap->sig == 0)
		return (0);
	return (error);
}

int
sys_orbis_thr_set_name(struct thread *td, struct orbis_thr_set_name_args *uap)
{
	struct thr_set_name_args ap = { .id = uap->id, .name = uap->name };
	int error;

	error = sys_thr_set_name(td, &ap);
	if (error == ESRCH && uap->id == -1)
		return (0);
	return (error);
}

/*
 * MEASURED PS4 11.00 title: tests/experiments/t6_sched_priority.expected.
 * FIFO/RR use 256..767; other policies, including OTHER, return EINVAL.
 * The READ libkernel K/S/W+0x58280 OTHER row is library-only.
 * Only the Orbis sysent uses these bounds; scheduling and 455/466 are separate.
 */
static int
orbis_sched_priority_bound(struct thread *td, int policy, bool maximum)
{

	switch (policy) {
	case 1: /* FIFO */
	case 3: /* RR */
		td->td_retval[0] = maximum ? 767 : 256;
		return (0);
	default:
		return (EINVAL);
	}
}

int
sys_orbis_sched_get_priority_max(struct thread *td,
    struct orbis_sched_get_priority_max_args *uap)
{

	return (orbis_sched_priority_bound(td, uap->policy, true));
}

int
sys_orbis_sched_get_priority_min(struct thread *td,
    struct orbis_sched_get_priority_min_args *uap)
{

	return (orbis_sched_priority_bound(td, uap->policy, false));
}
