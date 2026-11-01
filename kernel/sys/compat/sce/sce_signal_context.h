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

#if defined(_KERNEL) || defined(SCE_SIGNAL_CONTEXT_ADAPTER_TEST)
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
