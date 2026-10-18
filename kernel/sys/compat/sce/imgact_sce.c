/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * imgact_sce: the image activator for Sony executables (chapter 04).
 *
 * Recognises an ELF64 x86-64 image with e_type ET_SCE_EXEC or
 * ET_SCE_EXEC_ASLR and a PT_SCE_PROCPARAM header, replaces the address
 * space, and loads the image through the in-kernel dynamic linker
 * (sce_dynlib.c), which becomes the process's object table (handle 0).
 * imgact_elf cannot be used because it rejects any e_type other than
 * ET_EXEC and ET_DYN before it consults brands (S17).
 *
 * S04: what else exec does (load libkernel, relocate, set up TLS, call
 * initialisers) is decided in docs/research/s04-*.md; see sce_exec_finish.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/exec.h>
#include <sys/imgact.h>
#include <sys/imgact_elf.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/module.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/sysent.h>
#include <sys/vnode.h>

#include <vm/vm.h>
#include <vm/vm_param.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <vm/vm_extern.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_event.h>

struct sysentvec *sce_exec_sysvec;

/*
 * Not registered in elf_brand_list: imgact_elf never sees these images.
 * It exists because the native ELF core dump code (elf64_coredump, used as
 * sv_coredump) reads p_elf_brandinfo->machine, so a Sony process can dump
 * core like any FreeBSD process (chapter 03).
 */
static Elf64_Brandinfo sce_brandinfo = {
	.brand = ELFOSABI_FREEBSD,
	.machine = EM_X86_64,
	.sysvec = NULL,			/* set at exec time */
};

static int
imgact_sce(struct image_params *imgp)
{
	const Elf64_Ehdr *hdr;
	const Elf64_Phdr *phdr;
	struct sysentvec *sv;
	struct sce_proc *sp;
	struct sce_obj *obj;
	struct thread *td = curthread;
	Elf64_Auxargs *aa;
	bool procparam;
	int error, i;

	hdr = (const Elf64_Ehdr *)imgp->image_header;
	if (!IS_ELF(*hdr) || hdr->e_ident[EI_CLASS] != ELFCLASS64 ||
	    hdr->e_ident[EI_DATA] != ELFDATA2LSB ||
	    hdr->e_machine != EM_X86_64 ||
	    (hdr->e_type != ET_SCE_EXEC && hdr->e_type != ET_SCE_EXEC_ASLR))
		return (-1);
	if (hdr->e_phentsize != sizeof(Elf64_Phdr) || hdr->e_phnum == 0 ||
	    hdr->e_phoff > PAGE_SIZE ||
	    hdr->e_phnum * sizeof(Elf64_Phdr) > PAGE_SIZE - hdr->e_phoff)
		return (-1);
	phdr = (const Elf64_Phdr *)(imgp->image_header + hdr->e_phoff);
	procparam = false;
	for (i = 0; i < hdr->e_phnum; i++)
		if (phdr[i].p_type == PT_SCE_PROCPARAM)
			procparam = true;
	if (!procparam)
		return (-1);

	/* A Sony image from here on: errors are errno values, not -1. */
	sv = sce_exec_sysvec;
	if (sv == NULL) {
		uprintf("imgact_sce: no Sony personality loaded\n");
		return (ENOEXEC);
	}

	VOP_UNLOCK(imgp->vp);
	error = exec_new_vmspace(imgp, sv);
	if (error != 0) {
		vn_lock(imgp->vp, LK_SHARED | LK_RETRY);
		return (error);
	}

	/*
	 * The old image's table went with sv_onexec_old; start a new one.
	 * Its lock is taken before the vnode lock, the order 594 and 599 use
	 * (sce_dynlib_load_path() opens modules under it).
	 */
	sp = sce_proc_get(imgp->proc);
	sx_xlock(&sp->lock);
	vn_lock(imgp->vp, LK_SHARED | LK_RETRY);
	error = sce_dynlib_load(td, sp, imgp->vp,
	    imgp->execpath != NULL ? imgp->execpath : "", true, &obj);
	if (error != 0)
		uprintf("imgact_sce: the image cannot be loaded (error %d)\n",
		    error);
	if (error == 0 && (obj->entry < obj->text_start ||
	    obj->entry >= obj->text_end)) {
		uprintf("imgact_sce: entry 0x%jx is outside the text segment\n",
		    (uintmax_t)obj->entry);
		error = ENOEXEC;
	}
	sx_xunlock(&sp->lock);
	if (error == 0)
		error = exec_map_stack(imgp);
	if (error != 0) {
		/*
		 * The new table belongs to this image only. The process still
		 * runs under its old sysvec, whose sv_onexit may not be ours
		 * (a native shell exec'ing a broken Sony image), so free it
		 * here rather than leak it.
		 */
		sce_proc_free(imgp->proc);
		return (error);
	}

	/*
	 * ELF auxiliary vector (written by the personality's
	 * sv_copyout_auxargs): AT_PAGESZ is the Sony page, 16 KiB (S07).
	 * AT_BASE stays 0 until libkernel is loaded at exec (M2, op-s98.1).
	 */
	aa = malloc(sizeof(*aa), M_TEMP, M_WAITOK | M_ZERO);
	aa->execfd = -1;
	aa->phent = hdr->e_phentsize;
	aa->phnum = hdr->e_phnum;
	aa->pagesz = SCE_PAGE_SIZE;
	aa->entry = obj->entry;
	imgp->auxargs = aa;

	sce_brandinfo.sysvec = sv;
	imgp->interpreted = 0;
	imgp->entry_addr = obj->entry;
	imgp->proc->p_sysent = sv;
	imgp->proc->p_elf_brandinfo = &sce_brandinfo;
	return (0);
}

static struct execsw sce_execsw = {
	.ex_imgact = imgact_sce,
	.ex_name = "SCE ELF64",
};

/* Whether a process (zombies included) still runs with the Sony sysvec. */
static bool
sce_inuse(void)
{
	struct proc *p;
	bool busy = false;

	if (sce_exec_sysvec == NULL)
		return (false);
	sx_slock(&allproc_lock);
	FOREACH_PROC_IN_SYSTEM(p) {
		if (p->p_sysent == sce_exec_sysvec) {
			busy = true;
			break;
		}
	}
	sx_sunlock(&allproc_lock);
	return (busy);
}

/*
 * EXEC_SET's handler, plus what makes unloading safe: no Sony process may
 * outlive the code its sysvec, syscalls and knotes point into (the static
 * sysent entries are not reference counted), and the kqueue slot must be
 * free of knotes (sce_event.c).
 */
static int
sce_modevent(module_t mod __unused, int type, void *data __unused)
{
	int error;

	switch (type) {
	case MOD_LOAD:
		error = exec_register(&sce_execsw);
		if (error != 0)
			printf("sce: exec_register failed (%d)\n", error);
		return (error);
	case MOD_QUIESCE:
		return (sce_inuse() ? EBUSY : 0);
	case MOD_UNLOAD:
		if (sce_inuse())
			return (EBUSY);
		error = sce_event_unload();
		if (error != 0)
			return (error);
		error = exec_unregister(&sce_execsw);
		if (error != 0)
			printf("sce: exec_unregister failed (%d)\n", error);
		return (error);
	default:
		return (EOPNOTSUPP);
	}
}

static moduledata_t sce_mod = {
	"sce",
	sce_modevent,
	NULL
};
DECLARE_MODULE(sce, sce_mod, SI_SUB_EXEC, SI_ORDER_ANY);
