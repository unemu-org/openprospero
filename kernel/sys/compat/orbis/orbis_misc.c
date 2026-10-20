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
#include <sys/proc.h>
#include <sys/syscallsubr.h>
#include <sys/sysent.h>
#include <sys/sysproto.h>

#include <compat/sce/sce.h>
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
 * Unsandboxed personality policy (op-gf6.11). 585 returns the flag itself,
 * not a status plus an output pointer. Zero makes libkernel use
 * /system/common/lib. No randomized alias exists yet.
 * ABI/evidence and unmeasured error/length policy: m3-sandbox-path.md.
 */
int
sys_orbis_is_in_sandbox(struct thread *td,
    struct orbis_is_in_sandbox_args *uap __unused)
{

	td->td_retval[0] = 0;
	return (0);
}

int
sys_orbis_randomized_path(struct thread *td,
    struct orbis_randomized_path_args *uap)
{
	size_t len;
	int error;

	/* Only selector 0 is established by the 11.00 random-word wrapper. */
	if (uap->selector != 0)
		return (EINVAL);
	error = copyin(uap->len, &len, sizeof(len));
	if (error != 0)
		return (error);
	if (len < 1)
		return (EINVAL);
	/* Empty, terminated string; never clear the caller's unused capacity. */
	error = copyout("", uap->buf, 1);
	if (error != 0)
		return (error);
	/* Provisional policy: keep capacity unchanged; require writable size_t. */
	error = copyout(&len, uap->len, sizeof(len));
	if (error != 0)
		return (error);
	td->td_retval[0] = 0;
	return (0);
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
