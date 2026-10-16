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

/* Where a needed module is looked for (assumed for the prototype: the
 * console's search order for DT_NEEDED is not established). */
static const char *const sce_module_dirs[] = {
	"",				/* the executable's directory */
	"sce_module/",			/* <exec dir>/sce_module */
	"/system/common/lib/",
};

int
sce_dynlib_load_path(struct thread *td, struct sce_proc *sp, const char *path,
    bool is_exec, struct sce_obj **objp)
{
	struct nameidata nd;
	int error, flags;

	NDINIT(&nd, LOOKUP, FOLLOW, UIO_SYSSPACE, path);
	flags = FREAD;
	error = vn_open(&nd, &flags, 0, NULL);
	if (error != 0)
		return (error);
	NDFREE_PNBUF(&nd);
	error = sce_dynlib_load(td, sp, nd.ni_vp, path, is_exec, objp);
	VOP_UNLOCK(nd.ni_vp);
	vn_close(nd.ni_vp, FREAD, td->td_ucred, td);
	return (error);
}

static struct sce_obj *
sce_find_path(struct sce_proc *sp, const char *path)
{
	struct sce_obj *obj;

	TAILQ_FOREACH(obj, &sp->objs, link)
		if (strcmp(obj->path, path) == 0)
			return (obj);
	return (NULL);
}

static struct sce_obj *
sce_find_module(struct sce_proc *sp, const char *name)
{
	struct sce_obj *obj;

	TAILQ_FOREACH(obj, &sp->objs, link)
		if (strcmp(obj->module.name, name) == 0)
			return (obj);
	return (NULL);
}

/* Load what `obj` needs that is not loaded yet, depth first. */
static int
sce_load_needed(struct thread *td, struct sce_proc *sp, struct sce_obj *obj,
    int depth)
{
	struct sce_obj *dep;
	char *path, *slash;
	size_t dirlen;
	u_int d;
	int error, i;

	if (depth > 16)
		return (ELOOP);
	path = malloc(MAXPATHLEN, M_TEMP, M_WAITOK);
	slash = strrchr(obj->path, '/');
	dirlen = slash != NULL ? slash - obj->path + 1 : 0;
	error = 0;
	for (i = 0; i < obj->nneeded && error == 0; i++) {
		if (sce_find_module(sp, obj->needed[i].name) != NULL)
			continue;
		error = ENOENT;
		for (d = 0; d < nitems(sce_module_dirs) && error == ENOENT; d++) {
			if (sce_module_dirs[d][0] == '/')
				snprintf(path, MAXPATHLEN, "%s%s.sprx",
				    sce_module_dirs[d], obj->needed[i].name);
			else
				snprintf(path, MAXPATHLEN, "%.*s%s%s.prx",
				    (int)dirlen, obj->path, sce_module_dirs[d],
				    obj->needed[i].name);
			error = sce_dynlib_load_path(td, sp, path, false, &dep);
		}
		if (error == 0)
			error = sce_load_needed(td, sp, dep, depth + 1);
		else
			sce_unsupported(td, "dynlib", "%s needs %s: error %d",
			    obj->module.name, obj->needed[i].name, error);
	}
	free(path, M_TEMP);
	return (error);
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

	sx_xlock(&sp->lock);
	exec = sce_dynlib_find_handle(sp, SCE_DYNLIB_HANDLE_EXEC);
	error = exec == NULL ? ENOEXEC : sce_load_needed(td, sp, exec, 0);
	if (error == 0)
		error = sce_dynlib_relocate_pending(td, sp);
	sx_xunlock(&sp->lock);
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
	struct sce_obj *obj;
	char *path;
	int error, handle;

	path = malloc(MAXPATHLEN, M_TEMP, M_WAITOK);
	error = copyinstr(uap->path, path, MAXPATHLEN, NULL);
	if (error != 0)
		goto out;
	sx_xlock(&sp->lock);
	obj = sce_find_path(sp, path);
	if (obj != NULL) {
		obj->refs++;
	} else {
		error = sce_dynlib_load_path(td, sp, path, false, &obj);
		if (error == 0)
			error = sce_load_needed(td, sp, obj, 0);
		if (error == 0)
			error = sce_dynlib_relocate_pending(td, sp);
	}
	handle = error == 0 ? obj->handle : -1;
	sx_xunlock(&sp->lock);
	if (error == 0)
		error = copyout(&handle, uap->handle, sizeof(handle));
out:
	free(path, M_TEMP);
	return (error);
}

/* 595 dynlib_unload_prx(handle, flags, 0): reference count only in the
 * prototype; the mapping stays (unload is sized, not built). */
int
sys_dynlib_unload_prx(struct thread *td, struct dynlib_unload_prx_args *uap)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_obj *obj;
	int error = 0;

	sx_xlock(&sp->lock);
	obj = sce_dynlib_find_handle(sp, uap->handle);
	if (obj == NULL || obj->is_exec)
		error = ESRCH;
	else if (obj->refs > 1)
		obj->refs--;
	else
		sce_unsupported(td, "dynlib", "unload of %s", obj->module.name);
	sx_xunlock(&sp->lock);
	return (error);
}

/* 591 dynlib_dlsym(handle, name, void **addr). libkernel passes plain names
 * and, for module_start/module_stop, NID text (READ 0x2c04d); both are
 * accepted here (the NID form is assumed, console experiment E1). */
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
	sx_slock(&sp->lock);
	obj = sce_dynlib_find_handle(sp, uap->handle);
	if (obj == NULL)
		error = ESRCH;
	else
		error = sce_dynlib_dlsym(obj, name, &addr);
	sx_sunlock(&sp->lock);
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

	sx_slock(&sp->lock);
	TAILQ_FOREACH(obj, &sp->objs, link) {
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
	sx_sunlock(&sp->lock);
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
	sx_slock(&sp->lock);
	obj = sce_dynlib_find_handle(sp, uap->handle);
	if (obj == NULL) {
		error = ESRCH;
	} else {
		info->size = sizeof(*info);
		strlcpy(info->name, obj->module.name, sizeof(info->name));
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
	sx_sunlock(&sp->lock);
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

	sx_slock(&sp->lock);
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
	sx_sunlock(&sp->lock);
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

	sx_slock(&sp->lock);
	obj = sce_dynlib_find_handle(sp, SCE_DYNLIB_HANDLE_EXEC);
	if (obj != NULL) {
		param = obj->procparam;
		size = obj->procparam_size;
	}
	sx_sunlock(&sp->lock);
	if (obj == NULL)
		return (ESRCH);
	error = copyout(&param, uap->param, sizeof(param));
	if (error == 0)
		error = copyout(&size, uap->size, sizeof(size));
	return (error);
}
