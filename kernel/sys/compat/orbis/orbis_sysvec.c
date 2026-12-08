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
#include <sys/exec.h>
#include <sys/eventhandler.h>
#include <sys/lock.h>
#include <sys/mutex.h>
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
#include <sys/mman.h>
#include <vm/vm.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>

#if defined(__amd64__)
#include <machine/fpu.h>
#endif
#include <machine/frame.h>
#include <machine/md_var.h>
#include <machine/pcb.h>
#if defined(__aarch64__)
#include <machine/armreg.h>
#endif

#include <compat/sce/sce.h>
#include <compat/sce/sce_xi_exec.h>
#include <compat/sce/sce_xi_signal_lifecycle.h>
#include <compat/sce/sce_thread_context.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_tempdata.h>
#include <compat/orbis/orbis_exec.h>
#include <compat/orbis/orbis_proto.h>
#include <compat/orbis/orbis_syscall.h>
#include <compat/orbis/orbis_signal.h>
#if defined(SCE_HOST_AMD64)
#include <compat/prospero/prospero.h>
#endif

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
#if defined(__amd64__)
extern struct sysentvec elf64_freebsd_sysvec_la48;
extern struct sysentvec elf64_freebsd_sysvec_la57;
extern int la57;
#endif

SDT_PROVIDER_DEFINE(orbis);
/* orbis:::nosys(int code, uint64_t rip after the syscall instruction) */
SDT_PROBE_DEFINE2(orbis, , , nosys, "int", "uint64_t");

struct sysentvec orbis_sysvec;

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
	rip = sce_xi_guest_rip(td);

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
#if defined(SCE_HOST_AMD64)
	int error;
#endif

#if defined(SCE_HOST_AMD64)
	/* amd64 fast entry omits these caller-clobbered slots. Normalize
	 * them before any AST can export the frame or take a full iret path. */
	td->td_frame->tf_r10 = td->td_frame->tf_rcx;
	td->td_frame->tf_r11 = td->td_frame->tf_rflags;
	/* FreeBSD fast_syscall_common leaves these two slots uninitialized.
	 * Our full signal context exports them: do not disclose kernel-stack
	 * residue as guest state. Define the personality's syscall image here,
	 * before argument fetch, errors, or AST delivery. A trap or successful
	 * 417 subsequently supplies its own complete metadata. */
	td->td_frame->tf_trapno = 0;
	td->td_frame->tf_addr = 0;
#endif
	if (sce_xi_translated(td->td_proc))
		return (sce_xi_fetch_syscall_args(td, orbis_sysent,
		    ORBIS_SYS_MAXSYSCALL, &orbis_nosys_sysent));
#if defined(SCE_HOST_ARM64)
	return (ENOEXEC);
#else
	sce_thread_context_syscall_enter(td);
	error = cpu_fetch_syscall_args(td);
	if (error == 0 && td->td_sa.callp == &nosys_sysent)
		td->td_sa.callp = &orbis_nosys_sysent;
	return (error);
#endif
}

static void
orbis_set_syscall_retval(struct thread *td, int error)
{
	/* Test replacement before consulting new-image translated state. */
	if (sce_xi_exec_replaced(td, error)) {
		cpu_set_syscall_retval(td, error);
		return;
	}
	if (sce_xi_translated(td->td_proc)) {
		sce_xi_set_syscall_retval(td, error);
		return;
	}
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
#if defined(SCE_HOST_AMD64)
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

#endif

static void
orbis_exec_setregs(struct thread *td, struct image_params *imgp,
    uintptr_t stack)
{
#if defined(SCE_HOST_ARM64)
	uint64_t tcr, asid;
#endif

	exec_setregs(td, imgp, stack);
#if defined(SCE_HOST_ARM64)
	/* Guest noncanonical pointers must not alias via ARM top-byte-ignore. */
	critical_enter();
	td->td_proc->p_md.md_tcr &= ~TCR_TBI0;
	tcr = READ_SPECIALREG(tcr_el1);
	if ((tcr & TCR_TBI0) != 0) {
		WRITE_SPECIALREG(tcr_el1, tcr & ~TCR_TBI0);
		isb();
		/* Like native exec_setregs: TBI0 can be cached in the TLB. */
		asid = READ_SPECIALREG(ttbr0_el1) & TTBR_ASID_MASK;
		__asm __volatile("tlbi aside1is, %0; dsb ish; isb" : : "r" (asid));
	}
	critical_exit();
#endif
	/* Also covers branded static images which bypass imgact_sce. */
	sce_clock_proc_init(td->td_proc, sce_proc_get(td->td_proc));
	sce_thread_start(td);
#if defined(SCE_HOST_AMD64)
	orbis_fpu_init(td);
#endif
	if (sce_xi_translated(td->td_proc))
		sce_xi_setregs(td, ORBIS_INITIAL_MXCSR, ORBIS_INITIAL_FPUCW);
}

/* FreeBSD installs p_start after process_fork callbacks. Initialize here,
 * before the child enters userspace, and preserve the existing thread hook. */
static void
orbis_schedtail(struct thread *td)
{
	sce_clock_proc_init(td->td_proc, sce_proc_get(td->td_proc));
	sce_thread_schedtail(td);
}

/* A handler starts with the initial FPU state, as natively (sendsig drops
 * it); on the console that state is 0x9fc0 too (ASSUMED: measured for the
 * main thread and new threads, not inside a handler). */
static void
orbis_sendsig(sig_t catcher, ksiginfo_t *ksi, sigset_t *mask)
{
	if (sce_xi_translated(curproc) &&
	    sce_xi_sendsig_contain(catcher, ksi, mask))
		return;
#if defined(SCE_HOST_AMD64)
	orbis_sendsig_abi(catcher, ksi, mask);
	orbis_fpu_init(curthread);
#else
	/* Every Sony image on this host must be translated. */
	sce_xi_signal_fatal(curthread, "XI_ARM64_NATIVE_SIGNAL");
#endif
}

/* Sony process state owns its sce_aspace through p_emuldata (sys/compat/sce). */
static void
orbis_onexit(struct proc *p)
{
	sce_xi_exec_proc_exit(p);
	sce_xi_signal_proc_exit(p);
	sce_proc_free(p);
	exit_onexit(p);
}

static void
orbis_onexec_old(struct thread *td)
{
	sce_xi_exec_commit(td);
	sce_thread_context_exec(td);
	sce_thread_exec(td);
	sce_proc_free(td->td_proc);
	exec_onexec_old(td);
}

#include <compat/orbis/orbis_exec_stack.h>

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

static int
orbis_sigaltstack(struct thread *td, void *args)
{

	if (sce_xi_translated(td->td_proc))
		return (sce_xi_sigaltstack(td, args));
	return (sys_sigaltstack(td, args));
}

/* 324/325 in a translated process: its vmspace also holds the translator's
 * reservations, code caches and allocations, which MCL_CURRENT|MCL_FUTURE
 * would wire (original mini-syscore's mlockall exhausted a 16 GiB arm64
 * guest within seconds). ASSUMED: argument checks as FreeBSD, then success
 * without wiring. Native processes keep FreeBSD's semantics. */
static int
orbis_mlockall(struct thread *td, void *args)
{
	struct mlockall_args *uap = args;

	if (!sce_xi_translated(td->td_proc))
		return (sys_mlockall(td, args));
	if (uap->how == 0 || (uap->how & ~(MCL_CURRENT | MCL_FUTURE)) != 0)
		return (EINVAL);
	sce_unsupported(td, "mlockall",
	    "how %#x: translated process, ASSUMED success without wiring", uap->how);
	return (0);
}

static int
orbis_munlockall(struct thread *td, void *args)
{

	if (!sce_xi_translated(td->td_proc))
		return (sys_munlockall(td, args));
	return (0);
}

#if defined(SCE_HOST_ARM64)
/* Only exec's temporary grow-down reservation uses this value. The image
 * activator replaces it with the fixed 2 MiB stack and 16 KiB guard. */
static u_long orbis_exec_stacksize = SCE_MAIN_STACK_SIZE + SCE_PAGE_SIZE;

static void
orbis_arm64_layout(struct sysentvec *sv)
{

	/* sv_maxuser remains the native 48-bit map ceiling: XI's own mappings
	 * need its upper half. Guest admission uses XI_GUEST_LIMIT instead.
	 * All guest stack addresses follow the amd64 LA48 Orbis personality. */
	sv->sv_usrstack = XI_GUEST_MAXUSER - SCE_PAGE_SIZE;
	sv->sv_psstrings = sv->sv_usrstack - sizeof(struct ps_strings);
	sv->sv_maxssiz = &orbis_exec_stacksize;
	sv->sv_shared_page_base = sv->sv_usrstack;
	sv->sv_shared_page_len = SCE_PAGE_SIZE;
	/* XI installs our x86 signal page here after exec_map_stack. Do not
	 * map ARM instructions or advertise ARM timehands/HWCAP in guest auxv.
	 * The static native runtime receives its separate, authored auxv. */
	sv->sv_shared_page_obj = NULL;
	sv->sv_sigcode = NULL;
	sv->sv_szsigcode = NULL;
	sv->sv_sigcode_offset = XI_X86_SIGCODE_OFFSET;
	sv->sv_flags &= ~(SV_TIMEKEEP | SV_RNG_SEED_VER | SV_DSO_SIG);
	sv->sv_hwcap = sv->sv_hwcap2 = sv->sv_hwcap3 = sv->sv_hwcap4 = NULL;
}
#endif

static void
orbis_sysvec_install(const struct sysentvec *native)
{
	vm_offset_t delta;
	int i;

	/*
	 * Start from the native host ELF64 sysentvec and replace the guest ABI
	 * fields. ARM's map ceiling and native exec hooks still serve XI.
	 */
	orbis_sysvec = *native;
#if !defined(SCE_HOST_AMD64)
	/* Guest policy is x86-64: MINSIGSTKSZ 2048, as the amd64 personality,
	 * not the native arm64 minimum. */
	orbis_sysvec.sv_minsigstksz = 2048;
#endif
	orbis_sysvec.sv_size = ORBIS_SYS_MAXSYSCALL;
	orbis_sysvec.sv_table = orbis_sysent;
	/* Scratch formatting keeps open's native ABI, name and systrace IDs. */
	orbis_sysent[5].sy_call = sce_tempdata_open;
	/* S32 prototype: retain 431's generated ABI and DTrace probe IDs.
	 * The wrapper delegates untranslated calls to the native handler. */
	orbis_sysent[431].sy_call = sce_xi_thr_exit;
	/* Keep 53's generated ABI and live systrace IDs for the XI adapter too. */
	orbis_sysent[53].sy_call = orbis_sigaltstack;
	/* Translated processes must not wire the translator's mappings. */
	orbis_sysent[324].sy_call = orbis_mlockall;
	orbis_sysent[325].sy_call = orbis_munlockall;
	orbis_sysvec.sv_syscallnames = orbis_syscallnames;
	orbis_sysvec.sv_fetch_syscall_args = orbis_fetch_syscall_args;
	orbis_sysvec.sv_set_syscall_retval = orbis_set_syscall_retval;
	orbis_sysvec.sv_name = "Orbis ELF64";
	orbis_sysvec.sv_flags &= ~SV_SIGSYS;
	orbis_native_copyout_auxargs = orbis_sysvec.sv_copyout_auxargs;
	orbis_sysvec.sv_copyout_auxargs = orbis_copyout_auxargs;
	orbis_sysvec.sv_onexit = orbis_onexit;
	orbis_sysvec.sv_onexec_old = orbis_onexec_old;
	orbis_sysvec.sv_ontdexit = sce_thread_exit;
	orbis_sysvec.sv_schedtail = orbis_schedtail;
	orbis_sysvec.sv_fixlimit = orbis_fixlimit;
	orbis_sysvec.sv_setregs = orbis_exec_setregs;
	orbis_sysvec.sv_sendsig = orbis_sendsig;
#if defined(__aarch64__)
	orbis_arm64_layout(&orbis_sysvec);
	orbis_sysvec.sv_copyout_strings = orbis_arm64_copyout_strings;
	/* Native ARM core notes cannot describe XI x86 state. */
	orbis_sysvec.sv_coredump = NULL;
	/* Native protect applies BTI/ARM ELF properties, not guest properties. */
	orbis_sysvec.sv_protect = NULL;
#endif
	orbis_sysvec.sv_trapsignal = sce_xi_trapsignal;
	orbis_sysvec.sv_sigpost = sce_xi_sigpost;
#if defined(SCE_HOST_ARM64)
	/* ARM publishes after native ELF activation, later than signal SYSINIT. */
	orbis_sysvec.sv_sigadmit = sce_xi_sigadmit;
#endif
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

	/* Publish both personalities after their shared hooks are initialized. */
	sce_exec_sysvec = &orbis_sysvec;
#if defined(SCE_HOST_AMD64)
	prospero_sysvec_install(&orbis_sysvec);
#endif
}
#if defined(SCE_HOST_AMD64)
static void
orbis_sysvec_init(void *arg __unused)
{
	orbis_sysvec_install(la57 ? &elf64_freebsd_sysvec_la57 :
	    &elf64_freebsd_sysvec_la48);
}
SYSINIT(orbis_sysvec, SI_SUB_EXEC, SI_ORDER_ANY, orbis_sysvec_init, NULL);
#elif defined(__aarch64__)
/* The native sysvec is static. process_exec exposes imgp->sysent at
 * exec_new_vmspace, including init's first native ELF. All SI_SUB_EXEC
 * initializers (and the native shared page) have completed by then.
 * No native/FreeBSD source patch or symbol export is needed. */
static eventhandler_tag orbis_native_exec_tag;
static struct mtx orbis_sysvec_lock;
MTX_SYSINIT(orbis_sysvec_lock, &orbis_sysvec_lock, "Orbis sysvec", MTX_DEF);
static void
orbis_native_exec(void *arg __unused, struct proc *p __unused,
    struct image_params *imgp)
{
	const struct sysentvec *native = imgp->sysent;

	if (native->sv_table != sysent ||
	    (native->sv_flags & SV_LP64) == 0)
		return;
	mtx_lock(&orbis_sysvec_lock);
	if (sce_exec_sysvec == NULL) {
		orbis_sysvec_install(native);
		printf("orbis: arm64 XI personality ready (translation required)\n");
	}
	mtx_unlock(&orbis_sysvec_lock);
}
static void
orbis_sysvec_init(void *arg __unused)
{
	orbis_native_exec_tag = EVENTHANDLER_REGISTER(process_exec,
	    orbis_native_exec, NULL, EVENTHANDLER_PRI_FIRST);
	KASSERT(orbis_native_exec_tag != NULL, ("Orbis native sysvec capture"));
}
SYSINIT(orbis_sysvec, SI_SUB_EXEC, SI_ORDER_ANY, orbis_sysvec_init, NULL);
#else
#error "orbis_sysvec.c: unsupported architecture"
#endif

static void
orbis_sysvec_uninit(void *arg __unused)
{
#if defined(__aarch64__)
	if (orbis_native_exec_tag != NULL)
		EVENTHANDLER_DEREGISTER(process_exec, orbis_native_exec_tag);
#endif
	sce_prospero_sysvec = NULL;
	if (sce_exec_sysvec == &orbis_sysvec)
		sce_exec_sysvec = NULL;
}
SYSUNINIT(orbis_sysvec, SI_SUB_EXEC, SI_ORDER_ANY, orbis_sysvec_uninit, NULL);

/* DECLARE_MODULE(sce) is in imgact_sce.c; this names the file's version. */
MODULE_VERSION(orbis, 1);
/* NOSTD syscalls use the real handlers exported by these modules. */
MODULE_DEPEND(orbis, sem, 1, 1, 1);
MODULE_DEPEND(orbis, mqueuefs, 1, 1, 1);
