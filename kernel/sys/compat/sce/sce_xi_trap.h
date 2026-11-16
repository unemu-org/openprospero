/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Pure XI v2 trap mapping; no process or VM state.
 */
#ifndef _COMPAT_SCE_SCE_XI_TRAP_H_
#define	_COMPAT_SCE_SCE_XI_TRAP_H_

#include <sys/types.h>
#ifdef _KERNEL
#include <sys/errno.h>
#include <sys/signal.h>
#include <compat/sce/sce_xi.h>
#endif

/* Guest trap numbers, matching FreeBSD amd64, independent of host. */
#define SCE_X86_PRIVINFLT 1
#define SCE_X86_BPTFLT 3
#define SCE_X86_PROTFLT 9
#define SCE_X86_TRCTRAP 10
#define SCE_X86_PAGEFLT 12
#define SCE_X86_DIVIDE 18
#define SCE_X86_OFLOW 20
#define SCE_X86_STKFLT 27

struct sce_xi_trap {
	int		signo;
	int		code;
	int		trapno;
	uint64_t	addr;
	uint32_t	reason;	/* XI_REFUSE_* on error */
};

/* Translator-only ranges are unmapped from the guest's point of view. */
bool	sce_xi_trap_excluded(uint64_t addr);

/* rip is the native guest trap/fault RIP, normalized by the translator.
 * fault_resolved/signo/code are the caller's PGFLT result below maxuser:
 * unresolved SIGSEGV/SEGV_MAPERR in excluded ranges, vm_fault_trap elsewhere.
 * Other forms never require a page lookup. */
int	sce_xi_trap_map(uint32_t form, uint32_t detail, uint64_t addr,
	    uint64_t rip, bool gate_dpl3, uint64_t maxuser, bool fault_resolved,
	    int fault_signo, int fault_code, struct sce_xi_trap *);

#endif
