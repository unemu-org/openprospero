/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * TemporaryData: let the original userspace newfs format its private GEOM
 * provider without lowering the Sony jail's securelevel. op-1y2.22.1.
 * Evidence and scope: docs/research/s35-tempdata.md.
 */
#include "opt_capsicum.h"
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/capsicum.h>
#include <sys/conf.h>
#include <sys/fcntl.h>
#include <sys/file.h>
#include <sys/filedesc.h>
#include <sys/jail.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/module.h>
#include <sys/namei.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/sysproto.h>
#include <sys/ucred.h>
#include <sys/vnode.h>
#include <geom/geom.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_tempdata.h>

/* A native read-only mount requests no GEOM exclusive access. Guard the
 * backing disk's access method instead: every label, cdev and filesystem
 * consumer must traverse it. Only the admitted native open may acquire
 * access until its final close/destruction. No I/O method is replaced.
 * Fail closed on layouts other than our whole-disk LABEL -> DISK topology. */
struct sce_tempdata_guard {
	struct g_consumer *pin;
	g_access_t *access;
	struct thread *opening;
	bool orphaned;
};
static struct sce_tempdata_guard *sce_tempdata_guard;
/* g_modevent posts registration while cold. Only its init callback may
 * admit callers; all class state is protected by the topology lock. */
static bool sce_tempdata_ready;
/* A native process may inherit the file. Retain each registration device
 * until unload drains devfs's callbacks, including their return epilogues.
 * Admission uses topology; unload owns the list after closing admission.
 * Entries are reused across opens of the same cdev. */
struct sce_tempdata_device {
	LIST_ENTRY(sce_tempdata_device) link;
	struct cdev *dev;
};
static LIST_HEAD(, sce_tempdata_device) sce_tempdata_devices =
    LIST_HEAD_INITIALIZER(sce_tempdata_devices);

static void
sce_tempdata_class_init(struct g_class *mp __unused)
{

	g_topology_assert();
	sce_tempdata_ready = true;
}

static void
sce_tempdata_class_fini(struct g_class *mp __unused)
{

	g_topology_assert();
	sce_tempdata_ready = false;
}

static void
sce_tempdata_orphan(struct g_consumer *cp)
{
	struct sce_tempdata_guard *guard = cp->private;

	g_topology_assert();
	guard->orphaned = true;
	/* Keep the attachment until the file destructor releases the guard. */
}

static struct g_class sce_tempdata_class = {
	.name = "SCE_TEMPDATA",
	.version = G_VERSION,
	.init = sce_tempdata_class_init,
	.fini = sce_tempdata_class_fini,
	.orphan = sce_tempdata_orphan,
};

int
sce_tempdata_load(module_t mod)
{

	g_topology_assert_not();
	return (g_modevent(mod, MOD_LOAD, &sce_tempdata_class));
}

int
sce_tempdata_unload(module_t mod)
{
	struct sce_tempdata_device *device;
	int error;

	g_topology_lock();
	/* Include candidate pins sleeping in access_idle, before publication of
	 * sce_tempdata_guard. Never destroy a live pin on behalf of unload. */
	if (!sce_tempdata_ready || !LIST_EMPTY(&sce_tempdata_class.geom)) {
		g_topology_unlock();
		return (EBUSY);
	}
	/* Close admission before dropping topology for native class unload. */
	sce_tempdata_ready = false;
	g_topology_unlock();
	/* No live guard or new admission remains. Devfs, not the destructor,
	 * signals completion after returning from all module callback code.
	 * Never wait under topology: a destructor may still be using it. */
	while ((device = LIST_FIRST(&sce_tempdata_devices)) != NULL) {
		sce_tempdata_devfs_drain(device->dev);
		LIST_REMOVE(device, link);
		dev_rel(device->dev);
		free(device, M_TEMP);
	}
	error = g_modevent(mod, MOD_UNLOAD, &sce_tempdata_class);
	if (error != 0) {
		g_topology_lock();
		sce_tempdata_ready = true;
		g_topology_unlock();
	}
	return (error);
}

static int
sce_tempdata_access(struct g_provider *pp, int r, int w, int e)
{
	struct sce_tempdata_guard *guard = sce_tempdata_guard;

	g_topology_assert();
	KASSERT(guard != NULL && guard->pin->provider == pp,
	    ("scratch provider guard"));
	if ((r > 0 || w > 0 || e > 0) &&
	    (guard->orphaned || guard->opening != curthread))
		return (EBUSY);
	return (guard->access(pp, r, w, e));
}

/* g_access can sleep with G_GEOM_IN_ACCESS set. Never replace/restore a
 * method or inspect admission counts until an in-flight call has finished.
 * The attached consumer pins both the provider and its geom while sleeping. */
static void
sce_tempdata_access_idle(struct g_geom *gp)
{

	g_topology_assert();
	while ((gp->flags & G_GEOM_IN_ACCESS) != 0) {
		gp->flags |= G_GEOM_ACCESS_WAIT;
		g_topology_sleep(gp, 0);
	}
}

bool
sce_tempdata_busy(void)
{
	bool busy;

	g_topology_lock();
	busy = !LIST_EMPTY(&sce_tempdata_class.geom);
	g_topology_unlock();
	return (busy);
}

static int
sce_tempdata_write_acquire(struct cdev *dev, struct thread *td,
    struct sce_tempdata_guard **result)
{
	struct sce_tempdata_guard *guard;
	struct sce_tempdata_device *device, *candidate;
	struct g_provider *label, *disk;
	struct g_consumer *upstream;
	struct g_geom *gp;
	int error = EBUSY;

	guard = malloc(sizeof(*guard), M_TEMP, M_WAITOK | M_ZERO);
	candidate = malloc(sizeof(*candidate), M_TEMP, M_WAITOK | M_ZERO);
	g_topology_lock();
	if (!sce_tempdata_ready) {
		error = ENXIO;
		goto fail;
	}
	if (sce_tempdata_guard != NULL)
		goto fail;
	label = g_dev_getprovider(dev);
	if (label == NULL || strcmp(label->name, "label/da0x8") != 0 ||
	    strcmp(label->geom->class->name, "LABEL") != 0) {
		error = EPERM;
		goto fail;
	}
	upstream = LIST_FIRST(&label->geom->consumer);
	if (upstream == NULL || LIST_NEXT(upstream, consumer) != NULL ||
	    (disk = upstream->provider) == NULL ||
	    strcmp(disk->geom->class->name, "DISK") != 0 ||
	    LIST_FIRST(&disk->geom->provider) != disk ||
	    LIST_NEXT(disk, provider) != NULL) {
		error = EPERM;
		goto fail;
	}
	gp = g_new_geomf(&sce_tempdata_class, "scratch guard");
	guard->pin = g_new_consumer(gp);
	guard->pin->private = guard;
	error = g_attach(guard->pin, disk);
	if (error != 0) {
		g_destroy_consumer(guard->pin);
		g_destroy_geom(gp);
		goto fail;
	}
	sce_tempdata_access_idle(disk->geom);
	if (sce_tempdata_guard != NULL || guard->orphaned || disk->error != 0 ||
	    (disk->flags & (G_PF_ORPHAN | G_PF_WITHER)) != 0 ||
	    (disk->geom->flags & G_GEOM_WITHER) != 0 ||
	    disk->acr != 0 || disk->acw != 0 || disk->ace != 0) {
		g_detach(guard->pin);
		g_destroy_consumer(guard->pin);
		g_destroy_geom(gp);
		error = EBUSY;
		goto fail;
	}
	guard->access = disk->geom->access;
	guard->opening = td;
	LIST_FOREACH(device, &sce_tempdata_devices, link)
		if (device->dev == dev)
			break;
	if (device == NULL) {
		dev_ref(dev);
		candidate->dev = dev;
		LIST_INSERT_HEAD(&sce_tempdata_devices, candidate, link);
		candidate = NULL;
	}
	sce_tempdata_guard = guard;
	disk->geom->access = sce_tempdata_access;
	g_topology_unlock();
	free(candidate, M_TEMP);
	*result = guard;
	return (0);
fail:
	g_topology_unlock();
	free(candidate, M_TEMP);
	free(guard, M_TEMP);
	return (error);
}

/* Called after native final close, or after device I/O has been disabled.
 * The attachment also protects cleanup after provider/cdev destruction. */
static void
sce_tempdata_write_release(void *arg)
{
	struct sce_tempdata_guard *guard = arg;
	struct g_geom *gp;

	g_topology_lock();
	KASSERT(sce_tempdata_guard == guard, ("scratch writer guard"));
	gp = guard->pin->provider->geom;
	sce_tempdata_access_idle(gp);
	KASSERT(gp->access == sce_tempdata_access, ("scratch access method"));
	gp->access = guard->access;
	sce_tempdata_guard = NULL;
	gp = guard->pin->geom;
	g_detach(guard->pin);
	g_destroy_consumer(guard->pin);
	g_destroy_geom(gp);
	g_topology_unlock();
	free(guard, M_TEMP);
}

/* Resolve with the jail's credentials and pin the cdev before inspecting it.
 * The caller owns an unlocked vnode and a device thread reference on success. */
int
sce_tempdata_source(const char *path, struct vnode **vpp, struct cdev **devp,
    int *ref)
{
	struct nameidata nd;
	struct vnode *vp;
	struct cdev *dev;
	int error;

	NDINIT(&nd, LOOKUP, FOLLOW | LOCKLEAF, UIO_SYSSPACE, path);
	error = namei(&nd);
	if (error != 0)
		return (error);
	NDFREE_PNBUF(&nd);
	vp = nd.ni_vp;
	if (vp->v_type != VCHR) {
		vput(vp);
		return (EPERM);
	}
	if (devvn_refthread(vp, &dev, ref) == NULL) {
		vput(vp);
		return (ENXIO);
	}
	if (strcmp(devtoname(dev), "label/da0x8") != 0) {
		dev_relthread(dev, *ref);
		vput(vp);
		return (EPERM);
	}
	*vpp = vp;
	*devp = dev;
	VOP_UNLOCK(vp);
	return (0);
}

int
sce_tempdata_open(struct thread *td, void *args)
{
	static const char scratch[] = "/dev/da0x8.crypt";
	struct open_args *uap = args;
	struct sce_proc *sp;
	struct cdev *dev;
	struct sce_tempdata_guard *guard;
	struct pwd *pwd;
	struct vnode *vp;
	struct file *fp, *fpop;
	struct ucred *saved, *opencred;
	char path[sizeof(scratch)];
	bool system;
	int error, fd, flags, ref;

	/* Only the READ O_RDWR request may borrow authority. Copy once: a
	 * subsequent user-string change can only affect the native fallback. */
	if ((uap->flags & ~O_CLOEXEC) != O_RDWR ||
	    copyinstr(uap->path, path, sizeof(path), NULL) != 0 ||
	    strcmp(path, scratch) != 0)
		return (sys_open(td, uap));
	if (sce_exec_sysvec == NULL || td->td_proc->p_sysent != sce_exec_sysvec ||
	    !jailed(td->td_ucred) || td->td_ucred->cr_uid != 0 ||
	    IN_CAPABILITY_MODE(td))
		return (EPERM);
	sp = sce_proc_get(td->td_proc);
	sx_slock(&sp->lock);
	system = !sp->title;
	sx_sunlock(&sp->lock);
	if (!system)
		return (EPERM);
	pwd = pwd_hold(td);
	error = pwd->pwd_rdir == td->td_ucred->cr_prison->pr_root &&
	    pwd->pwd_jdir == pwd->pwd_rdir && pwd->pwd_adir == pwd->pwd_rdir &&
	    (pwd->pwd_rdir->v_vflag & VV_ROOT) != 0 ? 0 : EPERM;
	pwd_drop(pwd);
	if (error != 0)
		return (error);

	/* Jail lookup/permissions first. Never reopen a validated path with host
	 * credentials: jailed root can replace a devfs symlink concurrently. */
	error = sce_tempdata_source(path, &vp, &dev, &ref);
	if (error != 0)
		return (error);
	error = sce_tempdata_write_acquire(dev, td, &guard);
	if (error != 0) {
		dev_relthread(dev, ref);
		vrele(vp);
		return (error);
	}
	/* Allocate with the original credentials: the descriptor must not carry
	 * prison0 authority into later operations. Native devfs owns its ops. */
	error = falloc_noinstall(td, &fp);
	if (error != 0) {
		dev_relthread(dev, ref);
		vrele(vp);
		sce_tempdata_write_release(guard);
		return (error);
	}
	flags = FREAD | FWRITE | (uap->flags & O_CLOEXEC);
	fp->f_flag = flags & FMASK;
	saved = td->td_ucred;
	opencred = crdup(saved);
	prison_free(opencred->cr_prison);
	opencred->cr_prison = &prison0;
	prison_hold(&prison0);
	td->td_ucred = opencred;
	vn_lock(vp, LK_EXCLUSIVE | LK_RETRY);
	/* VOP_ACCESS/MAC still receive saved. Only g_dev_open's securelevel
	 * check sees prison0. The disk access guard excludes all other consumers,
	 * including native read-only mounts through separate cdevs. */
	error = vn_open_vnode(vp, flags, saved, td, fp);
	td->td_ucred = saved;
	crfree(opencred);
	g_topology_lock();
	guard->opening = NULL;
	g_topology_unlock();
	if (error != 0) {
		vput(vp);
		dev_relthread(dev, ref);
		fdrop(fp, td);
		sce_tempdata_write_release(guard);
		return (error);
	}
	KASSERT(fp->f_ops != &badfileops, ("scratch open without devfs ops"));
	fp->f_vnode = vp;
	VOP_UNLOCK(vp);
	/* Keep the device thread reference through registration: vnode unlock
	 * permits reclaim, and fp->f_data alone does not pin the cdev. */
	fpop = td->td_fpop;
	td->td_fpop = fp;
	error = devfs_set_cdevpriv(guard, sce_tempdata_write_release);
	td->td_fpop = fpop;
	dev_relthread(dev, ref);
	if (error != 0) {
		fdrop(fp, td);
		sce_tempdata_write_release(guard);
		return (error);
	}
	error = finstall(td, fp, &fd, flags, NULL);
	fdrop(fp, td);
	if (error == 0)
		td->td_retval[0] = fd;
	return (error);
}
