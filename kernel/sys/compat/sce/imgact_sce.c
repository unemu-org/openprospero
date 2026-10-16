/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * imgact_sce: the image activator for Sony executables (chapter 04).
 *
 * F3 STUB. It recognises an ELF64 x86-64 image with e_type ET_SCE_EXEC or
 * ET_SCE_EXEC_ASLR and a PT_SCE_PROCPARAM header, maps its PT_LOAD segments
 * at their p_vaddr and starts it at e_entry with the personality's
 * sysentvec. No relocation, no dynlib, no libkernel, no auxv, no TLS: that
 * is the M2 loader (op-s98.1). imgact_elf cannot be used because it rejects
 * any e_type other than ET_EXEC and ET_DYN before it consults brands (S17).
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/exec.h>
#include <sys/imgact.h>
#include <sys/imgact_elf.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/module.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/sysent.h>
#include <sys/vnode.h>

#include <vm/vm.h>
#include <vm/vm_param.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <vm/vm_object.h>
#include <vm/vm_extern.h>

#include <compat/sce/sce.h>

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
	.compat_3_brand = NULL,
	.interp_path = NULL,
	.sysvec = NULL,			/* set at exec time */
	.interp_newpath = NULL,
	.flags = 0,
	.brand_note = NULL,
};

static bool
sce_is_exec(const Elf64_Ehdr *hdr)
{
	return (hdr->e_type == ET_SCE_EXEC || hdr->e_type == ET_SCE_EXEC_ASLR);
}

static int
sce_map_segment(struct image_params *imgp, vm_map_t map, const Elf64_Phdr *ph)
{
	vm_object_t object;
	vm_offset_t start, fend, mend;
	vm_prot_t prot;
	int rv;

	prot = 0;
	if ((ph->p_flags & PF_R) != 0)
		prot |= VM_PROT_READ;
	if ((ph->p_flags & PF_W) != 0)
		prot |= VM_PROT_WRITE;
	if ((ph->p_flags & PF_X) != 0)
		prot |= VM_PROT_EXECUTE;
	start = ph->p_vaddr;
	fend = round_page(start + ph->p_filesz);
	mend = round_page(start + ph->p_memsz);

	if (fend > start) {
		object = imgp->object;
		vm_object_reference(object);
		vm_map_lock(map);
		rv = vm_map_insert(map, object, ph->p_offset, start, fend,
		    prot, VM_PROT_ALL,
		    MAP_COPY_ON_WRITE | MAP_PREFAULT | MAP_VN_EXEC);
		vm_map_unlock(map);
		if (rv != KERN_SUCCESS) {
			vm_object_deallocate(object);
			return (vm_mmap_to_errno(rv));
		}
		VOP_SET_TEXT_CHECKED(imgp->vp);
	}
	if (mend > fend) {
		vm_map_lock(map);
		rv = vm_map_insert(map, NULL, 0, fend, mend, prot,
		    VM_PROT_ALL, 0);
		vm_map_unlock(map);
		if (rv != KERN_SUCCESS)
			return (vm_mmap_to_errno(rv));
	}
	return (0);
}

static int
imgact_sce(struct image_params *imgp)
{
	const Elf64_Ehdr *hdr;
	const Elf64_Phdr *phdr;
	struct sysentvec *sv;
	bool entry_ok, procparam;
	int error, i;

	hdr = (const Elf64_Ehdr *)imgp->image_header;
	if (!IS_ELF(*hdr) || hdr->e_ident[EI_CLASS] != ELFCLASS64 ||
	    hdr->e_ident[EI_DATA] != ELFDATA2LSB ||
	    hdr->e_machine != EM_X86_64 || !sce_is_exec(hdr))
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
	entry_ok = false;
	for (i = 0; i < hdr->e_phnum; i++)
		if (phdr[i].p_type == PT_LOAD &&
		    hdr->e_entry >= phdr[i].p_vaddr &&
		    hdr->e_entry - phdr[i].p_vaddr < phdr[i].p_memsz)
			entry_ok = true;
	if (!entry_ok) {
		uprintf("imgact_sce: entry 0x%jx is in no PT_LOAD\n",
		    (uintmax_t)hdr->e_entry);
		return (ENOEXEC);
	}
	sv = sce_exec_sysvec;
	if (sv == NULL) {
		uprintf("imgact_sce: no Sony personality loaded\n");
		return (ENOEXEC);
	}
	for (i = 0; i < hdr->e_phnum; i++) {
		if (phdr[i].p_type != PT_LOAD)
			continue;
		if (((phdr[i].p_offset | phdr[i].p_vaddr) & PAGE_MASK) != 0 ||
		    phdr[i].p_vaddr < sv->sv_minuser || phdr[i].p_vaddr == 0 ||
		    phdr[i].p_vaddr + phdr[i].p_memsz > sv->sv_maxuser ||
		    phdr[i].p_filesz > phdr[i].p_memsz ||
		    phdr[i].p_offset + phdr[i].p_filesz >
		    imgp->attr->va_size ||
		    (phdr[i].p_filesz != phdr[i].p_memsz &&
		    (phdr[i].p_filesz & PAGE_MASK) != 0)) {
			uprintf("imgact_sce: segment %d needs the M2 loader "
			    "(relocation or unaligned layout)\n", i);
			return (ENOEXEC);
		}
	}

	VOP_UNLOCK(imgp->vp);
	error = exec_new_vmspace(imgp, sv);
	vn_lock(imgp->vp, LK_SHARED | LK_RETRY);
	if (error != 0)
		return (error);

	for (i = 0; i < hdr->e_phnum; i++) {
		if (phdr[i].p_type != PT_LOAD || phdr[i].p_memsz == 0)
			continue;
		error = sce_map_segment(imgp, &imgp->proc->p_vmspace->vm_map,
		    &phdr[i]);
		if (error != 0)
			return (error);
	}

	error = exec_map_stack(imgp);
	if (error != 0)
		return (error);

	sce_brandinfo.sysvec = sv;
	imgp->interpreted = 0;
	imgp->entry_addr = hdr->e_entry;
	imgp->proc->p_sysent = sv;
	imgp->proc->p_elf_brandinfo = &sce_brandinfo;
	return (0);
}

static struct execsw sce_execsw = {
	.ex_imgact = imgact_sce,
	.ex_name = "SCE ELF64",
};
EXEC_SET(sce, sce_execsw);
