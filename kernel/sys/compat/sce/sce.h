/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Shared by the Sony personalities (Orbis now, Prospero later): image
 * format constants, the image activator and the mdbg_service (601) logger.
 * docs/architecture/03-personality.md, 04-loader-dynlib.md, 06-processes-threads.md.
 */
#ifndef _COMPAT_SCE_SCE_H_
#define	_COMPAT_SCE_SCE_H_

/* e_type of Sony executables (chapter 03). */
#define	ET_SCE_EXEC		0xfe00
#define	ET_SCE_EXEC_ASLR	0xfe10
#define	ET_SCE_DYNAMIC		0xfe18

/* Sony program header types (chapter 04). */
#define	PT_SCE_DYNLIBDATA	0x61000000
#define	PT_SCE_PROCPARAM	0x61000001
#define	PT_SCE_MODULEPARAM	0x61000002
#define	PT_SCE_RELRO		0x61000010
#define	PT_SCE_COMMENT		0x6fffff00
#define	PT_SCE_LIBVERSION	0x6fffff01

/* The page size Sony processes see (S07); the kernel's PAGE_SIZE stays 4 KiB. */
#define	SCE_PAGE_SHIFT		14
#define	SCE_PAGE_SIZE		(1 << SCE_PAGE_SHIFT)
#define	SCE_PAGE_MASK		(SCE_PAGE_SIZE - 1)
/* The fixed main stack of a Sony process, as on the PS4 (imgact_sce.c). */
#define	SCE_MAIN_STACK_SIZE	(2 * 1024 * 1024)

/*
 * Guest x86-64 ABI values that FreeBSD names only in amd64 headers (S32 M7a-1):
 * the 2 MiB superpage (MAP_ALIGNED_SUPER, AT_PAGESIZES), the trap number a
 * lazy-binding fault reports, and the sysarch (165) operations. amd64 code
 * asserts each against FreeBSD's name.
 */
#define	SCE_SUPERPAGE_SHIFT	21
#define	SCE_SUPERPAGE_SIZE	(1 << SCE_SUPERPAGE_SHIFT)
#define	SCE_TRAP_PROTFLT	9
#define	SCE_SYSARCH_SET_IOPERM	4
#define	SCE_SYSARCH_GET_FSBASE	128
#define	SCE_SYSARCH_SET_FSBASE	129

/*
 * Host amd64 (S32, ADR-018). An untranslated Sony thread's x86-64 user state is
 * the native trapframe, mcontext and FPU save area, and code under
 * SCE_HOST_AMD64 reads it there. On arm64 that state lives in XI (S32 M4) and
 * the aarch64 branches refuse until then. M4 also adds sce_xi_translated()
 * branches inside the amd64 code for translated processes on the amd64
 * oracle. `grep -rn SCE_HOST_AMD64 kernel/sys` is that work list. Test it
 * with defined() only: kernel builds use -Wundef.
 */
#if defined(__amd64__)
#define	SCE_HOST_AMD64		1
#endif

/* mdbg_service (601) operation that prints text (ps4-abi-console-run ps4abi.c). */
#define	SCE_MDBG_OUT_TEXT	7
/* OpenProspero-private resolver diagnostic; never claimed as a Sony opcode. */
#define	SCE_MDBG_LAZY_MISS	0x4f504c54
/* Longest line copied in from user space, terminating NUL included. */
#define	SCE_MDBG_LINE_MAX	1024

#ifdef _KERNEL
struct sysentvec;
struct thread;

/* The sysentvec a Sony executable runs with; set by the personality. */
extern struct sysentvec *sce_exec_sysvec;

void	sce_thread_schedtail(struct thread *td);
void	sce_thread_exec(struct thread *td);
void	sce_thread_start(struct thread *td);
void	sce_thread_fork(struct thread *td, struct thread *child);

/* PFS create policy follows the personality's admitted load/unload path. */
int	sce_pfs_create_load(void);
void	sce_pfs_create_unload(void);

/* One rate-limited line; true only when emitted (chapter 10). */
bool	sce_unsupported(struct thread *td, const char *what, const char *fmt, ...)
	    __printflike(3, 4);
#endif

#endif /* !_COMPAT_SCE_SCE_H_ */
