/* SPDX-License-Identifier: BSD-2-Clause */
/* Native host ABI only: no Sony frame, native417, libc or guest state. */
#include <sys/types.h>
#include <ucontext.h>
#include "host_signal.h"

/* Pinned sys/x86/include/ucontext.h: 16 GPR words precede trapno.
 * Keep the Rust raw extractor independent of libc's private representations. */
_Static_assert(offsetof(ucontext_t, uc_mcontext) == 16, "native mcontext");
#if defined(__x86_64__)
_Static_assert(offsetof(mcontext_t, mc_trapno) == 128, "native trapno");
_Static_assert(offsetof(mcontext_t, mc_addr) == 136, "native addr");
_Static_assert(offsetof(mcontext_t, mc_err) == 152, "native err");

#elif defined(__aarch64__)
_Static_assert(offsetof(mcontext_t, mc_spare[0]) == 816, "private ESR");
_Static_assert(offsetof(mcontext_t, mc_spare[1]) == 824, "private FAR");
#else
#error "unsupported host"
#endif

static __thread struct xlate_slot *host_slot
    __attribute__((tls_model("initial-exec")));

void
orbis_xlate_set_slot(const struct xlate_slot *slot)
{
    host_slot = (struct xlate_slot *)(uintptr_t)slot;
}

static void __attribute__((noreturn))
host_failed(struct xlate_slot *slot, uint32_t reason)
{
    if (slot != NULL) {
        atomic_store_explicit(&slot->fatal_reason, reason, memory_order_relaxed);
        atomic_fetch_add_explicit(&slot->fatal_count, 1, memory_order_relaxed);
    }
    if (slot != NULL && slot->reserved[0] == 1) {
        uintptr_t rip = atomic_load_explicit(&slot->fault, memory_order_relaxed);
        uint64_t guest = rip ? *(volatile uint64_t *)rip : 0;
        uint64_t number = ((uint64_t)XI_TAG_CTL << XI_TAG_SHIFT) | XI_CTL_REPORT;
#if defined(__x86_64__)
        register uint64_t detail __asm__("r10") = reason;
        __asm__ volatile("syscall" : "+a"(number), "+r"(detail) :
            "D"((uint64_t)XI_REPORT_CHILD_FAILURE), "S"((uint64_t)0x104), "d"(guest) :
            "rcx", "r11", "cc", "memory");
#else
        register uint64_t x8 __asm__("x8") = number;
        register uint64_t x0 __asm__("x0") = XI_REPORT_CHILD_FAILURE;
        register uint64_t x1 __asm__("x1") = 0x104;
        register uint64_t x2 __asm__("x2") = guest;
        register uint64_t x3 __asm__("x3") = reason;
        __asm__ volatile("svc #0" : "+r"(x8), "+r"(x0), "+r"(x1), "+r"(x2), "+r"(x3) : : "cc", "memory");
#endif
    }
    /* Normal engine transport retains its existing private diagnostics. */
#if defined(__x86_64__)
    __asm__ volatile("syscall; ud2" : : "a"((uint64_t)1),
        "D"((uint64_t)70) : "rcx", "r11", "cc", "memory");
#else
    register uint64_t x8 __asm__("x8") = 1;
    register uint64_t x0 __asm__("x0") = 70;
    __asm__ volatile("svc #0; brk #0" : "+r"(x0), "+r"(x8) : : "cc", "memory");
#endif
    __builtin_unreachable();
}

static void
host_upcall(struct xlate_slot *slot, const struct xi_host_event *event)
{
    struct xlate_host_registers regs;
    mcontext_t *mc;
    uint32_t reason;

    if (slot == NULL || event == NULL || event->xh_host_context == 0)
        host_failed(slot, XI_HOST_BAD_EVENT);
    /* Volatile integer stores prohibit lowering initialization to libc memset. */
    for (size_t i = 0; i < sizeof(regs) / sizeof(uint64_t); i++)
        ((volatile uint64_t *)&regs)[i] = 0;
    mc = &((ucontext_t *)(uintptr_t)event->xh_host_context)->uc_mcontext;
    /* Read-only execution-site evidence for ASYNC too. Only FAULT may edit
     * the saved context below; an ASYNC witness never redirects host state. */
#if defined(__x86_64__)
    regs.pc = mc->mc_rip;
    if (event->xh_reason == XI_HOST_FAULT) {
        regs.sp = mc->mc_rsp;
        regs.fp = mc->mc_rbp;
        regs.callee_saved[0] = mc->mc_rbx;
        regs.callee_saved[1] = mc->mc_r12;
        regs.callee_saved[2] = mc->mc_r13;
        regs.callee_saved[3] = mc->mc_r14;
        regs.callee_saved[4] = mc->mc_r15;
        regs.scratch = mc->mc_r11;
    }
#else
    regs.pc = mc->mc_gpregs.gp_elr;
    if (event->xh_reason == XI_HOST_FAULT) {
        regs.sp = mc->mc_gpregs.gp_sp;
        regs.fp = mc->mc_gpregs.gp_x[29];
        regs.lr = mc->mc_gpregs.gp_lr;
        for (size_t i = 0; i < 10; i++)
            regs.callee_saved[i] = mc->mc_gpregs.gp_x[19 + i];
        for (size_t i = 0; i < 8; i++)
            __builtin_memcpy(&regs.simd[i], &mc->mc_fpregs.fp_q[8 + i], sizeof(uint64_t));
        regs.scratch = mc->mc_gpregs.gp_x[9];
    }
#endif
    reason = orbis_xlate_host_event(slot, event, &regs);
    if (reason != 0)
        host_failed(slot, reason);
    if (event->xh_reason == XI_HOST_FAULT) {
        /* Copy EVERY amd64 recovery field, including r11. Leave host FP,
         * TLS, mask, selectors and all other registers exactly as captured. */
#if defined(__x86_64__)
        mc->mc_rip = regs.pc;
        mc->mc_rsp = regs.sp;
        mc->mc_rbp = regs.fp;
        mc->mc_rbx = regs.callee_saved[0];
        mc->mc_r12 = regs.callee_saved[1];
        mc->mc_r13 = regs.callee_saved[2];
        mc->mc_r14 = regs.callee_saved[3];
        mc->mc_r15 = regs.callee_saved[4];
        mc->mc_r11 = regs.scratch;
#else
        mc->mc_gpregs.gp_elr = regs.pc;
        mc->mc_gpregs.gp_sp = regs.sp;
        mc->mc_gpregs.gp_x[29] = regs.fp;
        mc->mc_gpregs.gp_lr = regs.lr;
        for (size_t i = 0; i < 10; i++)
            mc->mc_gpregs.gp_x[19 + i] = regs.callee_saved[i];
        for (size_t i = 0; i < 8; i++)
            __builtin_memcpy(&mc->mc_fpregs.fp_q[8 + i], &regs.simd[i], sizeof(uint64_t));
        mc->mc_gpregs.gp_x[9] = regs.scratch;
#endif
    }
}

static void __attribute__((noreturn))
host_return(struct xlate_slot *slot, const struct xi_host_event *event)
{
    uint64_t number = ((uint64_t)XI_TAG_CTL << XI_TAG_SHIFT) |
        XI_CTL_HOST_SIGRETURN;
    uint64_t token = event->xh_token, context = event->xh_host_context;

    /* K's in-flight token also excludes recursion through the CTL5 boundary.
     * A successful restore resumes the interrupted host context, never here. */
    atomic_store_explicit(&slot->depth, 0, memory_order_release);
#if defined(__x86_64__)
    __asm__ volatile("syscall" : "+a"(number) : "D"(token), "S"(context) :
        "rcx", "r11", "cc", "memory");
#else
    register uint64_t x8 __asm__("x8") = number;
    register uint64_t x0 __asm__("x0") = token;
    register uint64_t x1 __asm__("x1") = context;
    __asm__ volatile("svc #0" : "+r"(x0), "+r"(x1), "+r"(x8) : : "cc", "memory");
#endif
    host_failed(slot, XI_HOST_RETURN_FAILED);
}

/* Restricted child TLS is exactly one explicit pointer, never a libthr TCB.
 * No compiler TLS access, errno, stack protector, allocator or libc here. */
static struct xlate_slot *
child_slot(void)
{
    struct xlate_slot *slot;
#if defined(__x86_64__)
    __asm__ volatile("movq %%fs:0, %0" : "=r"(slot));
#else
    uintptr_t tp;
    __asm__ volatile("mrs %0, tpidr_el0" : "=r"(tp));
    slot = *(struct xlate_slot **)tp;
#endif
    return slot;
}
void orbis_xlate_host_upcall(const struct xi_host_event *e) { host_upcall(host_slot, e); }
void orbis_xlate_host_return(const struct xi_host_event *e) { host_return(host_slot, e); }
void orbis_xlate_child_upcall(const struct xi_host_event *e) { host_upcall(child_slot(), e); }
void orbis_xlate_child_return(const struct xi_host_event *e) { host_return(child_slot(), e); }
