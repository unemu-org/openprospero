/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * A1 native ARM host transport. The saved context is never a Sony frame.
 * ESR/FAR occupy private mc_spare[0..1], mirrored by the runtime extractor.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/sdt.h>
#include <sys/signalvar.h>
#include <sys/ucontext.h>
#include <machine/frame.h>
#include <machine/pcb.h>
#include <machine/armreg.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_xi_signal_lifecycle.h>

MALLOC_DECLARE(M_XI_SIGNAL);
SDT_PROVIDER_DECLARE(sce);
SDT_PROBE_DEFINE3(sce, xi, , m3__host, "uint64_t", "uint32_t", "uint64_t");
SDT_PROBE_DEFINE2(sce, xi, , m3__hostreturn, "uint64_t", "int");

struct xi_native_host {
	struct sce_xi_signal_lifecycle lifecycle;
	ucontext_t saved, input;
	struct trapframe frame;
	uint64_t event;
};

struct sce_xi_signal_lifecycle *
sce_xi_host_lifecycle(struct sce_xi_sigstate *ss)
{
	return (&((struct xi_native_host *)ss->host)->lifecycle);
}

int
sce_xi_host_alloc(struct sce_xi_sigstate *ss)
{
	ss->host = malloc(sizeof(struct xi_native_host), M_XI_SIGNAL,
	    M_WAITOK | M_ZERO);
	return (0);
}

void
sce_xi_host_free(struct sce_xi_sigstate *ss)
{
	if (ss->host != NULL) {
		explicit_bzero(ss->host, sizeof(struct xi_native_host));
		free(ss->host, M_XI_SIGNAL);
		ss->host = NULL;
	}
}

int
sce_xi_host_build(struct thread *td, struct sce_xi_sigstate *ss,
    uint32_t reason, const struct ksiginfo *ksi)
{
	struct xi_native_host *host = ss->host;
	struct xi_host_event event;
	uint64_t context;
	int error;

	PROC_LOCK_ASSERT(td->td_proc, MA_NOTOWNED);
	/* A1's fixed FP transport has no SVE extension. Never truncate one. */
	if (td->td_pcb->pcb_svesaved != NULL)
		return (EOPNOTSUPP);
	PROC_LOCK(td->td_proc);
	if (!host->lifecycle.building || host->lifecycle.frozen ||
	    !ss->ready || ss->owner != td || ss->token != 0 ||
	    ss->host_sequence == UINT64_MAX) {
		PROC_UNLOCK(td->td_proc);
		return (EINVAL);
	}
	PROC_UNLOCK(td->td_proc);
	bzero(&host->saved, sizeof(host->saved));
	host->frame = *td->td_frame;
	error = get_mcontext(td, &host->saved.uc_mcontext, 0);
	if (error != 0)
		return (error);
	/* Native mcontext lacks abort syndrome/address. These are labelled
	 * host evidence, not a projected x86 error code or guest registers. */
	host->saved.uc_mcontext.mc_spare[0] = host->frame.tf_esr;
	host->saved.uc_mcontext.mc_spare[1] = host->frame.tf_far;
	host->saved.uc_stack.ss_flags = SS_DISABLE;
	context = (ss->reg.xr_host_stack_lo + XI_HOST_STACK_SIZE -
	    sizeof(ucontext_t)) & ~15UL;
	host->event = (context - sizeof(event)) & ~15UL;
	if (host->event < ss->reg.xr_host_stack_lo + PAGE_SIZE + 4096)
		return (ENOMEM);
	PROC_LOCK(td->td_proc);
	host->saved.uc_sigmask = td->td_sigmask;
	ss->host_sequence++;
	ss->token = ss->generation ^ ss->host_sequence;
	if (ss->token == 0)
		ss->token = ss->generation;
	ss->host_context = context;
	ss->host_reason = reason;
	event = (struct xi_host_event) {
		.xh_size = sizeof(event), .xh_version = XI_VERSION,
		.xh_reason = reason, .xh_token = ss->token,
		.xh_sequence = ss->host_sequence, .xh_tid = td->td_tid,
		.xh_host_context = context
	};
	PROC_UNLOCK(td->td_proc);
	if (ksi != NULL) {
		event.xh_signo = ksi->ksi_signo;
		event.xh_code = ksi->ksi_code;
		event.xh_addr = (uint64_t)ksi->ksi_addr;
	}
	error = copyout(&host->saved, (void *)context, sizeof(host->saved));
	if (error == 0)
		error = copyout(&event, (void *)host->event, sizeof(event));
	if (error != 0)
		return (error);
	/* Preserve runtime TPIDR/TLS and FP control. Callback C uses only
	 * integer registers; Rust's recovery boundary saves/restores FP. */
	td->td_frame->tf_x[0] = host->event;
	td->td_frame->tf_sp = host->event;
	td->td_frame->tf_elr = ss->reg.xr_trampoline;
	td->td_frame->tf_lr = 0;
	PROC_LOCK(td->td_proc);
	host->lifecycle.building = false;
	sce_xi_lifecycle_progress_locked(td->td_proc);
	PROC_UNLOCK(td->td_proc);
	SDT_PROBE3(sce, xi, , m3__host, event.xh_token, reason, ss->generation);
	return (0);
}

static bool
xi_host_stack_pointer(uint64_t sp)
{
	return ((sp & 15) == 0 &&
	    ((sp >= XI_HOST_HOLE_LO && sp < XI_HOST_HOLE_HI) ||
	    (sp >= XI_HOST_BAND_LO && sp < XI_HOST_BAND_HI)));
}

int
sce_xi_host_restore(struct thread *td, struct sce_xi_sigstate *ss,
    uint64_t context)
{
	struct xi_native_host *host = ss->host;
	ucontext_t normalized;
	mcontext_t *mc = &host->input.uc_mcontext;
	const mcontext_t *saved = &host->saved.uc_mcontext;
	int error;

	PROC_LOCK_ASSERT(td->td_proc, MA_NOTOWNED);
	if (context != ss->host_context)
		return (EINVAL);
	error = copyin((void *)context, &host->input, sizeof(host->input));
	if (error != 0)
		return (error);
	normalized = host->input;
	if (ss->host_reason == XI_HOST_FAULT) {
		if ((mc->mc_gpregs.gp_elr & 3) != 0 ||
		    !sce_xi_host_code(td, mc->mc_gpregs.gp_elr) ||
		    !xi_host_stack_pointer(mc->mc_gpregs.gp_sp))
			return (EINVAL);
		/* x86jit's one-frame ARM recovery output: PC/SP/FP/LR,
		 * x19..x28 and the ABI-preserved low halves of d8..d15. */
		normalized.uc_mcontext.mc_gpregs.gp_elr = saved->mc_gpregs.gp_elr;
		normalized.uc_mcontext.mc_gpregs.gp_sp = saved->mc_gpregs.gp_sp;
		normalized.uc_mcontext.mc_gpregs.gp_lr = saved->mc_gpregs.gp_lr;
		normalized.uc_mcontext.mc_gpregs.gp_x[9] = saved->mc_gpregs.gp_x[9];
		for (int i = 19; i <= 29; i++)
			normalized.uc_mcontext.mc_gpregs.gp_x[i] = saved->mc_gpregs.gp_x[i];
		for (int i = 8; i <= 15; i++) {
			uint64_t *dst = (uint64_t *)&normalized.uc_mcontext.mc_fpregs.fp_q[i];
			const uint64_t *src = (const uint64_t *)&saved->mc_fpregs.fp_q[i];
			dst[0] = src[0];
		}
	}
	/* ASYNC may edit nothing. Neither path may change FPCR/FPSR, masks,
	 * TLS, SPSR or metadata. Compare one kernel-private copy. */
	if (memcmp(&normalized, &host->saved, sizeof(normalized)) != 0)
		return (EINVAL);
	/* mc_ptr is zero; no user extension traversal or second copyin. */
	error = set_mcontext(td, mc);
	if (error != 0)
		return (error);
	td->td_frame->tf_esr = host->frame.tf_esr;
	td->td_frame->tf_far = host->frame.tf_far;
	PROC_LOCK(td->td_proc);
	ss->token = ss->host_context = 0;
	sce_xi_lifecycle_progress_locked(td->td_proc);
	PROC_UNLOCK(td->td_proc);
	return (EJUSTRETURN);
}

int
sce_xi_host_sigreturn(struct thread *td, void *args)
{
	syscallarg_t *a = args;
	struct sce_xi_sigstate *ss;
	int error;

	PROC_LOCK(td->td_proc);
	ss = sce_thread_xi_signal_locked(td);
	if (ss == NULL || !ss->ready)
		error = EPROTO;
	else if (ss->owner != td || ss->generation == 0 || a[0] == 0 ||
	    ss->token != a[0] || ss->host_context != a[1])
		error = EINVAL;
	else
		error = 0;
	PROC_UNLOCK(td->td_proc);
	if (error != 0)
		return (error);
	error = sce_xi_host_restore(td, ss, a[1]);
	SDT_PROBE2(sce, xi, , m3__hostreturn, a[0],
	    error == EJUSTRETURN ? 0 : error);
	return (error);
}
