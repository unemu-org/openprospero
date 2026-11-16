/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * PS4 11.00 signal frame, measured 2026-11-01 in an own payload.
 * See docs/research/s28-signal-frame.md; 632/634 use a separate layout.
 */
#ifndef _COMPAT_SCE_SIGNAL_CONTEXT_H_
#define _COMPAT_SCE_SIGNAL_CONTEXT_H_

#ifdef _KERNEL
#include <sys/types.h>
#else
#include <stdbool.h>
#include <stdint.h>
#endif

#define SCE_MC_LEN 0x480
#define SCE_MC_REG_SIZE 0xe0
#define SCE_XFP_SIZE 0x140
#define SCE_XSTATE_MASK 7ULL /* x87, SSE, AVX; larger hosts: ASSUMED policy */

struct sce_signal_context {
	uint32_t sigmask[4];
	uint8_t prefix[0x30];
	uint64_t onstack;
	uint64_t rdi, rsi, rdx, rcx, r8, r9, rax, rbx, rbp;
	uint64_t r10, r11, r12, r13, r14, r15;
	uint32_t trapno;
	uint16_t fs, gs;
	uint64_t addr;
	uint32_t flags;
	uint16_t es, ds;
	uint64_t err, rip, cs, rflags, rsp, ss;
	uint64_t len, fpformat, ownedfp;
	uint8_t unknown[0x20]; /* OPEN: varies on retail; export zero */
	uint8_t fpstate[0x200];
	uint64_t xstate_bv;
	uint8_t xstate_reserved[0x38]; /* standard, non-compacted XSAVE */
	uint8_t ymm_hi128[0x100];
	uint64_t fsbase, gsbase; /* gsbase inferred; retail value was zero */
	uint8_t spare[0x30];
	uint64_t uc_link;
	struct {
		uint64_t sp, size;
		uint32_t flags, pad;
	} uc_stack;
	uint8_t tail[0x20];
};

#define SCE_SIG_OFFSET(field, off) \
	_Static_assert(__builtin_offsetof(struct sce_signal_context, field) == \
	    (off), "Orbis signal " #field)
_Static_assert(sizeof(struct sce_signal_context) == 0x500, "Orbis ucontext");
SCE_SIG_OFFSET(onstack, 0x40);
SCE_SIG_OFFSET(flags, 0xd0);
SCE_SIG_OFFSET(rip, 0xe0);
SCE_SIG_OFFSET(rsp, 0xf8);
SCE_SIG_OFFSET(len, 0x108);
SCE_SIG_OFFSET(fpformat, 0x110);
SCE_SIG_OFFSET(ownedfp, 0x118);
SCE_SIG_OFFSET(unknown, 0x120);
SCE_SIG_OFFSET(fpstate, 0x140);
SCE_SIG_OFFSET(fpstate[0x190], 0x2d0);
SCE_SIG_OFFSET(xstate_bv, 0x340);
SCE_SIG_OFFSET(ymm_hi128[15 * 16], 0x470);
SCE_SIG_OFFSET(fsbase, 0x480);
SCE_SIG_OFFSET(gsbase, 0x488);
SCE_SIG_OFFSET(uc_link, 0x4c0);
SCE_SIG_OFFSET(uc_stack.sp, 0x4c8);
SCE_SIG_OFFSET(uc_stack.size, 0x4d0);
SCE_SIG_OFFSET(uc_stack.flags, 0x4d8);
#undef SCE_SIG_OFFSET

/* Portable guest-only adapter. Include XI, errno and string declarations
 * first. No native mcontext, PCB, TLS or host FPU participates here. */
#ifdef SCE_SIGNAL_XI_ADAPTER
struct sce_signal_xi_policy {
	uint64_t maxuser, user_flags, userchange;
	uint32_t mxcsr_mask;
	uint16_t cs, ss, fs, gs;
};

static inline int
sce_signal_xi_address(uint64_t addr, uint64_t maxuser)
{
	return (addr < maxuser &&
	    !(addr >= XI_HOST_HOLE_LO && addr < XI_HOST_HOLE_HI) &&
	    !(addr >= XI_HOST_BAND_LO && addr < XI_HOST_BAND_HI));
}

static inline int
sce_signal_xi_selectors(uint64_t cs, uint64_t ss, uint16_t ds,
    uint16_t es, uint16_t fs, uint16_t gs,
    const struct sce_signal_xi_policy *p)
{
	/* Explicit supported long-mode GDT subset. LDT/compatibility-mode
	 * contexts need engine semantics and remain a named acceptance gap. */
	return (cs == p->cs && ss == p->ss &&
	    (ds == 0 || ds == p->ss) && (es == 0 || es == p->ss) &&
	    (fs == 0 || fs == p->fs || fs == p->ss) &&
	    (gs == 0 || gs == p->gs || gs == p->ss));
}

static inline void
sce_signal_xi_fp_init(struct xi_ctx *c, uint32_t mxcsr,
    const struct sce_signal_xi_policy *p)
{
	uint16_t cw = 0x037f;

	memset(c->xc_fx, 0, sizeof(c->xc_fx));
	memset(c->xc_ymmh, 0, sizeof(c->xc_ymmh));
	memcpy(c->xc_fx, &cw, sizeof(cw));
	mxcsr &= p->mxcsr_mask;
	memcpy(c->xc_fx + 24, &mxcsr, sizeof(mxcsr));
	memcpy(c->xc_fx + 28, &p->mxcsr_mask, sizeof(p->mxcsr_mask));
	c->xc_xstate_bv = XI_GUEST_XSTATE_MASK;
	c->xc_flags = XI_CTX_FP;
}

static inline void
sce_signal_xi_fp_normalize(struct xi_ctx *c,
    const struct sce_signal_xi_policy *p)
{
	uint16_t cw = 0x037f;
	uint32_t mxcsr;

	if ((c->xc_xstate_bv & 1) == 0) {
		memset(c->xc_fx, 0, 24);
		memcpy(c->xc_fx, &cw, sizeof(cw));
		memset(c->xc_fx + 32, 0, 128);
	}
	/* MXCSR is legacy state, independent of absent XMM initialization. */
	if ((c->xc_xstate_bv & 2) == 0)
		memset(c->xc_fx + 160, 0, 256);
	if ((c->xc_xstate_bv & 4) == 0)
		memset(c->xc_ymmh, 0, sizeof(c->xc_ymmh));
	memcpy(&mxcsr, c->xc_fx + 24, sizeof(mxcsr));
	mxcsr &= p->mxcsr_mask; /* native fpusetregs masks reserved bits */
	memcpy(c->xc_fx + 24, &mxcsr, sizeof(mxcsr));
	memcpy(c->xc_fx + 28, &p->mxcsr_mask, sizeof(p->mxcsr_mask));
	memset(c->xc_fx + 416, 0, 96);
}

static inline int
sce_signal_xi_validate_image(const struct xi_ctx *c,
    const struct sce_signal_xi_policy *p, bool fault_image)
{
	if (c->xc_size != sizeof(*c) || c->xc_flags != XI_CTX_FP ||
	    c->xc_ret != 0 || c->xc_pad0 != 0 || c->xc_reserved != 0 ||
	    c->xc_aux[1] != 0 ||
	    c->xc_state_kind < XI_STATE_SYSCALL ||
	    c->xc_state_kind > XI_STATE_ASYNC ||
	    (c->xc_mc_flags & ~XI_GUEST_MC_FLAGS_MASK) != 0 ||
	    (c->xc_xstate_bv & ~XI_GUEST_XSTATE_MASK) != 0 ||
	    ((c->xc_rflags ^ p->user_flags) & ~p->userchange) != 0 ||
	    !sce_signal_xi_selectors(c->xc_cs, c->xc_ss, c->xc_ds,
	    c->xc_es, c->xc_fs, c->xc_gs, p) ||
	    (!sce_signal_xi_address(c->xc_rip, p->maxuser) &&
	    !(fault_image && c->xc_state_kind == XI_STATE_TRAP &&
	    c->xc_trapno == 12 && c->xc_rip == c->xc_fault_addr &&
	    ((c->xc_rip >= XI_HOST_HOLE_LO && c->xc_rip < XI_HOST_HOLE_HI) ||
	    (c->xc_rip >= XI_HOST_BAND_LO && c->xc_rip < XI_HOST_BAND_HI)))) ||
	    !sce_signal_xi_address(c->xc_gpr[4], p->maxuser) ||
	    c->xc_fsbase >= p->maxuser || c->xc_gsbase >= p->maxuser)
		return (EINVAL);
	return (0);
}

/* Resumable contexts always retain the strict guest address policy. */
static inline int
sce_signal_xi_validate(const struct xi_ctx *c,
    const struct sce_signal_xi_policy *p)
{
	return (sce_signal_xi_validate_image(c, p, false));
}

static inline void
sce_signal_xi_out(struct sce_signal_context *u, const struct xi_ctx *c)
{
	memset(u, 0, sizeof(*u));
#define SCE_XI_OUT(name, index) u->name = c->xc_gpr[index]
	SCE_XI_OUT(rax, 0); SCE_XI_OUT(rcx, 1); SCE_XI_OUT(rdx, 2);
	SCE_XI_OUT(rbx, 3); SCE_XI_OUT(rsp, 4); SCE_XI_OUT(rbp, 5);
	SCE_XI_OUT(rsi, 6); SCE_XI_OUT(rdi, 7); SCE_XI_OUT(r8, 8);
	SCE_XI_OUT(r9, 9); SCE_XI_OUT(r10, 10); SCE_XI_OUT(r11, 11);
	SCE_XI_OUT(r12, 12); SCE_XI_OUT(r13, 13); SCE_XI_OUT(r14, 14);
	SCE_XI_OUT(r15, 15);
#undef SCE_XI_OUT
	u->rip = c->xc_rip; u->rflags = c->xc_rflags;
	u->fsbase = c->xc_fsbase; u->gsbase = c->xc_gsbase;
	u->cs = c->xc_cs; u->ss = c->xc_ss;
	u->ds = c->xc_ds; u->es = c->xc_es;
	u->fs = c->xc_fs; u->gs = c->xc_gs;
	u->trapno = c->xc_trapno; u->err = c->xc_err;
	u->addr = c->xc_fault_addr; u->flags = c->xc_mc_flags;
	u->len = SCE_MC_LEN;
	u->fpformat = 0x10002; /* native FPFMT_XMM */
	u->ownedfp = 0x20002; /* canonical guest bytes, FPOWNED_PCB */
	memcpy(u->fpstate, c->xc_fx, sizeof(u->fpstate));
	memcpy(u->ymm_hi128, c->xc_ymmh, sizeof(u->ymm_hi128));
	u->xstate_bv = c->xc_xstate_bv;
}

/* Transactional: dst is untouched on rejection. NODEV preserves the current
 * guest FP; NONE installs architectural initial state, not Orbis entry FP. */
static inline int
sce_signal_xi_in(struct xi_ctx *dst, const struct sce_signal_context *u,
    const struct xi_ctx *current, const struct sce_signal_xi_policy *p)
{
	struct xi_ctx c = *current;
	unsigned i;

	if (u->len != SCE_MC_LEN || (u->flags & ~0xfU) != 0 ||
	    ((u->rflags ^ current->xc_rflags) & ~p->userchange) != 0 ||
	    !sce_signal_xi_selectors(u->cs, u->ss, u->ds, u->es,
	    u->fs, u->gs, p))
		return (EINVAL);
	/* Validate inline standard XSAVE even for legacy/NODEV contexts. */
	if ((u->xstate_bv & ~SCE_XSTATE_MASK) != 0)
		return (EINVAL);
	for (i = 0; i < sizeof(u->xstate_reserved); i++)
		if (u->xstate_reserved[i] != 0)
			return (EINVAL);
	if (u->fpformat == 0x10000) {
		/* NODEV ignores the owner and FP bytes, as native does. */
	} else if (u->fpformat != 0x10002)
		return (EINVAL);
	else if (u->ownedfp == 0x20000)
		sce_signal_xi_fp_init(&c, 0x1f80, p);
	else if (u->ownedfp == 0x20001 || u->ownedfp == 0x20002) {
		memcpy(c.xc_fx, u->fpstate, sizeof(c.xc_fx));
		memcpy(c.xc_ymmh, u->ymm_hi128, sizeof(c.xc_ymmh));
		c.xc_xstate_bv = u->xstate_bv;
		sce_signal_xi_fp_normalize(&c, p);
	} else
		return (EINVAL);
#define SCE_XI_IN(name, index) c.xc_gpr[index] = u->name
	SCE_XI_IN(rax, 0); SCE_XI_IN(rcx, 1); SCE_XI_IN(rdx, 2);
	SCE_XI_IN(rbx, 3); SCE_XI_IN(rsp, 4); SCE_XI_IN(rbp, 5);
	SCE_XI_IN(rsi, 6); SCE_XI_IN(rdi, 7); SCE_XI_IN(r8, 8);
	SCE_XI_IN(r9, 9); SCE_XI_IN(r10, 10); SCE_XI_IN(r11, 11);
	SCE_XI_IN(r12, 12); SCE_XI_IN(r13, 13); SCE_XI_IN(r14, 14);
	SCE_XI_IN(r15, 15);
#undef SCE_XI_IN
	c.xc_rip = u->rip; c.xc_rflags = u->rflags;
	c.xc_fsbase = u->fsbase; c.xc_gsbase = u->gsbase;
	c.xc_cs = u->cs; c.xc_ss = u->ss;
	c.xc_ds = u->ds; c.xc_es = u->es;
	c.xc_fs = u->fs; c.xc_gs = u->gs;
	c.xc_trapno = u->trapno; c.xc_err = u->err;
	c.xc_fault_addr = u->addr;
	c.xc_mc_flags = u->flags & XI_GUEST_MC_FLAGS_MASK;
	c.xc_state_kind = XI_STATE_ASYNC;
	c.xc_ret = 0;
	c.xc_aux[0] = c.xc_aux[1] = 0;
	if (sce_signal_xi_validate(&c, p) != 0)
		return (EINVAL);
	*dst = c;
	return (0);
}

/* Completion precedes deferred frame construction. A restart is a guest
 * instruction replay; the native host syscall must return exactly once. */
static inline void
sce_signal_xi_complete(struct xi_ctx *c, int error, uint64_t rax,
    uint64_t rdx, int restart_error)
{
	if (error == restart_error) {
		c->xc_rip -= 2;
		c->xc_ret = XI_RET_CONTEXT | XI_RET_RESTART;
	} else {
		if (error == 0) {
			c->xc_gpr[0] = rax;
			c->xc_gpr[2] = rdx;
			c->xc_rflags &= ~1ULL;
		} else {
			c->xc_gpr[0] = error;
			c->xc_rflags |= 1;
		}
		c->xc_ret = XI_RET_CONTEXT;
	}
	/* RCX/R11 already carry the immutable XI v3 IRET entry convention. */
	c->xc_state_kind = XI_STATE_ASYNC;
	c->xc_aux[0] = c->xc_aux[1] = 0;
}
#endif /* SCE_SIGNAL_XI_ADAPTER */

#if (defined(_KERNEL) && defined(__amd64__)) || defined(SCE_SIGNAL_CONTEXT_ADAPTER_TEST)
/* Include after native mcontext_t. The registers/tags retain native order. */
_Static_assert(__builtin_offsetof(mcontext_t, mc_fpstate) == SCE_MC_REG_SIZE,
    "native register/tag size");
_Static_assert(__builtin_offsetof(mcontext_t, mc_rdi) == 8,
    "native trapframe offset");
_Static_assert(__builtin_offsetof(mcontext_t, mc_len) == 0xc8,
    "native context length offset");
_Static_assert(__builtin_offsetof(mcontext_t, mc_flags) == 0x90,
    "native flags offset");
_Static_assert(__builtin_offsetof(mcontext_t, mc_rip) == 0xa0,
    "native PC offset");
_Static_assert(sizeof(((mcontext_t *)0)->mc_fpstate) == 0x200,
    "native savefpu legacy size");

static inline void
sce_signal_context_out(struct sce_signal_context *uc, const mcontext_t *mc,
    const char *xfpusave, size_t xfpusave_len)
{

	memset(uc, 0, sizeof(*uc));
	memcpy(&uc->onstack, mc, SCE_MC_REG_SIZE);
	uc->len = SCE_MC_LEN;
	uc->flags &= ~_MC_HASFPXSTATE;
	memcpy(uc->fpstate, mc->mc_fpstate, sizeof(uc->fpstate));
	if (xfpusave != NULL) {
		if (xfpusave_len > SCE_XFP_SIZE)
			xfpusave_len = SCE_XFP_SIZE;
		memcpy(&uc->xstate_bv, xfpusave, xfpusave_len);
		/* ASSUMED: on larger hosts retain only components 0-2.
		 * A standard header never advertises missing higher components. */
		uc->xstate_bv &= SCE_XSTATE_MASK;
		memset(uc->xstate_reserved, 0, sizeof(uc->xstate_reserved));
	}
	uc->fsbase = mc->mc_fsbase;
	uc->gsbase = mc->mc_gsbase;
}

static inline void
sce_signal_context_in(mcontext_t *mc, const struct sce_signal_context *uc)
{

	memset(mc, 0, sizeof(*mc));
	memcpy(mc, &uc->onstack, SCE_MC_REG_SIZE);
	mc->mc_len = sizeof(*mc);
	memcpy(mc->mc_fpstate, uc->fpstate, sizeof(uc->fpstate));
	mc->mc_fsbase = uc->fsbase;
	mc->mc_gsbase = uc->gsbase;
	/* No user extended-state pointer: 417 supplies the inline kernel copy. */
}
#endif
#endif
