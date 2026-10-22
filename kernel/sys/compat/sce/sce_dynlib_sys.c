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
#include <sys/vnode.h>
#include <sys/elf64.h>

#include <vm/vm.h>
#include <vm/vm_param.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <vm/vm_extern.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>

/*
 * 11.00 common modules need priv libraries (NpCommon -> Dipsw). There are
 * no common/priv filename collisions in that firmware; append priv to keep
 * existing precedence. Console DT_NEEDED order remains unmeasured; see
 * docs/research/m2-priv-lib-path.md for the inventory and path-string evidence.
 */
static const char *const sce_module_dirs[] = {
	"",				/* the requesting object's directory */
	"sce_module/",			/* <object dir>/sce_module */
	"/system/common/lib/",
	"/system/priv/lib/",
};

int
sce_dynlib_load_path(struct thread *td, struct sce_proc *sp, const char *path,
    enum sce_exec_role role, struct sce_obj **objp)
{
	struct nameidata nd;
	struct vnode *vp;
	int error;

	NDINIT(&nd, LOOKUP, FOLLOW | LOCKLEAF | LOCKSHARED, UIO_SYSSPACE, path);
	error = namei(&nd);
	if (error != 0)
		return (error);
	NDFREE_PNBUF(&nd);
	vp = nd.ni_vp;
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
		error = sce_dynlib_load(td, sp, vp, path, role, objp);
		VOP_UNSET_TEXT_CHECKED(vp);
	}
	VOP_UNLOCK(vp);
	vn_close(vp, FREAD, td->td_ucred, td);
	return (error);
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

/* Discover one object's direct dependencies; the caller walks the table. */
static int
sce_load_needed(struct thread *td, struct sce_proc *sp, struct sce_obj *obj)
{
	struct sce_obj *dep;
	const char *file, *slash;
	char *path;
	size_t dirlen, stemlen, modlen;
	u_int d;
	int error, i, j, len;

	path = malloc(MAXPATHLEN, M_TEMP, M_WAITOK);
	slash = strrchr(obj->path, '/');
	dirlen = slash != NULL ? slash - obj->path + 1 : 0;
	error = 0;
	for (i = 0; i < obj->nneeded_files && error == 0; i++) {
		file = obj->needed_files[i];
		/*
		 * DT_NEEDED selects the file; DT_SCE_NEEDED_MODULE supplies
		 * ids for symbol lookup. These lists can have different lengths
		 * (ShellCore's NpSns has no separate needed-module entry).
		 * Preserve the filename's case on UFS; never derive it from an id.
		 */
		if (file[0] == '\0' || strchr(file, '/') != NULL ||
		    strstr(file, "..") != NULL) {
			sce_dynlib_refused(td, obj->path,
			    "an empty DT_NEEDED filename or one with / or ..");
			error = ENOEXEC;
			break;
		}
		stemlen = strlen(file);
		if (stemlen >= SCE_DYNLIB_NAME_MAX) {
			sce_dynlib_refused(td, file, "DT_NEEDED filename too long");
			error = ENAMETOOLONG;
			break;
		}
		/* Exec already chose the runtime variant, including libkernel_sys. */
		if ((strcmp(file, "libkernel.prx") == 0 ||
		    strcmp(file, "libkernel.sprx") == 0) &&
		    sce_find_module(sp, "libkernel") != NULL)
			continue;
		/* Only the system directories translate the .prx suffix to .sprx. */
		if (stemlen >= 4 && strcmp(file + stemlen - 4, ".prx") == 0)
			stemlen -= 4;
		modlen = stemlen;
		if (modlen >= 5 && strcmp(file + modlen - 5, ".sprx") == 0)
			modlen -= 5;
		error = ENOENT;
		for (d = 0; d < nitems(sce_module_dirs) && error == ENOENT; d++) {
			if (sce_module_dirs[d][0] == '/' && file[stemlen] != '\0')
				len = snprintf(path, MAXPATHLEN, "%s%.*s.sprx",
				    sce_module_dirs[d], (int)stemlen, file);
			else
				len = snprintf(path, MAXPATHLEN, "%.*s%s%s",
				    sce_module_dirs[d][0] == '/' ? 0 :
				    (int)dirlen, obj->path, sce_module_dirs[d],
				    file);
			if (len < 0 || len >= MAXPATHLEN) {
				sce_dynlib_refused(td, file, "DT_NEEDED search path too long");
				error = ENAMETOOLONG;
				break;
			}
			if (sce_find_path(sp, path) != NULL) {
				error = 0;
				break;
			}
			error = sce_dynlib_load_path(td, sp, path, SCE_ROLE_MODULE, &dep);
			/* A non-directory search component cannot contain this file. */
			if (error == ENOTDIR)
				error = ENOENT;
		}
		if (error == ENOENT) {
			/*
			 * A missing file cannot reveal an alias's module identity.
			 * Authorise only an exact module-name / filename-stem match;
			 * never associate the independent tables by ordinal.
			 */
			for (j = 0; j < obj->nneeded; j++)
				if (strncmp(obj->needed[j].name, file, modlen) == 0 &&
				    obj->needed[j].name[modlen] == '\0')
					obj->needed_skipped[j] = true;
			sce_dynlib_missing(td, obj->module.name, file);
			error = 0;
		} else if (error != 0)
			sce_unsupported(td, "dynlib", "%s needs %s: error %d",
			    obj->module.name, file, error);
	}
	free(path, M_TEMP);
	if (error == 0)
		obj->needed_done = true;
	return (error);
}

/* Newly appended objects are visited too; loaded cycles need no recursion. */
static int
sce_load_graph(struct thread *td, struct sce_proc *sp)
{
	struct sce_obj *obj;
	int error;

	TAILQ_FOREACH(obj, &sp->aspace->objs, link) {
		if (obj->unloaded || obj->needed_done || !obj->pending)
			continue;
		error = sce_load_needed(td, sp, obj);
		if (error != 0)
			return (error);
	}
	return (0);
}

/* 599 dynlib_process_needed_and_relocate(void): the first thing libkernel's
 * entry does (READ 0x286d2). */
int
sys_dynlib_process_needed_and_relocate(struct thread *td,
    struct dynlib_process_needed_and_relocate_args *uap __unused)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_obj *exec;
	int error;

	error = sce_aspace_xlock(sp->aspace);
	if (error != 0)
		return (error);
	exec = sce_dynlib_find_handle(sp, SCE_DYNLIB_HANDLE_EXEC);
	if (sp->aspace->startup_done) {
		error = sp->aspace->startup_error;
		goto out;
	}
	error = exec == NULL ? ENOEXEC : sce_load_graph(td, sp);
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
	int error, handle;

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
		error = sce_dynlib_load_path(td, sp, path, SCE_ROLE_MODULE, &obj);
		if (error == 0)
			error = sce_load_graph(td, sp);
		if (error == 0)
			error = sce_dynlib_relocate_pending(td, sp);
		/*
		 * All or nothing: what this call loaded goes again. Only its
		 * own objects were relocated, and only into each other or
		 * into settled objects, so no older GOT points into them.
		 */
		if (error != 0)
			sce_dynlib_unload_after(td, sp, last);
		sce_dynlib_settle(sp);
	}
	handle = error == 0 ? obj->handle : -1;
	sx_xunlock(&sp->aspace->lock);
	if (error == 0)
		error = copyout(&handle, uap->handle, sizeof(handle));
out:
	free(path, M_TEMP);
	return (error);
}

/*
 * 595 dynlib_unload_prx(handle, flags, 0). The last reference retires the
 * handle: it is never handed out again (handles only grow), 591/592/608/649
 * and lookups by path or module name no longer see the object, and a later
 * 594 of the same file loads a fresh copy. The mapping stays (M2: real
 * unmapping), so code already bound to it keeps working.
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
	else if (--obj->refs == 0)
		obj->unloaded = true;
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

/* 649 dynlib_get_obj_member(handle, index, void **out): 1 init, 2 fini,
 * 8 module parameters (READ); other indexes are not known. */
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
	else if (uap->index == SCE_OBJ_MEMBER_MODPARAM)
		v = obj->procparam;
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
