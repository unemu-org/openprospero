/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * XI v5 amd64 native host transport. Guest frames never pass through here.
 * Native layout/save/restore discipline follows stable/15 exec_machdep.c;
 * registered stacks/trampolines replace native SA_ONSTACK and PROC_SIGCODE.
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
#include <machine/fpu.h>
#include <machine/frame.h>
#include <machine/md_var.h>
#include <machine/pcb.h>
#include <machine/psl.h>
#include <machine/segments.h>
#include <machine/sigframe.h>
#include <vm/vm.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_xi_signal_lifecycle.h>

MALLOC_DECLARE(M_XI_SIGNAL);
SDT_PROVIDER_DECLARE(sce);
/* Keep inherited token/reason positions; v2 also binds the registration. */
SDT_PROBE_DEFINE3(sce, xi, , m3__host, "uint64_t", "uint32_t", "uint64_t");
SDT_PROBE_DEFINE2(sce, xi, , m3__hostreturn, "uint64_t", "int");

struct xi_native_host {
	struct sce_xi_signal_lifecycle lifecycle;
	struct sigframe saved;
	ucontext_t input;
	uint64_t frame, event, extension, original_tf_flags, tlsbase;
	bool has_tlsbase;
	size_t extension_size;
	char *saved_extension, *input_extension;
};

struct sce_xi_signal_lifecycle *
sce_xi_host_lifecycle(struct sce_xi_sigstate *ss)
{
	return (&((struct xi_native_host *)ss->host)->lifecycle);
}

/* Native sigreturn uses this exact contiguous trapframe/mcontext prefix. */
_Static_assert(offsetof(mcontext_t, mc_len) - offsetof(mcontext_t, mc_rdi) ==
    sizeof(struct trapframe), "native host trapframe prefix");
_Static_assert(offsetof(struct sigframe, sf_uc) % _Alignof(ucontext_t) == 0,
    "native ucontext alignment");

int
sce_xi_host_alloc(struct sce_xi_sigstate *ss)
{
	struct xi_native_host *host;
	size_t extra, required;

	extra = cpu_max_ext_state_size > sizeof(struct savefpu) ?
	    cpu_max_ext_state_size - sizeof(struct savefpu) : 0;
	required = sizeof(struct sigframe) + extra + sizeof(struct xi_host_event) +
	    63 + 15 + 128 + 4096;
	if (required > XI_HOST_STACK_SIZE)
		return (ENOMEM);
	host = malloc(sizeof(*host) + 2 * extra, M_XI_SIGNAL, M_WAITOK | M_ZERO);
	host->saved_extension = (char *)(host + 1);
	host->input_extension = host->saved_extension + extra;
	ss->host = host;
	return (0);
}

void
sce_xi_host_free(struct sce_xi_sigstate *ss)
{
	struct xi_native_host *host = ss->host;

	if (host != NULL) {
		explicit_bzero(host, sizeof(*host) + 2 *
		    (cpu_max_ext_state_size > sizeof(struct savefpu) ?
		    cpu_max_ext_state_size - sizeof(struct savefpu) : 0));
		free(host, M_XI_SIGNAL);
		ss->host = NULL;
	}
}

int
sce_xi_host_build(struct thread *td, struct sce_xi_sigstate *ss,
    uint32_t reason, const struct ksiginfo *ksi)
{
	struct xi_native_host *host = ss->host;
	struct sigframe *sf = &host->saved;
	struct xi_host_event event;
	struct trapframe frame;
	struct pcb *pcb = td->td_pcb;
	char *extension;
	uint64_t top;
	int error;

	PROC_LOCK_ASSERT(td->td_proc, MA_NOTOWNED);
	PROC_LOCK(td->td_proc);
	if (!host->lifecycle.building || host->lifecycle.frozen ||
	    !ss->ready || ss->owner != td || ss->token != 0 ||
	    ss->host_sequence == UINT64_MAX) {
		PROC_UNLOCK(td->td_proc);
		return (EINVAL);
	}
	PROC_UNLOCK(td->td_proc);
	bzero(sf, sizeof(*sf));
	host->original_tf_flags = td->td_frame->tf_flags;
	host->tlsbase = pcb->pcb_tlsbase;
	host->has_tlsbase = (pcb->pcb_flags & PCB_TLSBASE) != 0;
	bcopy(td->td_frame, &sf->sf_uc.uc_mcontext.mc_rdi, sizeof(frame));
	/* Native selectors exclude FRED event metadata in the upper bytes. */
	sf->sf_uc.uc_mcontext.mc_cs = td->td_frame->tf_cs;
	sf->sf_uc.uc_mcontext.mc_ss = td->td_frame->tf_ss;
	sf->sf_uc.uc_mcontext.mc_len = sizeof(mcontext_t);
	get_fpcontext(td, &sf->sf_uc.uc_mcontext, &extension,
	    &host->extension_size);
	if (extension != NULL)
		bcopy(extension, host->saved_extension, host->extension_size);
	update_pcb_bases(pcb);
	sf->sf_uc.uc_mcontext.mc_fsbase = pcb->pcb_fsbase;
	sf->sf_uc.uc_mcontext.mc_gsbase = pcb->pcb_gsbase;
	/* Never interpret the guest's native td_sigstk as a host stack. */
	sf->sf_uc.uc_stack.ss_flags = SS_DISABLE;
	PROC_LOCK(td->td_proc);
	sf->sf_uc.uc_sigmask = td->td_sigmask;
	PROC_UNLOCK(td->td_proc);
	top = ss->reg.xr_host_stack_lo + XI_HOST_STACK_SIZE - 128;
	host->extension = (top - host->extension_size) & ~63UL;
	host->frame = (host->extension - sizeof(*sf)) & ~15UL;
	host->event = (host->frame - sizeof(event)) & ~15UL;
	if (host->event < ss->reg.xr_host_stack_lo + 4096)
		return (ENOMEM);
	if (host->extension_size != 0)
		sf->sf_uc.uc_mcontext.mc_xfpustate = host->extension;
	sf->sf_ahu.sf_handler = (void (*)(int))ss->reg.xr_upcall;
	/* Remote suspend admission only touches PROC-protected reasons. Publish
	 * transport identity under that same lock; native scratch stays owner-only. */
	PROC_LOCK(td->td_proc);
	ss->host_sequence++;
	ss->token = ss->generation ^ ss->host_sequence;
	if (ss->token == 0)
		ss->token = ss->generation;
	ss->host_context = host->frame + offsetof(struct sigframe, sf_uc);
	ss->host_reason = reason;
	bzero(&event, sizeof(event));
	event.xh_size = sizeof(event);
	event.xh_version = XI_VERSION;
	event.xh_reason = reason;
	event.xh_token = ss->token;
	event.xh_sequence = ss->host_sequence;
	event.xh_tid = (uint32_t)td->td_tid;
	event.xh_host_context = ss->host_context;
	PROC_UNLOCK(td->td_proc);
	if (ksi != NULL) {
		event.xh_signo = ksi->ksi_signo;
		event.xh_code = ksi->ksi_code;
		event.xh_addr = (uint64_t)ksi->ksi_addr;
		sf->sf_si = ksi->ksi_info;
	}
	error = copyout(sf, (void *)host->frame, sizeof(*sf));
	if (error == 0 && host->extension_size != 0)
		error = copyout(host->saved_extension, (void *)host->extension,
		    host->extension_size);
	if (error == 0)
		error = copyout(&event, (void *)host->event, sizeof(event));
	if (error != 0)
		return (error); /* caller takes named terminal path; no partial return */
	/* Publish the host entry only after all outputs are coherent. The own
	 * assembly trampoline receives RDI and establishes C call alignment. */
	frame = *td->td_frame;
	frame.tf_rdi = host->event;
	frame.tf_rsp = host->event;
	frame.tf_rip = ss->reg.xr_trampoline;
	frame.tf_rflags &= ~(PSL_T | PSL_D);
	frame.tf_cs = _ucodesel;
	frame.tf_ss = frame.tf_ds = frame.tf_es = _udatasel;
	frame.tf_fs = _ufssel;
	frame.tf_gs = _ugssel;
	frame.tf_flags = TF_HASSEGS;
	fpstate_drop(td);
	*td->td_frame = frame;
	PROC_LOCK(td->td_proc);
	host->lifecycle.building = false;
	sce_xi_lifecycle_progress_locked(td->td_proc);
	PROC_UNLOCK(td->td_proc);
	/* Match native sendsig: callbacks use runtime TLS, while CTL5 restores
	 * the interrupted FS base captured in saved.sf_uc above. */
	if ((pcb->pcb_flags & PCB_TLSBASE) != 0)
		pcb->pcb_fsbase = pcb->pcb_tlsbase;
	set_pcb_flags(pcb, PCB_FULL_IRET);
	SDT_PROBE3(sce, xi, , m3__host, event.xh_token, reason, ss->generation);
	return (0);
}

static bool
xi_host_stack_pointer(uint64_t sp)
{
	return ((sp >= XI_HOST_HOLE_LO && sp < XI_HOST_HOLE_HI) ||
	    (sp >= XI_HOST_BAND_LO && sp < XI_HOST_BAND_HI));
}

int
sce_xi_host_restore(struct thread *td, struct sce_xi_sigstate *ss,
    uint64_t context)
{
	struct xi_native_host *host = ss->host;
	ucontext_t normalized;
	mcontext_t *mc = &host->input.uc_mcontext;
	mcontext_t *saved = &host->saved.sf_uc.uc_mcontext;
	struct trapframe frame;
	int error;

	PROC_LOCK_ASSERT(td->td_proc, MA_NOTOWNED);
	if (context != ss->host_context)
		return (EINVAL);
	error = copyin((void *)context, &host->input, sizeof(host->input));
	if (error != 0)
		return (error);
	/* Native architectural validation, without sys_sigreturn's second
	 * copyin, CS-error trapsignal or restoration of its stale mask. */
	if (mc->mc_len != sizeof(*mc) || (mc->mc_flags & ~_MC_FLAG_MASK) != 0 ||
	    !EFL_SECURE(mc->mc_rflags, saved->mc_rflags) ||
	    (uint64_t)mc->mc_cs > UINT16_MAX ||
	    (uint64_t)mc->mc_ss > UINT16_MAX ||
	    !CS_SECURE(mc->mc_cs))
		return (EINVAL);
	normalized = host->input;
	if (ss->host_reason == XI_HOST_FAULT) {
		if (!sce_xi_host_code(td, mc->mc_rip) ||
		    !xi_host_stack_pointer(mc->mc_rsp))
			return (EINVAL);
		/* Exactly x86jit's one-frame recovery output; R11 is scratch too. */
#define XI_RECOVERY_FIELD(field) normalized.uc_mcontext.field = saved->field
		XI_RECOVERY_FIELD(mc_rip); XI_RECOVERY_FIELD(mc_rsp);
		XI_RECOVERY_FIELD(mc_rbp); XI_RECOVERY_FIELD(mc_rbx);
		XI_RECOVERY_FIELD(mc_r12); XI_RECOVERY_FIELD(mc_r13);
		XI_RECOVERY_FIELD(mc_r14); XI_RECOVERY_FIELD(mc_r15);
		XI_RECOVERY_FIELD(mc_r11);
#undef XI_RECOVERY_FIELD
	}
	/* ASYNC edits nothing. Both paths retain captured FP, bases, selectors,
	 * flags, unrelated GPRs and native metadata. Guest masks never come
	 * from user host transport. Copy extension once, then compare privately. */
	if (memcmp(&normalized, &host->saved.sf_uc, sizeof(normalized)) != 0)
		return (EINVAL);
	if (host->extension_size != 0) {
		error = copyin((void *)host->extension, host->input_extension,
		    host->extension_size);
		if (error != 0)
			return (error);
		if (memcmp(host->input_extension, host->saved_extension,
		    host->extension_size) != 0)
			return (EINVAL);
	}
	bcopy(&mc->mc_rdi, &frame, sizeof(frame));
	/* get_fpcontext adds mcontext-only extension bits to mc_flags. */
	frame.tf_flags = host->original_tf_flags;
	PROC_LOCK(td->td_proc);
	/* No mask restore at all: live native guest mask survives atomically.
	 * The native helper receives only our captured, validated FP image. */
	error = set_fpcontext(td, saved, host->extension_size != 0 ?
	    host->saved_extension : NULL,
	    host->extension_size);
	if (error == 0) {
		*td->td_frame = frame;
		update_pcb_bases(td->td_pcb);
		td->td_pcb->pcb_fsbase = saved->mc_fsbase;
		td->td_pcb->pcb_gsbase = saved->mc_gsbase;
		td->td_pcb->pcb_tlsbase = host->tlsbase;
		if (host->has_tlsbase)
			set_pcb_flags(td->td_pcb, PCB_TLSBASE);
		else
			clear_pcb_flags(td->td_pcb, PCB_TLSBASE);
		set_pcb_flags(td->td_pcb, PCB_FULL_IRET);
		ss->token = ss->host_context = 0;
		sce_xi_lifecycle_progress_locked(td->td_proc);
	}
	PROC_UNLOCK(td->td_proc);
	return (error == 0 ? EJUSTRETURN : error);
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
