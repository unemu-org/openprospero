/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis (PS4 11.00) personality: the sysentvec and the handler for unknown
 * system calls. Executables reach it through imgact_sce (sys/compat/sce).
 * docs/architecture/03-personality.md, 10-diagnostyka.md.
 */

/* First: FreeBSD's types held to the Orbis layout (generated; it sets the
 * defines that expose them before any system header is read). */
#include <compat/orbis/orbis_freebsd_layout.h>

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/imgact.h>
#include <sys/kernel.h>
#include <sys/module.h>
#include <sys/proc.h>
#include <sys/sdt.h>
#include <sys/syscall.h>
#include <sys/sysent.h>
#include <sys/sysproto.h>
#include <sys/syslog.h>

#include <machine/frame.h>
#include <machine/md_var.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>
#include <compat/orbis/orbis_syscall.h>

/* At most this many "unknown syscall" lines per second (chapter 10). */
#define	ORBIS_NOSYS_PPS		10

extern struct sysent orbis_sysent[];
extern const char *orbis_syscallnames[];
extern struct sysentvec elf64_freebsd_sysvec_la48;
extern struct sysentvec elf64_freebsd_sysvec_la57;
extern int la57;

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

/* The dynamic linker's table lives in p_emuldata (sys/compat/sce). */
static void
orbis_onexit(struct proc *p)
{
	sce_proc_free(p);
	exit_onexit(p);
}

static void
orbis_onexec_old(struct thread *td)
{
	sce_proc_free(td->td_proc);
	exec_onexec_old(td);
}

/*
 * The native ELF auxv writer, then the page sizes array AT_PAGESIZES points
 * to rewritten for a Sony process: 16 KiB first (S07). AT_PAGESZ itself
 * comes from imgact_sce's Elf_Auxargs.
 */
static int (*orbis_native_copyout_auxargs)(struct image_params *, uintptr_t);

static int
orbis_copyout_auxargs(struct image_params *imgp, uintptr_t base)
{
	u_long sizes[MAXPAGESIZES] = { SCE_PAGE_SIZE, NBPDR };
	int error;

	error = orbis_native_copyout_auxargs(imgp, base);
	if (error == 0 && imgp->pagesizes != NULL)
		error = copyout(sizes, imgp->pagesizes,
		    MIN(sizeof(sizes), (size_t)imgp->pagesizeslen));
	return (error);
}

static void
orbis_sysvec_init(void *arg __unused)
{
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
	orbis_sysvec.sv_name = "Orbis ELF64";
	orbis_sysvec.sv_flags &= ~SV_SIGSYS;
	orbis_native_copyout_auxargs = orbis_sysvec.sv_copyout_auxargs;
	orbis_sysvec.sv_copyout_auxargs = orbis_copyout_auxargs;
	orbis_sysvec.sv_onexit = orbis_onexit;
	orbis_sysvec.sv_onexec_old = orbis_onexec_old;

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

/* DECLARE_MODULE(sce) is in imgact_sce.c; this names the file's version. */
MODULE_VERSION(orbis, 1);
