/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * S29.3: READ save attachment envelopes, md vnode backend and GEOM slicer.
 * docs/research/s29-lvd-impl.md; ADR-016 decision 4 and amendment.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/disk.h>
#include <sys/eventhandler.h>
#include <sys/fcntl.h>
#include <sys/filedesc.h>
#include <sys/ioccom.h>
#include <sys/jail.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mdioctl.h>
#include <sys/module.h>
#include <sys/namei.h>
#include <sys/osd.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/syscallsubr.h>
#include <sys/sysent.h>
#include <sys/taskqueue.h>
#include <sys/uio.h>
#include <sys/vnode.h>
#include <geom/geom.h>
#include <geom/geom_slice.h>
#include <machine/atomic.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_lvd.h>

/* No taste callback: only explicitly admitted attachments create slices. */
static struct g_class sce_lvd_class = {
	.name = "SCE_LVD",
	.version = G_VERSION,
};

/* Start of the backend (host tests replace only native md/GEOM boundaries). */
static struct vnode *sce_lvd_mdctl;
struct sce_lvd_parent {
	struct g_provider *provider;
	char ident[DISK_IDENT_SIZE];
	off_t mediasize;
};

static int
sce_lvd_md(struct thread *td, u_long cmd, struct md_ioctl *md)
{
	struct cdevsw *dsw;
	struct cdev *dev;
	int error, ref;

	dsw = devvn_refthread(sce_lvd_mdctl, &dev, &ref);
	if (dsw == NULL)
		return (ENXIO);
	error = dsw->d_ioctl(dev, cmd, (caddr_t)md, FREAD | FWRITE, td);
	dev_relthread(dev, ref);
	return (error);
}

static struct g_geom *
sce_lvd_geom(u_int unit, const struct sce_lvd_parent *identity)
{
	struct g_geom *gp;
	struct g_consumer *cp;
	char name[32];

	g_topology_assert();
	snprintf(name, sizeof(name), "md%u", unit);
	LIST_FOREACH(gp, &sce_lvd_class.geom, geom) {
		cp = LIST_FIRST(&gp->consumer);
		if (strcmp(gp->name, name) == 0 && gp->spare0 == identity &&
		    (cp == NULL || (cp->provider == identity->provider &&
		    cp->provider != NULL && strcmp(cp->provider->name, name) == 0)))
			return (gp);
	}
	return (NULL);
}

/* The slicer's consumer index is private to this class. Only topology
 * changes this flag, including while the attach-time getattr is in flight. */
#define SCE_LVD_READ_HELD 1
#define SCE_LVD_BUSY_TRIES 10

static void
sce_lvd_drop_read(struct g_consumer *cp)
{
	g_topology_assert();
	if (cp->index == SCE_LVD_READ_HELD) {
		cp->index = 0;
		(void)g_access(cp, -1, 0, 0);
	}
}

static void
sce_lvd_orphan(struct g_consumer *cp)
{
	g_topology_assert();
	/* Until publication the attach path still holds gp/cp across getattr,
	 * including the windows just before and after the I/O itself. */
	if (!LIST_EMPTY(&cp->geom->provider) &&
	    (cp->acr + cp->acw + cp->ace > 1 || cp->nstart == cp->nend))
		sce_lvd_drop_read(cp);
	g_slice_orphan(cp);
}

static void
sce_lvd_spoiled(struct g_consumer *cp)
{
	g_topology_assert();
	if (!LIST_EMPTY(&cp->geom->provider) &&
	    (cp->acr + cp->acw + cp->ace > 1 || cp->nstart == cp->nend))
		sce_lvd_drop_read(cp);
	g_slice_spoiled(cp);
}

static int
sce_lvd_slice(u_int unit, uint64_t length, u_int blocksize,
    const struct vattr *va, struct sce_lvd_parent *identity)
{
	struct g_provider *pp;
	struct g_consumer *cp;
	struct g_geom *gp;
	char name[32], ident[DISK_IDENT_SIZE], expected[DISK_IDENT_SIZE];
	int error, len;

	snprintf(identity->ident, sizeof(identity->ident), "MD-DEV%ju-INO%ju",
	    (uintmax_t)va->va_fsid, (uintmax_t)va->va_fileid);
	g_waitidle(curthread);
	snprintf(name, sizeof(name), "md%u", unit);
	g_topology_lock();
	pp = g_provider_by_name(name);
	identity->provider = pp;
	identity->mediasize = pp != NULL ? pp->mediasize : 0;
	gp = pp != NULL ? g_slice_new(&sce_lvd_class, 1, pp, &cp,
	    NULL, 0, NULL) : NULL;
	if (gp != NULL) {
		gp->spare0 = identity;
		cp->index = SCE_LVD_READ_HELD;
		gp->orphan = sce_lvd_orphan;
		gp->spoiled = sce_lvd_spoiled;
	}
	g_topology_unlock();
	if (gp == NULL)
		return (ENXIO);
	/* md reopens the path. Verify its native identity against our held
	 * vnode before publishing anything, including after a rename race.
	 * The slicer's initial read access pins its parent across this I/O. */
	len = sizeof(ident);
	bzero(ident, sizeof(ident));
	error = g_io_getattr("GEOM::ident", cp, &len, ident);
	snprintf(expected, sizeof(expected), "MD-DEV%ju-INO%ju",
	    (uintmax_t)va->va_fsid, (uintmax_t)va->va_fileid);
	if (error == 0)
		memcpy(identity->ident, ident, sizeof(ident));
	if (error == 0 && memcmp(ident, expected, strlen(expected) + 1) != 0)
		error = ESTALE;
	g_topology_lock();
	if ((gp->flags & G_GEOM_WITHER) != 0)
		error = ENXIO;
	if (error == 0)
		error = g_slice_config(gp, 0, G_SLICE_CONFIG_SET, 0,
		    (off_t)length, blocksize, "lvd%u", unit);
	if (error != 0) {
		sce_lvd_drop_read(cp);
		(void)g_slice_destroy_geom(NULL, &sce_lvd_class, gp);
	}
	g_topology_unlock();
	return (error);
}

static int
sce_lvd_unslice(u_int unit, const struct sce_lvd_parent *identity,
    bool *busy_only)
{
	struct g_geom *gp;
	struct g_provider *pp;
	struct g_consumer *cp;
	bool busy;

	*busy_only = false;
	for (u_int i = 0; i < SCE_LVD_BUSY_TRIES; i++) {
		/* A last writer close posts retaste events. Drain outside topology
		 * before deciding whether an access belongs to a real opener. */
		g_waitidle(curthread);
		g_topology_lock();
		gp = sce_lvd_geom(unit, identity);
		if (gp == NULL) {
			*busy_only = false;
			g_topology_unlock();
			return (0);
		}
		busy = false;
		LIST_FOREACH(pp, &gp->provider, provider)
			busy |= pp->acr != 0 || pp->acw != 0 || pp->ace != 0;
		if (!busy)
			break;
		*busy_only = (gp->flags & G_GEOM_WITHER) == 0;
		g_topology_unlock();
		if (i + 1 == SCE_LVD_BUSY_TRIES)
			return (EBUSY);
		pause("lvdbusy", 1);
	}
	*busy_only = false;
	cp = LIST_FIRST(&gp->consumer);
	if (cp != NULL) {
		sce_lvd_drop_read(cp);
		(void)g_slice_destroy_geom(NULL, &sce_lvd_class, gp);
	}
	g_topology_unlock();
	/* g_waitidle alone does not promise that the wither washer ran.
	 * Refind under topology; never retain a dying geom pointer. */
	for (u_int i = 0; i < 5 * hz; i++) {
		g_waitidle(curthread);
		g_topology_lock();
		gp = sce_lvd_geom(unit, identity);
		g_topology_unlock();
		if (gp == NULL)
			return (0);
		pause("lvddrain", 1);
	}
	return (EBUSY);
}

/* Keep this temporary consumer until the synchronous getattr completes,
 * even if host root orphans it. Its provider cannot be freed in that window. */
static void
sce_lvd_check_orphan(struct g_consumer *cp)
{
	g_topology_assert();
	cp->flags |= G_CF_ORPHAN;
}

/* MDIOCQUERY unconditionally copyouts the vnode path, even with md_file NULL
 * or adjacent kernel storage. Use md's backing-vnode ident instead. Host root
 * can still replace mdN between this check and MDIOCDETACH (accepted TOCTOU). */
static int
sce_lvd_parent_matches(u_int unit, const struct sce_lvd_parent *identity,
    bool *matches)
{
	struct g_provider *pp;
	struct g_consumer *cp;
	struct g_geom *gp;
	char name[32], ident[DISK_IDENT_SIZE];
	int error, len;

	*matches = false;
	snprintf(name, sizeof(name), "md%u", unit);
	g_topology_lock();
	pp = g_provider_by_name(name);
	if (pp == NULL || pp != identity->provider ||
	    strcmp(pp->name, name) != 0 || pp->mediasize != identity->mediasize) {
		g_topology_unlock();
		return (0);
	}
	/* A newer registered slice may already own a host-reused md unit. */
	LIST_FOREACH(gp, &sce_lvd_class.geom, geom) {
		cp = LIST_FIRST(&gp->consumer);
		if (gp->spare0 != NULL && gp->spare0 != identity &&
		    cp != NULL && cp->provider == pp) {
			g_topology_unlock();
			return (0);
		}
	}
	gp = g_new_geomf(&sce_lvd_class, "lvdcheck%u", unit);
	gp->orphan = sce_lvd_check_orphan;
	gp->spoiled = sce_lvd_check_orphan;
	cp = g_new_consumer(gp);
	error = g_attach(cp, pp);
	/* BIO_GETATTR requires read access in g_io_check. Release it and
	 * the consumer before md detach, which must not wait on this probe. */
	if (error == 0)
		error = g_access(cp, 1, 0, 0);
	g_topology_unlock();
	if (error == 0) {
		len = sizeof(ident);
		bzero(ident, sizeof(ident));
		error = g_io_getattr("GEOM::ident", cp, &len, ident);
	}
	g_topology_lock();
	if (error == 0 && (cp->flags & G_CF_ORPHAN) == 0)
		*matches = memcmp(ident, identity->ident, sizeof(ident)) == 0;
	if (cp->acr != 0)
		(void)g_access(cp, -1, 0, 0);
	if (cp->provider != NULL)
		g_detach(cp);
	g_destroy_consumer(cp);
	g_destroy_geom(gp);
	g_topology_unlock();
	return (error);
}

static int
sce_lvd_node(u_int unit)
{
	struct nameidata nd;
	char name[32];
	int error;

	snprintf(name, sizeof(name), "/dev/lvd%u", unit);
	for (u_int i = 0; i < 5 * hz; i++) {
		g_waitidle(curthread); /* Never wait while holding topology. */
		NDINIT(&nd, LOOKUP, FOLLOW | LOCKLEAF, UIO_SYSSPACE, name);
		error = namei(&nd);
		if (error == 0) {
			NDFREE_PNBUF(&nd);
			error = nd.ni_vp->v_type == VCHR ? 0 : ENXIO;
			vput(nd.ni_vp);
			return (error);
		}
		if (error != ENOENT)
			return (error);
		pause("lvdnode", 1);
	}
	return (ENXIO);
}
/* End of the backend. */

/* Start of the handlers (host tests compile the production state machine). */
#define SCE_LVD_UNITS 64 /* ASSUMED bounded control registry. */
enum sce_lvd_state { LVD_FREE, LVD_ATTACHING, LVD_LIVE, LVD_DETACHING, LVD_CLEANUP };
static struct sce_lvd_entry {
	struct prison *owner;
	struct vnode *backing;
	struct sce_lvd_parent md_provider;
	u_int unit, mounting;
	enum sce_lvd_state state;
	bool readonly, attached, orphaned;
} sce_lvd_units[SCE_LVD_UNITS];
static struct sx sce_lvd_lock;
SX_SYSINIT(sce_lvd_lock, &sce_lvd_lock, "sce lvd registry");
static struct cdev *sce_lvd_dev;
static u_int sce_lvd_refs;
static struct timeout_task sce_lvd_prison_task;
static struct taskqueue *sce_lvd_taskqueue;
static bool sce_lvd_task_pending;
static u_int sce_lvd_task_retries;
static int sce_lvd_jail_slot;
#define SCE_LVD_PRISON_TRIES 10

static bool
sce_lvd_orbis(struct thread *td)
{
	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

static int
sce_lvd_admit(struct thread *td, struct pwd **held)
{
	struct sce_proc *sp;
	struct pwd *pwd;
	bool system;

	if (!sce_lvd_orbis(td))
		return (EPERM);
	sp = sce_proc_get(td->td_proc);
	sx_slock(&sp->lock);
	system = !sp->title;
	sx_sunlock(&sp->lock);
	if (!system || !jailed(td->td_ucred) || td->td_ucred->cr_uid != 0)
		return (EPERM);
	pwd = pwd_hold(td);
	if (pwd->pwd_rdir != td->td_ucred->cr_prison->pr_root ||
	    pwd->pwd_jdir != pwd->pwd_rdir || pwd->pwd_adir != pwd->pwd_rdir ||
	    (pwd->pwd_rdir->v_vflag & VV_ROOT) == 0) {
		pwd_drop(pwd);
		return (EPERM);
	}
	*held = pwd;
	return (0);
}

bool
sce_lvd_busy(void)
{
	bool busy;

	busy = atomic_load_acq_int(&sce_lvd_refs) != 0;
	sx_slock(&sce_lvd_lock);
	busy |= sce_lvd_task_pending;
	for (u_int i = 0; i < SCE_LVD_UNITS; i++)
		busy |= sce_lvd_units[i].state != LVD_FREE;
	sx_sunlock(&sce_lvd_lock);
	return (busy);
}

/* Pin the entry until native mount opens the provider (or fails). Never
 * retain the registry lock across VFS: mountcheckdirs takes allprison_lock,
 * while PR_METHOD_REMOVE takes the registry lock under allprison_lock. */
int
sce_lvd_mount_acquire(struct thread *td, u_int unit)
{
	int error = ENOENT;

	sx_xlock(&sce_lvd_lock);
	for (u_int i = 0; i < SCE_LVD_UNITS; i++) {
		if (!sce_lvd_units[i].attached || sce_lvd_units[i].unit != unit)
			continue;
		if (sce_lvd_units[i].orphaned ||
		    sce_lvd_units[i].owner != td->td_ucred->cr_prison)
			error = EPERM;
		else if (sce_lvd_units[i].state != LVD_LIVE)
			error = EBUSY;
		else if (sce_lvd_units[i].mounting == UINT_MAX)
			error = EBUSY;
		else {
			sce_lvd_units[i].mounting++;
			error = 0;
		}
		break;
	}
	sx_xunlock(&sce_lvd_lock);
	return (error);
}

void
sce_lvd_mount_release(u_int unit)
{

	sx_xlock(&sce_lvd_lock);
	for (u_int i = 0; i < SCE_LVD_UNITS; i++) {
		if (!sce_lvd_units[i].attached || sce_lvd_units[i].unit != unit)
			continue;
		KASSERT(sce_lvd_units[i].mounting != 0, ("lvd mount not pinned"));
		sce_lvd_units[i].mounting--;
		sx_xunlock(&sce_lvd_lock);
		return;
	}
	sx_xunlock(&sce_lvd_lock);
	panic("lvd mount pin lost");
}

static void
sce_lvd_file_free(void *data __unused)
{
	atomic_subtract_rel_int(&sce_lvd_refs, 1);
}

static int
sce_lvd_open(struct cdev *dev, int flags, int fmt __unused, struct thread *td)
{
	struct pwd *pwd;
	int error;

	error = sce_lvd_admit(td, &pwd);
	if (error != 0)
		return (error);
	pwd_drop(pwd);
	if ((flags & (FREAD | FWRITE)) != (FREAD | FWRITE))
		return (EINVAL);
	atomic_add_acq_int(&sce_lvd_refs, 1);
	error = devfs_set_cdevpriv(dev, sce_lvd_file_free);
	if (error != 0)
		sce_lvd_file_free(dev);
	return (error);
}

static int
sce_lvd_shape(const struct sce_lvd_request *a, const struct sce_lvd_descriptor *d)
{
	if (a->zero != 0 || a->unit != 0 || a->type != 5 || a->count != 1 ||
	    (a->flags != 0x14 && a->flags != 0x1c) ||
	    a->blocksize != a->blocksize2 ||
	    a->blocksize < 512 || a->blocksize > 32768 ||
	    !powerof2(a->blocksize) || a->length == 0 || a->length > OFF_MAX ||
	    a->length % a->blocksize != 0 || d->type != 1 || d->count != 1 ||
	    d->offset != 0 || d->length != a->length || d->secondary != 0 ||
	    d->reserved1 != 0 || d->reserved2 != 0)
		return (EINVAL);
	for (u_int i = 0; i < sizeof(d->zero); i++)
		if (d->zero[i] != 0)
			return (EINVAL);
	return (0);
}

/* Called with exclusive ownership of an ATTACHING/DETACHING entry, and
 * without registry, vnode or topology locks. Failures retain all identities. */
static int
sce_lvd_cleanup(struct thread *td, struct sce_lvd_entry *e, bool live)
{
	struct md_ioctl md;
	struct vnode *backing;
	struct prison *owner;
	bool busy_only = false, matches;
	int error;

	error = 0;
	if (e->attached) {
		error = sce_lvd_unslice(e->unit, &e->md_provider, &busy_only);
		if (error == 0)
			error = sce_lvd_parent_matches(e->unit, &e->md_provider, &matches);
		if (error == 0 && matches) {
			bzero(&md, sizeof(md));
			md.md_version = MDIOVERSION;
			md.md_unit = e->unit;
			error = sce_lvd_md(td, MDIOCDETACH, &md);
			if (error == ENOENT &&
			    sce_lvd_parent_matches(e->unit, &e->md_provider, &matches) == 0 &&
			    !matches)
				error = 0;
		}
	}
	backing = NULL;
	owner = NULL;
	sx_xlock(&sce_lvd_lock);
	if (error == 0) {
		backing = e->backing;
		owner = e->owner;
		bzero(e, sizeof(*e));
	} else
		e->state = busy_only && live ? LVD_LIVE : LVD_CLEANUP;
	sx_xunlock(&sce_lvd_lock);
	if (backing != NULL)
		vrele(backing);
	if (owner != NULL)
		prison_free(owner);
	return (error);
}

/* Also called by the prison0 mount release worker between unmount passes.
 * Claim entries under the registry lock; all GEOM, md, vnode and prison release work runs outside it and outside allprison_lock. */
int
sce_lvd_release_orphans(struct thread *td)
{
	struct sce_lvd_entry *e;
	int error = 0, cleanup;

	if (jailed(td->td_ucred))
		return (EPERM);
	for (u_int i = 0; i < SCE_LVD_UNITS; i++) {
		sx_xlock(&sce_lvd_lock);
		e = &sce_lvd_units[i];
		if (e->state == LVD_FREE || prison_isalive(e->owner)) {
			sx_xunlock(&sce_lvd_lock);
			continue;
		}
		e->orphaned = true;
		if (e->mounting != 0 ||
		    (e->state != LVD_LIVE && e->state != LVD_CLEANUP)) {
			sx_xunlock(&sce_lvd_lock);
			error = EBUSY;
			continue;
		}
		e->state = LVD_DETACHING;
		sx_xunlock(&sce_lvd_lock);
		cleanup = sce_lvd_cleanup(td, e, false);
		if (cleanup != 0 && error != EBUSY)
			error = cleanup;
	}
	return (error);
}

static void
sce_lvd_prison_cleanup(void *context __unused, int pending __unused)
{
	int error;

	error = sce_lvd_release_orphans(curthread);
	sx_xlock(&sce_lvd_lock);
	/* A removal may have marked an earlier slot while we were cleaning
	 * another one. Do not lose that work when the running task completes. */
	for (u_int i = 0; i < SCE_LVD_UNITS; i++)
		if (error == 0 && sce_lvd_units[i].orphaned)
			error = EBUSY;
	if (error == EBUSY && ++sce_lvd_task_retries < SCE_LVD_PRISON_TRIES)
		(void)taskqueue_enqueue_timeout(sce_lvd_taskqueue,
		    &sce_lvd_prison_task, hz);
	else
		sce_lvd_task_pending = false;
	sx_xunlock(&sce_lvd_lock);
}

static int
sce_lvd_prison_remove(void *object, void *data __unused)
{
	bool found = false;

	/* PR_METHOD_REMOVE holds allprison_lock: only mark and defer here. */
	sx_xlock(&sce_lvd_lock);
	for (u_int i = 0; i < SCE_LVD_UNITS; i++) {
		if (sce_lvd_units[i].state != LVD_FREE &&
		    sce_lvd_units[i].owner == object) {
			sce_lvd_units[i].orphaned = true;
			found = true;
		}
	}
	if (found) {
		sce_lvd_task_retries = 0;
		if (!sce_lvd_task_pending) {
			sce_lvd_task_pending = true;
			(void)taskqueue_enqueue_timeout(sce_lvd_taskqueue,
			    &sce_lvd_prison_task, 0);
		}
	}
	sx_xunlock(&sce_lvd_lock);
	return (0);
}

static int
sce_lvd_attach(struct thread *td, struct sce_lvd_io *io)
{
	struct sce_lvd_request *a = &io->arg;
	struct sce_lvd_descriptor d;
	struct sce_lvd_entry *e;
	struct nameidata nd;
	struct md_ioctl *md;
	struct vnode *vp, *lower;
	struct vattr va;
	char *path;
	u_int unit;
	int error, rollback;

	error = copyin((void *)(uintptr_t)a->descriptor, &d, sizeof(d));
	if (error != 0)
		return (error);
	error = sce_lvd_shape(a, &d);
	if (error != 0)
		return (error);
	/* md requires the path immediately after its ioctl, not another kernel
	 * allocation. Both path lookups use the actual caller's jailed creds. */
	md = malloc(sizeof(*md) + MAXPATHLEN, M_TEMP, M_WAITOK | M_ZERO);
	path = (char *)(md + 1);
	error = copyinstr((void *)(uintptr_t)d.path, path, MAXPATHLEN, NULL);
	if (error != 0)
		goto out;
	/* Absolute paths keep both lookups rooted at the checked jail root. */
	if (path[0] != '/') {
		error = EINVAL;
		goto out;
	}
	NDINIT(&nd, LOOKUP, FOLLOW | LOCKLEAF, UIO_SYSSPACE, path);
	error = namei(&nd);
	if (error != 0)
		goto out;
	NDFREE_PNBUF(&nd);
	vp = nd.ni_vp;
	error = vp->v_type == VREG ? VOP_GETATTR(vp, &va, td->td_ucred) : EINVAL;
	if (error == 0 && a->length > va.va_size)
		error = EINVAL;
	VOP_UNLOCK(vp);
	if (error != 0) {
		vrele(vp);
		goto out;
	}
	/* Nullfs views can name the same image with different upper vnodes.
	 * Keep the original vattr for md's ident, but reserve the underlying
	 * vnode identity, as sce_authinfo does when resolving backing trees. */
	lower = NULL;
	error = VOP_GETLOWVNODE(vp, &lower, FREAD);
	vrele(vp);
	if (error != 0 || lower == NULL) {
		if (lower != NULL)
			vrele(lower);
		if (error == 0)
			error = ENOENT;
		goto out;
	}
	vp = lower;
	e = NULL;
	sx_xlock(&sce_lvd_lock);
	/* Serialized with PR_METHOD_REMOVE: no slot may follow its marking pass. */
	if (!prison_isalive(td->td_ucred->cr_prison))
		error = ENXIO;
	for (u_int i = 0; error == 0 && i < SCE_LVD_UNITS; i++) {
		struct sce_lvd_entry *other = &sce_lvd_units[i];
		if (other->state == LVD_FREE) {
			if (e == NULL)
				e = other;
		} else if (!other->orphaned && other->backing == vp &&
		    (!other->readonly || a->flags == 0x14)) {
			error = EBUSY;
			break;
		}
	}
	if (error == 0 && e == NULL)
		error = ENOSPC;
	if (error == 0) {
		e->owner = td->td_ucred->cr_prison;
		prison_hold(e->owner);
		e->backing = vp;
		e->readonly = a->flags == 0x1c;
		e->state = LVD_ATTACHING;
	}
	sx_xunlock(&sce_lvd_lock);
	if (error != 0) {
		vrele(vp);
		goto out;
	}
	md->md_version = MDIOVERSION;
	md->md_type = MD_VNODE;
	md->md_file = path;
	md->md_options = MD_AUTOUNIT | (e->readonly ? MD_READONLY : 0);
	md->md_mediasize = (off_t)a->length;
	md->md_sectorsize = a->blocksize;
	error = sce_lvd_md(td, MDIOCATTACH, md);
	if (error == 0) {
		sx_xlock(&sce_lvd_lock);
		e->attached = true;
		e->unit = md->md_unit;
		sx_xunlock(&sce_lvd_lock);
		error = sce_lvd_slice(e->unit, a->length, a->blocksize, &va,
		    &e->md_provider);
	}
	if (error == 0)
		error = sce_lvd_node(e->unit);
	if (error == 0) {
		a->unit = e->unit;
		error = copyout(a, io->user_arg, sizeof(*a));
		io->delivered = error == 0;
	}
	if (error == 0) {
		sx_xlock(&sce_lvd_lock);
		e->state = LVD_LIVE;
		sx_xunlock(&sce_lvd_lock);
	} else {
		unit = e->unit;
		rollback = sce_lvd_cleanup(td, e, false);
		if (rollback != 0)
			sce_unsupported(td, "lvdctl", "unit %u rollback error %d; "
			    "retained for detach retry", unit, rollback);
	}
out:
	free(md, M_TEMP);
	return (error);
}

static int
sce_lvd_detach(struct thread *td, u_int unit)
{
	struct sce_lvd_entry *e;
	bool live = false;
	int error;

	e = NULL;
	error = ENOENT;
	sx_xlock(&sce_lvd_lock);
	for (u_int i = 0; i < SCE_LVD_UNITS; i++) {
		if (sce_lvd_units[i].state == LVD_FREE ||
		    !sce_lvd_units[i].attached || sce_lvd_units[i].unit != unit)
			continue;
		e = &sce_lvd_units[i];
		if (e->orphaned || e->owner != td->td_ucred->cr_prison)
			error = EPERM;
		else if (e->mounting != 0 ||
		    (e->state != LVD_LIVE && e->state != LVD_CLEANUP))
			error = EBUSY;
		else {
			live = e->state == LVD_LIVE;
			e->state = LVD_DETACHING;
			error = 0;
		}
		break;
	}
	sx_xunlock(&sce_lvd_lock);
	return (error == 0 ? sce_lvd_cleanup(td, e, live) : error);
}

static int
sce_lvd_ioctl(struct cdev *dev __unused, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td)
{
	struct pwd *pwd;
	struct sce_lvd_request *a;
	int error;

	if (!sce_lvd_orbis(td))
		return (EPERM);
	if (cmd != SCE_LVD_ATTACH && cmd != SCE_LVD_DETACH) {
		sce_unsupported(td, "lvdctl", "ioctl %#lx size %lu: "
		    "unsupported, ENOTTY", cmd, (u_long)IOCPARM_LEN(cmd));
		return (ENOTTY);
	}
	error = sce_lvd_admit(td, &pwd);
	if (error != 0)
		return (error);
	a = (void *)data;
	if (cmd == SCE_LVD_ATTACH)
		error = sce_lvd_attach(td, (void *)data);
	else
		error = sce_lvd_detach(td, a->unit);
	pwd_drop(pwd);
	return (error);
}

int
sce_lvd_user_ioctl(struct thread *td, int fd, void *user_arg)
{
	struct sce_lvd_io io;
	int error;

	error = copyin(user_arg, &io.arg, sizeof(io.arg));
	if (error != 0)
		return (error);
	io.user_arg = user_arg;
	io.delivered = false;
	/* Preserve kern_ioctl's descriptor and Capsicum command admission.
	 * A different device receiving this command sees the public prefix. */
	error = kern_ioctl(td, fd, SCE_LVD_ATTACH, (caddr_t)&io);
	if (error == 0 && !io.delivered)
		error = copyout(&io.arg, user_arg, sizeof(io.arg));
	return (error);
}

static int
sce_lvd_read(struct cdev *dev __unused, struct uio *uio, int flags __unused)
{
	if (!sce_lvd_orbis(uio->uio_td))
		return (EPERM);
	sce_unsupported(uio->uio_td, "lvdctl", "read: unsupported, ENODEV");
	return (ENODEV);
}

static int
sce_lvd_write(struct cdev *dev __unused, struct uio *uio, int flags __unused)
{
	if (!sce_lvd_orbis(uio->uio_td))
		return (EPERM);
	sce_unsupported(uio->uio_td, "lvdctl", "write: unsupported, ENOTTY");
	return (ENOTTY);
}

static struct cdevsw sce_lvd_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_lvdctl",
	.d_open = sce_lvd_open,
	.d_read = sce_lvd_read,
	.d_write = sce_lvd_write,
	.d_ioctl = sce_lvd_ioctl,
};
/* End of the handlers. */

static eventhandler_tag sce_lvd_root_tag;

static int
sce_lvd_init(void)
{
	struct nameidata nd;
	struct make_dev_args args;
	int error;

	if (curthread->td_ucred->cr_prison != &prison0)
		return (EPERM);
	if (sce_lvd_mdctl != NULL)
		return (0); /* A later mountroot event must not replace the reference. */
	NDINIT(&nd, LOOKUP, FOLLOW | LOCKLEAF, UIO_SYSSPACE, "/dev/mdctl");
	error = namei(&nd);
	if (error != 0)
		return (error);
	NDFREE_PNBUF(&nd);
	if (nd.ni_vp->v_type != VCHR) {
		vput(nd.ni_vp);
		return (ENXIO);
	}
	sce_lvd_mdctl = nd.ni_vp;
	VOP_UNLOCK(nd.ni_vp);
	make_dev_args_init(&args);
	args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
	args.mda_devsw = &sce_lvd_cdevsw;
	args.mda_uid = UID_ROOT;
	args.mda_gid = GID_WHEEL;
	args.mda_mode = 0600;
	error = make_dev_s(&args, &sce_lvd_dev, "lvdctl");
	if (error != 0) {
		vrele(sce_lvd_mdctl);
		sce_lvd_mdctl = NULL;
	}
	return (error);
}

static void
sce_lvd_mountroot(void *arg __unused)
{
	int error;

	error = sce_lvd_init();
	if (error != 0)
		printf("sce: lvdctl initialization failed: %d\n", error);
}

int
sce_lvd_load(void)
{
	osd_method_t methods[PR_MAXMETHOD] = {
		[PR_METHOD_REMOVE] = sce_lvd_prison_remove,
	};
	int error;

	/* GEOM DEV destruction needs taskqueue_thread while md detach sleeps. */
	sce_lvd_taskqueue = taskqueue_create("sce_lvd", M_WAITOK,
	    taskqueue_thread_enqueue, &sce_lvd_taskqueue);
	error = taskqueue_start_threads(&sce_lvd_taskqueue, 1, PWAIT, "sce lvd");
	if (error != 0) {
		taskqueue_free(sce_lvd_taskqueue);
		sce_lvd_taskqueue = NULL;
		return (error);
	}
	TIMEOUT_TASK_INIT(sce_lvd_taskqueue, &sce_lvd_prison_task, 0,
	    sce_lvd_prison_cleanup, NULL);
	sce_lvd_jail_slot = osd_jail_register(NULL, methods);
	/* The personality is preloaded at SI_SUB_EXEC, before any /dev exists.
	 * Complete trusted initialization at mountroot, before init executes.
	 * No lvdctl node is published if mdctl resolution fails. */
	sce_lvd_root_tag = EVENTHANDLER_REGISTER(mountroot,
	    sce_lvd_mountroot, NULL, EVENTHANDLER_PRI_ANY);
	/* No separate module: a refused personality load must register nothing. */
	error = sce_lvd_root_tag == NULL ? ENOMEM :
	    g_modevent(NULL, MOD_LOAD, &sce_lvd_class);
	if (error != 0) {
		if (sce_lvd_root_tag != NULL) {
			EVENTHANDLER_DEREGISTER(mountroot, sce_lvd_root_tag);
			sce_lvd_root_tag = NULL;
		}
		osd_jail_deregister(sce_lvd_jail_slot);
		sce_lvd_jail_slot = 0;
		taskqueue_free(sce_lvd_taskqueue);
		sce_lvd_taskqueue = NULL;
		return (error);
	}
	return (0);
}

void
sce_lvd_unload(void)
{
	int error;

	KASSERT(!sce_lvd_busy(), ("lvd unload with live units, descriptors or task"));
	osd_jail_deregister(sce_lvd_jail_slot);
	sce_lvd_jail_slot = 0;
	(void)taskqueue_cancel_timeout(sce_lvd_taskqueue, &sce_lvd_prison_task, NULL);
	taskqueue_drain_timeout(sce_lvd_taskqueue, &sce_lvd_prison_task);
	taskqueue_free(sce_lvd_taskqueue);
	sce_lvd_taskqueue = NULL;
	if (sce_lvd_root_tag != NULL) {
		EVENTHANDLER_DEREGISTER(mountroot, sce_lvd_root_tag);
		sce_lvd_root_tag = NULL;
	}
	if (sce_lvd_dev != NULL) {
		destroy_dev(sce_lvd_dev);
		sce_lvd_dev = NULL;
	}
	g_waitidle(curthread);
	/* Also drains a cold-load registration before a later device's rollback. */
	error = g_modevent(NULL, MOD_UNLOAD, &sce_lvd_class);
	if (error != 0)
		panic("lvd class unload after unit drain: %d", error);
	if (sce_lvd_mdctl != NULL) {
		vrele(sce_lvd_mdctl);
		sce_lvd_mdctl = NULL;
	}
}
