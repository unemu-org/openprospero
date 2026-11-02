/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Process identity of Sony processes (op-gf6.5, chapter 08 "Permissions"):
 * 587 get_authinfo, 610 budget_get_ptype and the 612 flag word (op-mol.8).
 * 607 get_self_auth_info: read-only file profile for listed Sony callers.
 * ABI and the unmeasured file-profile default: t2-fs-sandbox-type.md.
 * Design, evidence levels and assumptions: docs/research/m3-authinfo.md.
 *
 * The only source of values is runtime/policies/authinfo.toml, compiled by
 * tools/contracts into sce_authinfo_policy.h. A binary is identified by the
 * path of its backing vnode inside the caller's jail (walked up to the
 * backing prison root, see sce_authinfo_relpath). nullfs views, chroot and
 * symlinks do not change it; a binary without an entry, or whose path
 * cannot be resolved, gets the
 * default (title) profile.
 *
 * authinfo confers no FreeBSD privilege: no priv(9), MAC or ucred field
 * changes. It is what Sony userspace reads about itself. Native processes
 * never reach this file: the calls are in the Orbis table only, and a
 * target process must run with the Sony sysvec.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/fcntl.h>
#include <sys/jail.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mount.h>
#include <sys/mutex.h>
#include <sys/namei.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/sysent.h>
#include <sys/ucred.h>
#include <sys/uio.h>
#include <sys/vnode.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_budget.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_authinfo.h>
#include <compat/sce/sce_authinfo_policy.h>
#include <compat/orbis/orbis_proto.h>

/*
 * The path of the regular file vp relative to root, built in buf (size
 * bytes) by walking up the vnode tree with vn_vptocnp(9) until root, the
 * way vn_fullpath_dir() walks to rootvnode: mount roots cross to the
 * covered vnode, every other vnode to its parent. The walk stops at the
 * root VNODE, so the jail root's own name (and any rename of it, or of its
 * ancestors, during the walk) plays no part. Reaching the global root
 * first means vp is outside the jail: ENOENT. vp is referenced and stays
 * so; every reference taken here is released.
 */
static int
sce_authinfo_relpath(struct vnode *vp, struct vnode *root, char *buf,
    size_t size, char **pathp)
{
	struct vnode *up, *lower;
	size_t len;
	int error;

	if (vp->v_type != VREG || size < 2)
		return (EINVAL);
	len = size - 1;
	buf[len] = '\0';
	vref(vp);
	/* The file's own name; vp becomes its directory (held). */
	error = vn_vptocnp(&vp, buf, &len);
	if (error != 0)
		return (error);
	for (;;) {
		if (len == 0) {
			vrele(vp);
			return (ENAMETOOLONG);
		}
		buf[--len] = '/';
		/* Mount roots: to the covered vnode, as vn_fullpath_dir does. */
		while (vp != root && vp != rootvnode &&
		    (vp->v_vflag & VV_ROOT) != 0) {
			vn_lock(vp, LK_SHARED | LK_RETRY);
			if (VN_IS_DOOMED(vp) ||
			    (up = vp->v_mount->mnt_vnodecovered) == NULL ||
			    up->v_mountedhere != vp->v_mount) {
				vput(vp);
				return (ENOENT);
			}
			vref(up);
			vput(vp);
			/* A native filesystem can cover a nullfs jail directory.
			 * Its covered vnode belongs to the view, while root is a
			 * backing vnode. Rejoin the backing tree at every crossing,
			 * as we do for both endpoints below. Otherwise the walk
			 * includes /jails/<name> and silently selects a title profile.
			 * This also preserves app0's source identity after chroot. */
			lower = NULL;
			error = VOP_GETLOWVNODE(up, &lower, FREAD);
			vrele(up);
			if (error != 0 || lower == NULL)
				return (error != 0 ? error : ENOENT);
			vp = lower;
		}
		if (vp == root)
			break;
		if (vp == rootvnode) {
			vrele(vp);
			return (ENOENT);
		}
		error = vn_vptocnp(&vp, buf, &len);
		if (error != 0)
			return (error);
	}
	vrele(vp);
	*pathp = buf + len;
	return (0);
}

/*
 * The policy entry for vp, which is referenced and unlocked: its path
 * relative to the caller's backing prison root vnode (pr_root; rootvnode
 * for prison0), matched exactly. Anything that does not resolve, or lies
 * outside the jail, gets the default (title) profile and one log line: the
 * measured, least-privileged identity, so a failure can never raise a
 * process to a listed system identity. A match is only as trustworthy as
 * the file tree: the supervisor must protect /system and /system_ex
 * (docs/research/m3-authinfo.md section 2).
 */
static const struct sce_authinfo_policy *
sce_authinfo_policy(struct thread *td, struct vnode *vp, bool census)
{
	const struct sce_authinfo_policy *pol;
	struct vnode *lower, *root;
	char *buf, *path;
	int error, i;

	buf = malloc(MAXPATHLEN, M_TEMP, M_WAITOK);
	/*
	 * Native nullfs vptocnp follows the view's parents, so app0 would
	 * otherwise identify ShellUI by its transient sandbox path. Resolve
	 * both ends to their backing vnodes (the jail root may itself be a
	 * nullfs view). GETLOWVNODE returns an unlocked reference, including
	 * for an ordinary vnode. The walk must still reach this prison root;
	 * a backing file outside it never acquires a system identity.
	 * pr_root, unlike the process's inner chroot, is stable for the jail.
	 */
	lower = root = NULL;
	error = VOP_GETLOWVNODE(vp, &lower, FREAD);
	if (error == 0 && lower == NULL)
		error = ENOENT;
	if (error == 0) {
		error = VOP_GETLOWVNODE(td->td_ucred->cr_prison->pr_root,
		    &root, FREAD);
		if (error == 0 && root == NULL)
			error = ENOENT;
		if (error == 0) {
			error = sce_authinfo_relpath(lower, root, buf,
			    MAXPATHLEN, &path);
			vrele(root);
		}
		vrele(lower);
	}
	pol = &sce_authinfo_default;
	if (error != 0)
		sce_unsupported(td, "authinfo",
		    "executable path in the jail not resolved (error %d): "
		    "title profile", error);
	for (i = 0; error == 0 && i < SCE_AUTHINFO_NPOLICIES; i++) {
		if (strcmp(path, sce_authinfo_policies[i].path) == 0) {
			pol = &sce_authinfo_policies[i];
			break;
		}
	}
	/* ASSUMED profile boundary: census unlisted firmware exec images before
	 * the title memory profile changes. One line per image, independent of
	 * the shared sce_unsupported per-call budget. */
	if (census && error == 0 && pol == &sce_authinfo_default &&
	    (strncmp(path, "/system/", 8) == 0 ||
	    strncmp(path, "/system_ex/", 11) == 0))
		printf("sce.authinfo census pid=%d default title profile: %.*s\n",
		    td->td_proc->p_pid, MAXPATHLEN - 1, path);
	free(buf, M_TEMP);
	return (pol);
}

static void
sce_authinfo_fill(struct sce_authinfo *ai,
    const struct sce_authinfo_policy *pol)
{

	memset(ai, 0, sizeof(*ai));
	ai->authid = pol->authid;
	memcpy(ai->caps, pol->caps, sizeof(ai->caps));
	memcpy(ai->attrs, pol->attrs, sizeof(ai->attrs));
}

void
sce_authinfo_exec(struct thread *td, struct sce_proc *sp, struct vnode *vp)
{
	const struct sce_authinfo_policy *pol;

	sx_assert(&sp->lock, SA_XLOCKED);
	pol = sce_authinfo_policy(td, vp, true);
	sce_authinfo_fill(&sp->authinfo, pol);
	sp->ptype = sp->budget != NULL ? sce_budget_ptype(sp->budget) : pol->ptype;
	sp->proc_type_flags = pol->proc_type_flags;
	sp->title = pol == &sce_authinfo_default;
}

/*
 * The process 587 and 610 ask about. Which pid means "the caller" differs
 * per call (MEASURED, PS4 11.00 title, tests/experiments/m3_authinfo.app.expected):
 * 587 takes 0 (and -1 fails ESRCH), 610 takes -1 (and 0 fails ENOSYS, which
 * the caller handles before this). The caller's own pid is the caller for
 * both. Any other positive pid: a visible process that runs with the Sony
 * sysvec, the rule kern.proc.appinfo uses (ASSUMED); other negative pids
 * ESRCH (ASSUMED). Returns a held table or an errno; nothing is written.
 */
static int
sce_authinfo_target(struct thread *td, int pid, int self, struct sce_proc **spp)
{
	struct sce_proc *sp;
	struct proc *p;
	int error;

	if (pid == self || pid == td->td_proc->p_pid) {
		p = td->td_proc;
		PROC_LOCK(p);
	} else if (pid <= 0 || (p = pfind(pid)) == NULL)
		return (ESRCH);
	/* pfind returns a locked process. p_emuldata may belong to another ABI. */
	if (sce_exec_sysvec == NULL || p->p_sysent != sce_exec_sysvec ||
	    (p->p_flag & P_WEXIT) != 0) {
		PROC_UNLOCK(p);
		return (ESRCH);
	}
	error = p != td->td_proc ? p_cansee(td, p) : 0;
	sp = error == 0 ? sce_proc_hold(p) : NULL;
	PROC_UNLOCK(p);
	if (error != 0)
		return (error);
	if (sp == NULL)
		return (ESRCH);
	*spp = sp;
	return (0);
}

/* 587 get_authinfo(pid, info): the process's authinfo, 0x88 bytes. */
int
sys_orbis_get_authinfo(struct thread *td, struct orbis_get_authinfo_args *uap)
{
	struct sce_authinfo ai;
	struct sce_proc *sp;
	int error;

	error = sce_authinfo_target(td, uap->pid, 0, &sp);
	if (error != 0)
		return (error);
	sx_slock(&sp->lock);
	ai = sp->authinfo;
	sx_sunlock(&sp->lock);
	sce_proc_release(sp);
	error = copyout(&ai, uap->info, sizeof(ai));
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}

/* 612 get_proc_type_info: the caller's flag word (from the policy). */
int
sce_authinfo_proc_type_flags(struct thread *td, uint32_t *flagsp)
{
	struct sce_proc *sp;
	int error;

	error = sce_authinfo_target(td, td->td_proc->p_pid, 0, &sp);
	if (error != 0)
		return (error);
	sx_slock(&sp->lock);
	*flagsp = sp->proc_type_flags;
	sx_sunlock(&sp->lock);
	sce_proc_release(sp);
	return (0);
}

/* 610 budget_get_ptype(pid): the effective budget type in rax; policy default until assigned. */
int
sys_orbis_budget_get_ptype(struct thread *td,
    struct orbis_budget_get_ptype_args *uap)
{
	struct sce_proc *sp;
	int error, ptype;

	/* MEASURED: 610(0) is ENOSYS on a PS4 11.00 title (no signal). */
	if (uap->pid == 0)
		return (ENOSYS);
	error = sce_authinfo_target(td, uap->pid, -1, &sp);
	if (error != 0)
		return (error);
	sx_slock(&sp->lock);
	ptype = sp->ptype;
	sx_sunlock(&sp->lock);
	sce_proc_release(sp);
	td->td_retval[0] = ptype;
	return (0);
}

/*
 * READ: ShellCore 11.00 +0x6825e0 passes (path, authinfo[0x88]) to
 * 607 and returns the unsigned byte at +0x38, attrs[2] & 0xff.
 * ASSUMED: the exec policy also describes files, including its title
 * default for unlisted images. This is NOT SELF authentication. ELF/SELF
 * magic only bounds this compatibility query to image-like regular files;
 * it supplies no authority. No caller credentials or process state change.
 */
int
sys_orbis_get_self_auth_info(struct thread *td,
    struct orbis_get_self_auth_info_args *uap)
{
	struct sce_authinfo ai;
	struct sce_proc *sp;
	struct nameidata nd;
	struct vnode *vp;
	char *path;
	ssize_t resid;
	uint32_t magic;
	bool title;
	int error;

	error = sce_authinfo_target(td, 0, 0, &sp);
	if (error != 0)
		goto refused;
	sx_slock(&sp->lock);
	title = sp->title;
	sx_sunlock(&sp->lock);
	sce_proc_release(sp);
	path = malloc(MAXPATHLEN, M_TEMP, M_WAITOK);
	error = copyinstr(uap->path, path, MAXPATHLEN, NULL);
	if (error != 0)
		goto free_path;
	NDINIT(&nd, LOOKUP, FOLLOW | LOCKLEAF | LOCKSHARED, UIO_SYSSPACE,
	    path);
	error = namei(&nd);
	if (error != 0)
		goto free_path;
	NDFREE_PNBUF(&nd);
	vp = nd.ni_vp;
	if (vp->v_type != VREG)
		error = EINVAL;
	/* MEASURED title TMPS10054: namespace lookup and type precede refusal
	 * (tests/experiments/t3_auth607_order.expected). No file read or output
	 * copy is performed for a title, including a visible param.sfo. */
	else if (title)
		error = EPERM;
	else
		error = VOP_ACCESS(vp, VREAD, td->td_ucred, td);
	if (error == 0) {
		error = vn_rdwr(UIO_READ, vp, &magic, sizeof(magic), 0,
		    UIO_SYSSPACE, IO_NODELOCKED, td->td_ucred, NOCRED,
		    &resid, td);
		if (error == 0 && (resid != 0 ||
		    (magic != 0x464c457f && magic != 0x1d3d154f)))
			error = ENOEXEC;
	}
	VOP_UNLOCK(vp);
	if (error == 0)
		sce_authinfo_fill(&ai, sce_authinfo_policy(td, vp, false));
	vrele(vp);
free_path:
	free(path, M_TEMP);
	if (error == 0)
		error = copyout(&ai, uap->info, sizeof(ai));
	if (error == 0) {
		td->td_retval[0] = 0;
		return (0);
	}
refused:
	sce_unsupported(td, "get_self_auth_info", "607 refused: error %d",
	    error);
	return (error);
}
