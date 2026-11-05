/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis (PS4 11.00) personality: the sysentvec and the handler for unknown
 * system calls. Executables reach it through imgact_sce (sys/compat/sce).
 * docs/architecture/03-personality.md, 10-diagnostics.md.
 */

/* First: FreeBSD's types held to the Orbis layout (generated; it sets the
 * defines that expose them before any system header is read). */
#include <compat/orbis/orbis_freebsd_layout.h>
#include <compat/orbis/orbis_freebsd_class_layout.h>

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/imgact.h>
#include <sys/kernel.h>
#include <sys/module.h>
#include <sys/proc.h>
#include <sys/elf.h>
#include <sys/resource.h>
#include <sys/resourcevar.h>
#include <sys/sdt.h>
#include <sys/syscall.h>
#include <sys/sysent.h>
#include <sys/sysproto.h>
#include <sys/syslog.h>

#include <machine/fpu.h>
#include <machine/frame.h>
#include <machine/md_var.h>
#include <machine/pcb.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_thread_context.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>
#include <compat/orbis/orbis_syscall.h>
#include <compat/orbis/orbis_signal.h>

/* At most this many "unknown syscall" lines per second (chapter 10). */
#define	ORBIS_NOSYS_PPS		10

/*
 * The FPU state a PS4 11.00 thread starts with (op-5ry.35, MEASURED by
 * tests/experiments/t1_mxcsr.app.expected): MXCSR 0x9fc0 is FreeBSD's 0x1f80
 * with FTZ (bit 15) and DAZ (bit 6) set; the x87 control word is FreeBSD's.
 */
#define	ORBIS_INITIAL_MXCSR	0x9fc0
#define	ORBIS_INITIAL_FPUCW	0x037f

extern struct sysent orbis_sysent[];
extern const char *orbis_syscallnames[];
extern struct sysentvec elf64_freebsd_sysvec_la48;
extern struct sysentvec elf64_freebsd_sysvec_la57;
extern int la57;

SDT_PROVIDER_DEFINE(orbis);
/* orbis:::nosys(int code, uint64_t rip after the syscall instruction) */
SDT_PROBE_DEFINE2(orbis, , , nosys, "int", "uint64_t");

struct sysentvec orbis_sysvec;

#if defined(SCE_HOST_AMD64)
/*
 * Unknown or unimplemented system call: ENOSYS (never SIGSYS, never a fake
 * success), one rate-limited kernel log line and an SDT probe.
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

	/* amd64 fast entry omits these caller-clobbered slots. Normalize
	 * them before any AST can export the frame or take a full iret path. */
	td->td_frame->tf_r10 = td->td_frame->tf_rcx;
	td->td_frame->tf_r11 = td->td_frame->tf_rflags;
	sce_thread_context_syscall_enter(td);
	error = cpu_fetch_syscall_args(td);
	if (error == 0 && td->td_sa.callp == &nosys_sysent)
		td->td_sa.callp = &orbis_nosys_sysent;
	return (error);
}

static void
orbis_set_syscall_retval(struct thread *td, int error)
{
	cpu_set_syscall_retval(td, error);
	sce_thread_context_syscall_leave(td);
}

/*
 * Give td a fresh user FPU state with the Orbis MXCSR: FreeBSD's initial
 * state (fpu_initialstate, so the x87 and extended state are as natively)
 * written to the user save area and marked initialised, the way fpusetregs()
 * does for a context. FreeBSD's own initial state only enters where it would
 * otherwise be loaded lazily: after exec and on signal delivery, both of which
 * drop the FPU state first (fpstate_drop). Threads (thr_new, copy_thread()) and
 * fork children copy their creator's state, as natively; since every Orbis
 * image starts here, they inherit 0x9fc0 unless the creator changed it.
 */
static void
orbis_fpu_init(struct thread *td)
{
	struct savefpu *fsa;

	fpstate_drop(td);
	critical_enter();
	fsa = get_pcb_user_save_td(td);
	fpu_save_area_reset(fsa);
	fsa->sv_env.en_cw = ORBIS_INITIAL_FPUCW;
	fsa->sv_env.en_mxcsr = ORBIS_INITIAL_MXCSR & cpu_mxcsr_mask;
	fpuuserinited(td);
	critical_exit();
}

static void
orbis_exec_setregs(struct thread *td, struct image_params *imgp,
    uintptr_t stack)
{
	exec_setregs(td, imgp, stack);
	sce_thread_start(td);
	orbis_fpu_init(td);
}

/* A handler starts with the initial FPU state, as natively (sendsig drops
 * it); on the console that state is 0x9fc0 too (ASSUMED: measured for the
 * main thread and new threads, not inside a handler). */
static void
orbis_sendsig(sig_t catcher, ksiginfo_t *ksi, sigset_t *mask)
{
	orbis_sendsig_abi(catcher, ksi, mask);
	orbis_fpu_init(curthread);
}

/* Sony process state owns its sce_aspace through p_emuldata (sys/compat/sce). */
static void
orbis_onexit(struct proc *p)
{
	sce_proc_free(p);
	exit_onexit(p);
}

static void
orbis_onexec_old(struct thread *td)
{
	sce_thread_context_exec(td);
	sce_thread_exec(td);
	sce_proc_free(td->td_proc);
	exec_onexec_old(td);
}

/*
 * The native ELF auxv writer, then the page sizes array AT_PAGESIZES points
 * to rewritten for a Sony process: 16 KiB first (S07). AT_PAGESZ itself
 * comes from imgact_sce's Elf_Auxargs.
 */
static int (*orbis_native_copyout_auxargs)(struct image_params *, uintptr_t);

static void orbis_fixlimit(struct rlimit *, int);

static int
orbis_copyout_auxargs(struct image_params *imgp, uintptr_t base)
{
	u_long sizes[MAXPAGESIZES] = { SCE_PAGE_SIZE, SCE_SUPERPAGE_SIZE };
	Elf64_Auxinfo ai;
	struct rlimit rl;
	int error, i;

	error = orbis_native_copyout_auxargs(imgp, base);
	if (error == 0 && imgp->pagesizes != NULL)
		error = copyout(sizes, imgp->pagesizes,
		    MIN(sizeof(sizes), (size_t)imgp->pagesizeslen));
	/*
	 * AT_USRSTACKLIM: the native writer copies the raw stored limit
	 * (imgact_elf.c, pl_rlimit[RLIMIT_STACK].rlim_cur); a Sony process gets
	 * the value it reads through orbis_fixlimit, as getrlimit gives it.
	 */
	for (i = 0; error == 0 && i < AT_COUNT * 2; i++) {
		error = copyin((void *)(base + i * sizeof(ai)), &ai, sizeof(ai));
		if (error != 0 || ai.a_type == AT_NULL)
			break;
		if (ai.a_type == AT_USRSTACKLIM) {
			rl = imgp->proc->p_limit->pl_rlimit[RLIMIT_STACK];
			orbis_fixlimit(&rl, RLIMIT_STACK);
			ai.a_un.a_val = rl.rlim_cur;
			error = copyout(&ai, (void *)(base + i * sizeof(ai)),
			    sizeof(ai));
			break;
		}
	}
	return (error);
}

/*
 * RLIMIT_STACK as a Sony process sees it (op-s98.14): each of the current
 * and maximum value becomes min(value, 2 MiB) rounded down to 16 KiB. 2 MiB
 * is the fixed main stack imgact_sce maps and what getrlimit gives on the
 * PS4 (tests/experiments/m2_s07_stack: 2 MiB/2 MiB).
 *
 * The function is monotone and never raises a value, so cur <= max holds
 * and nothing is elevated: kern_proc_setrlimit() checks privilege against
 * the request before it calls this (kern_resource.c:694, :750) and stores
 * the result, which is at most the request. Its protection branch compares
 * the old and new values seen through this function; both are 16 KiB
 * multiples no larger than 2 MiB, so vm_map_protect() can only act on
 * 16 KiB-aligned parts of the fixed stack below the stack top, never on
 * another mapping. Lowering the limit makes the stack below the new limit
 * inaccessible and raising it makes it RW again, FreeBSD's own semantics.
 */
static rlim_t
orbis_stacklim(rlim_t v)
{
	if (v < 0 || v > SCE_MAIN_STACK_SIZE)
		v = SCE_MAIN_STACK_SIZE;
	return (rounddown2(v, SCE_PAGE_SIZE));
}

static void
orbis_fixlimit(struct rlimit *rl, int which)
{
	if (which != RLIMIT_STACK)
		return;
	rl->rlim_cur = orbis_stacklim(rl->rlim_cur);
	rl->rlim_max = orbis_stacklim(rl->rlim_max);
}

static void
orbis_sysvec_init(void *arg __unused)
{
	vm_offset_t delta;
	int i;

	/*
	 * Start from the native amd64 ELF64 sysentvec (stack layout, signal
	 * trampoline, shared page, ELF core dumps) and replace only what the
	 * personality owns.
	 */
	orbis_sysvec = la57 ? elf64_freebsd_sysvec_la57 :
	    elf64_freebsd_sysvec_la48;
	orbis_sysvec.sv_size = ORBIS_SYS_MAXSYSCALL;
	orbis_sysvec.sv_table = orbis_sysent;
	orbis_sysvec.sv_syscallnames = orbis_syscallnames;
	orbis_sysvec.sv_fetch_syscall_args = orbis_fetch_syscall_args;
	orbis_sysvec.sv_set_syscall_retval = orbis_set_syscall_retval;
	orbis_sysvec.sv_name = "Orbis ELF64";
	orbis_sysvec.sv_flags &= ~SV_SIGSYS;
	orbis_native_copyout_auxargs = orbis_sysvec.sv_copyout_auxargs;
	orbis_sysvec.sv_copyout_auxargs = orbis_copyout_auxargs;
	orbis_sysvec.sv_onexit = orbis_onexit;
	orbis_sysvec.sv_onexec_old = orbis_onexec_old;
	orbis_sysvec.sv_ontdexit = sce_thread_context_exit;
	orbis_sysvec.sv_schedtail = sce_thread_schedtail;
	orbis_sysvec.sv_fixlimit = orbis_fixlimit;
	orbis_sysvec.sv_setregs = orbis_exec_setregs;
	orbis_sysvec.sv_sendsig = orbis_sendsig;
	/* The PS4's main stack is RW (m2_s07_stack, p=3); signal trampolines
	 * are on the shared page, so nothing needs an executable stack.
	 * AT_STACKPROT follows (imgact_sce sets no stack_prot). */
	orbis_sysvec.sv_stackprot = VM_PROT_READ | VM_PROT_WRITE;

	/*
	 * The shared page, and the stack that ends where it starts, on a
	 * 16 KiB page of their own (op-s98.14). munmap and mprotect widen a
	 * range to whole 16 KiB pages (sce_vm.c), which is safe only while no
	 * two mappings share one. Natively the shared page is the 4 KiB below
	 * sv_maxuser, so the top of the stack and the shared page shared a
	 * 16 KiB page, and a widened mprotect of the stack's top changed it.
	 * Moving the base down to a 16 KiB boundary moves the stack top with
	 * it (sv_usrstack, sv_psstrings); imgact_sce gives the stack its fixed
	 * 2 MiB below that top. The rest of the shared page's 16 KiB page stays
	 * empty. Every other shared-page address is an offset from the base
	 * the process got (vm_shp_base).
	 */
	delta = orbis_sysvec.sv_shared_page_base & SCE_PAGE_MASK;
	orbis_sysvec.sv_shared_page_base -= delta;
	orbis_sysvec.sv_usrstack -= delta;
	orbis_sysvec.sv_psstrings -= delta;

	/*
	 * Generated UNIMPL slots point at nosys() and are SY_THR_ABSENT, which
	 * makes syscall_thread_enter() substitute the native nosys_sysent.
	 * Make them static entries of orbis_nosys() instead (S17).
	 */
	for (i = 0; i < ORBIS_SYS_MAXSYSCALL; i++) {
		if (orbis_sysent[i].sy_call == (sy_call_t *)nosys) {
			orbis_sysent[i].sy_call = orbis_nosys;
			orbis_sysent[i].sy_thrcnt = SY_THR_STATIC;
		}
	}

	/* Until Prospero exists, every Sony executable is an Orbis one. */
	sce_exec_sysvec = &orbis_sysvec;
}
SYSINIT(orbis_sysvec, SI_SUB_EXEC, SI_ORDER_ANY, orbis_sysvec_init, NULL);

static void
orbis_sysvec_uninit(void *arg __unused)
{
	if (sce_exec_sysvec == &orbis_sysvec)
		sce_exec_sysvec = NULL;
}
SYSUNINIT(orbis_sysvec, SI_SUB_EXEC, SI_ORDER_ANY, orbis_sysvec_uninit, NULL);

#elif defined(__aarch64__)
/*
 * arm64 (S32, ADR-018): an Orbis thread's x86-64 state lives in XI, which
 * arrives with M4 (op-xe1.26.7). Until then no Orbis sysentvec is built and
 * sce_exec_sysvec stays NULL, so imgact_sce refuses every Sony executable
 * with ENOEXEC; the module still loads (M7a-1, op-xe1.26.10.1).
 */
static void
orbis_sysvec_init(void *arg __unused)
{
	printf("orbis: arm64: no Orbis sysentvec before XI (S32 M4); "
	    "Sony executables are refused\n");
}
SYSINIT(orbis_sysvec, SI_SUB_EXEC, SI_ORDER_ANY, orbis_sysvec_init, NULL);

/* 417 restores an x86-64 guest frame, which comes from XI (S32 M4). */
int
sys_orbis_sigreturn(struct thread *td __unused,
    struct orbis_sigreturn_args *uap __unused)
{
	return (ENOSYS);
}
#else
#error "orbis_sysvec.c: unsupported architecture"
#endif

/* DECLARE_MODULE(sce) is in imgact_sce.c; this names the file's version. */
MODULE_VERSION(orbis, 1);
/* NOSTD syscalls use the real handlers exported by these modules. */
MODULE_DEPEND(orbis, sem, 1, 1, 1);
MODULE_DEPEND(orbis, mqueuefs, 1, 1, 1);
