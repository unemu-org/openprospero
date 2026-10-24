/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Application launch preparation, PS4 11.00. READ ABI, ASSUMED effects:
 * docs/research/t2-sandbox-path.md. 600 takes the source executable, not
 * the chroot directory. No random word, path rewriting or privilege grant.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/fcntl.h>
#include <sys/jail.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mutex.h>
#include <sys/namei.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/sysproto.h>
#include <sys/ucred.h>
#include <sys/uio.h>
#include <sys/vnode.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>

static int
sce_sandbox_caller(struct thread *td, struct sce_proc *sp, bool prepared)
{
	bool allowed;

	sx_slock(&sp->lock);
	allowed = !sp->title && (!prepared || sp->sandbox_path[0] != '\0');
	sx_sunlock(&sp->lock);
	return (allowed && jailed(td->td_ucred) &&
	    td->td_ucred->cr_uid == 0 ? 0 : EPERM);
}

/* Require an unambiguous absolute source name. Resolution remains native
 * namei within the current root/jail; symlinks have native semantics. */
static bool
sce_sandbox_source(const char *path)
{
	const char *p, *end;
	size_t len;

	if (path[0] != '/' || path[1] == '\0')
		return (false);
	for (p = path + 1; ; p = end + 1) {
		end = strchrnul(p, '/');
		len = end - p;
		if (len == 0 || (len == 1 && p[0] == '.') ||
		    (len == 2 && p[0] == '.' && p[1] == '.') ||
		    (len == 5 && strncmp(p, "jails", len) == 0))
			return (false);
		for (; p != end; p++)
			if ((unsigned char)*p <= ' ' || *p == '\\' ||
			    (unsigned char)*p == 0x7f)
				return (false);
		if (*end == '\0')
			return (true);
	}
}

int
sys_orbis_sandbox_path(struct thread *td, struct orbis_sandbox_path_args *uap)
{
	struct sce_proc *sp;
	struct nameidata nd;
	char *path;
	ssize_t resid;
	uint32_t magic;
	int error;

	sp = sce_proc_get(td->td_proc);
	error = sce_sandbox_caller(td, sp, false);
	if (error != 0)
		goto refused;
	path = malloc(MAXPATHLEN, M_TEMP, M_WAITOK | M_ZERO);
	error = copyinstr(uap->path, path, MAXPATHLEN, NULL);
	if (error == 0 && !sce_sandbox_source(path))
		error = EINVAL;
	if (error != 0)
		goto done;
	NDINIT(&nd, LOOKUP, FOLLOW | LOCKLEAF | LOCKSHARED, UIO_SYSSPACE, path);
	error = namei(&nd);
	if (error != 0)
		goto done;
	NDFREE_PNBUF(&nd);
	if (nd.ni_vp->v_type != VREG)
		error = EINVAL;
	else
		error = VOP_ACCESS(nd.ni_vp, VREAD | VEXEC, td->td_ucred, td);
	if (error == 0) {
		error = vn_rdwr(UIO_READ, nd.ni_vp, &magic, sizeof(magic), 0,
		    UIO_SYSSPACE, IO_NODELOCKED, td->td_ucred, NOCRED, &resid, td);
		if (error == 0 && (resid != 0 ||
		    (magic != 0x464c457f && magic != 0x1d3d154f)))
			error = ENOEXEC;
	}
	vput(nd.ni_vp);
	if (error == 0) {
		/* Publish only a complete, validated name. Failure keeps old state.
		 * It is preparation, not authority over this vnode at later exec. */
		sx_xlock(&sp->lock);
		memcpy(sp->sandbox_path, path, sizeof(sp->sandbox_path));
		sx_xunlock(&sp->lock);
		td->td_retval[0] = 0;
	}
done:
	free(path, M_TEMP);
refused:
	if (error != 0)
		sce_unsupported(td, "sandbox_path", "600 refused: error %d", error);
	return (error);
}

int
sys_orbis_chroot(struct thread *td, struct orbis_chroot_args *uap)
{
	struct chroot_args native = { .path = uap->path };
	int error;

	error = sce_sandbox_caller(td, sce_proc_get(td->td_proc), true);
	if (error != 0) {
		sce_unsupported(td, "chroot", "prepared system jail root required: EPERM");
		return (error);
	}
	/* Native lookup, permissions, MAC and pwd_chroot. The jail remains
	 * the outer boundary, including cwd, open directories and '..'. The
	 * caller separately does chdir("/"); do not fold it into 600 or 61. */
	return (sys_chroot(td, &native));
}
