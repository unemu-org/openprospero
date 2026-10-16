/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis (PS4) personality: sysentvec, image activator and the handler for
 * unknown system calls.  S17 prototype; see docs/research/s17-*.md.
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
#include <sys/sdt.h>
#include <sys/syscall.h>
#include <sys/sysent.h>
#include <sys/sysproto.h>
#include <sys/syslog.h>
#include <sys/vnode.h>

#include <vm/vm.h>
#include <vm/vm_param.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <vm/vm_object.h>
#include <vm/vm_extern.h>

#include <machine/frame.h>
#include <machine/md_var.h>

#include <compat/orbis/orbis_proto.h>
#include <compat/orbis/orbis_syscall.h>

#define	ET_SCE_EXEC_ASLR	0xfe10
#define	PT_SCE_PROCPARAM	0x61000001

/* At most this many "unknown syscall" lines per second (chapter 10). */
#define	ORBIS_NOSYS_PPS		10

extern struct sysent orbis_sysent[];
extern const char *orbis_syscallnames[];
extern struct sysentvec elf64_freebsd_sysvec_la48;
extern struct sysentvec elf64_freebsd_sysvec_la57;
extern int la57;

SDT_PROVIDER_DEFINE(orbis);
/* orbis:::nosys(int code, uint64_t rip-after-syscall) */
SDT_PROBE_DEFINE2(orbis, , , nosys, "int", "uint64_t");

static struct sysentvec orbis_sysvec;

/*
 * Unknown or unimplemented system call: ENOSYS (never SIGSYS, never a fake
 * success) plus one rate-limited kernel log line and an SDT probe.
 */
static int
orbis_nosys(struct thread *td, void *args __unused)
{
	static struct timeval last;
	static int curpps;
	struct proc *p;
	int code;
	uint64_t rip;

	p = td->td_proc;
	code = td->td_sa.original_code;
	rip = td->td_frame->tf_rip;

	SDT_PROBE2(orbis, , , nosys, code, rip);
	if (ppsratecheck(&last, &curpps, ORBIS_NOSYS_PPS))
		log(LOG_WARNING,
		    "orbis: pid %d (%s): unknown syscall %d, rip 0x%jx\n",
		    p->p_pid, p->p_comm, code, (uintmax_t)rip);
	return (ENOSYS);
}

static struct sysent orbis_nosys_sysent = {
	.sy_narg = 0,
	.sy_call = orbis_nosys,
	.sy_auevent = AUE_NULL,
	.sy_flags = 0,
	.sy_thrcnt = SY_THR_STATIC,
};

/* Native argument fetch; numbers beyond the table go to orbis_nosys(). */
static int
orbis_fetch_syscall_args(struct thread *td)
{
	int error;

	error = cpu_fetch_syscall_args(td);
	if (error == 0 && td->td_sa.callp == &nosys_sysent)
		td->td_sa.callp = &orbis_nosys_sysent;
	return (error);
}

/* Spike-only test system call (syscalls.master, number 700). */
int
sys_orbis_test(struct thread *td, struct orbis_test_args *uap)
{
	char buf[64];
	int error;

	if (uap->a < 0)
		return (EINVAL);
	error = copyinstr(uap->s, buf, sizeof(buf), NULL);
	if (error != 0)
		return (error);
	td->td_retval[0] = uap->a + uap->c;
	return (0);
}

/*
 * Minimal image activator: ELF64 x86-64 with e_type ET_SCE_EXEC_ASLR and a
 * PT_SCE_PROCPARAM header.  Maps page-aligned PT_LOAD segments at their
 * p_vaddr and starts at e_entry; no relocation, no dynamic linking, no auxv.
 * The real loader is imgact_sce (chapter 04); this exists only so that a
 * process gets orbis_sysvec.  imgact_elf cannot be reused: it rejects any
 * e_type other than ET_EXEC and ET_DYN before consulting brands.
 */
static int
orbis_imgact(struct image_params *imgp)
{
	const Elf64_Ehdr *hdr;
	const Elf64_Phdr *phdr;
	struct vmspace *vmspace;
	vm_map_t map;
	vm_object_t object;
	vm_offset_t start, fend, mend;
	vm_prot_t prot;
	bool procparam;
	int error, i;

	hdr = (const Elf64_Ehdr *)imgp->image_header;
	if (!IS_ELF(*hdr) || hdr->e_ident[EI_CLASS] != ELFCLASS64 ||
	    hdr->e_ident[EI_DATA] != ELFDATA2LSB ||
	    hdr->e_machine != EM_X86_64 || hdr->e_type != ET_SCE_EXEC_ASLR)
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

	/* From here on it is ours: errors are errno values, not -1. */
	for (i = 0; i < hdr->e_phnum; i++) {
		if (phdr[i].p_type != PT_LOAD)
			continue;
		if (((phdr[i].p_offset | phdr[i].p_vaddr) & PAGE_MASK) != 0 ||
		    phdr[i].p_vaddr < orbis_sysvec.sv_minuser ||
		    phdr[i].p_vaddr + phdr[i].p_memsz >
		    orbis_sysvec.sv_maxuser ||
		    phdr[i].p_filesz > phdr[i].p_memsz ||
		    phdr[i].p_offset + phdr[i].p_filesz >
		    imgp->attr->va_size)
			return (ENOEXEC);
	}

	VOP_UNLOCK(imgp->vp);
	error = exec_new_vmspace(imgp, &orbis_sysvec);
	vn_lock(imgp->vp, LK_SHARED | LK_RETRY);
	if (error != 0)
		return (error);

	vmspace = imgp->proc->p_vmspace;
	map = &vmspace->vm_map;
	object = imgp->object;
	for (i = 0; i < hdr->e_phnum; i++) {
		if (phdr[i].p_type != PT_LOAD || phdr[i].p_memsz == 0)
			continue;
		prot = 0;
		if (phdr[i].p_flags & PF_R)
			prot |= VM_PROT_READ;
		if (phdr[i].p_flags & PF_W)
			prot |= VM_PROT_WRITE;
		if (phdr[i].p_flags & PF_X)
			prot |= VM_PROT_EXECUTE;
		start = phdr[i].p_vaddr;
		fend = round_page(start + phdr[i].p_filesz);
		mend = round_page(start + phdr[i].p_memsz);
		/* A partial last file page would leak file bytes into bss. */
		if (phdr[i].p_filesz != phdr[i].p_memsz &&
		    (phdr[i].p_filesz & PAGE_MASK) != 0)
			return (ENOEXEC);
		if (fend > start) {
			vm_object_reference(object);
			vm_map_lock(map);
			error = vm_map_insert(map, object, phdr[i].p_offset,
			    start, fend, prot, VM_PROT_ALL,
			    MAP_COPY_ON_WRITE | MAP_PREFAULT | MAP_VN_EXEC);
			vm_map_unlock(map);
			if (error != KERN_SUCCESS) {
				vm_object_deallocate(object);
				return (ENOMEM);
			}
			VOP_SET_TEXT_CHECKED(imgp->vp);
		}
		if (mend > fend) {
			vm_map_lock(map);
			error = vm_map_insert(map, NULL, 0, fend, mend, prot,
			    VM_PROT_ALL, 0);
			vm_map_unlock(map);
			if (error != KERN_SUCCESS)
				return (ENOMEM);
		}
	}

	error = exec_map_stack(imgp);
	if (error != 0)
		return (error);

	imgp->interpreted = 0;
	imgp->entry_addr = hdr->e_entry;
	imgp->proc->p_sysent = &orbis_sysvec;
	return (0);
}

static struct execsw orbis_execsw = {
	.ex_imgact = orbis_imgact,
	.ex_name = "Orbis ELF64",
};

static void
orbis_sysvec_init(void *arg __unused)
{
	int i;

	/*
	 * Start from the native amd64 ELF64 sysentvec (stack layout, signal
	 * trampoline, shared page) and replace only what the personality owns.
	 */
	orbis_sysvec = la57 ? elf64_freebsd_sysvec_la57 :
	    elf64_freebsd_sysvec_la48;
	orbis_sysvec.sv_size = ORBIS_SYS_MAXSYSCALL;
	orbis_sysvec.sv_table = orbis_sysent;
	orbis_sysvec.sv_syscallnames = orbis_syscallnames;
	orbis_sysvec.sv_fetch_syscall_args = orbis_fetch_syscall_args;
	orbis_sysvec.sv_name = "Orbis ELF64";
	orbis_sysvec.sv_flags &= ~SV_SIGSYS;
	/* elf64_coredump() needs p_elf_brandinfo, which imgact_elf sets. */
	orbis_sysvec.sv_coredump = NULL;

	/*
	 * Generated UNIMPL slots point at nosys() and are SY_THR_ABSENT, which
	 * makes syscall_thread_enter() substitute the native nosys_sysent.
	 * Make them static entries of orbis_nosys() instead.
	 */
	for (i = 0; i < ORBIS_SYS_MAXSYSCALL; i++) {
		if (orbis_sysent[i].sy_call == (sy_call_t *)nosys) {
			orbis_sysent[i].sy_call = orbis_nosys;
			orbis_sysent[i].sy_thrcnt = SY_THR_STATIC;
		}
	}
}
SYSINIT(orbis_sysvec, SI_SUB_EXEC, SI_ORDER_ANY, orbis_sysvec_init, NULL);

EXEC_SET(orbis, orbis_execsw);
MODULE_VERSION(orbis, 1);
