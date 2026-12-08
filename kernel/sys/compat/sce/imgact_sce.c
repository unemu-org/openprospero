/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * imgact_sce: the image activator for Sony executables (chapter 04).
 *
 * Recognises ELF64 x86-64 SCE executable types and marked static ET_EXEC.
 * Valid process parameters in the Sony jail select the latter class.
 * Both use the shared Sony mapper/start path. Static exec retains mapping
 * metadata separately from the empty dynamic module table.
 * imgact_elf cannot be used because it rejects any e_type other than
 * ET_EXEC and ET_DYN before it consults brands (S17).
 *
 * S04: what else exec does (load libkernel, relocate, set up TLS, call
 * initialisers) is decided in docs/research/s04-*.md; see sce_exec_finish.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/cpuset.h>
#include <sys/exec.h>
#include <sys/imgact.h>
#include <sys/imgact_elf.h>
#include <sys/jail.h>
#include <sys/kernel.h>
#include <sys/linker.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/module.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/syscallsubr.h>
#include <sys/resourcevar.h>
#include <sys/racct.h>
#include <sys/sysent.h>
#include <sys/syslog.h>
#include <sys/vnode.h>

#include <vm/vm.h>
#include <vm/vm_param.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <vm/vm_extern.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_xi_exec.h>
#include <compat/sce/sce_net.h>
#include <compat/sce/sce_budget.h>
#include <compat/sce/sce_dipsw.h>
#include <compat/sce/sce_metadbg.h>
#include <compat/sce/sce_av.h>
#include <compat/sce/sce_scanin.h>
#include <compat/sce/sce_npdrm.h>
#include <compat/sce/sce_icc.h>
#include <compat/sce/sce_devact.h>
#include <compat/sce/sce_rng.h>
#include <compat/sce/sce_audio.h>
#include <compat/sce/sce_sbl_srv.h>
#include <compat/sce/sce_pfsctl.h>
#include <compat/sce/sce_lvd.h>
#include <compat/sce/sce_tempdata.h>
#include <compat/sce/sce_hid.h>
#include <compat/sce/sce_mbus.h>
#include <compat/sce/sce_sshot.h>
#include <compat/sce/sce_hmd.h>
#include <compat/orbis/dev/gc/graphics.h>
#include <compat/orbis/dev/uvd/codec.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_image.h>
#include <compat/sce/sce_event.h>
#include <compat/sce/sce_cpuset.h>

struct sysentvec *sce_exec_sysvec;
struct sysentvec *sce_prospero_sysvec;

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

/*
 * The main stack of a Sony process: one fixed, fully reserved mapping of
 * SCE_MAIN_STACK_SIZE directly below the stack top, with a SCE_PAGE_SIZE guard
 * below it, and no growth (op-s98.14). Measured on the PS4 11.00
 * (tests/experiments/m2_s07_stack.expected, docs/research/s07-stack.md): the
 * main stack is one 2 MiB RW entry with flags 0 right below kern.usrstack,
 * a 16 KiB inaccessible entry below it, and RLIMIT_STACK 2 MiB.
 *
 * exec_map_stack() has mapped FreeBSD's grow-down reservation (maxssiz, the
 * top sgrowsiz of it as stack, the rest a stack gap with a 4 KiB guard),
 * placed the shared page and set vm_maxsaddr, vm_stacktop and vm_ssize. The
 * reservation is replaced here, before exec copies the strings and auxv to
 * the top of the stack: a growing stack can end on a 4 KiB step (its guard,
 * a limit that is not a 16 KiB multiple), and then a 16 KiB-widened munmap
 * or mprotect reaches the guard. A Sony image gets no MAP_ASLR_STACK, so the
 * stack top is sv_usrstack, which orbis_sysvec.c puts on a 16 KiB boundary.
 * Native processes never come here.
 */
/*
 * Charges and limits are FreeBSD's for a new mapping: RLIMIT_AS (RLIMIT_VMEM)
 * and RACCT_VMEM through kern_mmap_racct_check(), as vm_mmap does, and
 * RACCT_STACK for the whole stack, as vm_map_growstack does for growth. Both
 * entries go in with vm_map_insert() under the map lock, which refuses an
 * overlap instead of deleting it (a kern.maxssiz below 2 MiB + 16 KiB must
 * not let the stack erase an image segment). On failure what was inserted is
 * removed and the charges are set back; exec then fails with the error.
 */
static int
sce_fixed_stack(struct image_params *imgp)
{
	struct thread *td = curthread;
	struct proc *p = imgp->proc;
	struct vmspace *vm = p->p_vmspace;
	vm_map_t map = &vm->vm_map;
	struct sysentvec *sv = p->p_sysent;
	vm_offset_t top = vm->vm_stacktop, lo;
	vm_prot_t prot;
	int error, rv;

	if (top != sv->sv_usrstack || (top & SCE_PAGE_MASK) != 0 ||
	    top < SCE_MAIN_STACK_SIZE + SCE_PAGE_SIZE)
		return (ENOEXEC);
	lo = top - SCE_MAIN_STACK_SIZE;
	/* The protection exec_map_stack() gave the stack. */
	prot = sv->sv_shared_page_obj != NULL && imgp->stack_prot != 0 ?
	    imgp->stack_prot : sv->sv_stackprot;

	vm_map_lock(map);
	rv = vm_map_delete(map, (vm_offset_t)vm->vm_maxsaddr, top);
	if (rv != KERN_SUCCESS) {
		vm_map_unlock(map);
		return (vm_mmap_to_errno(rv));
	}
	error = kern_mmap_racct_check(td, map, SCE_MAIN_STACK_SIZE);
#ifdef RACCT
	if (error == 0 && racct_enable) {
		PROC_LOCK(p);
		if (racct_set(p, RACCT_STACK, SCE_MAIN_STACK_SIZE) != 0) {
			racct_set_force(p, RACCT_VMEM, map->size);
			error = ENOMEM;
		}
		PROC_UNLOCK(p);
	}
#endif
	if (error != 0) {
		vm_map_unlock(map);
		return (error);
	}
	rv = vm_map_insert(map, NULL, 0, lo - SCE_PAGE_SIZE, lo, VM_PROT_NONE,
	    VM_PROT_NONE, MAP_CREATE_GUARD);
	if (rv == KERN_SUCCESS) {
		rv = vm_map_insert(map, NULL, 0, lo, top, prot, VM_PROT_ALL, 0);
		if (rv != KERN_SUCCESS)
			(void)vm_map_delete(map, lo - SCE_PAGE_SIZE, lo);
	}
	if (rv != KERN_SUCCESS) {
#ifdef RACCT
		if (racct_enable) {
			PROC_LOCK(p);
			racct_set_force(p, RACCT_VMEM, map->size);
			racct_set_force(p, RACCT_STACK, 0);
			PROC_UNLOCK(p);
		}
#endif
		vm_map_unlock(map);
		return (vm_mmap_to_errno(rv));
	}
	vm->vm_maxsaddr = (caddr_t)lo;
	vm->vm_ssize = btoc(SCE_MAIN_STACK_SIZE);
	vm_map_unlock(map);
	return (0);
}

/*
 * The refusal of a Sony exec outside a jail: one kernel log line (about one a
 * second: ppsratecheck() is unsynchronized, so concurrent refusals may each
 * log; a loop of refused execs still cannot flood msgbuf) and the reason on
 * the caller's terminal, as the activator's other refusals do.
 */
static void
sce_exec_unjailed(struct thread *td, struct image_params *imgp)
{
	static struct timeval last;
	static int curpps;

	if (ppsratecheck(&last, &curpps, 1))
		log(LOG_WARNING, "sce: pid %d (%s): exec of a Sony image outside "
		    "a jail refused: %.96s\n", td->td_proc->p_pid,
		    td->td_proc->p_comm,
		    imgp->execpath != NULL ? imgp->execpath : "?");
	uprintf("imgact_sce: a Sony image runs only inside a jail\n");
}

static int
imgact_sce(struct image_params *imgp)
{
	const Elf64_Ehdr *hdr;
	Elf64_Ehdr ehdr;
	struct sce_image *image;
	uint32_t magic;
	uint8_t appinfo[SCE_APPINFO_SIZE];
	struct sysentvec *sv;
	struct sce_proc *sp;
	struct vnode *xvp = NULL;
	struct sce_xi_exec_selection selection;
	struct sce_budget *budget;
	char sandbox_word[SCE_SANDBOX_WORD_LEN + 1];
	struct sce_obj *obj, *libkernel = NULL;
	vm_offset_t entry;
	struct thread *td = curthread;
	Elf64_Auxargs *aa;
	bool sony_jail, prospero;
	int error;

	hdr = (const Elf64_Ehdr *)imgp->image_header;
	memcpy(&magic, imgp->image_header, sizeof(magic));
	/* Native ELF gets first refusal only after the Sony marker probe. */
	if (magic != SCE_SELF_MAGIC && (!IS_ELF(*hdr) ||
	    hdr->e_ident[EI_CLASS] != ELFCLASS64 ||
	    hdr->e_ident[EI_DATA] != ELFDATA2LSB ||
	    hdr->e_machine != EM_X86_64 ||
	    (hdr->e_type != ET_EXEC && hdr->e_type != ET_SCE_EXEC &&
	    hdr->e_type != ET_SCE_EXEC_ASLR)))
		return (-1);
	if (magic != SCE_SELF_MAGIC && hdr->e_type == ET_EXEC) {
		/* The jail name is administrator-selected, never image metadata.
		 * pr_mtx protects it against a concurrent jail rename. */
		prison_lock(td->td_ucred->cr_prison);
		sony_jail = jailed(td->td_ucred) &&
		    strcmp(td->td_ucred->cr_prison->pr_name, "sony") == 0;
		prison_unlock(td->td_ucred->cr_prison);
		error = sce_image_probe_exec(td, imgp->vp, hdr, sony_jail);
		if (error != 0)
			return (error);
	}
	/* kern_exec owns this reference, including all error-path releases. */
	KASSERT(imgp->textset, ("sce exec without a text reference"));
	image = malloc(sizeof(*image), M_TEMP, M_WAITOK);
	error = sce_image_open(td, imgp->vp, image);
	if (error != 0) {
		free(image, M_TEMP);
		uprintf("imgact_sce: the image cannot be loaded (error %d)\n", error);
		return (error);
	}
	ehdr = image->ehdr;
	prospero = image->prospero;
	error = sce_image_exec(image) ? 0 : ENOEXEC;
	free(image, M_TEMP);
	if (error != 0)
		return (error);
	hdr = &ehdr;

	/* A Sony image from here on: errors are errno values, not -1. */
	sv = prospero ? sce_prospero_sysvec : sce_exec_sysvec;
	if (sv == NULL) {
		uprintf("imgact_sce: no Sony personality loaded\n");
		return (ENOEXEC);
	}
	/*
	 * A Sony process runs only inside a jail (op-gf6.24,
	 * docs/research/m3-sony-jail.md): the jail is what limits its
	 * privileges (prison_priv_check, process visibility, sysctl writes
	 * only for CTLFLAG_PRISON). Refused before anything of the process
	 * changes, so the caller gets the error and keeps running.
	 */
	if (!jailed(td->td_ucred)) {
		sce_exec_unjailed(td, imgp);
		return (EPERM);
	}

	/*
	 * Another ABI may keep its own state in p_emuldata across exec and
	 * free it afterwards (the Linux ABI does so in linux_common_execve
	 * when the new image is not Linux). Sony state cannot share the field
	 * with it (sce_dynlib.h), so only a FreeBSD-ABI process (native or
	 * Sony) may exec a Sony image. Refused before anything changes.
	 */
	if (imgp->proc->p_sysent != sv &&
	    SV_PROC_ABI(imgp->proc) != SV_ABI_FREEBSD) {
		uprintf("imgact_sce: exec from a non-FreeBSD ABI is refused\n");
		return (ENOEXEC);
	}

	VOP_UNLOCK(imgp->vp);
	error = sce_xi_exec_select_image(imgp, &selection);
	if (error == 0 && prospero && selection.selected) {
		/* This skeleton admits native amd64 only; XI is Orbis-specific. */
		error = ENOEXEC;
	}
	xvp = selection.translator;
	if (error != 0) {
		if (xvp != NULL)
			vrele(xvp);
		vn_lock(imgp->vp, LK_SHARED | LK_RETRY);
		return (error);
	}
	/* Explicit budget and firmware launch identity survive the old sysvec
	 * hook. Fresh image/address-space state still follows ADR-013. */
	sce_sandbox_exec_word(imgp->proc, sandbox_word);
	sce_appinfo_exec_copy(imgp->proc, appinfo);
	budget = sce_budget_exec_hold(imgp->proc);
	error = exec_new_vmspace(imgp, sv);
	if (error != 0) {
		sce_budget_drop(budget);
		if (xvp != NULL)
			vrele(xvp);
		vn_lock(imgp->vp, LK_SHARED | LK_RETRY);
		return (error);
	}

	/*
	 * Start new process and address-space state. p_sysent is still the
	 * previous image's sysvec: a Sony image's state went with its
	 * sv_onexec_old; any other p_emuldata value is not ours and is
	 * replaced, never adopted (sce_proc_exec). Take the process lock
	 * before the aspace lock, both before the vnode lock (594 and 599 also
	 * take aspace before vnode). sce_dynlib_load_path() opens modules
	 * under the aspace lock.
	 */
	sp = sce_proc_exec(imgp->proc);
	/* The selected mode/flags cannot change after VM replacement. */
	sp->xi.start.xs_flags = selection.start_flags;
	sp->xi.selected = selection.selected;
	/* Capture the immutable birth projection before libkernel startup. */
	sce_clock_proc_init(imgp->proc, sp);
	sx_xlock(&sp->lock);
	sp->budget = budget; /* transfer the temporary exec reference */
	sp->budget_set = budget != NULL;
	memcpy(sp->sandbox_word, sandbox_word, sizeof(sp->sandbox_word));
	memcpy(sp->appinfo, appinfo, sizeof(sp->appinfo));
	sx_xlock(&sp->aspace->lock);
	vn_lock(imgp->vp, LK_SHARED | LK_RETRY);
	error = sce_dynlib_load(td, sp, imgp->vp,
	    imgp->execpath != NULL ? imgp->execpath : "", SCE_ROLE_EXEC, &obj);
	if (error != 0)
		uprintf("imgact_sce: the image cannot be loaded (error %d)\n",
		    error);
	if (error == 0 && (obj->entry < obj->text_start ||
	    obj->entry >= obj->text_end)) {
		uprintf("imgact_sce: entry 0x%jx is outside the text segment\n",
		    (uintmax_t)obj->entry);
		error = ENOEXEC;
	}
	/* Never hold the executable vnode across lookup of the second root. */
	VOP_UNLOCK(imgp->vp);
	/* Identity from the policy by the vnode's path (op-gf6.5). */
	if (error == 0) {
		sce_authinfo_exec(td, sp, imgp->vp);
		sce_dmem_profile(sp->aspace, sp->title);
	}
	/* Dynamic format, independent of the object's relocation lifecycle. */
	if (error == 0 && obj->dynlib != NULL) {
		/*
		 * Both variants identify as libkernel in DT_NEEDED. Select the
		 * exec root from the identity assigned above, before 599 runs.
		 * The system/title policy boundary is ASSUMED, not a measured
		 * Sony authinfo predicate (docs/research/t2-libkernel-sys.md).
		 * Never fall back: the title variant lacks system imports.
		 */
		error = sce_dynlib_load_system(td, sp, sp->sandbox_word,
		    sp->title ? SCE_LIBKERNEL_PATH : SCE_LIBKERNEL_SYS_PATH, sp->title,
		    SCE_ROLE_LIBKERNEL, &libkernel);
		if (error == 0 && (libkernel->entry < libkernel->text_start ||
		    libkernel->entry >= libkernel->text_end))
			error = ENOEXEC;
		if (error != 0)
			uprintf("imgact_sce: exec libkernel cannot be loaded "
			    "(error %d)\n", error);
	}
	if (error == 0)
		entry = libkernel != NULL ? libkernel->entry : obj->entry;
	else
		sce_dynlib_unload_after(td, sp, NULL);
	sx_xunlock(&sp->aspace->lock);
	sx_xunlock(&sp->lock);
	if (error == 0 && budget == NULL)
		sce_budget_default(td, sp);
	vn_lock(imgp->vp, LK_SHARED | LK_RETRY);
	/*
	 * exec_map_stack() places the stack and the shared page by
	 * p->p_sysent, so it has to be the Sony sysvec by now, as imgact_elf
	 * sets it before the same call (op-s98.14). Until then a Sony process
	 * got them where its parent's ABI puts them.
	 */
	if (error == 0) {
		imgp->proc->p_sysent = sv;
		error = exec_map_stack(imgp);
	}
	if (error == 0) {
		error = sce_fixed_stack(imgp);
		if (error != 0)
			uprintf("imgact_sce: the main stack cannot be mapped "
			    "(error %d)\n", error);
	}
	if (error == 0) {
		/* cpuset(2)'s output uses the newly mapped stack before exec
		 * copies arguments there. Only the dedicated jail root requires
		 * detachment; retain an administrator's named child and any
		 * explicit cpuset_setid assignment across exec. */
		VOP_UNLOCK(imgp->vp);
		error = sce_cpuset_exec(td,
		    imgp->proc->p_vmspace->vm_stacktop - sizeof(cpusetid_t));
		vn_lock(imgp->vp, LK_SHARED | LK_RETRY);
	}
	if (error == 0 && xvp != NULL) {
		VOP_UNLOCK(imgp->vp);
		error = sce_xi_exec_map(td, imgp, sp, xvp);
		vrele(xvp);
		xvp = NULL;
		vn_lock(imgp->vp, LK_SHARED | LK_RETRY);
		/* Format refusals already carry the mapper's precise reason. */
		if (error != 0 && error != ENOEXEC)
			uprintf("imgact_sce: translator: mapping failed (error %d)\n",
			    error);
	}
	if (error != 0) {
		/*
		 * The new table belongs to this image only. Depending on where
		 * the failure happened the process runs under its old sysvec,
		 * whose sv_onexit may not be ours (a native shell exec'ing a
		 * broken Sony image), or already under ours; free it here in
		 * both cases rather than leak it (sv_onexit then finds NULL).
		 */
		VOP_UNLOCK(imgp->vp);
		if (xvp != NULL)
			vrele(xvp);
		sx_xlock(&sp->aspace->lock);
		sce_dynlib_unload_after(td, sp, NULL);
		sx_xunlock(&sp->aspace->lock);
		sce_proc_free(imgp->proc);
		vn_lock(imgp->vp, LK_SHARED | LK_RETRY);
		return (error);
	}

	/*
	 * ELF auxiliary vector (written by the personality's
	 * sv_copyout_auxargs): AT_PAGESZ is the Sony page, 16 KiB (S07).
	 * AT_ENTRY remains the executable entry when RIP starts in libkernel.
	 */
	aa = malloc(sizeof(*aa), M_TEMP, M_WAITOK | M_ZERO);
	aa->execfd = -1;
	aa->phent = hdr->e_phentsize;
	aa->phnum = hdr->e_phnum;
	aa->pagesz = SCE_PAGE_SIZE;
	aa->entry = obj->entry;
	aa->base = libkernel != NULL ? libkernel->base : 0;
	imgp->auxargs = aa;

	sce_brandinfo.sysvec = sv;
	imgp->interpreted = 0;
	imgp->entry_addr = entry;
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

	if (sce_av_busy() || sce_scanin_busy() || sce_npdrm_busy() ||
	    sce_rng_busy() || sce_pfsctl_busy() || sce_sbl_srv_busy() ||
	    sce_lvd_busy() || sce_tempdata_busy() || sce_icc_busy() ||
	    sce_devact_busy() || sce_hid_busy() || sce_mbus_busy() ||
	    sce_sshot_busy() || sce_hmd_busy() || orbis_graphics_busy() || orbis_codec_busy())
		return (true);
	if (sce_exec_sysvec == NULL)
		return (false);
	sx_slock(&allproc_lock);
	FOREACH_PROC_IN_SYSTEM(p) {
		if (sce_is_sony_sysvec(p->p_sysent)) {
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
sce_modevent(module_t mod, int type, void *data __unused)
{
	static bool loaded;
	int error;

	switch (type) {
	case MOD_LOAD:
		/* exec_register appends. After boot, native ELF would consume
		 * marked ET_EXEC first, bypassing Sony preflight in the jail. */
		if ((module_file(mod)->flags & LINKER_FILE_MODULES) == 0) {
			printf("sce: orbis.ko requires boot preload before native ELF; "
			    "late loading refused\n");
			return (EOPNOTSUPP);
		}
		error = sce_fork_load();
		if (error != 0)
			return (error);
		error = exec_register(&sce_execsw);
		if (error != 0) {
			printf("sce: exec_register failed (%d)\n", error);
			sce_fork_unload();
			return (error);
		}
		error = sce_dynlib_substitute_load();
		if (error != 0) {
			exec_unregister(&sce_execsw);
			sce_fork_unload();
			return (error);
		}
		error = sce_dmem_load();
		if (error == 0) {
			error = sce_dipsw_load();
			if (error == 0) {
				error = sce_metadbg_load();
				if (error == 0) {
					error = sce_av_load();
					if (error == 0) {
						error = sce_scanin_load();
						if (error == 0) {
							error = sce_npdrm_load();
							if (error == 0) {
								error = sce_icc_load();
								if (error == 0) {
									error = sce_devact_load();
									if (error == 0) {
										error = sce_hid_load();
										if (error == 0) {
											error = sce_mbus_load();
											if (error != 0)
												sce_hid_unload();
										}
										if (error != 0)
											sce_devact_unload();
									}
									if (error != 0)
										sce_icc_unload();
								}
								if (error != 0)
									sce_npdrm_unload();
							}
							if (error != 0)
								sce_scanin_unload();
						}
						if (error != 0)
							sce_av_unload();
					}
					if (error != 0)
						sce_metadbg_unload();
				}
				if (error != 0)
					sce_dipsw_unload();
			}
			if (error != 0)
				sce_dmem_unload();
		}
		if (error == 0) {
			error = orbis_graphics_load();
			if (error == 0) {
				error = orbis_codec_load();
				if (error == 0) {
					error = sce_sshot_load();
					if (error == 0) {
						error = sce_hmd_load();
						if (error == 0) {
							error = sce_rng_load();
							if (error == 0) {
								error = sce_sbl_srv_load();
								if (error == 0) {
									error = sce_lvd_load();
									if (error == 0) {
										error = sce_pfsctl_load();
										if (error == 0) {
											error = sce_pfs_create_load();
											if (error == 0) {
												error = sce_audio_load();
												if (error == 0) {
													/* Last fallible load: cold GEOM
													 * registration is asynchronous. */
													error = sce_tempdata_load(mod);
													if (error != 0)
														sce_audio_unload();
												}
												if (error != 0)
													sce_pfs_create_unload();
											}
											if (error != 0)
												sce_pfsctl_unload();
										}
										if (error != 0)
											sce_lvd_unload();
									}
									if (error != 0)
										sce_sbl_srv_unload();
								}
								if (error != 0)
									sce_rng_unload();
							}
							if (error != 0)
								sce_hmd_unload();
						}
						if (error != 0)
							sce_sshot_unload();
					}
					if (error != 0)
						orbis_codec_unload();
				}
				if (error != 0)
					orbis_graphics_unload();
			}
			if (error != 0) {
				sce_mbus_unload();
				sce_hid_unload();
				sce_devact_unload();
				sce_icc_unload();
				sce_npdrm_unload();
				sce_scanin_unload();
				sce_av_unload();
				sce_metadbg_unload();
				sce_dipsw_unload();
				sce_dmem_unload();
			}
		}
		if (error != 0) {
			sce_dynlib_substitute_unload();
			exec_unregister(&sce_execsw);
			sce_fork_unload();
		} else
			loaded = true;
		return (error);
	case MOD_QUIESCE:
		return (sce_inuse() || sce_netif_busy() ? EBUSY : 0);
	case MOD_UNLOAD:
		/* module_register_init calls UNLOAD even after a failed LOAD. */
		if (!loaded)
			return (0);
		if (sce_inuse() || sce_netif_busy())
			return (EBUSY);
		error = sce_tempdata_unload(mod);
		if (error != 0)
			return (error);
		error = sce_event_unload();
		if (error != 0)
			goto restore_tempdata;
		error = exec_unregister(&sce_execsw);
		if (error != 0) {
			printf("sce: exec_unregister failed (%d)\n", error);
			goto restore_tempdata;
		} else {
			sce_dynlib_substitute_unload();
			sce_audio_unload();
			sce_pfs_create_unload();
			sce_fork_unload();
			sce_pfsctl_unload();
			sce_lvd_unload();
			sce_sbl_srv_unload();
			sce_rng_unload();
			sce_hmd_unload();
			sce_sshot_unload();
			orbis_codec_unload();
			orbis_graphics_unload();
			sce_mbus_unload();
			sce_hid_unload();
			sce_devact_unload();
			sce_icc_unload();
			sce_npdrm_unload();
			sce_scanin_unload();
			sce_av_unload();
			sce_metadbg_unload();
			sce_dipsw_unload();
			sce_dmem_unload();
			loaded = false;
		}
		return (error);
	restore_tempdata:
		/* The module remains loaded after a later unload veto. Restore
		 * the class through its native lifecycle before allowing opens. */
		if (sce_tempdata_load(mod) != 0)
			printf("sce: failed to restore TemporaryData GEOM class\n");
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
/* Preloaded module SYSINITs join the boot ordering. Native ELF registers
 * at SI_ORDER_ANY; ET_EXEC needs our marker probe before native branding.
 * A late kldload cannot reorder the append-only exec handler list. */
DECLARE_MODULE(sce, sce_mod, SI_SUB_EXEC, SI_ORDER_FIRST);
