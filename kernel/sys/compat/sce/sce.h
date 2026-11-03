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
