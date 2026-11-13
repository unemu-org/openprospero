/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Kernel-owned, single-directory UFS backend. No process fds or user buffers.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/endian.h>
#include <sys/fcntl.h>
#include <sys/jail.h>
#include <sys/lock.h>
#include <sys/mount.h>
#include <sys/namei.h>
#include <sys/proc.h>
#include <sys/signalvar.h>
#include <sys/ucred.h>
#include <sys/vnode.h>
#include <compat/sce/sce_regmgr.h>
#include <compat/sce/sce_regmgr_policy.h>
#include <compat/sce/sce_regmgr_store.h>

static const char * const regmgr_names[] = { "openprospero-regmgr.0",
    "openprospero-regmgr.1" };
#define REGMGR_TEMP "openprospero-regmgr.tmp"

/* All backend components are constant single names, with no symlink traversal.
 * The store belongs to the kernel, regardless of the caller's effective UID.
 * Only the initial system_data lookup uses the caller's search credentials. */
static int
regmgr_lookup(struct vnode *dir, const char *name, enum nameiop op,
    struct componentname *cn, struct vnode **vp)
{
	memset(cn, 0, sizeof(*cn));
	cn->cn_nameiop = op;
	cn->cn_flags = ISLASTCN | LOCKPARENT | LOCKLEAF | NOCACHE;
	cn->cn_lkflags = LK_EXCLUSIVE;
	cn->cn_cred = proc0.p_ucred;
	cn->cn_nameptr = __DECONST(char *, name);
	cn->cn_namelen = strlen(name);
	cn->cn_pnbuf = cn->cn_nameptr;
	*vp = NULL;
	return (VOP_LOOKUP(dir, vp, cn));
}

static int
regmgr_sync(struct vnode *vp)
{
	int error;

	vn_lock(vp, LK_EXCLUSIVE | LK_RETRY);
	error = VOP_FSYNC(vp, MNT_WAIT, curthread);
	VOP_UNLOCK(vp);
	return (error);
}

int
sce_regmgr_store_open(struct thread *td, struct vnode **result)
{
	struct prison *pr = td->td_ucred->cr_prison;
	struct nameidata nd;
	struct componentname cn;
	struct vnode *system, *dir;
	struct mount *mp;
	struct vattr va;
	int error;

	/* Never attach to the host's /system_data or a child's chroot. */
	if (pr == &prison0)
		return (EAGAIN);
	while (pr->pr_parent != &prison0)
		pr = pr->pr_parent;
retry:
	vref(pr->pr_root); /* namei consumes the start reference */
	NDINIT_ATVP(&nd, LOOKUP, LOCKLEAF | NOFOLLOW, UIO_SYSSPACE,
	    "system_data", pr->pr_root);
	error = namei(&nd);
	if (error == ERELOOKUP) {
		error = sig_intr();
		if (error == 0)
			goto retry;
	}
	if (error != 0)
		return (error == ENOENT ? EAGAIN : error);
	NDFREE_PNBUF(&nd);
	system = nd.ni_vp;
	mp = system->v_mount;
	if (system->v_type != VDIR || strcmp(mp->mnt_stat.f_fstypename, "ufs") != 0 ||
	    (strcmp(mp->mnt_stat.f_mntfromname, "/dev/da0x9.crypt") != 0 &&
	    strcmp(mp->mnt_stat.f_mntfromname, "/dev/label/da0x9.crypt") != 0)) {
		vput(system);
		return (EAGAIN);
	}
	VOP_UNLOCK(system);
	error = vn_start_write(system, &mp, V_WAIT | V_PCATCH);
	if (error != 0) {
		vrele(system);
		return (error);
	}
	vn_lock(system, LK_EXCLUSIVE | LK_RETRY);
	error = regmgr_lookup(system, "settings", CREATE, &cn, &dir);
	if (error == EJUSTRETURN) {
		VATTR_NULL(&va);
		va.va_type = VDIR;
		va.va_mode = 0755;
		error = VOP_MKDIR(system, &dir, &cn, &va);
	}
	if (error == 0) {
		if (dir->v_type != VDIR || dir->v_mount != system->v_mount)
			error = EFTYPE;
		else {
			error = VOP_GETATTR(dir, &va, proc0.p_ucred);
			if (error == 0 && (va.va_uid != 0 || (va.va_mode & 0022) != 0))
				error = EPERM;
		}
		VOP_UNLOCK(dir);
	}
	VOP_UNLOCK(system);
	if (error == 0)
		error = regmgr_sync(system); /* Persist creation of settings itself. */
	vrele(system);
	vn_finished_write(mp);
	if (error != 0) {
		if (dir != NULL)
			vrele(dir);
		if (error == ERELOOKUP) {
			error = sig_intr();
			if (error == 0)
				goto retry;
		}
		return (error);
	}
	*result = dir;
	return (0);
}

void
sce_regmgr_store_close(struct vnode *dir)
{
	vrele(dir);
}

static int
regmgr_regular(struct vnode *vp, struct vattr *va)
{
	int error;

	if (vp->v_type != VREG)
		return (EFTYPE);
	error = VOP_GETATTR(vp, va, proc0.p_ucred);
	if (error == 0 && (va->va_nlink != 1 || va->va_uid != 0))
		error = EFTYPE;
	return (error);
}

int
sce_regmgr_store_read(struct vnode *dir, unsigned int slot, struct regmgr_record *r)
{
	struct componentname cn;
	struct vnode *vp;
	struct vattr va;
	ssize_t resid;
	int error;

	KASSERT(slot < nitems(regmgr_names), ("registry generation"));
	vn_lock(dir, LK_EXCLUSIVE | LK_RETRY);
	error = regmgr_lookup(dir, regmgr_names[slot], LOOKUP, &cn, &vp);
	VOP_UNLOCK(dir);
	if (error != 0)
		return (error);
	error = regmgr_regular(vp, &va);
	if (error == 0 && !regmgr_record_size(va.va_size))
		error = EFTYPE;
	if (error == 0) {
		memset(r, 0, sizeof(*r));
		error = vn_rdwr(UIO_READ, vp, r, va.va_size, 0, UIO_SYSSPACE,
		    IO_NODELOCKED, proc0.p_ucred, NOCRED, &resid, curthread);
		if (error == 0 && (resid != 0 ||
		    le32dec(r->header + 12) != va.va_size))
			error = EFTYPE;
	}
	vput(vp);
	return (error);
}

/* Same-directory rename, with the native mount rename lock and VOP reference
 * convention: unlocked source pair, locked target pair, all consumed by VOP. */
static int
regmgr_rename(struct vnode *dir, const char *target, bool *renamed)
{
	struct componentname from, to;
	struct vnode *src, *dst;
	struct mount *mp = dir->v_mount;
	int error;

	lockmgr(&mp->mnt_renamelock, LK_EXCLUSIVE, NULL);
	vn_lock(dir, LK_EXCLUSIVE | LK_RETRY);
	error = regmgr_lookup(dir, REGMGR_TEMP, DELETE, &from, &src);
	if (error != 0) {
		VOP_UNLOCK(dir);
		goto out;
	}
	VOP_UNLOCK(src);
	VOP_UNLOCK(dir);
	vref(dir); /* source parent */
	vref(dir); /* target parent */
	vn_lock(dir, LK_EXCLUSIVE | LK_RETRY);
	error = regmgr_lookup(dir, target, RENAME, &to, &dst);
	if (error == EJUSTRETURN)
		error = 0;
	if (error == 0 && (src->v_type != VREG ||
	    (dst != NULL && dst->v_type != VREG)))
		error = EFTYPE;
	if (error == 0) {
		error = VOP_RENAME(dir, src, &from, dir, dst, &to, 0);
		/* ERELOOKUP requests a fresh lookup, without changing namespace.
		 * Other rename errors can leave durability uncertain. */
		*renamed = error != ERELOOKUP;
	} else {
		if (dst != NULL)
			vput(dst);
		vput(dir);
		vrele(dir);
		vrele(src);
	}
out:
	lockmgr(&mp->mnt_renamelock, LK_RELEASE, NULL);
	return (error);
}

int
sce_regmgr_store_write(struct vnode *dir, unsigned int slot,
    const struct regmgr_record *r, bool *renamed)
{
	struct componentname cn;
	struct vnode *vp;
	struct mount *mp;
	struct vattr va;
	ssize_t resid;
	int error;

	KASSERT(slot < nitems(regmgr_names), ("registry generation"));
	*renamed = false;
retry:
	error = vn_start_write(dir, &mp, V_WAIT | V_PCATCH);
	if (error != 0)
		return (error);
	vn_lock(dir, LK_EXCLUSIVE | LK_RETRY);
	error = regmgr_lookup(dir, REGMGR_TEMP, CREATE, &cn, &vp);
	if (error == EJUSTRETURN) {
		VATTR_NULL(&va);
		va.va_type = VREG;
		va.va_mode = 0600;
		error = VOP_CREATE(dir, &vp, &cn, &va);
	}
	VOP_UNLOCK(dir);
	if (error == ERELOOKUP) {
		if (vp != NULL)
			vput(vp);
		vn_finished_write(mp);
		error = sig_intr();
		if (error == 0)
			goto retry;
		return (error);
	}
	if (error != 0)
		goto out;
	error = regmgr_regular(vp, &va);
	if (error == 0) {
		VATTR_NULL(&va);
		va.va_size = 0;
		error = VOP_SETATTR(vp, &va, proc0.p_ucred);
	}
	if (error == 0) {
		error = vn_rdwr(UIO_WRITE, vp, __DECONST(void *, r), sizeof(*r),
		    0, UIO_SYSSPACE, IO_NODELOCKED, proc0.p_ucred, NOCRED,
		    &resid, curthread);
		if (error == 0 && resid != 0)
			error = EIO;
	}
	if (error == 0)
		error = VOP_FSYNC(vp, MNT_WAIT, curthread);
	vput(vp);
	if (error == 0) {
retry_rename:
		error = regmgr_rename(dir, regmgr_names[slot], renamed);
		if (error == ERELOOKUP) {
			/* VOP_RENAME consumed its references. Drop the write hold
			 * before checking signals and taking a fresh vnode pair. */
			vn_finished_write(mp);
			error = sig_intr();
			if (error == 0)
				error = vn_start_write(dir, &mp, V_WAIT | V_PCATCH);
			if (error != 0)
				return (error);
			goto retry_rename;
		}
		if (error == 0)
			error = regmgr_sync(dir);
	}
out:
	vn_finished_write(mp);
	return (error);
}
