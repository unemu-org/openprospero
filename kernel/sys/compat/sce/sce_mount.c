/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * 22/378: confined retail UFS/tmpfs, PFS saves and SysCore/LNC views.
 * Evidence and policy: docs/research/{t2-nmount,s29-nmount-pfs}.md.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/eventhandler.h>
#include <sys/conf.h>
#include <sys/fcntl.h>
#include <sys/filedesc.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/jail.h>
#include <sys/malloc.h>
#include <sys/mount.h>
#include <sys/module.h>
#include <sys/mutex.h>
#include <sys/namei.h>
#include <sys/priv.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/stat.h>
#include <sys/sysctl.h>
#include <sys/syslog.h>
#include <sys/ucred.h>
#include <sys/uio.h>
#include <sys/vnode.h>

#include <fs/nullfs/null.h>

#include <security/mac/mac_policy.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_lvd.h>
#include <compat/sce/sce_tempdata.h>
#include <compat/orbis/orbis_proto.h>

/* No unbounded allocation or user pointer is passed to the native mount. */
#define SCE_MOUNT_IOVS 20
#define SCE_MNT_VENDOR 0x10000000
#define SCE_EXFAT_OPTS 0x3f0
#define SCE_UFS_OPTS 0x7c00
#define SCE_TMPFS_OPTS 0x38000
#define SCE_PFS_OPTS 0x1fc0000
#define SCE_PFS_ERRMSG 0x1000000
#define SCE_PFS_ERRLEN 255
struct sce_mount_options {
	char type[MFSNAMELEN];
	char path[MAXPATHLEN];
	char from[MAXPATHLEN];
	char mode[8], size[16], inodes[16];
	char budgetid[8];
	void *errmsg;
	u_int unit;
	bool disk, readonly, target;
};

/* Track the actual mount object at publication, never by a second namei.
 * Pending records are allocated before mounting; event callbacks cannot
 * fail allocation. Unmount removes the record before an fsid can be reused. */
/* ASSUMED: a bound, not a retail value. VM S27 startup: after first-boot
 * setup ShellCore keeps eight daemons/ShellUI alive at 56-81 sandbox views
 * each (~500), so 512 refused later launches. 4096 leaves room for the
 * remaining daemons, a title and mini-apps; each record is bounded.
 * ENOSPC uses the measured callers' mount-error path; EMFILE would
 * incorrectly describe a process file-descriptor limit. */
#define SCE_MOUNT_LIMIT 4096
struct sce_mount_record {
	LIST_ENTRY(sce_mount_record) link;
	struct prison *prison;
	struct thread *pending;
	struct mount *mp;
	fsid_t fsid;
	/* ADR-016: these bits attest sigverify=0, a validated ekpfs, SD,
	 * budgetid below, playgo=0, disc=0 and errmsg. They affect no disk
	 * bytes. Never retain key bytes or user pointers in a mount record. */
	u_int pfs_options;
	char budgetid[8];
};
static LIST_HEAD(, sce_mount_record) sce_mounts = LIST_HEAD_INITIALIZER(sce_mounts);
static struct mtx sce_mount_mtx;
MTX_SYSINIT(sce_mount_mtx, &sce_mount_mtx, "sce mounts", MTX_DEF);

static void
sce_mount_record_free(struct sce_mount_record *r)
{
	if (r != NULL) {
		prison_free(r->prison);
		free(r, M_TEMP);
	}
}

/* Count and insert under one lock: pending requests consume budget too. */
static int
sce_mount_reserve(struct thread *td, u_int pfs_options, const char *budgetid)
{
	struct sce_mount_record *r, *it;
	u_int count = 0;

	r = malloc(sizeof(*r), M_TEMP, M_WAITOK | M_ZERO);
	r->prison = td->td_ucred->cr_prison;
	prison_hold(r->prison);
	r->pending = td;
	r->pfs_options = pfs_options;
	if (pfs_options != 0)
		strlcpy(r->budgetid, budgetid, sizeof(r->budgetid));
	mtx_lock(&sce_mount_mtx);
	LIST_FOREACH(it, &sce_mounts, link) {
		if (it->prison == r->prison)
			count++;
	}
	if (count < SCE_MOUNT_LIMIT)
		LIST_INSERT_HEAD(&sce_mounts, r, link);
	mtx_unlock(&sce_mount_mtx);
	if (count >= SCE_MOUNT_LIMIT) {
		sce_mount_record_free(r);
		return (ENOSPC);
	}
	return (0);
}

/* Publication transfers ownership to the unmount event, possibly already run. */
static void
sce_mount_cancel(struct thread *td)
{
	struct sce_mount_record *r;

	mtx_lock(&sce_mount_mtx);
	LIST_FOREACH(r, &sce_mounts, link) {
		if (r->pending == td) {
			LIST_REMOVE(r, link);
			break;
		}
	}
	mtx_unlock(&sce_mount_mtx);
	sce_mount_record_free(r);
}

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
	sce_mount_record_free(r);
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
		sce_mount_record_free(r);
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
sce_mount_unmount_ref(struct vnode *vp, struct vnode *root,
    struct prison *prison, int flags, int *error)
{
	struct mount *mp = NULL;
	struct sce_mount_record *r;

	*error = EPERM;
	mtx_lock(&sce_mount_mtx);
	if ((vp->v_vflag & VV_ROOT) != 0 && vp != root) {
		LIST_FOREACH(r, &sce_mounts, link) {
			if (r->mp != vp->v_mount || r->prison != prison ||
			    fsidcmp(&r->fsid, &vp->v_mount->mnt_stat.f_fsid) != 0)
				continue;
			if (flags != 0 && r->pfs_options == 0) {
				*error = EINVAL;
				break;
			}
			mp = vp->v_mount;
			vfs_ref(mp);
			*error = 0;
			break;
		}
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
	int error, priority, best, blocked = 0, pass = 0;
	int cursor_priority = 3;
	size_t cursor_length = SIZE_MAX, length;
	uintptr_t cursor_address = UINTPTR_MAX;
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
			    (strcmp(type, "nullfs") != 0 && strcmp(type, "devfs") != 0 &&
		    strcmp(type, "ufs") != 0 && strcmp(type, "tmpfs") != 0)))) {
				error = EBUSY;
				break;
			}
			priority = base ? 0 : (dev ? 1 : 2);
			length = strlen(path);
			/* Each busy mount is tried once per pass, allowing unrelated
			 * descendants (including mounted saves) to be released. */
			if (priority > cursor_priority || (priority == cursor_priority &&
			    (length > cursor_length || (length == cursor_length &&
			    (uintptr_t)mp >= cursor_address))))
				continue;
			if (priority > best || (priority == best &&
			    (length > strlen(next->mnt_stat.f_mntonname) ||
			    (length == strlen(next->mnt_stat.f_mntonname) &&
			    (uintptr_t)mp > (uintptr_t)next)))) {
				next = mp;
				best = priority;
			}
		}
		if (error == 0 && next != NULL)
			vfs_ref(next);
		mtx_unlock(&mountlist_mtx);
		mtx_unlock(&sce_mount_mtx);
		if (error != 0)
			return (error);
		/* After one descendant pass release dead prisons' md vnodes, then
		 * retry busy backing filesystems once. No mount locks are held. */
		if (release && blocked != 0 && best < 2) {
			if (next != NULL)
				vfs_rel(next);
			if (pass++ != 0)
				return (blocked);
			error = sce_lvd_release_orphans(td);
			if (error != 0 && error != EBUSY)
				return (error);
			blocked = 0;
			cursor_priority = 3;
			cursor_length = SIZE_MAX;
			cursor_address = UINTPTR_MAX;
			continue;
		}
		if (release && best <= 0) {
			error = sce_lvd_release_orphans(td);
			if (error != 0) {
				if (next != NULL)
					vfs_rel(next);
				return (error);
			}
		}
		if (next == NULL)
			return (0);
		cursor_priority = best;
		cursor_length = strlen(next->mnt_stat.f_mntonname);
		cursor_address = (uintptr_t)next;
		error = dounmount(next, 0, td);
		if (error == EBUSY)
			blocked = error;
		else if (error != 0)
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

/* Discover the output pair before parsing input so even a bad earlier value
 * gets a diagnostic. Do not read errmsg as an input string. Probe the entire
 * writable extent before mounting, rather than discovering EFAULT afterwards. */
static int
sce_mount_errmsg(const struct iovec *iov, u_int count,
    struct sce_mount_options *opts)
{
	char name[24], empty[SCE_PFS_ERRLEN] = { 0 };
	int error = 0;

	for (u_int i = 0; i < count; i += 2) {
		if (sce_mount_string(&iov[i], name, sizeof(name)) != 0 ||
		    strcmp(name, "errmsg") != 0)
			continue;
		if (opts->errmsg != NULL || iov[i + 1].iov_len != sizeof(empty))
			return (EINVAL);
		opts->errmsg = iov[i + 1].iov_base;
		error = copyout(empty, opts->errmsg, sizeof(empty));
		if (error != 0) {
			opts->errmsg = NULL;
			return (error);
		}
	}
	return (error);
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

/* A launch root is one component ending in '_' and exactly three digits.
 * Do not bind policy to a title ID, random word, source or view-table entry. */
static bool
sce_mount_sandbox(const char *path)
{
	static const char prefix[] = "/mnt/sandbox/";
	const char *name, *end;

	if (strncmp(path, prefix, sizeof(prefix) - 1) != 0)
		return (false);
	name = path + sizeof(prefix) - 1;
	end = strchr(name, '/');
	return (end != NULL && end - name > 4 && end[-4] == '_' &&
	    end[-3] >= '0' && end[-3] <= '9' &&
	    end[-2] >= '0' && end[-2] <= '9' &&
	    end[-1] >= '0' && end[-1] <= '9' && end[1] != '\0');
}

/* Firmware content must remain immutable for the executable identity walk. */
static bool
sce_mount_firmware(const struct sce_mount_options *opts)
{
	static const struct { const char *path, *from; } firmware[] = {
		{ "/system", "/dev/da0x4.crypt" },
		{ "/system_ex", "/dev/da0x5.crypt" },
		{ "/preinst", "/dev/da0x0.crypt" },
		{ "/preinst2", "/dev/da0x1.crypt" }
	};
	u_int i;

	/* Either identity protects firmware, independently of type and flags.
	 * Keep preinst2 immutable too, including when populated in later images. */
	for (i = 0; i < nitems(firmware); i++)
		if (strcmp(opts->path, firmware[i].path) == 0 ||
		    strcmp(opts->from, firmware[i].from) == 0)
			return (true);
	return (false);
}

/* Fixed retail source/destination pairs, never a host disk or arbitrary /dev.
 * All source lookups still use the jail's filtered devfs and pwd root. */
static bool
sce_mount_retail(const struct sce_mount_options *opts)
{
	static const struct { const char *path, *from; } disks[] = {
		{ "/system", "/dev/da0x4.crypt" },
		{ "/system_ex", "/dev/da0x5.crypt" },
		{ "/preinst", "/dev/da0x0.crypt" },
		{ "/preinst2", "/dev/da0x1.crypt" },
		{ "/system_data", "/dev/da0x9.crypt" },
		{ "/user", "/dev/da0x13.crypt" },
		{ "/eap_user", "/dev/da0x14.crypt" },
		{ "/update", "/dev/da0x12.crypt" }
	};
	u_int i;

	for (i = 0; i < nitems(disks); i++)
		if (strcmp(opts->path, disks[i].path) == 0 &&
		    strcmp(opts->from, disks[i].from) == 0)
			return (true);
	return (false);
}

/* Sony options are bounded and consumed here, never passed to native UFS.
 * NULL flags and exfat empty strings intentionally have distinct encodings. */
static int
sce_mount_parse(const struct iovec *iov, u_int count,
    struct sce_mount_options *opts, u_int *seenp)
{
	static const struct {
		const char *name, *value;
		u_int bit;
		bool nullok;
	} extra[] = {
		{ "large", "yes", 0x10, false },
		{ "timezone", "static", 0x20, false },
		{ "async", "", 0x40, false },
		{ "ignoreacl", "", 0x80, false },
		{ "dirmask", "511", 0x100, false },
		{ "mask", "511", 0x200, false },
		{ "alloc_policy", "zone", 0x400, false },
		{ "nocrypt", "yes", 0x800, true },
		{ "compressedfile", "yes", 0x1000, true },
		{ "inhibit_rebuild", NULL, 0x2000, true },
		{ "dry_run", NULL, 0x4000, true },
		{ "sigverify", "0", 0x40000, false },
		{ "mkeymode", "SD", 0x100000, false },
		{ "playgo", "0", 0x400000, false },
		{ "disc", "0", 0x800000, false }
	};
	char name[24], buf[16], key[65], *value;
	size_t size;
	u_int i, j, bit, seen = 0;
	int error;

	for (i = 0; i < count; i += 2) {
		error = sce_mount_string(&iov[i], name, sizeof(name));
		if (error != 0)
			return (error);
		value = NULL;
		size = 0;
		if (strcmp(name, "fstype") == 0) {
			bit = 1; value = opts->type; size = sizeof(opts->type);
		} else if (strcmp(name, "fspath") == 0) {
			bit = 2; value = opts->path; size = sizeof(opts->path);
		} else if (strcmp(name, "from") == 0 || strcmp(name, "target") == 0) {
			bit = 4; value = opts->from; size = sizeof(opts->from);
			opts->target = strcmp(name, "target") == 0;
		} else if (strcmp(name, "ekpfs") == 0) {
			bit = 0x80000;
			error = sce_mount_string(&iov[i + 1], key, sizeof(key));
			if (error == 0 && iov[i + 1].iov_len != sizeof(key))
				error = EINVAL;
			if (error == 0) {
				for (j = 0; j < sizeof(key) - 1; j++)
					if (!((key[j] >= '0' && key[j] <= '9') ||
					    (key[j] >= 'a' && key[j] <= 'f')))
						error = EINVAL;
			}
			explicit_bzero(key, sizeof(key));
			if (error != 0)
				return (error);
		} else if (strcmp(name, "budgetid") == 0) {
			bit = 0x200000; value = opts->budgetid; size = sizeof(opts->budgetid);
		} else if (strcmp(name, "errmsg") == 0) {
			bit = SCE_PFS_ERRMSG;
			if (iov[i + 1].iov_len != SCE_PFS_ERRLEN)
				return (EINVAL);
		} else if (strcmp(name, "ro") == 0) {
			bit = 8;
			if (iov[i + 1].iov_len != 0)
				return (EINVAL);
		} else if (strcmp(name, "mode") == 0) {
			bit = 0x8000; value = opts->mode; size = sizeof(opts->mode);
		} else if (strcmp(name, "size") == 0) {
			bit = 0x10000; value = opts->size; size = sizeof(opts->size);
		} else if (strcmp(name, "inodes") == 0) {
			bit = 0x20000; value = opts->inodes; size = sizeof(opts->inodes);
		} else {
			for (j = 0; j < nitems(extra); j++)
				if (strcmp(name, extra[j].name) == 0)
					break;
			if (j == nitems(extra))
				return (EINVAL);
			bit = extra[j].bit;
			if (extra[j].nullok && iov[i + 1].iov_base == NULL &&
			    iov[i + 1].iov_len == 0) {
				/* Accepted NULL flag. */
			} else {
				if (extra[j].value == NULL)
					return (EINVAL);
				error = sce_mount_string(&iov[i + 1], buf, sizeof(buf));
				if (error != 0)
					return (error);
				if (strcmp(buf, extra[j].value) != 0)
					return (EINVAL);
			}
		}
		if ((seen & bit) != 0)
			return (EINVAL);
		seen |= bit;
		if (value != NULL) {
			error = sce_mount_string(&iov[i + 1], value, size);
			if (error != 0)
				return (error);
		}
	}
	*seenp = seen;
	return (0);
}

/* LNC's source-less devfs request has no ruleset/source controls.
 * Only a direct application's dev leaf is admitted, with no extra options. */
static int
sce_mount_shape(struct sce_mount_options *opts, u_int seen, int flags)
{
	const char *leaf;
	static const char prefix[] = "/mnt/sandbox/";

	opts->readonly = sce_mount_firmware(opts);
	/* Updates (including rw remounts) are never part of this adapter. */
	if ((flags & MNT_UPDATE) != 0)
		return (EINVAL);
	if (strcmp(opts->type, "pfs") == 0) {
		if (seen != (7 | SCE_PFS_OPTS) || opts->target ||
		    (flags != 0 && flags != MNT_RDONLY) ||
		    (strcmp(opts->budgetid, "system") != 0 &&
		    strcmp(opts->budgetid, "game") != 0 &&
		    strcmp(opts->budgetid, "miniapp") != 0))
			return (EINVAL);
		if (!sce_mount_path(opts->path) ||
		    strncmp(opts->path, "/mnt/pfs/", 9) != 0 || opts->path[9] == '\0' ||
		    strchr(opts->path + 9, '/') != NULL)
			return (EPERM);
		/* Canonical decimal spelling only, with checked u_int arithmetic. */
		if (strncmp(opts->from, "/dev/lvd", 8) != 0 ||
		    opts->from[8] < '0' || opts->from[8] > '9' ||
		    (opts->from[8] == '0' && opts->from[9] != '\0'))
			return (EINVAL);
		opts->unit = 0;
		for (leaf = opts->from + 8; *leaf != '\0'; leaf++) {
			if (*leaf < '0' || *leaf > '9' ||
			    opts->unit > (UINT_MAX - (*leaf - '0')) / 10)
				return (EINVAL);
			opts->unit = opts->unit * 10 + (*leaf - '0');
		}
		opts->disk = true;
		return (0);
	}
	if (strcmp(opts->type, "exfatfs") == 0 ||
	    strcmp(opts->type, "ufs") == 0) {
		/* READ ShellCore +0x3d6ea0: scratch alone consumes budgetid=game.
		 * It is accounting metadata, not a native UFS option. */
		if (strcmp(opts->path, "/app_tmp") == 0 ||
		    strcmp(opts->from, "/dev/da0x8.crypt") == 0) {
			if (strcmp(opts->path, "/app_tmp") != 0 ||
			    strcmp(opts->from, "/dev/da0x8.crypt") != 0)
				return (EPERM);
			if (strcmp(opts->type, "ufs") != 0 ||
			    seen != (7 | 0x200000) ||
			    strcmp(opts->budgetid, "game") != 0 ||
			    (flags & ~MNT_RDONLY) != SCE_MNT_VENDOR)
				return (EINVAL);
			opts->disk = true;
			return (0);
		}
		if (!sce_mount_retail(opts))
			return (EPERM);
		if (strcmp(opts->type, "exfatfs") == 0) {
			if ((flags & SCE_MNT_VENDOR) != 0 ||
			    (seen != (7 | 0xf0) && seen != (7 | SCE_EXFAT_OPTS)))
				return (EINVAL);
			/* ADR-015: even E(update, flags=0) is read-only. */
			opts->readonly = true;
		} else {
			if ((seen & 7) != 7 || (seen & ~(15 | SCE_UFS_OPTS)) != 0)
				return (EINVAL);
			/* P really mounts: mini explicitly unmounts before F. The
			 * read-only native mount validates UFS without writing it. */
			opts->readonly |= (seen & (8 | 0x4000)) != 0;
		}
		opts->disk = true;
		return (0);
	}
	if ((flags & SCE_MNT_VENDOR) != 0)
		return (EINVAL);
	if (strcmp(opts->type, "tmpfs") == 0) {
		if (flags != 0)
			return (EINVAL);
		if (seen == (3 | SCE_TMPFS_OPTS) &&
		    strcmp(opts->path, "/system_tmp") == 0 &&
		    strcmp(opts->mode, "755") == 0 &&
		    strcmp(opts->size, "262144") == 0 &&
		    strcmp(opts->inodes, "512") == 0)
			return (0);
		if (seen == (3 | 0x30000) && strcmp(opts->path, "/mnt") == 0 &&
		    strcmp(opts->size, "524288") == 0 &&
		    strcmp(opts->inodes, "2048") == 0)
			return (0);
		return (EINVAL);
	}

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
	if (seen != 7 && seen != 15)
		return (EINVAL);
	if (strcmp(opts->type, "nullfs") != 0)
		return (EOPNOTSUPP);
	if (!sce_mount_path(opts->path) || !sce_mount_path(opts->from))
		return (EPERM);
	if (!sce_mount_sandbox(opts->path) &&
	    !(strcmp(opts->path, "/user/data") == 0 &&
	    strcmp(opts->from, "/data") == 0))
		return (EPERM);
	return (0);
}

static uint64_t
sce_mount_flags(const struct sce_mount_options *opts, u_int seen, int flags)
{

	return ((flags & ~SCE_MNT_VENDOR) |
	    ((opts->readonly || (seen & 8) != 0) ? MNT_RDONLY : 0) |
	    MNT_NOSUID | MNT_NOCOVER |
	    (strcmp(opts->type, "pfs") == 0 ? MNT_UNTRUSTED : 0));
}

/* LNC creates the mountpoint beforehand. Source lookup remains jailed. */
static int
sce_mount_directory(const char *path)
{
	struct nameidata nd;
	int error;

	NDINIT(&nd, LOOKUP, FOLLOW | LOCKLEAF, UIO_SYSSPACE, path);
	error = namei(&nd);
	if (error != 0)
		return (error);
	NDFREE_PNBUF(&nd);
	error = nd.ni_vp->v_type == VDIR ? 0 : ENOTDIR;
	vput(nd.ni_vp);
	return (error);
}

/* One component per namei: NOFOLLOW alone only protects the final component.
 * Keep vnode references, never turn a checked destination back into a lookup. */
static int
sce_mount_walk(struct vnode *root, const char *path, struct vnode **result)
{
	struct nameidata nd;
	struct vnode *vp;
	char *copy, *rest, *component;
	int error = 0;

	copy = strdup(path, M_TEMP);
	rest = copy;
	vp = root;
	vref(vp);
	while ((component = strsep(&rest, "/")) != NULL) {
		if (*component == '\0')
			continue;
		NDINIT_ATVP(&nd, LOOKUP, NOFOLLOW | LOCKLEAF, UIO_SYSSPACE,
		    component, vp);
		error = namei(&nd); /* Consumes the start vnode reference. */
		vp = NULL;
		if (error != 0)
			break;
		NDFREE_PNBUF(&nd);
		vp = nd.ni_vp;
		if (vp->v_type != VDIR) {
			error = vp->v_type == VLNK ? ELOOP : ENOTDIR;
			vput(vp);
			vp = NULL;
			break;
		}
		VOP_UNLOCK(vp);
	}
	free(copy, M_TEMP);
	*result = vp;
	return (error);
}

/* Walk parent identities (including mount crossings), not path prefixes.
 * vn_vptocnp consumes its input reference, including on failure. A rename
 * outside the held root during the forward walk fails this check. */
static int
sce_mount_beneath(struct vnode *vp, struct vnode *root)
{
	struct vnode *covered;
	char component[MAXPATHLEN];
	size_t len;
	int error, depth;

	vref(vp);
	for (depth = 0; vp != root && depth < MAXPATHLEN; depth++) {
		if ((vp->v_vflag & VV_ROOT) != 0) {
			vn_lock(vp, LK_SHARED | LK_RETRY);
			covered = vp->v_mount->mnt_vnodecovered;
			if (VN_IS_DOOMED(vp) || covered == NULL ||
			    covered->v_mountedhere != vp->v_mount) {
				vput(vp);
				return (EPERM);
			}
			vref(covered);
			vput(vp);
			vp = covered;
		} else {
			len = sizeof(component);
			error = vn_vptocnp(&vp, component, &len);
			if (error != 0)
				return (error);
		}
	}
	error = vp == root ? 0 : EPERM;
	vrele(vp);
	return (error);
}

/* Match orbis-console.sh and devfs.orbis.rules: these are relative links to
 * the existing jail-owned A sides, never aliases of the host console or B.
 * Rules set the target modes (0600/0666) on every devfs instance. Native
 * devfs_symlink covers the hidden console cdev without unhiding it.
 * Called on the locked, unpublished devfs root with mount credentials;
 * failure tears down the whole new mount through native rollback. */
static int
sce_mount_devfs_links(struct vnode *root, struct thread *td)
{
	static const char * const names[] = {
		"console", "deci_stdin", "deci_stdout", "deci_stderr"
	};
	struct componentname cn;
	struct vattr va;
	struct vnode *link;
	const char *target;
	u_int i;
	int error;

	bzero(&cn, sizeof(cn));
	cn.cn_nameiop = CREATE;
	cn.cn_flags = ISLASTCN;
	cn.cn_cred = td->td_ucred;
	VATTR_NULL(&va);
	va.va_type = VLNK;
	va.va_mode = ACCESSPERMS;
	for (i = 0; i < nitems(names); i++) {
		cn.cn_nameptr = __DECONST(char *, names[i]);
		cn.cn_namelen = strlen(names[i]);
		target = i == 0 ? "nmdm-orbis-sony-consoleA" :
		    "nmdm-orbis-sony-deciA";
		error = VOP_SYMLINK(root, &link, &cn, &va, target);
		if (error != 0)
			return (error);
		vput(link);
	}
	return (0);
}

#include <compat/sce/sce_mount_vfs.h>

int
sys_orbis_nmount(struct thread *td, struct orbis_nmount_args *uap)
{
	struct sce_mount_options *opts;
	struct sce_proc *sp;
	struct iovec iov[SCE_MOUNT_IOVS];
	struct vfsconf *vfsp;
	struct vfsoptlist *optlist;
	struct vnode *sandbox, *destination, *source = NULL;
	struct cdev *source_dev = NULL;
	struct uio auio;
	char *global, *globalbuf;
	struct ucred *saved, *mountcred;
	struct pwd *pwd;
	char ruleset[6];
	u_int seen;
	int error, source_ref;
	uint64_t flags;
	bool system, lvd_held = false;

	sp = sce_proc_get(td->td_proc);
	sx_slock(&sp->lock);
	system = !sp->title;
	sx_sunlock(&sp->lock);
	if (!system || !jailed(td->td_ucred) || td->td_ucred->cr_uid != 0) {
		sce_unsupported(td, "nmount", "system jail root required: EPERM");
		return (EPERM);
	}
	if (uap->iovcnt < 4 || uap->iovcnt > SCE_MOUNT_IOVS ||
	    (uap->iovcnt & 1) != 0) {
		sce_unsupported(td, "nmount", "iovcnt %u flags %#x: EINVAL",
		    uap->iovcnt, uap->flags);
		return (EINVAL);
	}
	opts = malloc(sizeof(*opts), M_TEMP, M_WAITOK | M_ZERO);
	error = copyin(uap->iovp, iov, uap->iovcnt * sizeof(*iov));
	seen = 0;
	if (error == 0)
		error = sce_mount_errmsg(iov, uap->iovcnt, opts);
	if (error == 0)
		error = sce_mount_parse(iov, uap->iovcnt, opts, &seen);
	if (error == 0 &&
	    (uap->flags & ~(MNT_RDONLY | MNT_NOSUID | MNT_NOEXEC | SCE_MNT_VENDOR)) != 0)
		error = EINVAL;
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
	if (strcmp(opts->type, "pfs") == 0) {
		error = sce_lvd_mount_acquire(td, opts->unit);
		if (error != 0)
			goto out;
		lvd_held = true;
	}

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
	/* Keep this cdev alive through native mount, verification and rollback.
	 * The native source lookup may race a devfs rename; it starts read-only
	 * and must match this device before any writable access is requested. */
	if (strcmp(opts->from, "/dev/da0x8.crypt") == 0) {
		error = sce_tempdata_source(opts->from, &source, &source_dev,
		    &source_ref);
		if (error != 0) {
			pwd_drop(pwd);
			goto out;
		}
	}
	/* Reserve before lookup/allocation; every failure returns the slot. */
	error = sce_mount_reserve(td, strcmp(opts->type, "pfs") == 0 ?
	    seen & SCE_PFS_OPTS : 0, opts->budgetid);
	if (error != 0) {
		pwd_drop(pwd);
		goto out;
	}
	sandbox = destination = NULL;
	optlist = NULL;
	globalbuf = NULL;
	vfsp = vfs_byname_kld(opts->disk ? "ufs" : opts->type, td, &error);
	if (vfsp == NULL)
		goto finish;
	if (strcmp(opts->type, "nullfs") == 0) {
		error = sce_mount_directory(opts->from);
		if (error != 0)
			goto finish;
	}
	if (strcmp(opts->type, "pfs") == 0) {
		error = sce_mount_walk(pwd->pwd_rdir, "mnt/pfs", &sandbox);
		if (error == 0)
			error = sce_mount_walk(sandbox,
			    opts->path + strlen("/mnt/pfs/"), &destination);
	} else if (opts->disk || strcmp(opts->type, "tmpfs") == 0 ||
	    strcmp(opts->path, "/user/data") == 0) {
		error = sce_mount_walk(pwd->pwd_rdir, opts->path + 1, &destination);
	} else {
		error = sce_mount_walk(pwd->pwd_rdir, "mnt/sandbox", &sandbox);
		if (error == 0)
			error = sce_mount_walk(sandbox,
			    opts->path + strlen("/mnt/sandbox/"), &destination);
	}
	if (error != 0)
		goto finish;
	/* Only a label for statfs: this string is never used for mount lookup. */
	error = vn_fullpath_global(destination, &global, &globalbuf);
	if (error != 0)
		goto finish;
	if (strlen(global) >= MNAMELEN) {
		error = ENAMETOOLONG;
		goto finish;
	}
	/* Build only private, validated filesystem options. */
	iov[0] = (struct iovec){ __DECONST(char *, "fstype"), 7 };
	iov[1] = (struct iovec){ opts->disk ? "ufs" : opts->type,
	    opts->disk ? 4 : strlen(opts->type) + 1 };
	iov[2] = (struct iovec){ __DECONST(char *, "fspath"), 7 };
	iov[3] = (struct iovec){ global, strlen(global) + 1 };
	if (strcmp(opts->type, "devfs") == 0) {
		iov[4] = (struct iovec){ __DECONST(char *, "ruleset"), 8 };
		iov[5] = (struct iovec){ ruleset, strlen(ruleset) + 1 };
	} else {
		iov[4] = (struct iovec){ __DECONST(char *, "from"), 5 };
		iov[5] = (struct iovec){ opts->from, strlen(opts->from) + 1 };
	}
	bzero(&auio, sizeof(auio));
	auio.uio_iov = iov;
	auio.uio_iovcnt = 6;
	if (strcmp(opts->type, "tmpfs") == 0) {
		iov[4] = (struct iovec){ "size", 5 };
		iov[5] = (struct iovec){ opts->size, strlen(opts->size) + 1 };
		iov[6] = (struct iovec){ "inodes", 7 };
		iov[7] = (struct iovec){ opts->inodes, strlen(opts->inodes) + 1 };
		auio.uio_iovcnt = 8;
		if (opts->mode[0] != '\0') {
			iov[8] = (struct iovec){ "mode", 5 };
			iov[9] = (struct iovec){ opts->mode, strlen(opts->mode) + 1 };
			auio.uio_iovcnt = 10;
		}
	}
	auio.uio_segflg = UIO_SYSSPACE;
	error = vfs_buildopts(&auio, &optlist);
	if (error != 0)
		goto finish;
	error = sce_mount_beneath(destination,
	    sandbox != NULL ? sandbox : pwd->pwd_rdir);
	if (error != 0)
		goto finish;
	vn_lock(destination, LK_EXCLUSIVE | LK_RETRY);
	saved = td->td_ucred;
	mountcred = crdup(saved);
	prison_free(mountcred->cr_prison);
	mountcred->cr_prison = &prison0;
	prison_hold(&prison0);
	td->td_ucred = mountcred;
	flags = sce_mount_flags(opts, seen, uap->flags);
	/* Consumes this exact locked vnode and the vfsconf reference. */
	error = sce_mount_vnode(td, vfsp, global, destination,
	    flags, &optlist, source_dev);
	destination = NULL;
	vfsp = NULL;
	td->td_ucred = saved;
	crfree(mountcred);
finish:
	if (destination != NULL)
		vrele(destination);
	if (sandbox != NULL)
		vrele(sandbox);
	if (vfsp != NULL)
		vfs_unref_vfsconf(vfsp);
	if (optlist != NULL)
		vfs_freeopts(optlist);
	free(globalbuf, M_TEMP);
	pwd_drop(pwd);
	sce_mount_cancel(td);

out:
	if (source != NULL) {
		dev_relthread(source_dev, source_ref);
		vrele(source);
	}
	if (lvd_held)
		sce_lvd_mount_release(opts->unit);
	if (error != 0 && opts->errmsg != NULL) {
		char message[SCE_PFS_ERRLEN] = { 0 };

		snprintf(message, sizeof(message), "sce nmount: error %d", error);
		if (copyout(message, opts->errmsg, sizeof(message)) != 0)
			error = EFAULT;
	}
	if (error != 0)
		sce_unsupported(td, "nmount", "%s %s -> %s flags %#x: error %d",
		    opts->type, opts->from, opts->path, uap->flags, error);
	else
		/* Successful iov-only systrace records cannot identify app0's
		 * backing tree. These are the validated, kernel-owned options. */
		log(LOG_INFO, "sce: pid %d (%s): nmount %s %s -> %s flags %#x: ok\n",
		    td->td_proc->p_pid, td->td_proc->p_comm, opts->type,
		    opts->from, opts->path, uap->flags);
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
	/* sceFsUmountSaveData's 0x80000 is native MNT_FORCE, for PFS only. */
	if (uap->flags != 0 && uap->flags != MNT_FORCE) {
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
	mp = sce_mount_unmount_ref(nd.ni_vp, pwd->pwd_rdir,
	    td->td_ucred->cr_prison, uap->flags, &error);
	vput(nd.ni_vp);
	if (mp == NULL) {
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
	error = dounmount(mp, uap->flags, td);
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

/* Retail PFS create rule (op-hdt.43); docs/research/s29-pfs-create.md.
 * MAC runs after the absent-leaf lookup, before VOP_CREATE, with the same
 * post-umask vattr. Existing opens and unlink never reach this check.
 * The locked parent keeps its mount alive while we inspect the registry.
 * Match identity, not a pathname, filesystem name or mount-owner prison. */
static int
sce_pfs_check_create(struct ucred *cred __unused, struct vnode *dvp,
    struct label *dvplabel __unused, struct componentname *cnp __unused,
    struct vattr *vap)
{
	struct sce_mount_record *r;
	struct sce_proc *sp;
	struct mount *mp;
	int error = 0;

	/* mkdir and other vnode types retain native behavior. */
	if (vap->va_type != VREG || (vap->va_mode & S_IROTH) != 0 ||
	    sce_exec_sysvec == NULL ||
	    curthread->td_proc->p_sysent != sce_exec_sysvec)
		return (0);
	/* Own-thread borrow: exec single-threads before replacing p_emuldata
	 * or setting title; fork copies it before publishing the child. There
	 * is no runtime title setter. Avoid sp->lock under the locked vnode
	 * (identity locks precede vnode locks), and no lazy allocation here. */
	sp = curthread->td_proc->p_emuldata;
	if (sp == NULL || !sp->title)
		return (0);
	mp = dvp->v_mount;
	/* null_nodeget shares the lower vnode's lock and holds its reference;
	 * the locked parent stabilizes every lower vnode, including stacks.
	 * Follow the actual directory, not an unlocked mount's lower root. */
	while (strcmp(mp->mnt_stat.f_fstypename, "nullfs") == 0) {
		dvp = NULLVPTOLOWERVP(dvp);
		mp = dvp->v_mount;
	}
	mtx_lock(&sce_mount_mtx);
	LIST_FOREACH(r, &sce_mounts, link) {
		if (r->mp == mp && r->pfs_options != 0 &&
		    fsidcmp(&r->fsid, &mp->mnt_stat.f_fsid) == 0) {
			error = EINVAL;
			break;
		}
	}
	mtx_unlock(&sce_mount_mtx);
	return (error);
}

static struct mac_policy_ops sce_pfs_ops = {
	.mpo_vnode_check_create = sce_pfs_check_create,
};
static struct mac_policy_conf sce_pfs_conf = {
	.mpc_name = "sce_pfs_create",
	.mpc_fullname = "Orbis PFS create mode",
	.mpc_ops = &sce_pfs_ops,
	.mpc_loadtime_flags = MPC_LOADTIME_FLAG_UNLOADOK,
};
/* Dependency metadata only: registration belongs to sce_modevent so a
 * refused personality load cannot leave a separate policy module behind. */
MODULE_DEPEND(sce, kernel_mac_support, MAC_VERSION, MAC_VERSION, MAC_VERSION);

int
sce_pfs_create_load(void)
{

	return (mac_policy_modevent(NULL, MOD_LOAD, &sce_pfs_conf));
}

void
sce_pfs_create_unload(void)
{
	int error;

	/* UNLOADOK, no label slot: pinned MAC unregister cannot refuse this. */
	error = mac_policy_modevent(NULL, MOD_UNLOAD, &sce_pfs_conf);
	if (error != 0)
		panic("pfs create policy unload: %d", error);
}
