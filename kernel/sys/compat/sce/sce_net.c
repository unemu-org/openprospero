/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis network startup, op-mol.5. READ evidence and provisional policies:
 * docs/research/t2-net-init.md. Epoll is a userspace kevent wrapper, not a
 * separate kernel ABI. Native FreeBSD sysent and sources are unchanged.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/capsicum.h>
#include <sys/file.h>
#include <sys/filedesc.h>
#include <sys/lock.h>
#include <sys/proc.h>
#include <sys/sdt.h>
#include <sys/socket.h>
#include <sys/socketvar.h>
#include <sys/sx.h>
#include <sys/syscallsubr.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_net.h>
#include <compat/orbis/orbis_proto.h>

SDT_PROVIDER_DECLARE(sce);
/* Records the copied name, even when creation fails (fd = -errno). */
SDT_PROBE_DEFINE4(sce, , , net__create, "pid_t", "int", "char *", "char *");

/* Start of handlers (host tests replace only kernel services). */
int
sys_orbis_socketex(struct thread *td, struct orbis_socketex_args *uap)
{
	char name[SCE_NET_NAME_MAX];
	int error, type;

	error = copyinstr(uap->name, name, sizeof(name), NULL);
	if (error != 0)
		return (error);
	type = uap->type;
	if (uap->domain == AF_INET && type == 12 && uap->protocol == 241) {
		error = sce_netif_socket(td);
		goto done;
	}
	if (type == 6) {
		/* Only the scratch socket used to install libSceNet's P2P seed.
		 * No P2P packet format, virtual ports or P2P data I/O is claimed. */
		if (uap->domain != AF_INET || uap->protocol != 0 ||
		    strcmp(name, "SceNetInit") != 0) {
			sce_unsupported(td, "socketex", "name %s domain %d "
			    "type %d protocol %d: P2P transport unavailable",
			    name, uap->domain, type, uap->protocol);
			error = ENOSYS;
			goto done;
		}
		type = SOCK_DGRAM;
	}
	error = kern_socket(td, uap->domain, type, uap->protocol);
done:
	SDT_PROBE4(sce, , , net__create, td->td_proc->p_pid,
	    error == 0 ? (int)td->td_retval[0] : -error, "socketex", name);
	return (error);
}

int
sys_orbis_netcontrol(struct thread *td, struct orbis_netcontrol_args *uap)
{
	uint32_t seed;
	int error;

	/* libSceNet+a2a0: output is used to seed its local PRNG (+a400).
	 * Other selectors have unrelated payloads: never clear an opaque buf. */
	if (uap->fd != -1 || uap->op != 0x14) {
		error = sce_netif_control(td, uap->fd, uap->op, uap->buf,
		    uap->size);
		if (error != ENOSYS)
			return (error);
		sce_unsupported(td, "netcontrol", "fd %d op %#x size %u: "
		    "ENOSYS", uap->fd, uap->op, uap->size);
		return (ENOSYS);
	}
	if (uap->size != sizeof(seed))
		return (EINVAL);
	seed = arc4random();
	error = copyout(&seed, uap->buf, sizeof(seed));
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}

int
sys_orbis_socketclose(struct thread *td, struct orbis_socketclose_args *uap)
{

	/* Same descriptor table as 97/113; native close owns knote teardown.
	 * Whether Sony rejects non-socket descriptors remains unmeasured. */
	return (kern_close(td, uap->fd));
}

int
sys_orbis_kqueueex(struct thread *td, struct orbis_kqueueex_args *uap)
{
	char name[SCE_NET_NAME_MAX];
	int error;

	error = copyinstr(uap->name, name, sizeof(name), NULL);
	if (error != 0)
		return (error);
	error = kern_kqueue(td, 0, false, NULL);
	SDT_PROBE4(sce, , , net__create, td->td_proc->p_pid,
	    error == 0 ? (int)td->td_retval[0] : -error, "kqueueex", name);
	return (error);
}

/*
 * READ: libSceNet+955..a04 passes 16 zero bytes, 16 PRNG bytes and 4 zero
 * bytes to this input-only ioctl, and requires success. Provisionally keep
 * the seed in the image's P2P init state; no P2P data plane exists yet.
 * Never swallow another ioctl or accept an unreadable/unknown layout.
 */
int
sce_net_ioctl(struct thread *td, int fd, const void *data)
{
	struct sce_proc *sp;
	struct file *fp;
	struct socket *so;
	cap_rights_t rights;
	uint8_t arg[36];
	int error;
	size_t i;

	error = getsock(td, fd, cap_rights_init_one(&rights, CAP_IOCTL), &fp);
	if (error != 0)
		return (error);
	so = fp->f_data;
	if (so->so_type != SOCK_DGRAM) {
		fdrop(fp, td);
		return (EOPNOTSUPP);
	}
	error = copyin(data, arg, sizeof(arg));
	fdrop(fp, td);
	if (error != 0)
		return (error);
	for (i = 0; i < sizeof(arg); i++) {
		if ((i < 16 || i >= 32) && arg[i] != 0)
			return (EINVAL);
	}
	sp = sce_proc_get(td->td_proc);
	if (sp == NULL)
		return (EINVAL);
	sx_xlock(&sp->lock);
	memcpy(sp->net_p2p_seed, arg + 16, sizeof(sp->net_p2p_seed));
	sp->net_p2p_seed_set = true;
	sx_xunlock(&sp->lock);
	sce_unsupported(td, "net-p2p-init", "retained image seed; "
	    "P2P transport unavailable (provisional)");
	td->td_retval[0] = 0;
	return (0);
}
