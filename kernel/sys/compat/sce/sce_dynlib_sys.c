/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * The dynlib system calls (chapter 04). Arguments and the structures filled
 * are those libkernel 11.00 uses (READ from its wrappers and callers; the
 * addresses are in docs/research/s04-*.md). S04 PROTOTYPE.
 *
 * The split this follows (READ, S04): the kernel maps, binds symbols and
 * relocates (599 at start-up, 594 for later modules, 596 for copy
 * relocations); libkernel's user-space part keeps its own module list from
 * 592 and 608, sets up all TLS (DTV, __tls_get_addr) and calls every
 * DT_INIT/DT_FINI as init(args, argp, module_start).
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/fcntl.h>
#include <sys/eventhandler.h>
#include <sys/jail.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mount.h>
#include <sys/mutex.h>
#include <sys/namei.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/sysent.h>
#include <sys/sysproto.h>
#include <sys/syslog.h>
#include <sys/vnode.h>
#include <sys/elf64.h>

#include <vm/vm.h>
#include <vm/vm_param.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <vm/vm_extern.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_xi.h>
#include <compat/orbis/orbis_proto.h>

/* The sole eager-set policy; ROOT documents the existing exec runtime path; app SDK PRXs remain
 * solely on the original userspace preload path. No caller/module-name exceptions. */
enum sce_eager_stage { ROOT, BOOT, EXEC_NEEDED };
static const struct {
 enum sce_eager_stage stage;
 const char *name, *path, *evidence;
} sce_eager[] = {
#define SCE_EAGER(stage, name, path, evidence) { stage, name, path, evidence },
#include "../../../../runtime/policies/dynlib-eager.def"
#undef SCE_EAGER
};

/* Policy is compiled from its sole source, as for the eager set above. */
enum sce_substitute_scope { SCE_SUBSTITUTE_TITLE };
static const struct sce_substitute_policy {
	const char *module, *file, *replacement;
	enum sce_substitute_scope scope;
	const char *evidence;
} sce_substitutes[] = {
#define SCE_SUBSTITUTE(module, file, replacement, scope, evidence) \
	{ module, file, replacement, SCE_SUBSTITUTE_ ## scope, evidence },
#include "../../../../runtime/policies/dynlib-substitute.def"
#undef SCE_SUBSTITUTE
};

static int
sce_substitute_policy(bool title, const char *path)
{
	const char *file;
	u_int i;

	file = strrchr(path, '/');
	file = file == NULL ? path : file + 1;
	for (i = 0; i < nitems(sce_substitutes); i++)
		if (title && sce_substitutes[i].scope == SCE_SUBSTITUTE_TITLE &&
		    strcmp(file, sce_substitutes[i].file) == 0)
			return ((int)i);
	return (-1);
}

enum sce_substitute_action { SCE_KEEP_IMAGE, SCE_USE_VMLIB, SCE_REFUSE_VMLIB };
static enum sce_substitute_action
sce_substitute_decide(bool title, const char *path, bool identity,
    bool replacement)
{
	if (sce_substitute_policy(title, path) < 0 || !identity)
		return (SCE_KEEP_IMAGE);
	return (replacement ? SCE_USE_VMLIB : SCE_REFUSE_VMLIB);
}

static struct vnode *sce_substitute_vnodes[nitems(sce_substitutes)];
static eventhandler_tag sce_substitute_root_tag;
static struct sx sce_substitute_lock;

/* Resolve in prison0 at each mountroot, including reroots. Drop the previous
 * root's references even if the new replacement is absent or invalid.
 * Loads take their own reference before dropping the cache lock, then recheck
 * identity under a text hold. Never acquire this lock with a vnode locked. */
static void
sce_substitute_mountroot(void *arg __unused)
{
	struct thread *td = curthread;
	struct nameidata nd;
	struct vnode *vp;
	u_int i;
	int error;

	KASSERT(td->td_ucred->cr_prison == &prison0,
	    ("dynlib substitute resolution outside prison0"));
	sx_xlock(&sce_substitute_lock);
	for (i = 0; i < nitems(sce_substitutes); i++) {
		if (sce_substitute_vnodes[i] != NULL) {
			vrele(sce_substitute_vnodes[i]);
			sce_substitute_vnodes[i] = NULL;
		}
		NDINIT(&nd, LOOKUP, FOLLOW | LOCKLEAF | LOCKSHARED,
		    UIO_SYSSPACE, sce_substitutes[i].replacement);
		error = namei(&nd);
		if (error == 0) {
			NDFREE_PNBUF(&nd);
			vp = nd.ni_vp;
			if (vp->v_type != VREG ||
			    (vp->v_mount->mnt_flag & MNT_NOEXEC) != 0)
				error = EACCES;
			else
				error = vn_open_vnode(vp, FREAD, td->td_ucred, td, NULL);
			if (error == 0) {
				error = VOP_SET_TEXT(vp);
				if (error == 0) {
					error = sce_dynlib_vnode_matches(td, vp,
					    sce_substitutes[i].module);
					VOP_UNSET_TEXT_CHECKED(vp);
				}
				if (error == 0) {
					vref(vp);
					sce_substitute_vnodes[i] = vp;
				}
				VOP_UNLOCK(vp);
				vn_close(vp, FREAD, td->td_ucred, td);
			} else
				vput(vp);
		}
		if (error != 0)
			log(LOG_ERR, "dynlib vmlib %s unavailable error %d\n",
			    sce_substitutes[i].module, error);
	}
	sx_xunlock(&sce_substitute_lock);
}

int
sce_dynlib_substitute_load(void)
{
	sx_init(&sce_substitute_lock, "sce dynlib substitute");
	sce_substitute_root_tag = EVENTHANDLER_REGISTER(mountroot,
	    sce_substitute_mountroot, NULL, EVENTHANDLER_PRI_ANY);
	if (sce_substitute_root_tag == NULL)
		sx_destroy(&sce_substitute_lock);
	return (sce_substitute_root_tag == NULL ? ENOMEM : 0);
}

void
sce_dynlib_substitute_unload(void)
{
	u_int i;

	if (sce_substitute_root_tag != NULL) {
		EVENTHANDLER_DEREGISTER(mountroot, sce_substitute_root_tag);
		sce_substitute_root_tag = NULL;
	}
	for (i = 0; i < nitems(sce_substitutes); i++) {
		if (sce_substitute_vnodes[i] != NULL) {
			vrele(sce_substitute_vnodes[i]);
			sce_substitute_vnodes[i] = NULL;
		}
	}
	sx_destroy(&sce_substitute_lock);
}

static int
sce_load_candidate(struct thread *td, struct sce_proc *sp, const char *path,
    bool title, enum sce_exec_role role, const char *provider,
    struct sce_obj **objp)
{
	struct nameidata nd;
	struct vnode *vp;
	enum sce_substitute_action action;
	bool vmlib = false;
	int error, policy;

	NDINIT(&nd, LOOKUP, FOLLOW | LOCKLEAF | LOCKSHARED, UIO_SYSSPACE, path);
	error = namei(&nd);
	if (error != 0)
		return (error);
	NDFREE_PNBUF(&nd);
	vp = nd.ni_vp;
	policy = sce_substitute_policy(title, path);
	/*
	 * The image becomes executable code, so the rules exec applies to a
	 * file hold here too (exec_check_permissions): a regular file, on a
	 * file system not mounted noexec. Checked before the open, so no
	 * device's open routine ever runs for a 594. Read permission is what
	 * vn_open_vnode() checks; like rtld's dlopen, no execute bit is
	 * required.
	 */
	if (vp->v_type != VREG || (vp->v_mount->mnt_flag & MNT_NOEXEC) != 0) {
		vput(vp);
		return (EACCES);
	}
	error = vn_open_vnode(vp, FREAD, td->td_ucred, td, NULL);
	if (error != 0) {
		vput(vp);
		return (error);
	}
	/*
	 * Match kern_exec's exec_check_permissions(): a vnode lock alone
	 * does not exclude writes through an existing shared mapping. Hold
	 * a text reference from before the first header read through the
	 * last segment/dynamic-table read. Our mappings are anonymous, so
	 * they need no vnode text reference after the copy completes.
	 */
	error = VOP_SET_TEXT(vp);
	if (error == 0) {
		/* DATA discovery must reject an unrelated original before deciding
		 * to substitute. Preserve its ENOENT without a vmlib refusal. */
		if (provider != NULL) {
			error = sce_dynlib_vnode_matches(td, vp, provider);
			if (error != 0)
				goto text_done;
		}
		if (policy >= 0) {
			error = sce_dynlib_vnode_matches(td, vp,
			    sce_substitutes[policy].module);
			/* ENOENT is a valid, different identity. Read/parse failures
			 * must not turn a possible substitution into a native load. */
			if (error != 0 && error != ENOENT)
				goto text_done;
		}
		action = sce_substitute_decide(title, path, policy >= 0 && error == 0,
		    true);
		error = 0;
		if (action != SCE_KEEP_IMAGE) {
			/* Never hold the requested vnode while locking the cached
			 * replacement, even if both paths happen to name one file. */
			VOP_UNSET_TEXT_CHECKED(vp);
			VOP_UNLOCK(vp);
			vn_close(vp, FREAD, td->td_ucred, td);
			sx_slock(&sce_substitute_lock);
			vp = sce_substitute_vnodes[policy];
			if (vp != NULL)
				vref(vp);
			sx_sunlock(&sce_substitute_lock);
			if (sce_substitute_decide(title, path, true,
			    vp != NULL) == SCE_REFUSE_VMLIB)
				goto refused;
			vn_lock(vp, LK_SHARED | LK_RETRY);
			if (vp->v_type != VREG ||
			    (vp->v_mount->mnt_flag & MNT_NOEXEC) != 0) {
				vput(vp);
				goto refused;
			}
			error = vn_open_vnode(vp, FREAD, td->td_ucred, td, NULL);
			if (error != 0) {
				vput(vp);
				goto refused;
			}
			error = VOP_SET_TEXT(vp);
			if (error != 0) {
				VOP_UNLOCK(vp);
				vn_close(vp, FREAD, td->td_ucred, td);
				goto refused;
			}
			error = sce_dynlib_vnode_matches(td, vp,
			    sce_substitutes[policy].module);
			if (error != 0)
				error = ENOEXEC;
			vmlib = true;
		}
		if (error == 0)
			error = sce_dynlib_load(td, sp, vp, path, role, objp);
text_done:
		VOP_UNSET_TEXT_CHECKED(vp);
	}
	VOP_UNLOCK(vp);
	vn_close(vp, FREAD, td->td_ucred, td);
	if (vmlib) {
		if (error != 0)
			goto report_refused;
		(*objp)->vmlib = true;
		log(LOG_WARNING, "dynlib vmlib %s pid %d comm %s\n",
		    sce_substitutes[policy].module, td->td_proc->p_pid,
		    td->td_proc->p_comm);
	}
	return (error);
refused:
	error = ENOEXEC;
report_refused:
	log(LOG_ERR, "dynlib vmlib %s refused pid %d comm %s error %d\n",
	    sce_substitutes[policy].module, td->td_proc->p_pid,
	    td->td_proc->p_comm, error);
	return (error);
}

int
sce_dynlib_load_path(struct thread *td, struct sce_proc *sp, const char *path,
    bool title, enum sce_exec_role role, struct sce_obj **objp)
{
 return (sce_load_candidate(td, sp, path, title, role, NULL, objp));
}

/* Kernel-selected library roots follow the same namespace as libkernel's
 * 585/602 branch. Explicit 594 paths still go straight to native namei.
 * word and title are snapshots taken before the aspace lock, or under the
 * sp->lock already held at exec. No load path may acquire sp->lock again. */
int
sce_dynlib_load_system(struct thread *td, struct sce_proc *sp, const char *word,
    const char *path, bool title, enum sce_exec_role role, struct sce_obj **objp)
{
	char resolved[MAXPATHLEN];
	int len;

	if (word[0] == '\0' || strncmp(path, "/system/", 8) != 0)
		return (sce_dynlib_load_path(td, sp, path, title, role, objp));
	len = snprintf(resolved, sizeof(resolved), "/%s/%s", word, path + 8);
	if (len < 0 || len >= (int)sizeof(resolved))
		return (ENAMETOOLONG);
	return (sce_dynlib_load_path(td, sp, resolved, title, role, objp));
}

static struct sce_obj *
sce_find_path(struct sce_proc *sp, const char *path)
{
	struct sce_obj *obj;

	TAILQ_FOREACH(obj, &sp->aspace->objs, link)
		if (!obj->unloaded && strcmp(obj->path, path) == 0)
			return (obj);
	return (NULL);
}

static struct sce_obj *
sce_find_module(struct sce_proc *sp, const char *name)
{
	struct sce_obj *obj;

	TAILQ_FOREACH(obj, &sp->aspace->objs, link)
		if (!obj->unloaded && strcmp(obj->module.name, name) == 0)
			return (obj);
	return (NULL);
}

/* DATA cannot hold a callable resolver: this path is for object/TLS targets,
 * with absolute function addresses excluded (S25). Try exact filename stems first,
 * then preview the declared aliases' bounded metadata without mapping them.
 * Filename and needed-module tables are never associated by ordinal. */
static int
sce_load_data_provider(struct thread *td, struct sce_proc *sp,
    struct sce_obj *obj, const char *name, const char *word, bool title)
{
 char common[64], priv[64];
 const char *dirs[] = { "", "sce_module/", common, priv };
 struct sce_obj *dep;
 const char *file, *slash;
 char *path, from[256], to[256];
 size_t stem, module_stem, dirlen;
 int i, d, pass, len, error = ENOENT, first_error = 0;
 snprintf(common, sizeof(common), "/%s/common/lib/", word[0] ? word : "system");
 snprintf(priv, sizeof(priv), "/%s/priv/lib/", word[0] ? word : "system");
 sce_dynlib_escape(from, sizeof(from), obj->module.name, SCE_DYNLIB_NAME_MAX);
 sce_dynlib_escape(to, sizeof(to), name, SCE_DYNLIB_NAME_MAX);
 log(LOG_WARNING, "sce: pid %d: dynlib: eager by data import: %s needs %s\n",
     td->td_proc->p_pid, from, to);
 slash = strrchr(obj->path, '/');
 dirlen = slash != NULL ? slash - obj->path + 1 : 0;
 path = malloc(MAXPATHLEN, M_TEMP, M_WAITOK);
 for (pass = 0; pass < 2; pass++) {
  for (i = 0; i < obj->nneeded_files; i++) {
   file = obj->needed_files[i];
   module_stem = strlen(file);
   if (module_stem >= 5 && strcmp(file + module_stem - 5, ".sprx") == 0) module_stem -= 5;
   else if (module_stem >= 4 && strcmp(file + module_stem - 4, ".prx") == 0) module_stem -= 4;
   bool exact = strlen(name) == module_stem && strncmp(file, name, module_stem) == 0;
   if (exact != (pass == 0)) continue;
   stem = strlen(file);
   if (stem >= 4 && strcmp(file + stem - 4, ".prx") == 0) stem -= 4;
   for (d = 0; d < (int)nitems(dirs); d++) {
    if (dirs[d][0] == '/' && file[stem] != '\0')
     len = snprintf(path, MAXPATHLEN, "%s%.*s.sprx", dirs[d], (int)stem, file);
    else
     len = snprintf(path, MAXPATHLEN, "%.*s%s%s", dirs[d][0] == '/' ? 0 :
         (int)dirlen, obj->path, dirs[d], file);
    if (len < 0 || len >= MAXPATHLEN) {
     if (first_error == 0) first_error = ENAMETOOLONG;
     continue;
    }
    dep = sce_find_path(sp, path);
    if (dep != NULL) continue;
    error = sce_load_candidate(td, sp, path, title, SCE_ROLE_MODULE, name, &dep);
    /* Runtime identity reuse can return an existing object under another
     * path. It cannot supply the missing library or advance discovery;
     * release that extra reference and keep the filename walk bounded. */
    if (error == 0 && strcmp(dep->path, path) != 0) {
     dep->refs--;
     error = ENOENT;
    }
    if (error == 0) goto out;
    /* A broken unrelated function-only candidate cannot decide whether
     * another declared filename provides this DATA identity. */
    if (error != ENOTDIR && error != ENOENT && first_error == 0)
     first_error = error;
   }
  }
 }
 error = first_error != 0 ? first_error : ENOENT;
out:
 free(path, M_TEMP);
 return (error);
}

/* Evidence-promoted libraries are eager only when actually declared by
 * the executable. Each row records this evidence-supported scope; no
 * process-name exception is used. The
 * mandatory BOOT set remains separate from optional dependency eligibility. */
static int
sce_load_eager_needed(struct thread *td, struct sce_proc *sp,
    struct sce_obj *obj, const char *word, bool title)
{
 struct sce_obj *dep;
 const char *file;
 size_t stem;
 u_int k;
 int i, error;
 if (!obj->is_exec) return (0);
 for (i = 0; i < obj->nneeded_files; i++) {
  file = obj->needed_files[i];
  stem = strlen(file);
  if (stem >= 5 && strcmp(file + stem - 5, ".sprx") == 0) stem -= 5;
  else if (stem >= 4 && strcmp(file + stem - 4, ".prx") == 0) stem -= 4;
  for (k = 0; k < nitems(sce_eager); k++) {
   if (sce_eager[k].stage != EXEC_NEEDED || strlen(sce_eager[k].name) != stem ||
       strncmp(file, sce_eager[k].name, stem) != 0 ||
       sce_find_module(sp, sce_eager[k].name) != NULL)
    continue;
   error = sce_dynlib_load_system(td, sp, word, sce_eager[k].path, title, SCE_ROLE_MODULE, &dep);
   if (error != 0) return (error);
   if (strcmp(dep->module.name, sce_eager[k].name) != 0) return (ENOEXEC);
  }
 }
 return (0);
}

/* DT_NEEDED is metadata, not a discovery request. Validate even unused
 * filenames, so hostile metadata never becomes an implicit path escape. */
static int
sce_load_graph(struct thread *td, struct sce_proc *sp, const char *word, bool title)
{
 struct sce_obj *obj;
 const char *file, *provider;
 int i, error;
 TAILQ_FOREACH(obj, &sp->aspace->objs, link) {
  if (obj->unloaded || obj->needed_done || !obj->pending)
   continue;
  for (i = 0; i < obj->nneeded_files; i++) {
   file = obj->needed_files[i];
   if (file[0] == '\0' || strchr(file, '/') != NULL ||
       strstr(file, "..") != NULL || strlen(file) >= SCE_DYNLIB_NAME_MAX) {
    sce_dynlib_refused(td, obj->path, "invalid lazy DT_NEEDED filename");
    return (ENOEXEC);
   }
  }
  error = sce_load_eager_needed(td, sp, obj, word, title);
  if (error != 0) return (error);
  while ((error = sce_dynlib_data_need(sp, obj, &provider)) == 0) {
   error = sce_load_data_provider(td, sp, obj, provider, word, title);
   /* Exhausted declared files: relocation reports the unresolved DATA
    * import and refuses it. Never turn missing DATA into a lazy slot. */
   if (error == ENOENT) break;
   if (error != 0) return (error);
  }
  if (error != ENOENT) return (error);
  obj->needed_done = true;
 }
 return (0);
}

static int
sce_load_bootstrap(struct thread *td, struct sce_proc *sp, const char *word, bool title)
{
 struct sce_obj *obj;
 u_int i;
 int error;
 for (i = 0; i < nitems(sce_eager); i++) {
  if (sce_eager[i].stage != BOOT ||
      sce_find_module(sp, sce_eager[i].name) != NULL)
   continue;
  error = sce_dynlib_load_system(td, sp, word, sce_eager[i].path, title,
      SCE_ROLE_MODULE, &obj);
  if (error != 0)
   return (error);
 }
 return (sce_load_graph(td, sp, word, title));
}

/* 599 dynlib_process_needed_and_relocate(void): the first thing libkernel's
 * entry does (READ 0x286d2). */
int
sys_dynlib_process_needed_and_relocate(struct thread *td,
    struct dynlib_process_needed_and_relocate_args *uap __unused)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_obj *exec;
	char word[SCE_SANDBOX_WORD_LEN + 1];
	bool title;
	int error;

	sx_slock(&sp->lock);
	memcpy(word, sp->sandbox_word, sizeof(word));
	title = sp->title;
	sx_sunlock(&sp->lock);

	error = sce_aspace_xlock(sp->aspace);
	if (error != 0)
		return (error);
	exec = sce_dynlib_find_handle(sp, SCE_DYNLIB_HANDLE_EXEC);
	if (sp->aspace->startup_done) {
		error = sp->aspace->startup_error;
		goto out;
	}
	error = exec == NULL ? ENOEXEC : sce_load_bootstrap(td, sp, word, title);
	if (error == 0)
		error = sce_dynlib_relocate_pending(td, sp);
	/*
	 * A failed 599 leaves what it loaded in place: the executable may
	 * already be bound into it, so taking it out would leave dangling GOT
	 * entries. Libkernel cannot start the process then. What stays
	 * unrelocated is never relocated or bound into by a later 594, and
	 * 594 refuses to hand out its handle.
	 */
	sce_dynlib_settle(sp);
	sp->aspace->startup_error = error;
	sp->aspace->startup_done = true;
out:
	sx_xunlock(&sp->aspace->lock);
	return (error);
}

/* 596 dynlib_do_copy_relocations(void): no R_X86_64_COPY is supported yet;
 * the relocation loop refuses images that carry one. */
int
sys_dynlib_do_copy_relocations(struct thread *td,
    struct dynlib_do_copy_relocations_args *uap __unused)
{
	td->td_retval[0] = 0;
	return (0);
}

/* 594 dynlib_load_prx(path, flags, int *handle, 0) */
int
sys_dynlib_load_prx(struct thread *td, struct dynlib_load_prx_args *uap)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_obj *obj, *last;
	char *path;
	char word[SCE_SANDBOX_WORD_LEN + 1];
	bool title;
	int error, handle;

	sx_slock(&sp->lock);
	memcpy(word, sp->sandbox_word, sizeof(word));
	title = sp->title;
	sx_sunlock(&sp->lock);

	path = malloc(MAXPATHLEN, M_TEMP, M_WAITOK);
	error = copyinstr(uap->path, path, MAXPATHLEN, NULL);
	if (error != 0)
		goto out;
	error = sce_aspace_xlock(sp->aspace);
	if (error != 0)
		goto out;
	/* No dynamic runtime in a static process. Refuse before the rollback
	 * boundary: its empty module list is not an exec rollback request. */
	if (sp->aspace->static_exec != NULL) {
		sx_xunlock(&sp->aspace->lock);
		error = ENOEXEC;
		goto out;
	}
	obj = sce_find_path(sp, path);
	if (obj != NULL && !obj->relocated) {
		error = ENOEXEC;	/* left unrelocated by a failed 599 */
	} else if (obj != NULL) {
		obj->refs++;
	} else {
		last = TAILQ_LAST(&sp->aspace->objs, sce_obj_list);
		error = sce_dynlib_load_path(td, sp, path, title, SCE_ROLE_MODULE, &obj);
		if (error == 0)
			error = sce_load_graph(td, sp, word, title);
		if (error == 0)
			error = sce_dynlib_relocate_pending(td, sp);
		if (error == 0)
			error = sce_dynlib_bind_pending(td, sp, NULL);
		/*
		 * Late publication pins every old slot before any write and
		 * cannot fail after its first store. On failure no older slot
		 * points into these new objects, so rollback is safe.
		 */
		if (error != 0)
			sce_dynlib_unload_after(td, sp, last);
		sce_dynlib_settle(sp);
	}
	handle = error == 0 ? obj->handle : -1;
	sx_xunlock(&sp->aspace->lock);
	if (error == 0) {
		sce_xi_dynlib_range(td, (uintptr_t)uap->handle, sizeof(handle), 0);
		error = copyout(&handle, uap->handle, sizeof(handle));
	}
out:
	free(path, M_TEMP);
	return (error);
}

/*
 * 595 dynlib_unload_prx(handle, flags, 0). The last reference retires the
 * handle: it is never handed out again (handles only grow), 591/592/608/649
 * and lookups by path or module name no longer see the object, and a later
 * 594 of the same file loads a fresh copy. Bound PLT slots reset before
 * retirement; live data references refuse last unload. Mappings remain
 * retained for in-flight calls (actual unmapping/quiescence is future work).
 */
int
sys_dynlib_unload_prx(struct thread *td, struct dynlib_unload_prx_args *uap)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_obj *obj;
	int error = 0;

	error = sce_aspace_xlock(sp->aspace);
	if (error != 0)
		return (error);
	obj = sce_dynlib_find_handle(sp, uap->handle);
	if (obj == NULL || obj->is_exec)
		error = ESRCH;
	else if (obj->is_libkernel && obj->refs == 1)
		error = EBUSY;
	else if (obj->refs > 1)
  obj->refs--;
 else {
  error = sce_dynlib_bind_pending(td, sp, obj);
  if (error == 0) {
   obj->refs = 0;
   obj->unloaded = true;
  }
 }
	sx_xunlock(&sp->aspace->lock);
	return (error);
}

/* 591 dynlib_dlsym(handle, name, void **addr). Console 11.00 accepts names
 * only; sce_dynlib_dlsym hashes the name to find the exported NID. */
int
sys_dynlib_dlsym(struct thread *td, struct dynlib_dlsym_args *uap)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_obj *obj;
	char name[SCE_DYNLIB_NAME_MAX];
	vm_offset_t addr;
	int error;

	error = copyinstr(uap->name, name, sizeof(name), NULL);
	if (error != 0)
		return (error);
	sx_slock(&sp->aspace->lock);
	obj = sce_dynlib_find_handle(sp, uap->handle);
	if (obj == NULL)
		error = ESRCH;
	else
		error = sce_dynlib_dlsym(obj, name, &addr);
	sx_sunlock(&sp->aspace->lock);
	if (error == 0)
		error = copyout(&addr, uap->addr, sizeof(addr));
	return (error);
}

/* 592 dynlib_get_list / 659 dynlib_get_list2 (handles, max, size_t *count),
 * in load order (= libkernel's DT_INIT order, READ 0x2afc0). */
static int
sce_get_list(struct thread *td, int *uhandles, size_t max, size_t *ucount)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_obj *obj;
	size_t n = 0;
	int error = 0, h;

	sx_slock(&sp->aspace->lock);
	TAILQ_FOREACH(obj, &sp->aspace->objs, link) {
		if (obj->unloaded)
			continue;
		if (n >= max) {
			error = ENOMEM;
			break;
		}
		h = obj->handle;
		error = copyout(&h, &uhandles[n], sizeof(h));
		if (error != 0)
			break;
		n++;
	}
	sx_sunlock(&sp->aspace->lock);
	if (error == 0)
		error = copyout(&n, ucount, sizeof(n));
	return (error);
}

int
sys_dynlib_get_list(struct thread *td, struct dynlib_get_list_args *uap)
{
	return (sce_get_list(td, uap->handles, uap->max, uap->count));
}

int
sys_dynlib_get_list2(struct thread *td, struct dynlib_get_list2_args *uap)
{
	return (sce_get_list(td, uap->handles, uap->max, uap->count));
}

/*
 * Console 11.00 reports the file name, including .sprx/.prx (or eboot.bin),
 * not DT_SCE_MODULE_INFO. See dynlib_list.expected and
 * m2_unresolved.app.expected. Keep module.name for dependency/symbol lookup.
 */
static const char *
sce_module_filename(const struct sce_obj *obj)
{
	const char *slash;

	slash = strrchr(obj->path, '/');
	return (slash != NULL ? slash + 1 : obj->path);
}

/*
 * 593 dynlib_get_info(handle, info), sceKernelGetModuleInfo. The 0x160-byte
 * copyout is MEASURED on 11.00. Size validation, zero size on success and
 * errno/validation order are ASSUMED to follow 608; m2-module-info.md.
 */
int
sys_dynlib_get_info(struct thread *td, struct dynlib_get_info_args *uap)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_module_info *info;
	struct sce_obj *obj;
	uint64_t usize;
	int error, i;

	error = copyin(uap->info, &usize, sizeof(usize));
	if (error != 0)
		return (error);
	if (usize != sizeof(*info))
		return (EINVAL);
	info = malloc(sizeof(*info), M_TEMP, M_WAITOK | M_ZERO);
	sx_slock(&sp->aspace->lock);
	obj = sce_dynlib_find_handle(sp, uap->handle);
	if (obj == NULL) {
		error = ESRCH;
	} else {
		strlcpy(info->name, sce_module_filename(obj), sizeof(info->name));
		for (i = 0; i < obj->nsegs; i++)
			info->segments[i] = obj->segs[i];
		info->segment_count = obj->nsegs;
		memcpy(info->fingerprint, obj->fingerprint,
		    sizeof(info->fingerprint));
	}
	sx_sunlock(&sp->aspace->lock);
	if (error == 0)
		error = copyout(info, uap->info, sizeof(*info));
	free(info, M_TEMP);
	return (error);
}

/* 608 dynlib_get_info_ex(handle, flags, info): flags 1 and 2 are passed by
 * libkernel (start-up, unwind); the prototype fills the same fields for
 * every flag (their difference is not established). */
int
sys_dynlib_get_info_ex(struct thread *td, struct dynlib_get_info_ex_args *uap)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_module_info_ex *info;
	struct sce_obj *obj;
	uint64_t usize;
	int error, i;

	error = copyin(uap->info, &usize, sizeof(usize));
	if (error != 0)
		return (error);
	if (usize != sizeof(*info))
		return (EINVAL);
	info = malloc(sizeof(*info), M_TEMP, M_WAITOK | M_ZERO);
	sx_slock(&sp->aspace->lock);
	obj = sce_dynlib_find_handle(sp, uap->handle);
	if (obj == NULL) {
		error = ESRCH;
	} else {
		/* Console 11.00 copies out size as zero (the buffer is M_ZERO). */
		strlcpy(info->name, sce_module_filename(obj), sizeof(info->name));
		info->handle = obj->handle;
		info->tls_index = obj->tls_index;
		info->tls_init_addr = obj->tls_init;
		info->tls_init_size = obj->tls_init_size;
		info->tls_size = obj->tls_size;
		info->tls_offset = obj->tls_offset;
		info->tls_align = obj->tls_align;
		info->init_proc = obj->init;
		info->fini_proc = obj->fini;
		info->eh_frame_hdr_addr = obj->eh_frame_hdr;
		info->eh_frame_addr = obj->eh_frame;
		info->eh_frame_hdr_size = obj->eh_frame_hdr_size;
		for (i = 0; i < obj->nsegs; i++)
			info->segments[i] = obj->segs[i];
		info->segment_count = obj->nsegs;
		info->ref_count = obj->refs;
	}
	sx_sunlock(&sp->aspace->lock);
	if (error == 0)
		error = copyout(info, uap->info, sizeof(*info));
	free(info, M_TEMP);
	return (error);
}

/* 649 dynlib_get_obj_member: MEASURED title 11.00, t3_dynlib_649_660.expected.
 * READ meanings and remaining absence/encoding assumptions:
 * docs/research/t3-dynlib-audit.md. */
int
sys_dynlib_get_obj_member(struct thread *td,
    struct dynlib_get_obj_member_args *uap)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_obj *obj;
	vm_offset_t v = 0;
	int error = 0;

	sx_slock(&sp->aspace->lock);
	obj = sce_dynlib_find_handle(sp, uap->handle);
	if (obj == NULL)
		error = ESRCH;
	else if (uap->index == SCE_OBJ_MEMBER_INIT)
		v = obj->init;
	else if (uap->index == SCE_OBJ_MEMBER_FINI)
		v = obj->fini;
	else if (uap->index == SCE_OBJ_MEMBER_EH_HDR)
		v = obj->eh_frame_hdr;
	else if (uap->index == SCE_OBJ_MEMBER_EH_FRAME)
		v = obj->eh_frame;
	else if (uap->index == SCE_OBJ_MEMBER_TLS_INIT)
		v = obj->tls_init;
	else if (uap->index == SCE_OBJ_MEMBER_MODPARAM)
		v = obj->is_exec ? 0 : obj->procparam;
	else if (uap->index >= 0 && uap->index <= SCE_OBJ_MEMBER_MEASURED_MAX)
		/* Indexes 0, 5, 6 and 9 are measured EINVAL: a retail answer,
		 * not an unsupported request, so nothing is logged. */
		error = EINVAL;
	else {
		sce_unsupported(td, "dynlib_get_obj_member", "index %d",
		    uap->index);
		error = EINVAL;
	}
	sx_sunlock(&sp->aspace->lock);
	if (error == 0)
		error = copyout(&v, uap->out, sizeof(v));
	return (error);
}

/* 660: both measured title inputs fail without any output. There is no
 * accepted size/layout in the record. Keep ENOSYS for unmeasured inputs;
 * do not invent a successful structure from 608's rejected size. */
int
sys_dynlib_get_info2(struct thread *td, struct dynlib_get_info2_args *uap)
{
	uint64_t size;
	int error;

	error = copyin(uap->info, &size, sizeof(size));
	if (error != 0)
		return (error);
	if (size == 0xa5a5a5a5a5a5a5a5ULL || size == 0x1a8)
		return (EINVAL);
	sce_unsupported(td, "dynlib_get_info2", "unmeasured size %#jx",
	    (uintmax_t)size);
	return (ENOSYS);
}

/* 598 dynlib_get_proc_param(void **param, size_t *size): the executable's
 * PT_SCE_PROCPARAM in user memory (READ 0x1a790, 0x1a920). */
int
sys_dynlib_get_proc_param(struct thread *td,
    struct dynlib_get_proc_param_args *uap)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_obj *obj;
	uint64_t param = 0, size = 0;
	int error;

	sx_slock(&sp->aspace->lock);
	obj = sp->aspace->static_exec;
	if (obj == NULL)
		obj = sce_dynlib_find_handle(sp, SCE_DYNLIB_HANDLE_EXEC);
	if (obj != NULL) {
		param = obj->procparam;
		size = obj->procparam_size;
	}
	sx_sunlock(&sp->aspace->lock);
	if (obj == NULL)
		return (ESRCH);
	error = copyout(&param, uap->param, sizeof(param));
	if (error == 0)
		error = copyout(&size, uap->size, sizeof(size));
	return (error);
}
