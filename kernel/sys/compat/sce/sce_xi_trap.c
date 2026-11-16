/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * XI trap mapping. READ: FreeBSD sys/amd64/amd64/trap.c:409-492,
 * 851-856; runtime/orbis-xlate/XI.md section 7.
 */
#include <sys/types.h>

#include <compat/sce/sce_xi_trap.h>

bool
sce_xi_trap_excluded(uint64_t addr)
{

	return ((addr >= XI_HOST_HOLE_LO && addr < XI_HOST_HOLE_HI) ||
	    (addr >= XI_HOST_BAND_LO && addr < XI_HOST_BAND_HI));
}

int
sce_xi_trap_map(uint32_t form, uint32_t detail, uint64_t addr, uint64_t rip,
    bool gate_dpl3, uint64_t maxuser, bool fault_resolved, int fault_signo,
    int fault_code, struct sce_xi_trap *trap)
{
	*trap = (struct sce_xi_trap){ .addr = rip, .reason = XI_REFUSE_CTL };
	switch (form) {
	case XI_TRAP_INTN:
		if (detail > 255)
			return (EINVAL);
		/* The translator publishes the native fault RIP, already at INT n. */
		if (!gate_dpl3)
			goto protflt;
		if (detail == 4) {
			trap->signo = SIGFPE;
			trap->code = FPE_INTOVF;
			trap->trapno = SCE_X86_OFLOW;
			break;
		}
		if (detail != 3)
			return (EINVAL);
		/* The DPL-3 breakpoint gate has the EXC 3 result. */
		/* FALLTHROUGH */
	case XI_TRAP_EXC:
		switch (detail) {
		case 0:
			trap->signo = SIGFPE;
			trap->code = FPE_INTDIV;
			trap->trapno = SCE_X86_DIVIDE;
			break;
		case 1:
			trap->signo = SIGTRAP;
			trap->code = TRAP_TRACE;
			trap->trapno = SCE_X86_TRCTRAP;
			break;
		case 3:
			trap->signo = SIGTRAP;
			trap->code = TRAP_BRKPT;
			trap->trapno = SCE_X86_BPTFLT;
			break;
		case 6:
			trap->signo = SIGILL;
			trap->code = ILL_PRVOPC;
			trap->trapno = SCE_X86_PRIVINFLT;
			break;
		case 12:
			/* READ: FreeBSD sys/amd64/amd64/trap.c:409,450-454,
			 * 719-727: RIP, SIGBUS/BUS_ADRERR, native trap number. */
			trap->signo = SIGBUS;
			trap->code = BUS_ADRERR;
			trap->trapno = SCE_X86_STKFLT;
			break;
		case 13:
			goto protflt;
		default:
			/* #MF (16) needs the guest FSW, which XI v2 lacks. */
			return (EINVAL);
		}
		break;
	case XI_TRAP_PRIV:
	case XI_TRAP_NONCANON:
protflt:
		trap->signo = SIGBUS;
		trap->code = BUS_OBJERR;
		trap->trapno = SCE_X86_PROTFLT;
		break;
	case XI_TRAP_PGFLT:
		if (detail != XI_ACC_READ && detail != XI_ACC_WRITE &&
		    detail != XI_ACC_EXEC)
			return (EINVAL);
		trap->addr = addr;
		trap->trapno = SCE_X86_PAGEFLT;
		if (addr >= maxuser) {
			trap->signo = SIGSEGV;
			trap->code = SEGV_MAPERR;
		} else if (fault_resolved) {
			trap->reason = XI_REFUSE_ACCESSIBLE;
			return (EINVAL);
		} else {
			trap->signo = fault_signo;
			trap->code = fault_code;
		}
		break;
	default:
		return (EINVAL);
	}
	trap->reason = 0;
	return (0);
}
