/*-
 * SPDX-License-Identifier: BSD-4-Clause
 *
 * Copyright (c) 2003 Peter Wemm.
 * Copyright (c) 1992 Terrence R. Lambert.
 * Copyright (c) 1982, 1987, 1990 The Regents of the University of California.
 * All rights reserved.
 *
 * This code is derived from software contributed to Berkeley by
 * William Jolitz.
 *
 * Redistribution and use in source and binary forms, with or without
 * modification, are permitted provided that the following conditions
 * are met:
 * 1. Redistributions of source code must retain the above copyright
 *    notice, this list of conditions and the following disclaimer.
 * 2. Redistributions in binary form must reproduce the above copyright
 *    notice, this list of conditions and the following disclaimer in the
 *    documentation and/or other materials provided with the distribution.
 * 3. All advertising materials mentioning features or use of this software
 *    must display the following acknowledgement:
 *	This product includes software developed by the University of
 *	California, Berkeley and its contributors.
 * 4. Neither the name of the University nor the names of its contributors
 *    may be used to endorse or promote products derived from this software
 *    without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE REGENTS AND CONTRIBUTORS ``AS IS'' AND
 * ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
 * IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
 * ARE DISCLAIMED.  IN NO EVENT SHALL THE REGENTS OR CONTRIBUTORS BE LIABLE
 * FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
 * DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS
 * OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
 * HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
 * LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY
 * OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF
 * SUCH DAMAGE.
 */

/*
 * Orbis-only signal delivery and 417, adapted from the pinned native amd64
 * sendsig/sigreturn boundaries above. Native FPU/context helpers own the
 * machine-state implementation. Userspace evidence and assumptions:
 * docs/research/s28-signal-frame.md. Native processes keep native sendsig.
 */
#include <compat/orbis/orbis_freebsd_layout.h>
#include <compat/orbis/orbis_freebsd_class_layout.h>
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/proc.h>
#include <sys/exec.h>
#include <sys/signalvar.h>
#include <sys/syscallsubr.h>
#include <sys/sysent.h>
#include <sys/ucontext.h>
#include <vm/vm.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <machine/frame.h>
#include <machine/fpu.h>
#include <x86/x86_var.h>
#include <machine/md_var.h>
#include <machine/pcb.h>
#include <machine/segments.h>
#include <machine/sigframe.h>
#include <machine/psl.h>
#include <machine/trap.h>
#include <compat/orbis/orbis_proto.h>
#include <compat/orbis/orbis_signal.h>
#include <compat/sce/sce_signal_context.h>

/* ASSUMED: retain the native shared-page trampoline's handler and context
 * offsets. Its executable code only uses those offsets and syscall 417.
 * Its native DWARF register offsets do not describe the Sony context. */
struct orbis_sigframe {
	sig_t handler;
	struct sce_signal_context uc __aligned(16);
	siginfo_t si;
};
_Static_assert(offsetof(struct orbis_sigframe, handler) ==
    offsetof(struct sigframe, sf_ahu), "trampoline handler");
_Static_assert(offsetof(struct orbis_sigframe, uc) ==
    offsetof(struct sigframe, sf_uc), "trampoline context");
_Static_assert(offsetof(struct orbis_sigframe, si) -
    offsetof(struct orbis_sigframe, uc) == 0x500, "measured siginfo offset");
_Static_assert(sizeof(struct trapframe) == offsetof(mcontext_t, mc_len) - 8,
    "trapframe block");
_Static_assert(sizeof(((struct sce_signal_context *)0)->uc_stack) ==
    sizeof(stack_t), "native stack layout size");
_Static_assert(offsetof(ucontext_t, uc_stack) - offsetof(ucontext_t, uc_link) ==
    8, "native ucontext tail order");
_Static_assert(TF_HASSEGS == _MC_HASSEGS, "native segment flag");
_Static_assert(sizeof(sigset_t) == 16, "Sony signal mask");
_Static_assert(sizeof(siginfo_t) == 80, "11.00 siginfo size (ASSUMED tail)");
_Static_assert(offsetof(siginfo_t, si_code) == 8, "Sony siginfo code");
_Static_assert(offsetof(siginfo_t, si_addr) == 0x18, "Sony siginfo address");

void
orbis_sendsig_abi(sig_t catcher, ksiginfo_t *ksi, sigset_t *mask)
{
	struct orbis_sigframe sf, *sfp;
	mcontext_t mc;
	struct thread *td;
	struct proc *p;
	struct pcb *pcb;
	struct sigacts *psp;
	struct trapframe *regs;
	char *sp, *xfpusave;
	size_t xfpusave_len;
	int sig, oonstack;

	td = curthread;
	p = td->td_proc;
	pcb = td->td_pcb;
	psp = p->p_sigacts;
	regs = td->td_frame;
	PROC_LOCK_ASSERT(p, MA_OWNED);
	mtx_assert(&psp->ps_mtx, MA_OWNED);
	sig = ksi->ksi_signo;
	oonstack = sigonstack(regs->tf_rsp);
	memset(&sf, 0, sizeof(sf));
	memset(&mc, 0, sizeof(mc));
	mc.mc_onstack = oonstack;
	/* READ FreeBSD: the contiguous trapframe is the mcontext GPR block.
	 * get_mcontext takes PROC_LOCK itself, already held at this boundary. */
	memcpy(&mc.mc_rdi, regs, sizeof(*regs));
	/* Like native sendsig, do not export FRED event metadata in the
	 * upper bytes of the mcontext selector slots. */
	mc.mc_cs = regs->tf_cs;
	mc.mc_ss = regs->tf_ss;
	get_fpcontext(td, &mc, &xfpusave, &xfpusave_len);
	update_pcb_bases(pcb);
	mc.mc_fsbase = pcb->pcb_fsbase;
	mc.mc_gsbase = pcb->pcb_gsbase;

	/* ASSUMED retail policy: native alternate-stack selection and red zone. */
	if ((td->td_pflags & TDP_ALTSTACK) != 0 && !oonstack &&
	    SIGISMEMBER(psp->ps_sigonstack, sig)) {
		sp = (char *)td->td_sigstk.ss_sp + td->td_sigstk.ss_size;
#ifdef COMPAT_43
		td->td_sigstk.ss_flags |= SS_ONSTACK;
#endif
	} else
		sp = (char *)regs->tf_rsp - 128;
	/* MEASURED: uc % 64 == 0x10; all XSAVE state is inside uc. */
	sfp = (struct orbis_sigframe *)rounddown2((uintptr_t)sp - sizeof(sf), 64);
	sce_signal_context_out(&sf.uc, &mc, xfpusave, xfpusave_len);
	sf.uc.uc_stack.sp = (uintptr_t)td->td_sigstk.ss_sp;
	sf.uc.uc_stack.size = td->td_sigstk.ss_size;
	sf.uc.uc_stack.flags = (td->td_pflags & TDP_ALTSTACK) != 0 ?
	    (oonstack ? SS_ONSTACK : 0) : SS_DISABLE;
	memcpy(sf.uc.sigmask, mask, sizeof(sf.uc.sigmask));
	sf.handler = catcher;
	regs->tf_rdi = sig;
	regs->tf_rdx = (register_t)&sfp->uc;
	regs->tf_rcx = (register_t)ksi->ksi_addr;
	if (SIGISMEMBER(psp->ps_siginfo, sig)) {
		regs->tf_rsi = (register_t)&sfp->si;
		/* READ libkernel consumes code +8 and addr +0x18. ASSUMED:
		 * other siginfo fields keep the native layout and semantics. */
		sf.si = ksi->ksi_info;
		sf.si.si_signo = sig;
	} else
		regs->tf_rsi = ksi->ksi_code;
	mtx_unlock(&psp->ps_mtx);
	PROC_UNLOCK(p);
	if (copyout(&sf, sfp, sizeof(sf)) != 0) {
		PROC_LOCK(p);
		sigexit(td, SIGILL);
	}
	fpstate_drop(td);
	regs->tf_rsp = (register_t)sfp;
	regs->tf_rip = PROC_SIGCODE(p);
	regs->tf_rflags &= ~(PSL_T | PSL_D);
	regs->tf_cs = _ucodesel;
	regs->tf_ds = regs->tf_ss = regs->tf_es = _udatasel;
	regs->tf_fs = _ufssel;
	regs->tf_gs = _ugssel;
	regs->tf_flags = TF_HASSEGS;
	if ((pcb->pcb_flags & PCB_TLSBASE) != 0)
		pcb->pcb_fsbase = pcb->pcb_tlsbase;
	PROC_LOCK(p);
	mtx_lock(&psp->ps_mtx);
}

int
sys_orbis_sigreturn(struct thread *td, struct orbis_sigreturn_args *uap)
{
	struct sce_signal_context uc;
	mcontext_t mc;
	ksiginfo_t ksi;
	sigset_t mask;
	struct trapframe *regs;
	struct pcb *pcb;
	char *xfpustate;
	size_t xfpustate_len;
	int error;

	error = copyin(uap->context, &uc, sizeof(uc));
	if (error != 0)
		return (error);
	/* ASSUMED: 417 accepts the length written by libkernel's save helper;
	 * reserved flags use the native mask, as does native sigreturn. */
	if (uc.len != SCE_MC_LEN || (uc.flags & ~_MC_FLAG_MASK) != 0)
		return (EINVAL);
	sce_signal_context_in(&mc, &uc);
	regs = td->td_frame;
	if (!EFL_SECURE(mc.mc_rflags, regs->tf_rflags) ||
	    (uint64_t)mc.mc_ss > 0xffff || (uint64_t)mc.mc_cs > 0xffff)
		return (EINVAL);
	if (!CS_SECURE(mc.mc_cs)) {
		ksiginfo_init_trap(&ksi);
		ksi.ksi_signo = SIGBUS;
		ksi.ksi_code = BUS_OBJERR;
		ksi.ksi_trapno = T_PROTFLT;
		ksi.ksi_addr = (void *)regs->tf_rip;
		trapsignal(td, &ksi);
		return (EINVAL);
	}
	/* Like native sigreturn, validate/restore FPU state before the frame.
	 * fpusetxstate accepts a short standard extension but does not check
	 * per-component bounds. Never advertise components absent here.
	 * ASSUMED: components above AVX are not restored on larger hosts. */
	xfpustate = NULL;
	xfpustate_len = 0;
	if (use_xsave && cpu_max_ext_state_size > sizeof(struct savefpu)) {
		if ((uc.xstate_bv & ~SCE_XSTATE_MASK) != 0)
			return (EINVAL);
		xfpustate = (char *)&uc.xstate_bv;
		xfpustate_len = MIN(SCE_XFP_SIZE,
		    cpu_max_ext_state_size - sizeof(struct savefpu));
	}
	/* get_fpcontext still uses FPFMT_XMM without XSAVE; in that case
	 * pass NULL/0 and let set_fpcontext restore only the legacy area. */
	error = set_fpcontext(td, &mc, xfpustate, xfpustate_len);
	if (error != 0)
		return (error);
	memcpy(regs, &mc.mc_rdi, sizeof(*regs));
	pcb = td->td_pcb;
	update_pcb_bases(pcb);
	pcb->pcb_fsbase = mc.mc_fsbase;
	pcb->pcb_gsbase = mc.mc_gsbase;
#ifdef COMPAT_43
	if (uc.onstack & 1)
		td->td_sigstk.ss_flags |= SS_ONSTACK;
	else
		td->td_sigstk.ss_flags &= ~SS_ONSTACK;
#endif
	memcpy(&mask, uc.sigmask, sizeof(mask));
	/* ASSUMED retail policy: native unmaskable signals and pending ASTs. */
	kern_sigprocmask(td, SIG_SETMASK, &mask, NULL, 0);
	return (EJUSTRETURN);
}
