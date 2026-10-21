/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Three Sony calls on a title's start path that the kernel answers without
 * the state the console has (op-gf6.11, docs/research/t1-start-stubs.md):
 * 532 regmgr_call, 605 workaround8849 and 612 get_proc_type_info. Each one
 * gives the answer that sends its 11.00 caller down the path a title without
 * that state takes on the console; none of them keeps state.
 * Records: contracts/orbis/syscalls.toml.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/proc.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_authinfo.h>
#include <compat/orbis/orbis_proto.h>

/* Start of the handlers (tests/orbis/test_start_stubs.py compiles from here). */

/*
 * 532 regmgr_call(op, id, result, value, len): the registry manager.
 * READ (11.00): libSceRegMgr, libSceSysmodule, libSceLibcInternal and
 * libkernel issue it directly, with no IPC, so the registry is a kernel
 * function on the PS4. Every wrapper takes the status from *result when the
 * call returns 0 and an SCE code made from errno otherwise, and every caller
 * on a title's start path (libc, Sysmodule, CommonDialog) treats a failure
 * like value 0 or its preset default.
 * OpenProspero has no registry contents (none measured), so every operation
 * reports a missing entry: ENOENT, nothing read or written. Which status the
 * console gives for a missing key (errno or a 0x800d02xx word in *result) is
 * not measured.
 */
int
sys_orbis_regmgr_call(struct thread *td, struct orbis_regmgr_call_args *uap)
{
	uint64_t name;

	/* The by-name operations carry a 64-bit name hash in the value buffer. */
	name = 0;
	if (uap->value != NULL && uap->len >= sizeof(name))
		(void)copyin(uap->value, &name, sizeof(name));
	sce_unsupported(td, "regmgr_call",
	    "op %#x id %#x len %zu name %#jx: no registry, ENOENT",
	    uap->op, uap->id, uap->len, (uintmax_t)name);
	return (ENOENT);
}

/*
 * 605 workaround8849(id). READ (11.00): libkernel's start calls it once with
 * 0x78028a00 (0x29f94) and sets its flag 0x71274 only when it returns 0; the
 * flag only enables a timing line after a module load (0x2c1b9). MEASURED
 * (s05_init_values, PS4 11.00): 605(0) fails EINVAL. EINVAL for every id
 * leaves the flag clear; that the console does the same for 0x78028a00 is
 * ASSUMED.
 */
int
sys_orbis_workaround8849(struct thread *td __unused,
    struct orbis_workaround8849_args *uap __unused)
{

	return (EINVAL);
}

/*
 * 612 get_proc_type_info(info). READ (11.00 libSceSysmodule 0x27d0): the
 * caller sets the leading 64-bit size to 0x10 before every call and tests
 * flag bits 0x02, 0x10, 0x20, 0x40 and 0x80 in the 32-bit word at +0xc.
 * MEASURED (s05_init_values): size 0x40 fails EINVAL and leaves the buffer
 * as it was. Size 0x10 is answered with the size, 0 at +8 and the flags of
 * the caller's authinfo profile (proc_type_flags in
 * runtime/policies/authinfo.toml): an ordinary title is ASSUMED to have
 * none. MEASURED in the VM (op-mol.8, docs/research/t2-proc-type-flags.md):
 * with bit 0x20 libSceSysmodule takes the system preload list for SysCore
 * (no Np*, Http2) and SysCore reaches main; 0x02, 0x10, 0x40 and 0x80 alone
 * keep the title list. The listed system profiles' 0x20 is ASSUMED: chosen
 * by that experiment, not read from Sony code or measured on a console.
 */
#define	SCE_PROC_TYPE_INFO_SIZE	0x10

struct sce_proc_type_info {
	uint64_t	size;
	uint32_t	type;	/* not read by any 11.00 caller */
	uint32_t	flags;
};
_Static_assert(sizeof(struct sce_proc_type_info) == SCE_PROC_TYPE_INFO_SIZE,
    "612 info is 16 bytes");

int
sys_orbis_get_proc_type_info(struct thread *td,
    struct orbis_get_proc_type_info_args *uap)
{
	struct sce_proc_type_info info;
	int error;

	error = copyin(uap->info, &info.size, sizeof(info.size));
	if (error != 0)
		return (error);
	if (info.size != SCE_PROC_TYPE_INFO_SIZE)
		return (EINVAL);
	info.type = 0;
	error = sce_authinfo_proc_type_flags(td, &info.flags);
	if (error != 0)
		return (error);
	error = copyout(&info, uap->info, sizeof(info));
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}
