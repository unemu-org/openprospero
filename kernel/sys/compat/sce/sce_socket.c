/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Codec proxy local-socket peer identity. t2-uvd-vce-boot.md.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/capsicum.h>
#include <sys/domain.h>
#include <sys/file.h>
#include <sys/filedesc.h>
#include <sys/proc.h>
#include <sys/protosw.h>
#include <sys/socket.h>
#include <sys/socketvar.h>
#include <sys/sockopt.h>
#include <sys/ucred.h>
#include <sys/un.h>
#include <compat/sce/sce_net.h>

int
sce_net_local_ioctl(struct thread *td, int fd, u_long command, void *data)
{
	struct filedesc *fdp = td->td_proc->p_fd;
	struct file *fp;
	struct socket *so;
	struct xucred cred;
	struct sockopt option;
	uint32_t enable;
	int error;

	/* Same locked fd/command capability admission as kern_ioctl, then
	 * retain this exact file across copy and socket operations. */
	FILEDESC_SLOCK(fdp);
	fp = fget_noref(fdp, fd);
	if (fp == NULL)
		error = EBADF;
	else if ((error = cap_ioctl_check(fdp, fd, command)) == 0 && !fhold(fp))
		error = EBADF;
	FILEDESC_SUNLOCK(fdp);
	if (error != 0)
		return (error);
	if (fp->f_type != DTYPE_SOCKET) {
		error = ENOTSOCK;
		goto done;
	}
	so = fp->f_data;
	if (so->so_type != SOCK_STREAM || so->so_proto->pr_domain->dom_family != AF_UNIX) {
		error = EOPNOTSUPP;
		goto done;
	}
	switch (command) {
	case SCE_LOCAL_PEER_ENABLE:
		error = copyin(data, &enable, sizeof(enable));
		if (error == 0 && enable != 1)
			error = EINVAL;
		/* ASSUMED admission: native Unix streams already snapshot peer
		 * credentials at connection; no fabricated PID or mutable toggle. */
		break;
	case SCE_LOCAL_PEER_PID:
		bzero(&option, sizeof(option));
		option.sopt_dir = SOPT_GET;
		option.sopt_level = SOL_LOCAL;
		option.sopt_name = LOCAL_PEERCRED;
		option.sopt_val = &cred;
		option.sopt_valsize = sizeof(cred);
		/* NULL sopt_td selects kernel storage, as kern_getsockopt. */
		error = sogetopt(so, &option);
		if (error == 0)
			error = copyout(&cred.cr_pid, data, sizeof(cred.cr_pid));
		break;
	default:
		error = ENOTTY;
	}
 done:
	fdrop(fp, td);
	return (error);
}
