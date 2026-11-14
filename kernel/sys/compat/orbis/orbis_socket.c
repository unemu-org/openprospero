/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Orbis-only socket option state. docs/research/rpd-memory.md, round 3.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/capsicum.h>
#include <sys/file.h>
#include <sys/lock.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/socket.h>
#include <sys/socketvar.h>
#include <sys/sysproto.h>
#include <security/audit/audit.h>
#include <compat/orbis/orbis_proto.h>

/* MEASURED PS4 11.00: tests/experiments/t8_rpd_sockopt.expected.
 * No symbolic name or traffic effect is known. ASSUMED: no network effect.
 * This bit is unused by native FreeBSD; only Orbis dispatch admits it.
 */
#define ORBIS_SO_04000000 0x04000000

int
sys_orbis_setsockopt(struct thread *td, struct orbis_setsockopt_args *uap)
{
	struct setsockopt_args native = { .s = uap->s, .level = uap->level,
	    .name = uap->name, .val = uap->val, .valsize = uap->valsize };
	struct file *fp;
	struct socket *so;
	cap_rights_t rights;
	int error, value;

	if (uap->level != SOL_SOCKET || uap->name != ORBIS_SO_04000000)
		return (sys_setsockopt(td, &native));
	/* Preserve the native syscall's initial pointer/length admission. */
	if (uap->val == NULL && uap->valsize != 0)
		return (EFAULT);
	if ((int)uap->valsize < 0)
		return (EINVAL);
	AUDIT_ARG_FD(uap->s);
	error = getsock(td, uap->s,
	    cap_rights_init(&rights, CAP_SETSOCKOPT), &fp);
	if (error != 0)
		return (error);
	/* Retain this exact socket across user copies; never copy while locked. */
	if (uap->valsize < sizeof(value))
		error = EINVAL;
	else
		error = copyin(uap->val, &value, sizeof(value));
	if (error == 0) {
		so = fp->f_data;
		SOCK_LOCK(so);
		if (value != 0)
			so->so_options |= ORBIS_SO_04000000;
		else
			so->so_options &= ~ORBIS_SO_04000000;
		SOCK_UNLOCK(so);
	}
	fdrop(fp, td);
	return (error);
}

int
sys_orbis_getsockopt(struct thread *td, struct orbis_getsockopt_args *uap)
{
	struct getsockopt_args native = { .s = uap->s, .level = uap->level,
	    .name = uap->name, .val = uap->val, .avalsize = uap->avalsize };
	struct file *fp;
	struct socket *so;
	cap_rights_t rights;
	socklen_t size = 0;
	int error, value;

	if (uap->level != SOL_SOCKET || uap->name != ORBIS_SO_04000000)
		return (sys_getsockopt(td, &native));
	if (uap->val != NULL) {
		error = copyin(uap->avalsize, &size, sizeof(size));
		if (error != 0)
			return (error);
	}
	if ((int)size < 0)
		return (EINVAL);
	AUDIT_ARG_FD(uap->s);
	error = getsock(td, uap->s,
	    cap_rights_init(&rights, CAP_GETSOCKOPT), &fp);
	if (error != 0)
		return (error);
	if (size < sizeof(value)) {
		error = EINVAL;
	} else {
		so = fp->f_data;
		SOCK_LOCK(so);
		value = so->so_options & ORBIS_SO_04000000;
		SOCK_UNLOCK(so);
		error = copyout(&value, uap->val, sizeof(value));
		if (error == 0) {
			size = sizeof(value);
			error = copyout(&size, uap->avalsize, sizeof(size));
		}
	}
	fdrop(fp, td);
	return (error);
}
