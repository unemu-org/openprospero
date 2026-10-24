/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * 22/378: confined nullfs and devfs mounts for SysCore and SceLncService.
 * Evidence, supported subset and privilege scope: docs/research/t2-nmount.md.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/eventhandler.h>
#include <sys/fcntl.h>
#include <sys/filedesc.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/jail.h>
#include <sys/malloc.h>
#include <sys/mount.h>
#include <sys/mutex.h>
#include <sys/namei.h>
#include <sys/priv.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/sysctl.h>
#include <sys/ucred.h>
#include <sys/uio.h>
#include <sys/vnode.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>

/* No unbounded allocation or user pointer is passed to the native mount. */
#define SCE_MOUNT_IOVS 8
struct sce_mount_options {
	char type[MFSNAMELEN];
	char path[MAXPATHLEN];
	char from[MAXPATHLEN];
};

/* Track the actual mount object at publication, never by a second namei.
 * Pending records are allocated before kernel_mount; event callbacks cannot
 * fail allocation. Unmount removes the record before an fsid can be reused. */
struct sce_mount_record {
	LIST_ENTRY(sce_mount_record) link;
	struct thread *pending;
	struct mount *mp;
	fsid_t fsid;
};
static LIST_HEAD(, sce_mount_record) sce_mounts = LIST_HEAD_INITIALIZER(sce_mounts);
static struct mtx sce_mount_mtx;
MTX_SYSINIT(sce_mount_mtx, &sce_mount_mtx, "sce mounts", MTX_DEF);

static void
sce_mount_published(void *arg __unused, struct mount *mp,
    struct vnode *vp __unused, struct thread *td)
{
	struct sce_mount_record *r;

	mtx_lock(&sce_mount_mtx);
	LIST_FOREACH(r, &sce_mounts, link) {
		if (r->pending == td) {
			r->pending = NULL;
			r->mp = mp;
			r->fsid = mp->mnt_stat.f_fsid;
			break;
		}
	}
	mtx_unlock(&sce_mount_mtx);
}

static void
sce_mount_unpublished(void *arg __unused, struct mount *mp,
    struct thread *td __unused)
{
	struct sce_mount_record *r;

	mtx_lock(&sce_mount_mtx);
	LIST_FOREACH(r, &sce_mounts, link) {
		if (r->mp == mp) {
			LIST_REMOVE(r, link);
			break;
		}
	}
	mtx_unlock(&sce_mount_mtx);
	free(r, M_TEMP);
}
EVENTHANDLER_DEFINE(vfs_mounted, sce_mount_published, NULL, EVENTHANDLER_PRI_ANY);
EVENTHANDLER_DEFINE(vfs_unmounted, sce_mount_unpublished, NULL, EVENTHANDLER_PRI_ANY);

static void
sce_mount_uninit(void *arg __unused)
{
	struct sce_mount_record *r;

	EVENTHANDLER_DEREGISTER(vfs_mounted, vfs_mounted_tag);
	EVENTHANDLER_DEREGISTER(vfs_unmounted, vfs_unmounted_tag);
	while ((r = LIST_FIRST(&sce_mounts)) != NULL) {
		LIST_REMOVE(r, link);
		free(r, M_TEMP);
	}
}
SYSUNINIT(sce_mount, SI_SUB_CONFIGURE, SI_ORDER_ANY, sce_mount_uninit, NULL);

static bool
sce_mount_owned(struct mount *mp)
{
	struct sce_mount_record *r;
	bool found = false;

	mtx_assert(&sce_mount_mtx, MA_OWNED);
	LIST_FOREACH(r, &sce_mounts, link) {
		if (r->mp == mp && fsidcmp(&r->fsid, &mp->mnt_stat.f_fsid) == 0) {
			found = true;
			break;
		}
	}
	return (found);
}

/* The leaf is locked by namei. Take the mount reference before dropping it;
 * an unmount/remount at the same pathname cannot substitute a new identity. */
static struct mount *
sce_mount_unmount_ref(struct vnode *vp, struct vnode *root)
{
	struct mount *mp = NULL;

	mtx_lock(&sce_mount_mtx);
	if ((vp->v_vflag & VV_ROOT) != 0 && vp != root &&
	    sce_mount_owned(vp->v_mount)) {
		mp = vp->v_mount;
		vfs_ref(mp);
	}
	mtx_unlock(&sce_mount_mtx);
	return (mp);
}

/* Inspect structured kernel records. Only adapter-owned descendants and the
 * wrapper's two fixed mountpoints are eligible. Validate the entire snapshot
 * before touching anything, then take a reference to the deepest mount.
 * dounmount consumes that reference: no pathname or fsid is looked up again,
 * even if another host thread removes a mount or redirects a symlink. */
static int
sce_mount_release(bool release, struct thread *td)
{
	static const char root[] = "/jails/sony";
	struct mount *mp, *next;
	const char *path, *type;
	int error, priority, best;
	bool base, dev;

	for (;;) {
		next = NULL;
		best = -1;
		error = 0;
		mtx_lock(&sce_mount_mtx);
		mtx_lock(&mountlist_mtx);
		TAILQ_FOREACH(mp, &mountlist, mnt_list) {
			path = mp->mnt_stat.f_mntonname;
			base = strcmp(path, root) == 0;
			if (!base && (strncmp(path, root, sizeof(root) - 1) != 0 ||
			    path[sizeof(root) - 1] != '/'))
				continue;
			type = mp->mnt_stat.f_fstypename;
			dev = strcmp(path, "/jails/sony/dev") == 0;
			if (!release ||
			    (base && strcmp(type, "nullfs") != 0) ||
			    (dev && strcmp(type, "devfs") != 0) ||
			    (!base && !dev && (!sce_mount_owned(mp) ||
			    (strcmp(type, "nullfs") != 0 && strcmp(type, "devfs") != 0)))) {
				error = EBUSY;
				break;
			}
			priority = base ? 0 : (dev ? 1 : 2);
			if (priority > best || (priority == best &&
			    strlen(path) > strlen(next->mnt_stat.f_mntonname))) {
				next = mp;
				best = priority;
			}
		}
		if (error == 0 && next != NULL)
			vfs_ref(next);
		mtx_unlock(&mountlist_mtx);
		mtx_unlock(&sce_mount_mtx);
		if (error != 0 || next == NULL)
			return (error);
		error = dounmount(next, 0, td);
		if (error != 0)
			return (error);
	}
}

static int
sce_mount_lifecycle(SYSCTL_HANDLER_ARGS)
{
	int action = 0, error;

	/* Host-only, even if this OID is ever exposed through another adapter. */
	if (jailed(req->td->td_ucred))
		return (EPERM);
	error = priv_check(req->td, PRIV_VFS_UNMOUNT);
	if (error != 0)
		return (error);
	error = sysctl_handle_int(oidp, &action, 0, req);
	if (error != 0 || req->newptr == NULL)
		return (error);
	if (action != 0 && action != 1)
		return (EINVAL);
	return (sce_mount_release(action == 1, req->td));
}
SYSCTL_DECL(_kern_sce);
SYSCTL_PROC(_kern_sce, OID_AUTO, mount_lifecycle,
    CTLTYPE_INT | CTLFLAG_RW | CTLFLAG_MPSAFE, NULL, 0,
    sce_mount_lifecycle, "I", "host sony mount lifecycle: 0 validate empty, 1 release owned mounts");

static int
sce_mount_string(const struct iovec *iov, char *out, size_t size)
{
	int error;

	if (iov->iov_len == 0 || iov->iov_len > size)
		return (EINVAL);
	error = copyin(iov->iov_base, out, iov->iov_len);
	if (error != 0) {
		out[0] = '\0';
		return (error);
	}
	/* Reject embedded NULs as well as unterminated byte arrays. */
	if (out[iov->iov_len - 1] != '\0' ||
	    strnlen(out, iov->iov_len) != iov->iov_len - 1) {
		/* The diagnostic prints copied fields even on failure. */
		out[0] = '\0';
		return (EINVAL);
	}
	return (0);
}

static bool
sce_mount_path(const char *path)
{
	const char *p, *end;
	size_t len;

	/* No supported request needs control bytes, whitespace or backslashes. */
	for (p = path; *p != '\0'; p++) {
		if ((unsigned char)*p <= ' ' || *p == '\\' ||
		    (unsigned char)*p == 0x7f)
			return (false);
	}
	if (path[0] != '/' || path[1] == '\0')
		return (false);
	for (p = path + 1; *p != '\0'; p = end + 1) {
		end = strchrnul(p, '/');
		len = end - p;
		if (len == 0 || (len == 1 && p[0] == '.') ||
		    (len == 2 && p[0] == '.' && p[1] == '.'))
			return (false);
		/* The step-1 root aliases host /, including its jail directory.
		 * Never traverse that recursive alias or the filtered device tree. */
		if ((len == 5 && strncmp(p, "jails", len) == 0) ||
		    (p == path + 1 && len == 3 && strncmp(p, "dev", len) == 0))
			return (false);
		if (*end == '\0')
			break;
	}
	return (true);
}

/* LNC's source-less devfs request has no ruleset/source controls.
 * Only a direct application's dev leaf is admitted, with no extra options. */
static int
sce_mount_shape(struct sce_mount_options *opts, u_int seen, int flags)
{
	const char *leaf;
	static const char prefix[] = "/mnt/sandbox/";

	if (strcmp(opts->type, "devfs") == 0) {
		if (seen != 3 || flags != 0)
			return (EINVAL);
		if (!sce_mount_path(opts->path) ||
		    strncmp(opts->path, prefix, sizeof(prefix) - 1) != 0)
			return (EPERM);
		leaf = strchr(opts->path + sizeof(prefix) - 1, '/');
		if (leaf == NULL || strcmp(leaf, "/dev") != 0)
			return (EPERM);
		return (0);
	}
	if (seen != 7)
		return (EINVAL);
	if (strcmp(opts->type, "nullfs") != 0)
		return (EOPNOTSUPP);
	if (!sce_mount_path(opts->path) || !sce_mount_path(opts->from))
		return (EPERM);
	return (0);
}

int
sys_orbis_nmount(struct thread *td, struct orbis_nmount_args *uap)
{
	struct sce_mount_options *opts;
	struct sce_mount_record *record, *pending;
	struct sce_proc *sp;
	struct iovec iov[SCE_MOUNT_IOVS];
	struct mntarg *ma;
	struct ucred *saved, *mountcred;
	struct pwd *pwd;
	char name[16], *value;
	char ruleset[6];
	size_t size;
	u_int i, bit, seen;
	int error;
	bool system;

	sp = sce_proc_get(td->td_proc);
	sx_slock(&sp->lock);
	system = !sp->title;
	sx_sunlock(&sp->lock);
	if (!system || !jailed(td->td_ucred) || td->td_ucred->cr_uid != 0) {
		sce_unsupported(td, "nmount", "system jail root required: EPERM");
		return (EPERM);
	}
	if (uap->iovcnt < 4 || uap->iovcnt > SCE_MOUNT_IOVS ||
	    (uap->iovcnt & 1) != 0 ||
	    (uap->flags & ~(MNT_RDONLY | MNT_NOSUID | MNT_NOEXEC)) != 0) {
		sce_unsupported(td, "nmount", "iovcnt %u flags %#x: EINVAL",
		    uap->iovcnt, uap->flags);
		return (EINVAL);
	}
	opts = malloc(sizeof(*opts), M_TEMP, M_WAITOK | M_ZERO);
	error = copyin(uap->iovp, iov, uap->iovcnt * sizeof(*iov));
	seen = 0;
	for (i = 0; error == 0 && i < uap->iovcnt; i += 2) {
		error = sce_mount_string(&iov[i], name, sizeof(name));
		if (error != 0)
			break;
		if (strcmp(name, "fstype") == 0) {
			bit = 1;
			value = opts->type;
			size = sizeof(opts->type);
		} else if (strcmp(name, "fspath") == 0) {
			bit = 2;
			value = opts->path;
			size = sizeof(opts->path);
		} else if (strcmp(name, "from") == 0 || strcmp(name, "target") == 0) {
			bit = 4;
			value = opts->from;
			size = sizeof(opts->from);
		} else {
			sce_unsupported(td, "nmount", "unknown option %s: EINVAL", name);
			error = EINVAL;
			break;
		}
		if ((seen & bit) != 0) {
			error = EINVAL;
			break;
		}
		seen |= bit;
		error = sce_mount_string(&iov[i + 1], value, size);
	}
	if (error == 0)
		error = sce_mount_shape(opts, seen, uap->flags);
	/* Borrowing prison0 must not discard the jail's device filtering.
	 * Zero means no filtering: refuse it rather than creating a host view.
	 * Only the host controls this jail parameter and its ruleset contents. */
	if (error == 0 && strcmp(opts->type, "devfs") == 0) {
		prison_lock(td->td_ucred->cr_prison);
		if (td->td_ucred->cr_prison->pr_devfs_rsnum == 0)
			error = EPERM;
		snprintf(ruleset, sizeof(ruleset), "%u",
		    (u_int)td->td_ucred->cr_prison->pr_devfs_rsnum);
		prison_unlock(td->td_ucred->cr_prison);
	}
	if (error != 0)
		goto out;

	/* Namei uses p_pd's root and jail directory, independently of td_ucred.
	 * Require the caller's actual jail root, no alternate ABI root. Other
	 * threads retain jailed credentials and cannot widen these directories.
	 * Absolute symlinks and .. in symlink targets stay rooted here too.
	 * Never translate a guest string to a prison0 pathname. */
	pwd = pwd_hold(td);
	if (pwd->pwd_rdir != td->td_ucred->cr_prison->pr_root ||
	    pwd->pwd_jdir != pwd->pwd_rdir || pwd->pwd_adir != pwd->pwd_rdir ||
	    (pwd->pwd_rdir->v_vflag & VV_ROOT) == 0) {
		pwd_drop(pwd);
		error = EPERM;
		goto out;
	}
	ma = mount_arg(NULL, "fstype", opts->type, -1);
	ma = mount_arg(ma, "fspath", opts->path, -1);
	if (strcmp(opts->type, "devfs") == 0) {
		ma = mount_arg(ma, "ruleset", ruleset, -1);
	} else {
		ma = mount_arg(ma, "from", opts->from, -1);
	}
	/* All options are now private kernel strings. Borrow only this thread's
	 * mount credentials; neither p_ucred nor prison allow flags change.
	 * The root must itself be a mount root, as in the sony lifecycle.
	 * NOCOVER then refuses even raced symlink aliases of that root/devfs and stops
	 * repeated launch attempts from stacking mounts. Native unmount remains
	 * denied; Orbis unmount and host cleanup require recorded identities. */
	record = malloc(sizeof(*record), M_TEMP, M_WAITOK | M_ZERO);
	record->pending = td;
	mtx_lock(&sce_mount_mtx);
	LIST_INSERT_HEAD(&sce_mounts, record, link);
	mtx_unlock(&sce_mount_mtx);
	saved = td->td_ucred;
	mountcred = crdup(saved);
	prison_free(mountcred->cr_prison);
	mountcred->cr_prison = &prison0;
	prison_hold(&prison0);
	td->td_ucred = mountcred;
	error = kernel_mount(ma, (u_int)uap->flags | MNT_NOSUID | MNT_NOCOVER);
	td->td_ucred = saved;
	crfree(mountcred);
	pwd_drop(pwd);
	/* A successful publication belongs to the unmount event now (and may
	 * already have been removed). Only an unpublished pending record is ours. */
	pending = NULL;
	mtx_lock(&sce_mount_mtx);
	LIST_FOREACH(record, &sce_mounts, link) {
		if (record->pending == td) {
			LIST_REMOVE(record, link);
			pending = record;
			break;
		}
	}
	mtx_unlock(&sce_mount_mtx);
	free(pending, M_TEMP);
out:
	if (error != 0)
		sce_unsupported(td, "nmount", "%s %s -> %s flags %#x: error %d",
		    opts->type, opts->from, opts->path, uap->flags, error);
	free(opts, M_TEMP);
	return (error);
}

/* Resolve once with the caller's jailed directories and credentials, then
 * remove only that held, adapter-created mount. Never re-resolve a path or
 * search mount-table text after borrowing the calling thread's credentials. */
int
sys_orbis_unmount(struct thread *td, struct orbis_unmount_args *uap)
{
	struct nameidata nd;
	struct sce_proc *sp;
	struct mount *mp;
	struct pwd *pwd;
	struct ucred *saved, *mountcred;
	char *path;
	int error;
	bool system;

	sp = sce_proc_get(td->td_proc);
	sx_slock(&sp->lock);
	system = !sp->title;
	sx_sunlock(&sp->lock);
	if (!system || !jailed(td->td_ucred) || td->td_ucred->cr_uid != 0) {
		sce_unsupported(td, "unmount", "system jail root required: EPERM");
		return (EPERM);
	}
	/* No force, by-fsid, recursive or deferred unmounts. */
	if (uap->flags != 0) {
		sce_unsupported(td, "unmount", "flags %#x: EINVAL", uap->flags);
		return (EINVAL);
	}
	path = malloc(MAXPATHLEN, M_TEMP, M_WAITOK | M_ZERO);
	error = copyinstr(uap->path, path, MAXPATHLEN, NULL);
	if (error != 0)
		goto out;
	if (!sce_mount_path(path)) {
		error = EPERM;
		goto out;
	}
	pwd = pwd_hold(td);
	if (pwd->pwd_rdir != td->td_ucred->cr_prison->pr_root ||
	    pwd->pwd_jdir != pwd->pwd_rdir || pwd->pwd_adir != pwd->pwd_rdir ||
	    (pwd->pwd_rdir->v_vflag & VV_ROOT) == 0) {
		error = EPERM;
		goto drop;
	}
	NDINIT(&nd, LOOKUP, FOLLOW | LOCKLEAF, UIO_SYSSPACE, path);
	error = namei(&nd);
	if (error != 0)
		goto drop;
	NDFREE_PNBUF(&nd);
	mp = sce_mount_unmount_ref(nd.ni_vp, pwd->pwd_rdir);
	vput(nd.ni_vp);
	if (mp == NULL) {
		error = EPERM;
		goto drop;
	}
	saved = td->td_ucred;
	mountcred = crdup(saved);
	prison_free(mountcred->cr_prison);
	mountcred->cr_prison = &prison0;
	prison_hold(&prison0);
	td->td_ucred = mountcred;
	/* dounmount consumes our reference even on failure. Busy mounts stay
	 * tracked; the unmount event removes successful identities. */
	error = dounmount(mp, 0, td);
	td->td_ucred = saved;
	crfree(mountcred);
drop:
	pwd_drop(pwd);
out:
	if (error != 0)
		sce_unsupported(td, "unmount", "flags %#x: error %d", uap->flags, error);
	free(path, M_TEMP);
	return (error);
}
