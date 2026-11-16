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
#include <sys/sdt.h>
#include <sys/exec.h>
#include <sys/signalvar.h>
#include <sys/syscallsubr.h>
#include <sys/sysent.h>
#include <sys/ucontext.h>
#include <vm/vm.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <machine/frame.h>
#if defined(__amd64__)
#include <machine/fpu.h>
#include <x86/x86_var.h>
#include <machine/md_var.h>
#include <machine/pcb.h>
#include <machine/segments.h>
#include <machine/sigframe.h>
#include <machine/psl.h>
#include <machine/trap.h>
#endif
#include <compat/sce/sce.h>
#include <compat/sce/sce_xi_md.h>
#include <compat/orbis/orbis_proto.h>
#include <compat/orbis/orbis_signal.h>
#include <compat/sce/sce_xi.h>
#include <compat/sce/sce_xi_trap.h>
#define SCE_SIGNAL_XI_ADAPTER 1
#include <compat/sce/sce_signal_context.h>

/* W: borrowed snapshots, valid only during the probe. No guest assertions. */
SDT_PROVIDER_DECLARE(sce);
SDT_PROBE_DEFINE5(sce, xi, , m3__frame, "uintptr_t", "uintptr_t",
    "uint64_t", "uintptr_t", "int");
SDT_PROBE_DEFINE2(sce, xi, , m3__context, "uintptr_t", "int");
SDT_PROBE_DEFINE1(sce, xi, , m3__resume, "uintptr_t");

/* ASSUMED: retain the native shared-page trampoline's handler and context
 * offsets. Its executable code only uses those offsets and syscall 417.
 * Its native DWARF register offsets do not describe the Sony context. */
struct orbis_sigframe {
	sig_t handler;
	struct sce_signal_context uc __aligned(16);
	siginfo_t si;
};
/* The A1 own x86 trampoline uses these two offsets on either host. */
_Static_assert(offsetof(struct orbis_sigframe, handler) == 0, "XI trampoline handler");
_Static_assert(offsetof(struct orbis_sigframe, uc) == 16, "XI trampoline context");
#if defined(__amd64__)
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
#endif
_Static_assert(sizeof(sigset_t) == 16, "Sony signal mask");
_Static_assert(sizeof(siginfo_t) == 80, "11.00 siginfo size (ASSUMED tail)");

static bool
orbis_signal_onstack(uint64_t rsp, const stack_t *ss, bool enabled)
{
	return (enabled && rsp >= (uintptr_t)ss->ss_sp &&
	    rsp - (uintptr_t)ss->ss_sp < ss->ss_size);
}

static uintptr_t
orbis_signal_frame_address(uint64_t rsp, const stack_t *ss, bool use_alt)
{
	uint64_t top;

	if (use_alt) {
		top = (uintptr_t)ss->ss_sp + ss->ss_size;
		if (top < (uintptr_t)ss->ss_sp)
			return (0);
	} else {
		if (rsp < 128)
			return (0);
		top = rsp - 128;
	}
	if (top < sizeof(struct orbis_sigframe))
		return (0);
	return (rounddown2(top - sizeof(struct orbis_sigframe), 64));
}

static void
orbis_signal_frame_payload(struct orbis_sigframe *sf, sig_t catcher,
    const ksiginfo_t *ksi, const sigset_t *mask, const stack_t *ss,
    bool enabled, bool onstack, bool siginfo)
{
	sf->uc.onstack = onstack;
	sf->uc.uc_stack.sp = (uintptr_t)ss->ss_sp;
	sf->uc.uc_stack.size = ss->ss_size;
	sf->uc.uc_stack.flags = enabled ? (onstack ? SS_ONSTACK : 0) : SS_DISABLE;
	memcpy(sf->uc.sigmask, mask, sizeof(sf->uc.sigmask));
	sf->handler = catcher;
	if (siginfo) {
		sf->si = ksi->ksi_info;
		sf->si.si_signo = ksi->ksi_signo;
	}
}

#if defined(__amd64__)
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
	char *xfpusave;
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
#ifdef COMPAT_43
		td->td_sigstk.ss_flags |= SS_ONSTACK;
#endif
	}
	/* MEASURED: uc % 64 == 0x10; all XSAVE state is inside uc. */
	sfp = (void *)orbis_signal_frame_address(regs->tf_rsp, &td->td_sigstk,
	    (td->td_pflags & TDP_ALTSTACK) != 0 && !oonstack &&
	    SIGISMEMBER(psp->ps_sigonstack, sig));
	sce_signal_context_out(&sf.uc, &mc, xfpusave, xfpusave_len);
	orbis_signal_frame_payload(&sf, catcher, ksi, mask, &td->td_sigstk,
	    (td->td_pflags & TDP_ALTSTACK) != 0, oonstack,
	    SIGISMEMBER(psp->ps_siginfo, sig));
	regs->tf_rdi = sig;
	regs->tf_rdx = (register_t)&sfp->uc;
	regs->tf_rcx = (register_t)ksi->ksi_addr;
	if (SIGISMEMBER(psp->ps_siginfo, sig)) {
		regs->tf_rsi = (register_t)&sfp->si;
	} else
		regs->tf_rsi = ksi->ksi_code;
	mtx_unlock(&psp->ps_mtx);
	PROC_UNLOCK(p);
	if (sfp == NULL || copyout(&sf, sfp, sizeof(sf)) != 0) {
		PROC_LOCK(p);
		sigexit(td, SIGILL);
	}
	SDT_PROBE5(sce, xi, , m3__frame, (uintptr_t)&sf.uc,
	    (uintptr_t)ksi, 0, (uintptr_t)&sfp->uc, 0);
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

#endif

/* Guest-only builder; K has already committed native mask/reset bookkeeping.
 * No guest register, selector, base or FP byte enters host machine state. */
int
orbis_xi_sendsig(struct thread *td, struct xi_ctx *ctx,
    const struct sce_xi_signal_event *event, const stack_t *ss)
{
	struct orbis_sigframe sf;
	struct xi_ctx next = *ctx;
	struct sce_signal_xi_policy policy = {
		.maxuser = XI_GUEST_LIMIT(td->td_proc->p_sysent),
		.user_flags = XI_X86_USER, .userchange = XI_X86_USERCHANGE,
		.mxcsr_mask = XI_X86_MXCSR_MASK,
		.cs = XI_X86_CS, .ss = XI_X86_SS, .fs = XI_X86_FS, .gs = XI_X86_GS
	};
	uintptr_t frame;
	uint64_t tlsbase;
	bool enabled, onstack;

	PROC_LOCK_ASSERT(td->td_proc, MA_NOTOWNED);
	if (sce_signal_xi_validate(&next, &policy) != 0 ||
	    event->sequence == 0 || event->sequence == UINT64_MAX)
		return (EINVAL);
	enabled = (ss->ss_flags & SS_DISABLE) == 0;
	onstack = orbis_signal_onstack(next.xc_gpr[4], ss, enabled);
	frame = orbis_signal_frame_address(next.xc_gpr[4], ss,
	    enabled && !onstack && (event->action_flags & SA_ONSTACK) != 0);
	if (frame == 0 || !sce_signal_xi_address(frame, policy.maxuser) ||
	    sizeof(sf) > policy.maxuser - frame ||
	    sce_xi_guest_va(td, frame, frame + sizeof(sf)) != 0)
		goto stack_failure;
	if (event->guest_trap) {
		next.xc_trapno = event->ksi.ksi_trapno;
		next.xc_err = event->err;
		/* The exact guest image carries the architectural fault address.
		 * Signal-specific si_addr can instead name the instruction. */
		next.xc_fault_addr = event->fault_addr;
#if defined(SCE_HOST_ARM64)
		/* x86 sets RF in the saved image for faults, including #UD and
		 * #PF, but not for debug/breakpoint/overflow traps. ESR has no
		 * equivalent. Never copy host SPSR bits into the guest image.
		 * Retiring RF belongs to execution: another frame can be built
		 * before the trampoline has executed its first instruction. */
		if (next.xc_trapno != SCE_X86_BPTFLT &&
		    next.xc_trapno != SCE_X86_TRCTRAP &&
		    next.xc_trapno != SCE_X86_OFLOW)
			next.xc_rflags |= 0x10000;
#endif
	}
	memset(&sf, 0, sizeof(sf));
	sce_signal_xi_fp_normalize(&next, &policy);
	sce_signal_xi_out(&sf.uc, &next);
	orbis_signal_frame_payload(&sf, event->catcher, &event->ksi,
	    &event->returnmask, ss, enabled, onstack,
	    (event->action_flags & SA_SIGINFO) != 0);
	if (copyout(&sf, (void *)frame, sizeof(sf)) != 0)
		goto stack_failure;
	SDT_PROBE5(sce, xi, , m3__frame, (uintptr_t)&sf.uc,
	    (uintptr_t)&event->ksi, event->sequence,
	    frame + offsetof(struct orbis_sigframe, uc), 1);
	next.xc_gpr[7] = event->ksi.ksi_signo;
	next.xc_gpr[2] = frame + offsetof(struct orbis_sigframe, uc);
	next.xc_gpr[1] = (uintptr_t)event->ksi.ksi_addr;
	next.xc_gpr[6] = (event->action_flags & SA_SIGINFO) != 0 ?
	    frame + offsetof(struct orbis_sigframe, si) : event->ksi.ksi_code;
	next.xc_gpr[4] = frame;
#if defined(SCE_HOST_ARM64)
	next.xc_rip = XI_GUEST_MAXUSER - SCE_PAGE_SIZE +
	    XI_X86_SIGCODE_OFFSET;
#else
	next.xc_rip = PROC_SIGCODE(td->td_proc);
#endif
	next.xc_rflags &= ~(XI_X86_TRACE | XI_X86_DIRECTION);
	next.xc_cs = XI_X86_CS;
	next.xc_ds = next.xc_ss = next.xc_es = XI_X86_SS;
	next.xc_fs = XI_X86_FS;
	next.xc_gs = XI_X86_GS;
	if (sce_thread_xi_tlsbase(td, &tlsbase))
		next.xc_fsbase = tlsbase;
	next.xc_mc_flags = XI_X86_HASSEGS;
	next.xc_state_kind = XI_STATE_ASYNC;
	next.xc_event_seq = event->sequence;
	next.xc_aux[0] = next.xc_aux[1] = 0;
	sce_signal_xi_fp_init(&next, 0x9fc0, &policy);
	/* Publish is K's responsibility; consume the record only after success. */
	next.xc_ret = 0;
	*ctx = next;
	return (0);
stack_failure:
	PROC_LOCK(td->td_proc);
	sigexit(td, SIGILL);
	return (EFAULT); /* NOTREACHED: native signal-stack failure policy */
}

#if defined(__amd64__)
/* Observation-only path, using the same native capture as sendsig. */
static void
orbis_signal_m3_return(struct thread *td, struct sce_signal_context *accepted)
{
	struct sce_signal_context uc = *accepted;
	struct trapframe *regs = td->td_frame;
	struct pcb *pcb = td->td_pcb;
	mcontext_t mc;
	char *xfpustate;
	size_t xfpustate_len;

	/* Context tail describes actual mask/stack ownership, including ignored
	 * uc_stack edits and unmaskable bits stripped by kern_sigprocmask. */
	memcpy(uc.sigmask, &td->td_sigmask, sizeof(uc.sigmask));
	uc.uc_stack.sp = (uintptr_t)td->td_sigstk.ss_sp;
	uc.uc_stack.size = td->td_sigstk.ss_size;
	uc.uc_stack.flags = (td->td_pflags & TDP_ALTSTACK) == 0 ? SS_DISABLE :
	    (orbis_signal_onstack(regs->tf_rsp, &td->td_sigstk, true) ? SS_ONSTACK : 0);
	SDT_PROBE2(sce, xi, , m3__context, (uintptr_t)&uc, 0);
	/* W: sample the RESTORED native machine, including real FPU state.
	 * No new machine-state mechanism; reuse the sendsig capture boundary.
	 * Only tracing runs pay for this second capture. */
	if (SDT_PROBES_ENABLED()) {
		memset(&mc, 0, sizeof(mc));
		memcpy(&mc.mc_rdi, regs, sizeof(*regs));
		mc.mc_cs = regs->tf_cs;
		mc.mc_ss = regs->tf_ss;
		get_fpcontext(td, &mc, &xfpustate, &xfpustate_len);
		mc.mc_fsbase = pcb->pcb_fsbase;
		mc.mc_gsbase = pcb->pcb_gsbase;
		sce_signal_context_out(&uc, &mc, xfpustate, xfpustate_len);
		memcpy(uc.sigmask, &td->td_sigmask, sizeof(uc.sigmask));
		uc.uc_stack.sp = (uintptr_t)td->td_sigstk.ss_sp;
		uc.uc_stack.size = td->td_sigstk.ss_size;
		uc.uc_stack.flags = (td->td_pflags & TDP_ALTSTACK) == 0 ? SS_DISABLE :
		    (orbis_signal_onstack(regs->tf_rsp, &td->td_sigstk, true) ? SS_ONSTACK : 0);
		SDT_PROBE1(sce, xi, , m3__resume, (uintptr_t)&uc);
	}
}

#endif

int
sys_orbis_sigreturn(struct thread *td, struct orbis_sigreturn_args *uap)
{
#if defined(SCE_HOST_ARM64)
	if (sce_xi_translated(td->td_proc))
		return (sce_xi_sigreturn(td, uap));
	return (ENOEXEC);
#else

	struct sce_signal_context uc;
	mcontext_t mc;
	ksiginfo_t ksi;
	sigset_t mask;
	struct trapframe *regs;
	struct pcb *pcb;
	char *xfpustate;
	size_t xfpustate_len;
	int error;

	/* Keep the real sysent identity (including systrace entry/return IDs).
	 * Guest 417 restores XI state; native Orbis still restores its frame. */
	if (sce_xi_translated(td->td_proc))
		return (sce_xi_sigreturn(td, uap));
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
	if (SDT_PROBES_ENABLED())
		orbis_signal_m3_return(td, &uc);
	return (EJUSTRETURN);
#endif
}
