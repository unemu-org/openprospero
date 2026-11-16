/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * XI v5 host transport, admissions and guest-only frame/return adapters.
 * READ: runtime/orbis-xlate/XI.md section 7. Guest dispositions stay real;
 * no native call here installs a handler, changes a mask or sets an altstack.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/mutex.h>
#include <sys/malloc.h>
#include <sys/sysctl.h>
#include <sys/proc.h>
#include <sys/sdt.h>
#include <sys/signalvar.h>
#include <sys/syscall.h>
#include <sys/sysent.h>
#include <sys/syslog.h>
#include <sys/sysproto.h>
#include <sys/syscallsubr.h>
#include <sys/ucoredump.h>
#include <sys/ucontext.h>

#include <bsm/audit_kevents.h>

#include <vm/vm.h>
#include <vm/vm_param.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <vm/vm_extern.h>

#include <machine/frame.h>
#include <machine/atomic.h>
#if defined(__amd64__)
#include <machine/segments.h>
#include <machine/trap.h>
#include <machine/fpu.h>
#include <machine/psl.h>
#include <x86/x86_var.h>
#else
#include <machine/armreg.h>
#endif
#include <compat/sce/sce_xi_md.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_xi.h>
#include <compat/sce/sce_xi_signal_lifecycle.h>
#include <compat/sce/sce_thread_context.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_xi_trap.h>
#include <compat/orbis/orbis_signal.h>
#define SCE_SIGNAL_XI_ADAPTER 1
#include <compat/sce/sce_signal_context.h>

SDT_PROVIDER_DECLARE(sce);
SDT_PROBE_DEFINE3(sce, xi, , contained, "int", "int", "uint64_t");
SDT_PROBE_DEFINE4(sce, xi, , trap, "uint32_t", "uint32_t", "uint64_t", "int");
SDT_PROBE_DEFINE1(sce, xi, , virtual, "uint32_t");
SDT_PROBE_DEFINE2(sce, xi, , m3__admit, "uint64_t", "int");
/* Private coverage evidence: registration epoch, request generation, token.
 * This records an exit hint, never guest readiness or a checkpoint. */
SDT_PROBE_DEFINE3(sce, xi, , m3t2__notify, "uint64_t", "uint64_t", "uint64_t");
SDT_PROBE_DEFINE3(sce, xi, , m3t3__notify, "uint64_t", "uint64_t", "uint64_t");
SDT_PROBE_DECLARE(sce, xi, , m3__context);

/* Native dispositions remain authoritative for all guest observers. The
 * owner-approved hooks replace Q's rejected permanent surrogate scheme. */
MALLOC_DEFINE(M_XI_SIGNAL, "xi_signal", "XI v5 host transport and admissions");
SYSCTL_DECL(_debug_sce_xlate);
static int xi_guest_signals;
SYSCTL_INT(_debug_sce_xlate, OID_AUTO, guest_signals, CTLFLAG_RW,
    &xi_guest_signals, 0,
    "Guest delivery for new XI registrations; live processes retain their mode");
static u_long xi_admission_overflows, xi_signal_faults;
SYSCTL_ULONG(_debug_sce_xlate, OID_AUTO, admission_overflows, CTLFLAG_RD,
    &xi_admission_overflows, 0, "XI_ADMISSION_OVERFLOW fatalities");
SYSCTL_ULONG(_debug_sce_xlate, OID_AUTO, signal_faults, CTLFLAG_RD,
    &xi_signal_faults, 0, "Named XI host transport fatalities");

void
sce_xi_signal_fatal(struct thread *td, const char *reason)
{
	PROC_LOCK_ASSERT(td->td_proc, MA_OWNED);
	atomic_add_long(&xi_signal_faults, 1);
	if (strcmp(reason, "XI_ADMISSION_OVERFLOW") == 0)
		atomic_add_long(&xi_admission_overflows, 1);
	log(LOG_WARNING, "sce: xi: pid %d: %s\n", td->td_proc->p_pid, reason);
	sigexit(td, SIGILL);
	panic("XI fatal sigexit returned");
}

static bool
xi_band(uint64_t lo, uint64_t size)
{
	return (size != 0 && lo >= XI_HOST_BAND_LO &&
	    lo < XI_HOST_BAND_HI && size <= XI_HOST_BAND_HI - lo);
}

static bool
xi_overlap(uint64_t a, uint64_t an, uint64_t b, uint64_t bn)
{
	/* Only validated, nonwrapping ranges reach here. */
	return (a < b + bn && b < a + an);
}

static bool
xi_mapping(struct thread *td, uint64_t lo, uint64_t size,
    vm_prot_t need, vm_prot_t forbid)
{
	vm_map_t map = &td->td_proc->p_vmspace->vm_map;
	vm_map_entry_t entry;
	uint64_t end = lo + size;
	bool valid;

	valid = end > lo && end <= VM_MAXUSER_ADDRESS;
	vm_map_lock_read(map);
	valid = valid && vm_map_lookup_entry(map, lo, &entry);
	while (valid && lo < end) {
		valid = entry != &map->header && entry->start <= lo &&
		    entry->end > lo && (entry->eflags & MAP_ENTRY_IS_SUB_MAP) == 0 &&
		    (entry->protection & need) == need &&
		    (entry->protection & forbid) == 0;
		if (!valid)
			break;
		lo = MIN(end, entry->end);
		entry = vm_map_entry_succ(entry);
	}
	vm_map_unlock_read(map);
	return (valid);
}

static bool
xi_host_address(uint64_t pc)
{
	return ((pc >= XI_HOST_HOLE_LO && pc < XI_HOST_IMAGE_HI) ||
	    xi_band(pc, 1));
}

bool
sce_xi_host_code(struct thread *td, uint64_t pc)
{
	return (xi_host_address(pc) && xi_mapping(td, pc, 1,
	    VM_PROT_READ | VM_PROT_EXECUTE, 0));
}

bool
sce_xi_signal_resources_overlap(const struct sce_xi_sigstate *a,
    const struct sce_xi_sigstate *b)
{
	uint64_t alo[] = { a->reg.xr_ctx, a->reg.xr_slot,
	    a->reg.xr_host_stack_lo - PAGE_SIZE, a->start_out };
	uint64_t blo[] = { b->reg.xr_ctx, b->reg.xr_slot,
	    b->reg.xr_host_stack_lo - PAGE_SIZE, b->start_out };
	uint64_t sizes[] = { sizeof(struct xi_ctx), XI_HOST_SLOT_SIZE,
	    XI_HOST_STACK_SIZE + 2 * PAGE_SIZE, sizeof(struct xi_start) };
	u_int i, j;

	for (i = 0; i < nitems(alo); i++)
		for (j = 0; j < nitems(blo); j++)
			if (xi_overlap(alo[i], sizes[i], blo[j], sizes[j]))
				return (true);
	return (false);
}

static int
xi_signal_reserve(struct thread *td, uint64_t descriptor,
    uint64_t start_out, const bool *child_mode, struct sce_xi_sigstate **result)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	struct sce_xi_sigstate *ss, *other;
	struct xi_registration reg;
	uint64_t lo[4], size[4];
	uint32_t ctx_size;
	u_int i, j;
	int error;

	*result = NULL;
	if ((descriptor & 7) != 0 || !xi_band(descriptor, sizeof(reg)) ||
	    (start_out & 7) != 0 || !((start_out >= XI_HOST_HOLE_LO &&
	    start_out <= XI_HOST_HOLE_HI - sizeof(struct xi_start)) ||
	    xi_band(start_out, sizeof(struct xi_start))))
		return (EINVAL);
	error = copyin((void *)descriptor, &reg, sizeof(reg));
	if (error != 0)
		return (error);
	if (reg.xr_version != XI_VERSION || reg.xr_size != sizeof(reg) ||
	    (reg.xr_ctx & (XI_CTX_ALIGN - 1)) != 0 ||
	    (reg.xr_slot & (XI_HOST_SLOT_ALIGN - 1)) != 0 ||
	    (reg.xr_host_stack_lo & PAGE_MASK) != 0 ||
	    reg.xr_host_stack_size != XI_HOST_STACK_SIZE ||
	    reg.xr_slot_size != XI_HOST_SLOT_SIZE ||
	    !xi_host_address(reg.xr_upcall) ||
	    !xi_host_address(reg.xr_trampoline) ||
	    !xi_band(reg.xr_ctx, sizeof(struct xi_ctx)) ||
	    !xi_band(reg.xr_slot, XI_HOST_SLOT_SIZE) ||
	    reg.xr_host_stack_lo < XI_HOST_BAND_LO + PAGE_SIZE ||
	    !xi_band(reg.xr_host_stack_lo - PAGE_SIZE,
	    XI_HOST_STACK_SIZE + 2 * PAGE_SIZE))
		return (EINVAL);
	for (i = 0; i < nitems(reg.xr_reserved); i++)
		if (reg.xr_reserved[i] != 0)
			return (EINVAL);
	lo[0] = reg.xr_ctx; size[0] = sizeof(struct xi_ctx);
	lo[1] = reg.xr_slot; size[1] = XI_HOST_SLOT_SIZE;
	lo[2] = reg.xr_host_stack_lo - PAGE_SIZE;
	size[2] = XI_HOST_STACK_SIZE + 2 * PAGE_SIZE;
	lo[3] = start_out; size[3] = sizeof(struct xi_start);
	for (i = 0; i < nitems(lo); i++) {
		if (xi_overlap(descriptor, sizeof(reg), lo[i], size[i]) ||
		    xi_overlap(reg.xr_upcall, 1, lo[i], size[i]) ||
		    xi_overlap(reg.xr_trampoline, 1, lo[i], size[i]))
			return (EINVAL);
		for (j = 0; j < i; j++)
			if (xi_overlap(lo[i], size[i], lo[j], size[j]))
				return (EINVAL);
	}
	if (!sce_xi_host_code(td, reg.xr_upcall) ||
	    !sce_xi_host_code(td, reg.xr_trampoline) ||
	    !xi_mapping(td, reg.xr_ctx, sizeof(struct xi_ctx),
	    VM_PROT_READ | VM_PROT_WRITE, 0) ||
	    !xi_mapping(td, reg.xr_slot, XI_HOST_SLOT_SIZE,
	    VM_PROT_READ | VM_PROT_WRITE, 0) ||
	    !xi_mapping(td, reg.xr_host_stack_lo, XI_HOST_STACK_SIZE,
	    VM_PROT_READ | VM_PROT_WRITE, VM_PROT_EXECUTE) ||
	    !xi_mapping(td, reg.xr_host_stack_lo - PAGE_SIZE, PAGE_SIZE,
	    0, VM_PROT_ALL) || !xi_mapping(td,
	    reg.xr_host_stack_lo + XI_HOST_STACK_SIZE, PAGE_SIZE, 0,
	    VM_PROT_ALL) || !xi_mapping(td, start_out, sizeof(struct xi_start),
	    VM_PROT_WRITE, 0))
		return (EFAULT);
	error = copyin((void *)reg.xr_ctx, &ctx_size, sizeof(ctx_size));
	if (error != 0)
		return (error);
	if (ctx_size != sizeof(struct xi_ctx))
		return (EINVAL);
	ss = malloc(sizeof(*ss), M_XI_SIGNAL, M_WAITOK | M_ZERO);
	ss->reg = reg;
	ss->start_out = start_out;
	ss->owner = td;
	/* Random epoch also prevents replay across recycled TIDs/registrations. */
	arc4random_buf(&ss->generation, sizeof(ss->generation));
	if (ss->generation == 0)
		ss->generation = 1;
	error = sce_xi_host_alloc(ss);
	if (error != 0) {
		free(ss, M_XI_SIGNAL);
		return (error);
	}
	PROC_LOCK(td->td_proc);
	if (sp->xi.registered &&
	    sce_xi_signal_lifecycle_blocked_locked(td->td_proc))
		error = EBUSY;
	for (other = sp->xi_signals; error == 0 && other != NULL; other = other->next) {
		if (other->owner == td || sce_xi_signal_resources_overlap(ss, other)) {
			error = EBUSY;
			break;
		}
	}
	if (error == 0) {
		/* All reservations in this process inherit the first registration's
		 * mode. Never reread the sysctl between raw trap and sendsig. */
		ss->guest_signals = child_mode != NULL ? *child_mode :
		    (sp->xi_signals != NULL ?
		    sp->xi_signals->guest_signals : xi_guest_signals != 0);
		ss->next = sp->xi_signals;
		sp->xi_signals = ss;
		*result = ss;
	} else {
		sce_xi_host_free(ss);
		free(ss, M_XI_SIGNAL);
	}
	PROC_UNLOCK(td->td_proc);
	return (error);
}

int
sce_xi_signal_reserve(struct thread *td, uint64_t descriptor,
    uint64_t start_out, struct sce_xi_sigstate **result)
{
	return (xi_signal_reserve(td, descriptor, start_out, NULL, result));
}

int
sce_xi_signal_reserve_child(struct thread *td, uint64_t descriptor,
    uint64_t start_out, bool guest_signals, struct sce_xi_sigstate **result)
{
	/* K's copying FINISH and shared-child entry adapters inherit caller mode. */
	return (xi_signal_reserve(td, descriptor, start_out, &guest_signals, result));
}

/* Process-wide caught gate includes reserved registrations and bootstrap.
 * No signal record exists yet in a copying child: translated + unregistered
 * must still retain newly posted caught signals in native pending queues. */
bool
sce_xi_signal_lifecycle_blocked_locked(struct proc *p)
{
	struct sce_proc *sp;
	struct sce_xi_sigstate *ss;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	if (!sce_xi_translated(p))
		return (false);
	sp = p->p_emuldata;
	if (!sp->xi.registered)
		return (true);
	for (ss = sp->xi_signals; ss != NULL; ss = ss->next)
		if (sce_xi_host_lifecycle(ss)->epoch != 0)
			return (true);
	return (false);
}

int
sce_xi_sigadmit(struct thread *td, int sig __unused)
{
	PROC_LOCK_ASSERT(td->td_proc, MA_OWNED);
	mtx_assert(&td->td_proc->p_sigacts->ps_mtx, MA_OWNED);
	return (!sce_xi_signal_lifecycle_blocked_locked(td->td_proc));
}

uint64_t
sce_xi_signal_lifecycle_service_locked(struct thread *td)
{
	struct sce_xi_sigstate *ss;
	struct sce_xi_signal_lifecycle *ls;

	PROC_LOCK_ASSERT(td->td_proc, MA_OWNED);
	ss = sce_thread_xi_signal_locked(td);
	if (ss == NULL || !ss->ready || ss->owner != td || ss->generation == 0)
		return (0);
	ls = sce_xi_host_lifecycle(ss);
	return (ls->epoch != ls->serviced_epoch ? ls->epoch : 0);
}

int
sce_xi_signal_lifecycle_begin_locked(struct thread *td, uint64_t epoch)
{
	struct proc *p = td->td_proc;
	struct sce_proc *sp = p->p_emuldata;
	struct sce_xi_sigstate *ss, *caller;
	struct sce_xi_signal_lifecycle *ls;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	caller = sce_thread_xi_signal_locked(td);
	if (epoch == 0 || !sce_xi_translated(p) || !sp->xi.registered ||
	    caller == NULL || !caller->ready || caller->owner != td ||
	    caller->generation == 0)
		return (EPROTO);
	/* Test every emission interval before mutating any gate. */
	for (ss = sp->xi_signals; ss != NULL; ss = ss->next) {
		ls = sce_xi_host_lifecycle(ss);
		if (ls->epoch != 0 || ss->raising ||
		    (ss == caller && (ss->token != 0 || ls->building)))
			return (EBUSY);
	}
	if (caller->count != 0)
		return (EAGAIN); /* K publishes SIGNAL_RETRY, never host replay */
	for (ss = sp->xi_signals; ss != NULL; ss = ss->next) {
		ls = sce_xi_host_lifecycle(ss);
		ls->epoch = epoch;
		ls->notified_epoch = ls->serviced_epoch = 0;
		if (ss->ready)
			sce_thread_context_lifecycle_kick_locked(ss->owner);
	}
	return (0);
}

int
sce_xi_signal_lifecycle_ack_locked(struct thread *td, uint64_t epoch)
{
	struct sce_xi_sigstate *ss;
	struct sce_xi_signal_lifecycle *ls;

	PROC_LOCK_ASSERT(td->td_proc, MA_OWNED);
	ss = sce_thread_xi_signal_locked(td);
	if (ss == NULL || !ss->ready || ss->owner != td || ss->generation == 0)
		return (EPROTO);
	ls = sce_xi_host_lifecycle(ss);
	if (epoch == 0 || ls->epoch != epoch)
		return (ESTALE);
	if (ss->token != 0 || ls->building || ss->raising)
		return (EBUSY);
	ls->serviced_epoch = epoch; /* K validates full member/continuation first */
	return (0);
}

int
sce_xi_signal_lifecycle_freeze_locked(struct proc *p, uint64_t epoch)
{
	struct sce_proc *sp = p->p_emuldata;
	struct sce_xi_sigstate *ss;
	struct sce_xi_signal_lifecycle *ls;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	if (epoch == 0 || sp == NULL || sp->xi_signals == NULL)
		return (ESTALE);
	for (ss = sp->xi_signals; ss != NULL; ss = ss->next) {
		ls = sce_xi_host_lifecycle(ss);
		if (ls->epoch != epoch)
			return (ESTALE);
		if (ss->token != 0 || ls->building || ss->raising ||
		    ls->serviced_epoch != epoch)
			return (EBUSY);
	}
	for (ss = sp->xi_signals; ss != NULL; ss = ss->next)
		sce_xi_host_lifecycle(ss)->frozen = true;
	return (0);
}

int
sce_xi_signal_lifecycle_release_locked(struct proc *p, uint64_t epoch)
{
	struct sce_proc *sp = p->p_emuldata;
	struct sce_xi_sigstate *ss;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	if (epoch == 0 || sp == NULL || sp->xi_signals == NULL)
		return (ESTALE);
	for (ss = sp->xi_signals; ss != NULL; ss = ss->next)
		if (sce_xi_host_lifecycle(ss)->epoch != epoch)
			return (ESTALE);
	for (ss = sp->xi_signals; ss != NULL; ss = ss->next) {
		sce_xi_host_lifecycle(ss)->epoch = 0;
		sce_xi_host_lifecycle(ss)->frozen = false;
		if (ss->ready)
			signotify(ss->owner);
	}
	return (0);
}

void
sce_xi_signal_release_locked(struct sce_xi_sigstate *ss)
{
	struct proc *p = ss->owner->td_proc;
	struct sce_proc *sp = p->p_emuldata;
	struct sce_xi_sigstate **link;

	PROC_LOCK_ASSERT(ss->owner->td_proc, MA_OWNED);
	ss->ready = false;
	ss->token = ss->host_context = 0;
	ss->generation = 0;
	for (link = &sp->xi_signals; *link != ss; link = &(*link)->next)
		KASSERT(*link != NULL, ("XI resource owner missing"));
	*link = ss->next;
	sce_xi_host_free(ss);
	explicit_bzero(ss, sizeof(*ss));
	free(ss, M_XI_SIGNAL);
	sce_xi_lifecycle_progress_locked(p);
}

void
sce_xi_signal_revoke_locked(struct thread *td)
{
	struct sce_xi_sigstate *ss;

	PROC_LOCK_ASSERT(td->td_proc, MA_OWNED);
	ss = sce_thread_xi_signal_locked(td);
	if (ss != NULL) {
		(void)sce_thread_xi_signal_set_locked(td, NULL);
		sce_xi_signal_release_locked(ss);
	}
}

void
sce_xi_signal_proc_exit(struct proc *p)
{
	struct sce_proc *sp;
	struct sce_xi_sigstate *ss;

	PROC_LOCK(p);
	sp = p->p_emuldata;
	if (sp != NULL) {
		while ((ss = sp->xi_signals) != NULL) {
			(void)sce_thread_xi_signal_set_locked(ss->owner, NULL);
			sce_xi_signal_release_locked(ss);
		}
	}
	PROC_UNLOCK(p);
}

void
sce_xi_signal_enter(struct thread *td, bool dispatcher)
{
	struct sce_xi_sigstate *ss;

	PROC_LOCK(td->td_proc);
	ss = sce_thread_xi_signal_locked(td);
	if (ss != NULL)
		ss->dispatcher = dispatcher;
	PROC_UNLOCK(td->td_proc);
}

void
sce_xi_signal_return(struct thread *td)
{
	struct sce_xi_sigstate *ss;
	uint64_t address;
	uint32_t service;
	int error;

	address = 0;
	service = 1;
	PROC_LOCK(td->td_proc);
	ss = sce_thread_xi_signal_locked(td);
	if (ss != NULL) {
		/* Existing records are drained by a tagged caller's dispatcher.
		 * Clear phase before final syscallret/AST, so NEW admissions there
		 * notify even when the last call was tagged. */
		if (ss->dispatcher && sce_xi_host_lifecycle(ss)->epoch == 0)
			ss->notified_sequence = ss->sequence;
		ss->dispatcher = false;
		mtx_lock(&td->td_proc->p_sigacts->ps_mtx);
		sce_xi_sigpost(td);
		mtx_unlock(&td->td_proc->p_sigacts->ps_mtx);
		if (ss->ready && ss->owner == td) {
			address = ss->reg.xr_slot + XI_SERVICE_WORD_OFFSET;
			service = sce_thread_context_service_locked(td) ||
			    ss->count != 0 || sce_xi_host_lifecycle(ss)->epoch != 0;
		}
	}
	PROC_UNLOCK(td->td_proc);
	/* Owner-only publication, AFTER completion publication and XI leave.
	 * No remote user access under PROC. A later admission cannot acknowledge
	 * a departed entry; ASYNC/ExitRequest or the next GUEST entry forces its
	 * next boundary. Never suppress ASYNC here based on this snapshot. */
	if (address != 0) {
		error = copyout(&service, (void *)address, sizeof(service));
		if (error != 0) {
			PROC_LOCK(td->td_proc);
			sce_xi_signal_fatal(td, "XI_SERVICE_COPYOUT");
		}
	}
}

#if !defined(SCE_HOST_AMD64)
/* FreeBSD vm_fault_trap uses SIGBUS/12 for protection faults in compat
 * mode (including images with no modern FreeBSD ABI note). 12 is its
 * UCODE_PAGEFLT, NOT arm64's exception class in ksi_trapno. */
static const char *
xi_arm64_access_reason(struct thread *td, const struct ksiginfo *ksi)
{
	uint64_t esr = td->td_frame->tf_esr;
	uint64_t ec = ESR_ELx_EXCEPTION(esr);
	uint64_t dfsc = esr & ISS_DATA_DFSC_MASK;

	if ((ksi->ksi_flags & KSI_TRAP) == 0)
		return ("not-trap");
	if ((uint64_t)ksi->ksi_trapno != ec)
		return ("exception-mismatch");
	if (ec == EXCP_DATA_ABORT_L && dfsc == 0x21)
		return (ksi->ksi_signo == SIGBUS && ksi->ksi_code == BUS_ADRALN ?
		    NULL : "alignment-signal");
	if (ec != EXCP_DATA_ABORT_L && ec != EXCP_INSN_ABORT_L)
		return ("exception-class");
	if (ksi->ksi_signo == SIGSEGV &&
	    (ksi->ksi_code == SEGV_MAPERR || ksi->ksi_code == SEGV_ACCERR))
		return (NULL);
	/* Only causes routed through native data_abort/vm_fault_trap qualify;
	 * external aborts, OOM and object errors remain fatal. */
	if (ksi->ksi_signo == SIGBUS && ksi->ksi_code == 12 &&
	    ((dfsc >= 4 && dfsc <= 7) || (dfsc >= 9 && dfsc <= 15)))
		return (NULL);
	return ("access-signal");
}
#endif

/* Only final native trap metadata identifies a recoverable raw host access.
 * Same-number user signals (including positive SI_LWP/QUEUE) never qualify. */
static bool
xi_host_access(struct thread *td __unused, const struct ksiginfo *ksi)
{
	if ((ksi->ksi_flags & KSI_TRAP) == 0)
		return (false);
#if defined(SCE_HOST_AMD64)
	if (ksi->ksi_trapno == T_PAGEFLT)
		return ((ksi->ksi_signo == SIGSEGV &&
		    (ksi->ksi_code == SEGV_MAPERR || ksi->ksi_code == SEGV_ACCERR)) ||
		    (ksi->ksi_signo == SIGBUS && ksi->ksi_code == T_PAGEFLT));
	return (ksi->ksi_trapno == T_ALIGNFLT && ksi->ksi_signo == SIGBUS &&
	    ksi->ksi_code == BUS_ADRALN);
#else
	return (xi_arm64_access_reason(td, ksi) == NULL);
#endif
}

int
sce_xi_trapsignal(struct thread *td, struct ksiginfo *ksi)
{
	struct sce_xi_sigstate *ss;
	struct sce_proc *sp;
	bool delivery;
	int error;

	if (!sce_xi_translated(td->td_proc))
		return (0);
	PROC_LOCK(td->td_proc);
	ss = sce_thread_xi_signal_locked(td);
	sp = td->td_proc->p_emuldata;
	/* Internal/unregistered threads inherit any live process reservation's
	 * mode too. Before the first reservation retain the configured policy. */
	delivery = sp->xi_signals != NULL ?
	    sp->xi_signals->guest_signals : xi_guest_signals != 0;
	/* No host recovery transport is usable before registration, including a
	 * copying child whose inherited guest action might catch this raw fault. */
	if (!sp->xi.registered && (ksi->ksi_flags & KSI_TRAP) != 0)
		sce_xi_signal_fatal(td, "XI_HOST_UNREGISTERED");
	if (ss != NULL && sce_xi_host_lifecycle(ss)->frozen &&
	    !ss->raising && (ksi->ksi_flags & KSI_TRAP) != 0)
		sce_xi_signal_fatal(td, "XI_LIFECYCLE_HOST_FAULT");
	if (!delivery) {
		PROC_UNLOCK(td->td_proc);
		return (0);
	}
	if (ss != NULL && ss->raising) {
		PROC_UNLOCK(td->td_proc);
		return (0);
	}
	/* Called for real user traps only. Compat-generated KSI_TRAP is excluded
	 * by the scoped raising marker, never by a host register heuristic. */
	if ((ksi->ksi_flags & KSI_TRAP) == 0 ||
#if defined(SCE_HOST_AMD64)
	    (td->td_frame->tf_cs & SEL_RPL_MASK) != SEL_UPL
#else
	    (td->td_frame->tf_spsr & PSR_M_MASK) != PSR_M_EL0t
#endif
	    ) {
		PROC_UNLOCK(td->td_proc);
		return (0);
	}
	if (ss == NULL || !ss->ready || ss->owner != td || ss->generation == 0)
		sce_xi_signal_fatal(td, "XI_HOST_UNREGISTERED");
	if (ss->token != 0 || sce_xi_host_lifecycle(ss)->building)
		sce_xi_signal_fatal(td, "XI_HOST_RECURSION");
#if defined(SCE_HOST_AMD64)
	if ((uint64_t)ksi->ksi_trapno != (uint64_t)td->td_frame->tf_trapno)
		sce_xi_signal_fatal(td, "XI_HOST_TRAP_METADATA");
#endif
	if (!xi_host_access(td, ksi)) {
#if !defined(SCE_HOST_AMD64)
		uint64_t pc = td->td_frame->tf_elr;
		log(LOG_WARNING, "sce: xi: pid %d: XI_HOST_NOT_RECOVERABLE "
		    "stage=kernel reason=%s esr=0x%jx far=0x%jx pc=0x%jx "
		    "pc_region=%s signo=%d code=%d trapno=%d\n",
		    td->td_proc->p_pid, xi_arm64_access_reason(td, ksi),
		    (uintmax_t)td->td_frame->tf_esr,
		    (uintmax_t)td->td_frame->tf_far, (uintmax_t)pc,
		    pc >= XI_HOST_HOLE_LO && pc < XI_HOST_IMAGE_HI ? "runtime-image" :
		    pc >= XI_HOST_BAND_LO && pc < XI_HOST_BAND_HI ? "host-band" :
		    pc < XI_GUEST_MAXUSER ? "guest-window" : "other-host",
		    ksi->ksi_signo, ksi->ksi_code, ksi->ksi_trapno);
#endif
		sce_xi_signal_fatal(td, "XI_HOST_NOT_RECOVERABLE");
	}
	sce_xi_host_lifecycle(ss)->building = true;
	PROC_UNLOCK(td->td_proc);
	error = sce_xi_host_build(td, ss, XI_HOST_FAULT, ksi);
	if (error != 0) {
		PROC_LOCK(td->td_proc);
		sce_xi_signal_fatal(td, "XI_HOST_FRAME");
	}
	return (1);
}

/* Compat-generated KSI_TRAP describes guest execution, not a raw host fault.
 * Scope provenance around trapsignal, including default/ignored dispositions;
 * sendsig alone is too late to distinguish it in sv_trapsignal. */
int
sce_xi_guest_trapsignal_checked(struct thread *td, struct ksiginfo *ksi,
    uint64_t error, uint64_t fault_addr)
{
	struct sce_xi_sigstate *ss;

	PROC_LOCK(td->td_proc);
	ss = sce_xi_translated(td->td_proc) ? sce_thread_xi_signal_locked(td) : NULL;
	if (sce_xi_signal_lifecycle_blocked_locked(td->td_proc)) {
		PROC_UNLOCK(td->td_proc);
		return (EBUSY);
	}
	if (ss != NULL) {
		KASSERT(!ss->raising, ("recursive XI guest trap"));
		ss->trap_err = error;
		ss->trap_addr = fault_addr;
		ss->raising = true;
	}
	PROC_UNLOCK(td->td_proc);
	trapsignal(td, ksi);
	PROC_LOCK(td->td_proc);
	if (ss != NULL)
		ss->raising = false;
	sce_xi_lifecycle_progress_locked(td->td_proc);
	PROC_UNLOCK(td->td_proc);
	return (0);
}

void
sce_xi_guest_trapsignal(struct thread *td, struct ksiginfo *ksi,
    uint64_t error, uint64_t fault_addr)
{
	if (sce_xi_guest_trapsignal_checked(td, ksi, error, fault_addr) != 0) {
		PROC_LOCK(td->td_proc);
		sce_xi_signal_fatal(td, "XI_LIFECYCLE_GUEST_TRAP");
	}
}

/* Owner-only frame construction; the durable reason may change remotely
 * while copyout drops PROC_LOCK. Cover only the identities selected here,
 * never a successor that happened to arrive during construction. */
static void
xi_notify_locked(struct thread *td)
{
	struct proc *p = td->td_proc;
	struct sce_xi_sigstate *ss;
	uint64_t generation, suspend, sequence, lifecycle;
	struct sce_xi_signal_lifecycle *ls;
	bool signal_hint, suspend_hint, lifecycle_hint;
	int error;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	if (!sce_xi_translated(p))
		return;
	ss = sce_thread_xi_signal_locked(td);
	if (ss == NULL || !ss->ready || ss->owner != td ||
	    ss->generation == 0 || ss->token != 0)
		return;
	ls = sce_xi_host_lifecycle(ss);
	if (ls->building || ls->frozen)
		return;
	signal_hint = ls->epoch == 0 && ss->count != 0 && !ss->dispatcher &&
	    ss->notified_sequence != ss->sequence;
	suspend = sce_thread_context_pending_locked(td);
	suspend_hint = suspend != 0 &&
	    ss->suspend_notified_generation != suspend;
	lifecycle = sce_xi_signal_lifecycle_service_locked(td);
	lifecycle_hint = lifecycle != 0 && ls->notified_epoch != lifecycle;
	if (!signal_hint && !suspend_hint && !lifecycle_hint)
		return;
	ls->building = true;
	generation = ss->generation;
	sequence = ss->sequence;
	PROC_UNLOCK(p);
	error = sce_xi_host_build(td, ss, XI_HOST_ASYNC, NULL);
	PROC_LOCK(p);
	if (error != 0)
		sce_xi_signal_fatal(td, "XI_HOST_FRAME");
	KASSERT(sce_thread_xi_signal_locked(td) == ss && ss->ready &&
	    ss->generation == generation, ("XI owner revoked during host frame"));
	/* An ASYNC always requests normal engine exit, so it covers both
	 * selected reasons. FAULT never comes through this coverage commit.
	 * Do not clear coverage at CTL5: it is not a stop acknowledgment. */
	if (ls->epoch == 0)
		ss->notified_sequence = sequence;
	if (lifecycle != 0 && ls->epoch == lifecycle) {
		ls->notified_epoch = lifecycle;
		SDT_PROBE3(sce, xi, , m3t3__notify, generation, lifecycle, ss->token);
	}
	if (sce_thread_context_pending_locked(td) == suspend) {
		ss->suspend_notified_generation = suspend;
		if (suspend != 0)
			SDT_PROBE3(sce, xi, , m3t2__notify, generation, suspend,
			    ss->token);
	}
}

/* Translated MOD3 attention only. In particular, SIG may have constructed
 * an ASYNC in this very AST pass. A live token must execute and return;
 * neither native mcontext capture nor a suspension wait belongs here. */
void
sce_xi_suspend_notify(struct thread *td)
{
	PROC_LOCK(td->td_proc);
	xi_notify_locked(td);
	PROC_UNLOCK(td->td_proc);
}

void
sce_xi_sigpost(struct thread *td)
{
	struct proc *p = td->td_proc;
	struct sigacts *ps = p->p_sigacts;
	struct sce_xi_sigstate *ss;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	mtx_assert(&ps->ps_mtx, MA_OWNED);
	if (!sce_xi_translated(p))
		return;
	ss = sce_thread_xi_signal_locked(td);
	if (ss == NULL || !ss->ready)
		return;
	/* Confirm actual native bookkeeping, while the same admission locks
	 * still exclude action changes. It was never done by queue-only sendsig. */
	if (ss->admission_pending && ss->count != 0) {
		ss->events[(ss->head + ss->count - 1) % XI_ADMISSION_LIMIT].effective_mask =
		    td->td_sigmask;
		ss->admission_pending = false;
	}
	mtx_unlock(&ps->ps_mtx);
	xi_notify_locked(td);
	mtx_lock(&ps->ps_mtx);
}

int
sce_xi_signal_peek(struct thread *td, uint64_t expected, struct sce_xi_event *out)
{
	struct sce_xi_sigstate *ss;
	int error;

	PROC_LOCK(td->td_proc);
	ss = sce_thread_xi_signal_locked(td);
	if (ss == NULL || !ss->ready)
		error = EPROTO;
	else if (sce_xi_signal_lifecycle_blocked_locked(td->td_proc))
		error = EBUSY;
	else if (ss->count == 0)
		error = expected == 0 ? ENOENT : EINVAL;
	else if (expected != 0 && expected != ss->events[ss->head].sequence)
		error = EINVAL;
	else {
		*out = ss->events[ss->head];
		error = 0;
	}
	PROC_UNLOCK(td->td_proc);
	return (error);
}

int
sce_xi_signal_commit(struct thread *td, uint64_t sequence)
{
	struct sce_xi_sigstate *ss;
	int error;

	PROC_LOCK(td->td_proc);
	ss = sce_thread_xi_signal_locked(td);
	error = ss == NULL || !ss->ready ? EPROTO : EINVAL;
	if (ss != NULL && ss->ready && ss->count != 0 &&
	    ss->events[ss->head].sequence == sequence) {
		explicit_bzero(&ss->events[ss->head], sizeof(ss->events[0]));
		ss->head = (ss->head + 1) % XI_ADMISSION_LIMIT;
		ss->count--;
		error = 0;
	}
	PROC_UNLOCK(td->td_proc);
	return (error);
}

/* Shared publication envelope validation for guest and CTL3/CTL6 adapters.
 * kind=0 accepts every defined exact image; a nonzero kind requires it. */
int
sce_xi_signal_snapshot(struct thread *td, struct xi_ctx *ctx, uint32_t kind)
{
	struct sce_xi_sigstate *ss;
	uint64_t address;
	int error;

	PROC_LOCK(td->td_proc);
	ss = sce_thread_xi_signal_locked(td);
	address = ss != NULL && ss->ready ? ss->reg.xr_ctx : 0;
	PROC_UNLOCK(td->td_proc);
	if (address == 0)
		return (EPROTO);
	error = copyin((void *)address, ctx, sizeof(*ctx));
	if (error != 0)
		return (error);
	if (ctx->xc_size != sizeof(*ctx) || ctx->xc_flags != XI_CTX_FP ||
	    ctx->xc_ret != 0 || ctx->xc_pad0 != 0 || ctx->xc_reserved != 0 ||
	    ctx->xc_aux[1] != 0 ||
	    (ctx->xc_mc_flags & ~XI_GUEST_MC_FLAGS_MASK) != 0 ||
	    (ctx->xc_xstate_bv & ~XI_GUEST_XSTATE_MASK) != 0 ||
	    ctx->xc_state_kind < XI_STATE_SYSCALL ||
	    ctx->xc_state_kind > XI_STATE_ASYNC ||
	    (kind != 0 && ctx->xc_state_kind != kind))
		return (EINVAL);
	return (0);
}

static struct sce_signal_xi_policy
xi_guest_policy(struct thread *td)
{
	return ((struct sce_signal_xi_policy) {
		.maxuser = XI_GUEST_LIMIT(td->td_proc->p_sysent),
		.user_flags = XI_X86_USER, .userchange = XI_X86_USERCHANGE,
		.mxcsr_mask = XI_X86_MXCSR_MASK,
		.cs = XI_X86_CS, .ss = XI_X86_SS, .fs = XI_X86_FS, .gs = XI_X86_GS
	});
}

int
sce_xi_snapshot(struct thread *td, struct xi_ctx *ctx, uint32_t kind)
{
	struct sce_signal_xi_policy policy = xi_guest_policy(td);
	int error;

	error = sce_xi_signal_snapshot(td, ctx, kind);
	if (error != 0)
		return (error);
	/* A fault image records where execution failed, including an excluded
	 * fetch target. It is not an authorization to resume at that address. */
	error = sce_signal_xi_validate_image(ctx, &policy,
	    kind == XI_STATE_TRAP);
	if (error == 0 && ((kind != 0 && ctx->xc_state_kind != kind) ||
	    (ctx->xc_aux[0] != 0 &&
	    !(kind == XI_STATE_SYSCALL && td->td_sa.code == 455))))
		error = EINVAL;
	if (error == 0)
		sce_signal_xi_fp_normalize(ctx, &policy);
	return (error);
}

int
sce_xi_publish(struct thread *td, const struct xi_ctx *ctx, uint32_t ret)
{
	struct xi_ctx out = *ctx;
	struct xi_ctx *user = (void *)sce_thread_xi_ctx(td);
	int error;

	if (user == NULL)
		return (EPROTO);
	if (ret != XI_RET_CONTEXT &&
	    ret != (XI_RET_CONTEXT | XI_RET_RESTART))
		return (EINVAL);
	out.xc_ret = 0;
	out.xc_pad0 = 0;
	out.xc_reserved = 0;
	out.xc_aux[0] = ctx->xc_aux[0];
	out.xc_aux[1] = ctx->xc_aux[1];
	error = copyout(&out, user, sizeof(out));
	if (error == 0 && suword32(&user->xc_ret, ret) != 0)
		error = EFAULT;
	return (error);
}

int
sce_xi_signal_frame(struct thread *td, struct xi_ctx *ctx,
    const struct sce_xi_signal_event *event)
{
	stack_t ss;
	int error;

	/* K validates the next sequence against its owned queue before calling.
	 * Its event/action/returnmask copy stays stable across this copyout. */
	error = sce_thread_xi_altstack(td, NULL, &ss);
	if (error != 0)
		return (error);
	return (orbis_xi_sendsig(td, ctx, event, &ss));
}

int
sce_xi_sig_deliver(struct thread *td, void *args)
{
	syscallarg_t *a = args;
	struct sce_xi_event admitted;
	struct sce_xi_signal_event event;
	struct xi_ctx ctx;
	int error;

	/* Peek owns a copy across guest stack/XI copyout. Native admission
	 * already committed the action and mask; do not apply either again. */
	error = sce_xi_snapshot(td, &ctx, 0);
	if (error != 0)
		return (error);
	error = sce_xi_signal_peek(td, a[0], &admitted);
	if (error == ENOENT)
		return (0); /* validated publication already has xc_ret == 0 */
	if (error != 0)
		return (error);
	bzero(&event, sizeof(event));
	ksiginfo_copy(&admitted.ksi, &event.ksi);
	event.catcher = admitted.action.sa_handler;
	event.action_flags = admitted.action.sa_flags;
	event.returnmask = admitted.returnmask;
	event.sequence = admitted.sequence;
	event.guest_trap = admitted.guest_trap;
	event.err = admitted.err;
	event.fault_addr = admitted.fault_addr;
	error = sce_xi_signal_frame(td, &ctx, &event);
	if (error != 0)
		return (error);
	error = sce_xi_publish(td, &ctx, XI_RET_CONTEXT);
	if (error != 0)
		return (error);
	error = sce_xi_signal_commit(td, admitted.sequence);
	KASSERT(error == 0, ("XI delivered admission lost owner"));
	return (error);
}

/* Observation-only: never supplies data to the signal return transaction. */
static void
xi_m3_context(struct thread *td, struct sce_signal_context *uc,
    const struct xi_ctx *next)
{
	/* Observe the normalized committed machine and the actual signal state. */
	if (SDT_PROBES_ENABLED()) {
		stack_t observed;
		sce_signal_xi_out(uc, next);
		memcpy(uc->sigmask, &td->td_sigmask, sizeof(uc->sigmask));
		if (sce_thread_xi_altstack(td, NULL, &observed) == 0) {
			uc->uc_stack.sp = (uintptr_t)observed.ss_sp;
			uc->uc_stack.size = observed.ss_size;
			uc->uc_stack.flags = (observed.ss_flags & SS_DISABLE) != 0 ?
			    SS_DISABLE : (next->xc_gpr[4] >= (uintptr_t)observed.ss_sp &&
			    next->xc_gpr[4] - (uintptr_t)observed.ss_sp < observed.ss_size ?
			    SS_ONSTACK : 0);
		}
	}
	SDT_PROBE2(sce, xi, , m3__context, (uintptr_t)uc, 1);
}

int
sce_xi_sigreturn(struct thread *td, void *args)
{
	syscallarg_t *a = args;
	struct sce_signal_context uc;
	struct xi_ctx current, next;
	struct sce_signal_xi_policy policy = xi_guest_policy(td);
	sigset_t mask;
	int error;

	error = sce_thread_xi_peek(td, &current);
	if (error != 0)
		return (error);
	/* Exactly one complete Sony copy; never native sys_sigreturn/417. */
	error = copyin((const void *)a[0], &uc, sizeof(uc));
	if (error != 0)
		return (error);
	error = sce_signal_xi_in(&next, &uc, &current, &policy);
	if (error != 0)
		return (error);
	next.xc_aux[1] = XI_SIGRETURN_COMMITTED;
	error = sce_xi_publish(td, &next, XI_RET_CONTEXT);
	if (error != 0)
		return (error); /* no guest mask/stack/image commit */
	error = sce_thread_xi_stage(td, &next, true);
	KASSERT(error == 0, ("XI guest return lost owner record"));
	memcpy(&mask, uc.sigmask, sizeof(mask));
	/* kern_sigprocmask strips KILL/STOP and schedules newly eligible ASTs.
	 * Guest onstack is always derived from restored RSP and guest53's range;
	 * uc_stack is an observation, never a replacement stack registration. */
	(void)kern_sigprocmask(td, SIG_SETMASK, &mask, NULL, 0);
	if (SDT_PROBES_ENABLED())
		xi_m3_context(td, &uc, &next);
	return (0);
}

int
sce_xi_sigaltstack(struct thread *td, void *args)
{
	struct sigaltstack_args *a = args;
	struct xi_ctx current;
	stack_t ss, old;
	uint64_t base, end;
	bool onstack;
	int error;

	error = sce_thread_xi_peek(td, &current);
	if (error != 0)
		return (error);
	if (a->ss != NULL) {
		error = copyin(a->ss, &ss, sizeof(ss));
		if (error != 0)
			return (error);
	}
	error = sce_thread_xi_altstack(td, NULL, &old);
	if (error != 0)
		return (error);
	base = (uintptr_t)old.ss_sp;
	onstack = (old.ss_flags & SS_DISABLE) == 0 &&
	    current.xc_gpr[4] >= base && current.xc_gpr[4] - base < old.ss_size;
	old.ss_flags = (old.ss_flags & SS_DISABLE) != 0 ? SS_DISABLE :
	    (onstack ? SS_ONSTACK : 0);
	if (a->ss != NULL) {
		if (onstack)
			return (EPERM);
		if ((ss.ss_flags & ~SS_DISABLE) != 0)
			return (EINVAL);
		if ((ss.ss_flags & SS_DISABLE) == 0) {
			if (ss.ss_size < td->td_proc->p_sysent->sv_minsigstksz)
				return (ENOMEM);
			base = (uintptr_t)ss.ss_sp;
			end = base + ss.ss_size;
			if (end < base || end > td->td_proc->p_sysent->sv_maxuser ||
			    sce_xi_guest_va(td, base, end) != 0)
				return (EINVAL);
		}
	}
	/* Output before mutation also gives predictable EFAULT rollback. */
	if (a->oss != NULL) {
		error = copyout(&old, a->oss, sizeof(old));
		if (error != 0)
			return (error);
	}
	return (a->ss != NULL ? sce_thread_xi_altstack(td, &ss, NULL) : 0);
}

static int
xi_sigaction(struct thread *td __unused, void *args)
{
	struct sigaction_args *uap = args;
	struct sigaction act, oact;
	int error;

	SDT_PROBE1(sce, xi, , virtual, SYS_sigaction);
	if (uap->act != NULL) {
		error = copyin(uap->act, &act, sizeof(act));
		if (error != 0)
			return (error);
	}
	/* READ: FreeBSD kern_sig.c:797-801,831-836. Flags are checked only
	 * for a real handler; even unknown flags on SIG_DFL/SIG_IGN pass. */
	if (!_SIG_VALID(uap->sig))
		return (EINVAL);
	if (uap->act != NULL) {
		if (act.sa_handler != SIG_DFL && act.sa_handler != SIG_IGN &&
		    (act.sa_flags & ~(SA_ONSTACK | SA_RESTART | SA_RESETHAND |
		    SA_NOCLDSTOP | SA_NODEFER | SA_NOCLDWAIT | SA_SIGINFO)) != 0)
			return (EINVAL);
		if ((uap->sig == SIGKILL || uap->sig == SIGSTOP) &&
		    act.sa_handler != SIG_DFL)
			return (EINVAL);
	}
	if (uap->oact != NULL) {
		bzero(&oact, sizeof(oact));
		oact.sa_handler = SIG_DFL;
		return (copyout(&oact, uap->oact, sizeof(oact)));
	}
	return (0);
}

static int
xi_sigprocmask(struct thread *td, void *args)
{
	struct sigprocmask_args *uap = args;
	sigset_t set, oset;
	int error;

	SDT_PROBE1(sce, xi, , virtual, SYS_sigprocmask);
	if (uap->set != NULL) {
		error = copyin(uap->set, &set, sizeof(set));
		if (error != 0)
			return (error);
		if (uap->how != SIG_BLOCK && uap->how != SIG_UNBLOCK &&
		    uap->how != SIG_SETMASK)
			return (EINVAL);
	}
	/* Internal workers have no guest record. The initial guest already has
	 * one before REGISTER_PROCESS installs its context. Testing only xi_ctx
	 * would let libthr's bootstrap BLOCK change the guest mask while its
	 * matching SETMASK restore below is deliberately virtualized away.
	 * Permit only strengthening internal masks; guest dispatchers retain
	 * their native guest mask throughout host libthr setup.
	 * This also makes the spawner's read-back verification meaningful. */
	if (uap->set != NULL && uap->how == SIG_BLOCK &&
	    !sce_thread_has_record(td)) {
		error = kern_sigprocmask(td, SIG_BLOCK, &set, &oset, 0);
		if (error != 0)
			return (error);
		return (uap->oset != NULL ?
		    copyout(&oset, uap->oset, sizeof(oset)) : 0);
	}
	if (uap->oset != NULL) {
		PROC_LOCK(td->td_proc);
		oset = td->td_sigmask;
		PROC_UNLOCK(td->td_proc);
		return (copyout(&oset, uap->oset, sizeof(oset)));
	}
	return (0);
}

static int
xi_sigaltstack(struct thread *td __unused, void *args)
{
	struct sigaltstack_args *uap = args;
	stack_t ss, oss;
	int error;

	SDT_PROBE1(sce, xi, , virtual, SYS_sigaltstack);
	if (uap->ss != NULL) {
		error = copyin(uap->ss, &ss, sizeof(ss));
		if (error != 0)
			return (error);
		if ((ss.ss_flags & ~SS_DISABLE) != 0)
			return (EINVAL);
		if ((ss.ss_flags & SS_DISABLE) == 0 && ss.ss_size < MINSIGSTKSZ)
			return (ENOMEM);
	}
	if (uap->oss != NULL) {
		bzero(&oss, sizeof(oss));
		oss.ss_flags = SS_DISABLE;
		return (copyout(&oss, uap->oss, sizeof(oss)));
	}
	return (0);
}

static int
xi_signal_refused(struct thread *td, void *args __unused)
{
	return (sce_xi_refused(td, ENOSYS, XI_REFUSE_NATIVE_SIG));
}

#define XI_SYSENT(n, fn) { .sy_narg = (n), .sy_call = (fn), \
	.sy_auevent = AUE_NULL, .sy_thrcnt = SY_THR_STATIC }
static struct sysent xi_sigaction_sysent = XI_SYSENT(3, xi_sigaction);
static struct sysent xi_sigprocmask_sysent = XI_SYSENT(3, xi_sigprocmask);
static struct sysent xi_sigaltstack_sysent = XI_SYSENT(2, xi_sigaltstack);
static struct sysent xi_signal_refused_sysent = XI_SYSENT(0, xi_signal_refused);
#undef XI_SYSENT

struct sysent *
sce_xi_native_signal(struct thread *td __unused, u_int code)
{
	switch (code) {
	case SYS_sigaction:
		return (&xi_sigaction_sysent);
	case SYS_sigprocmask:
		return (&xi_sigprocmask_sysent);
	case SYS_sigaltstack:
		return (&xi_sigaltstack_sysent);
	case SYS_sigfastblock:
	case SYS_sigreturn:
	case 342:	/* freebsd4_sigaction */
	case 344:	/* freebsd4_sigreturn */
	case SYS_setcontext:
	case SYS_swapcontext:
		return (&xi_signal_refused_sysent);
	default:
		return (NULL);
	}
}

static int
xi_page_error(uint64_t error, uint32_t access, bool delivery)
{

	if (error == XI_PF_ERROR_UNAVAILABLE)
		return (delivery ? EOPNOTSUPP : 0);
	if ((error & ~0x17UL) != 0 || (error & 4) == 0 ||
	    ((error & 2) != 0) != (access == XI_ACC_WRITE) ||
	    ((error & 16) != 0) != (access == XI_ACC_EXEC))
		return (EINVAL);
	return (0);
}

static int
xi_raise_trap(struct thread *td, void *args)
{
	syscallarg_t *a = args;
	struct proc *p = td->td_proc;
	struct sce_xi_trap trap;
	struct sce_xi_sigstate *ss;
	struct xi_ctx ctx;
	ksiginfo_t ksi;
	uint64_t rip;
	vm_prot_t prot;
	int error, signo, ucode;
	bool gate_dpl3, resolved, delivery;

	PROC_LOCK_ASSERT(p, MA_NOTOWNED);
	mtx_assert(&p->p_sigacts->ps_mtx, MA_NOTOWNED);
	/* Validate full-width inputs before narrowing or indexing the IDT. */
	if (a[0] > UINT32_MAX || a[1] > UINT32_MAX)
		return (sce_xi_refused(td, EINVAL, XI_REFUSE_CTL));
	error = sce_xi_snapshot(td, &ctx, XI_STATE_TRAP);
	if (error != 0)
		return (error);
	if (ctx.xc_aux[0] != 0)
		return (EINVAL);
	PROC_LOCK(p);
	ss = sce_thread_xi_signal_locked(td);
	delivery = ss != NULL && ss->guest_signals;
	PROC_UNLOCK(p);
	/* Raw-host faults can supply a reviewed error-code projection. Engine
	 * GuestMap failures (including low addresses outside HostRam) cannot.
	 * Preserve containment, but never admit missing evidence into a frame. */
	if (a[0] == XI_TRAP_PGFLT) {
		error = xi_page_error(ctx.xc_err, a[1], delivery);
		if (error != 0)
			return (sce_xi_refused(td, error, XI_REFUSE_CTL));
	}
	rip = ctx.xc_rip;
#if defined(SCE_HOST_AMD64)
	gate_dpl3 = a[0] == XI_TRAP_INTN && a[1] <= 255 &&
	    idt[a[1]].gd_dpl == SEL_UPL;
#else
	/* The supported guest long-mode DPL3 gates: #BP and #OF. */
	gate_dpl3 = a[0] == XI_TRAP_INTN && (a[1] == 3 || a[1] == 4);
#endif
	resolved = false;
	signo = ucode = 0;
	if (a[0] == XI_TRAP_PGFLT) {
		switch (a[1]) {
		case XI_ACC_READ:
			prot = VM_PROT_READ;
			break;
		case XI_ACC_WRITE:
			prot = VM_PROT_WRITE;
			break;
		case XI_ACC_EXEC:
			prot = VM_PROT_EXECUTE;
			break;
		default:
			return (sce_xi_refused(td, EINVAL, XI_REFUSE_CTL));
		}
		if (sce_xi_trap_excluded(a[2])) {
			/* Guest mappings cannot occupy translator-only ranges. */
			signo = SIGSEGV;
			ucode = SEGV_MAPERR;
		} else if (a[2] < XI_GUEST_LIMIT(p->p_sysent))
			resolved = vm_fault_trap(&p->p_vmspace->vm_map, a[2],
			    prot, VM_FAULT_NORMAL, &signo, &ucode) == KERN_SUCCESS;
	}
	error = sce_xi_trap_map(a[0], a[1], a[2], rip, gate_dpl3,
	    XI_GUEST_LIMIT(p->p_sysent), resolved, signo, ucode, &trap);
	if (error != 0)
		return (sce_xi_refused(td, error, trap.reason));
	/* si_addr is a signal-specific address (often RIP), whereas the
	 * architectural fault address is CR2 for #PF. Do not conflate them. */
	if (ctx.xc_trapno != (uint32_t)trap.trapno ||
	    (a[0] == XI_TRAP_PGFLT && ctx.xc_fault_addr != a[2]))
		return (EINVAL);
	ksiginfo_init_trap(&ksi);
	ksi.ksi_signo = trap.signo;
	ksi.ksi_code = trap.code;
	ksi.ksi_trapno = trap.trapno;
	ksi.ksi_addr = (void *)(uintptr_t)trap.addr;
	SDT_PROBE4(sce, xi, , trap, (uint32_t)a[0], (uint32_t)a[1], rip,
	    trap.signo);
	PROC_LOCK(p);
	ss = sce_thread_xi_signal_locked(td);
	if (ss == NULL || !ss->ready) {
		PROC_UNLOCK(p);
		return (EPROTO);
	}
	/* The outer adapter owns raising from before snapshot/VM resolution. */
	ss->trap_err = ctx.xc_err;
	ss->trap_addr = ctx.xc_fault_addr;
	PROC_UNLOCK(p);
	trapsignal(td, &ksi);
	return (0);
}

int
sce_xi_raise_trap(struct thread *td, void *args)
{
	struct proc *p = td->td_proc;
	struct sce_xi_sigstate *ss;
	int error;

	PROC_LOCK(p);
	ss = sce_thread_xi_signal_locked(td);
	if (ss == NULL || !ss->ready) {
		PROC_UNLOCK(p);
		return (EPROTO);
	}
	if (ss->raising || sce_xi_signal_lifecycle_blocked_locked(p)) {
		PROC_UNLOCK(p);
		return (EBUSY); /* no VM/trap/mask/admission side effect */
	}
	ss->raising = true;
	PROC_UNLOCK(p);
	error = xi_raise_trap(td, args);
	PROC_LOCK(p);
	ss->raising = false;
	PROC_UNLOCK(p);
	return (error);
}

bool
sce_xi_sendsig_contain(void (*catcher)(int),
    struct ksiginfo *ksi, sigset_t *mask)
{
	static struct timeval last;
	static int curpps;
	struct thread *td = curthread;
	struct proc *p = td->td_proc;
	struct sce_xi_sigstate *ss;
	struct sigacts *ps;
	struct sce_xi_event *event;
	int sig;

	if (!sce_xi_translated(p))
		return (false);
	PROC_LOCK_ASSERT(p, MA_OWNED);
	mtx_assert(&p->p_sigacts->ps_mtx, MA_OWNED);
	ss = sce_thread_xi_signal_locked(td);
	ps = p->p_sigacts;
	sig = ksi->ksi_signo;

	if (ss != NULL && ss->guest_signals && ss->ready) {
		if ((ksi->ksi_flags & KSI_TRAP) != 0 &&
		    ss->trap_err == XI_PF_ERROR_UNAVAILABLE) {
			mtx_unlock(&ps->ps_mtx);
			sce_xi_signal_fatal(td, "XI_PAGE_ERROR_UNAVAILABLE");
		}
		if (ss->count == XI_ADMISSION_LIMIT) {
			mtx_unlock(&ps->ps_mtx);
			sce_xi_signal_fatal(td, "XI_ADMISSION_OVERFLOW");
		}
		if (ss->sequence == UINT64_MAX) {
			mtx_unlock(&ps->ps_mtx);
			sce_xi_signal_fatal(td, "XI_ADMISSION_SEQUENCE");
		}
		event = &ss->events[(ss->head + ss->count) % XI_ADMISSION_LIMIT];
		bzero(event, sizeof(*event));
		ksiginfo_copy(ksi, &event->ksi);
		event->action.sa_handler = catcher;
		event->action.sa_mask = ps->ps_catchmask[_SIG_IDX(sig)];
		if (SIGISMEMBER(ps->ps_siginfo, sig))
			event->action.sa_flags |= SA_SIGINFO;
		if (SIGISMEMBER(ps->ps_sigonstack, sig))
			event->action.sa_flags |= SA_ONSTACK;
		if (SIGISMEMBER(ps->ps_signodefer, sig))
			event->action.sa_flags |= SA_NODEFER;
		if (SIGISMEMBER(ps->ps_sigreset, sig))
			event->action.sa_flags |= SA_RESETHAND;
		if (!SIGISMEMBER(ps->ps_sigintr, sig))
			event->action.sa_flags |= SA_RESTART;
		if (sig == SIGCHLD && (ps->ps_flag & PS_NOCLDSTOP) != 0)
			event->action.sa_flags |= SA_NOCLDSTOP;
		if (sig == SIGCHLD && (ps->ps_flag & PS_NOCLDWAIT) != 0)
			event->action.sa_flags |= SA_NOCLDWAIT;
		event->returnmask = *mask;
		event->guest_trap = (ksi->ksi_flags & KSI_TRAP) != 0;
		if (event->guest_trap) {
			event->err = ss->trap_err;
			event->fault_addr = ss->trap_addr;
		}
		event->sequence = ++ss->sequence;
		ss->count++;
		ss->admission_pending = true;
		SDT_PROBE2(sce, xi, , m3__admit, event->sequence, sig);
		/* No copyout, mask/reset change, lock drop or sleeping allocation.
		 * Native postsig_done commits before sv_sigpost can notify. */
		return (true);
	}
	SDT_PROBE3(sce, xi, , contained, ksi->ksi_signo, ksi->ksi_code,
	    (uint64_t)(uintptr_t)ksi->ksi_addr);
	/*
	 * Log only: ppsratecheck() is unsynchronized, so concurrent containments in
	 * different processes may each log a line (same convention as imgact_sce.c).
	 */
	if (ppsratecheck(&last, &curpps, 1))
		log(LOG_WARNING, "sce: xi: pid %d (%s): signal %d contained "
		    "(guest signal integration gate closed)\n", p->p_pid,
		    p->p_comm, ksi->ksi_signo);
	/* READ: FreeBSD kern_sig.c:3472-3479; sigexit requires PROC_LOCK. */
	mtx_unlock(&p->p_sigacts->ps_mtx);
	sigexit(td, ksi->ksi_signo);
	/* NOTREACHED */
	return (true);
}

static int
xi_coredump_probe(struct thread *td)
{
	struct proc *p = td->td_proc;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	/* p_emuldata is Sony state only after the sysvec test. No sleeping. */
	if (p->p_sysent == sce_exec_sysvec && sce_xi_translated(p))
		return (COREDUMPER_HIGH_PRIORITY);
	return (COREDUMPER_NOMATCH);
}

static int
xi_coredump_handle(struct thread *td, off_t limit __unused)
{
	struct proc *p = td->td_proc;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	PROC_UNLOCK(p);
	log(LOG_WARNING, "sce: xi: pid %d (%s): translated core dump refused\n",
	    p->p_pid, p->p_comm);
	return (EPERM);
}

static struct coredumper sce_xi_coredumper = {
	.cd_name = "sce_xi",
	.cd_probe = xi_coredump_probe,
	.cd_handle = xi_coredump_handle,
};

static void
xi_signal_init(void *arg __unused)
{
#if defined(SCE_HOST_AMD64)
	/* amd64 publishes at SI_ORDER_ANY. ARM installs admission when the
	 * first native ELF supplies its static sysvec, after all SYSINITs. */
	KASSERT(sce_exec_sysvec != NULL, ("XI signal policy without sysvec"));
	sce_exec_sysvec->sv_sigadmit = sce_xi_sigadmit;
#endif
	coredumper_register(&sce_xi_coredumper);
}
SYSINIT(sce_xi_signal, SI_SUB_EXEC, SI_ORDER_ANY + 1, xi_signal_init, NULL);

static void
xi_signal_uninit(void *arg __unused)
{
	if (sce_exec_sysvec != NULL)
		sce_exec_sysvec->sv_sigadmit = NULL;
	coredumper_unregister(&sce_xi_coredumper);
}
SYSUNINIT(sce_xi_signal, SI_SUB_EXEC, SI_ORDER_ANY, xi_signal_uninit, NULL);
