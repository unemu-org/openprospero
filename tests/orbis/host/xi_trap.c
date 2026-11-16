/* SPDX-License-Identifier: BSD-2-Clause */
#include <sys/types.h>
#include <sys/time.h>
#include <stdint.h>
#include <stdbool.h>
#include <assert.h>
#include <stdio.h>
#include <string.h>
#include <setjmp.h>

/* READ: FreeBSD sys/{sys/signal.h,x86/include/trap.h,sys/syscall.h}.
 * Never use the build host's signal numbers, codes or structures. */
#define EPROTO 92
#define EBUSY 16
#define KASSERT(c,m) assert(c)
#define EINVAL 22
#define ENOMEM 12
#define EFAULT 14
#define EPERM 1
#define ENOSYS 78
#define SIGILL 4
#define SIGTRAP 5
#define SIGFPE 8
#define SIGKILL 9
#define SIGBUS 10
#define SIGSEGV 11
#define SIGSTOP 17
#define SIGUSR1 30
#define SIGCHLD 20
#define FPE_INTDIV 2
#define FPE_INTOVF 1
#define TRAP_TRACE 2
#define TRAP_BRKPT 1
#define ILL_PRVOPC 5
#define BUS_OBJERR 3
#define BUS_ADRERR 2
#define BUS_OOMERR 100
#define SEGV_MAPERR 1
#define SEGV_ACCERR 2
#define T_DIVIDE 18
#define T_TRCTRAP 10
#define T_BPTFLT 3
#define T_PRIVINFLT 1
#define T_PROTFLT 9
#define T_STKFLT 27
#define T_OFLOW 20
#define T_PAGEFLT 12
#define _SIG_VALID(s) ((s) > 0 && (s) <= 128)
#define SIG_DFL ((void (*)(int))0)
#define SIG_IGN ((void (*)(int))1)
#define SA_ONSTACK 1
#define SA_RESTART 2
#define SA_RESETHAND 4
#define SA_NOCLDSTOP 8
#define SA_NODEFER 16
#define SA_NOCLDWAIT 32
#define SA_SIGINFO 64
#define SIG_BLOCK 1
#define SIG_UNBLOCK 2
#define SIG_SETMASK 3
#define PS_NOCLDSTOP 2
#define PS_NOCLDWAIT 1
#define _SIG_IDX(s) ((s)-1)
#define SIGISMEMBER(set,s) (((set).bits[((s)-1)/32] & (1U << (((s)-1)%32))) != 0)
#define KSI_TRAP 1
#define ksiginfo_copy(src,dst) (*(dst)=*(src))
#define SDT_PROBE2(...) ((void)0)

#define SS_DISABLE 4
#define MINSIGSTKSZ 2048
#define SYS_sigaction 416
#define SYS_sigprocmask 340
#define SYS_sigaltstack 53
#define SYS_sigfastblock 573
#define SYS_sigreturn 417
#define SYS_setcontext 422
#define SYS_swapcontext 423
#define VM_MAXUSER_ADDRESS UINT64_C(0x800000000000)
#define VM_PROT_READ 1
#define VM_PROT_WRITE 2
#define VM_PROT_EXECUTE 4
#define VM_FAULT_NORMAL 0
#define KERN_SUCCESS 0
#define SEL_UPL 3
#define MA_NOTOWNED 0
#define MA_OWNED 1
#define LOG_WARNING 4
#define AUE_NULL 0
#define SY_THR_STATIC 1
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define sigset_t xi_host_sigset_t
typedef struct { uint32_t bits[4]; } sigset_t;
typedef struct { void *ss_sp; size_t ss_size; int ss_flags; } stack_t;
typedef uint64_t syscallarg_t;
typedef int vm_prot_t;
struct sigaction { void (*sa_handler)(int); int sa_flags; sigset_t sa_mask; };
struct sigaction_args { int sig; const struct sigaction *act; struct sigaction *oact; };
struct sigprocmask_args { int how; const sigset_t *set; sigset_t *oset; };
struct sigaltstack_args { const stack_t *ss; stack_t *oss; };
struct sigacts { int ps_mtx, ps_flag; uint64_t sentinel;
    sigset_t ps_catchmask[128], ps_siginfo, ps_sigonstack, ps_signodefer, ps_sigreset, ps_sigintr;
};
struct vmspace { int vm_map; };
struct thread;
struct sysentvec { uint64_t sv_maxuser; int (*sv_sigadmit)(struct thread *,int); };
struct proc {
    struct sigacts *p_sigacts;
    struct sysentvec *p_sysent;
    struct vmspace *p_vmspace;
    int locked, p_pid;
    char p_comm[16];
    bool translated;
};
struct thread { struct { unsigned code; } td_sa; struct proc *td_proc; sigset_t td_sigmask; stack_t td_sigstk; };
struct ksiginfo { int ksi_signo, ksi_code, ksi_trapno; void *ksi_addr; unsigned ksi_flags; };
typedef struct ksiginfo ksiginfo_t;
struct sysent { int sy_narg; int (*sy_call)(struct thread *, void *); int sy_auevent, sy_thrcnt; };
struct coredumper {
    const char *cd_name;
    int (*cd_probe)(struct thread *);
    int (*cd_handle)(struct thread *, off_t);
};
#define COREDUMPER_HIGH_PRIORITY 100
#define COREDUMPER_NOMATCH (-1)
static struct { int gd_dpl; } idt[256];
static struct sysentvec sony_sysvec = {.sv_maxuser=VM_MAXUSER_ADDRESS}, other_sysvec;
static struct sysentvec *sce_exec_sysvec = &sony_sysvec;
static struct thread *curthread;
static struct coredumper *registered_dumper;
static int register_count, unregister_count, translated_checks;
static uint32_t refusal_reason;
static uint64_t guest_rip, fault_addr;
static int fault_result, fault_signo, fault_code, fault_calls, fault_prot;
static int trap_calls, exit_signal;
static ksiginfo_t last_trap;
static jmp_buf exit_jmp;
static unsigned probe_virtual, probe_trap, probe_contained;
static uint64_t last_virtual, last_probe_rip, last_contained_addr;
static int last_probe_signo;
#define PROC_LOCK_ASSERT(p, state) assert((p)->locked == (state))
#define PROC_LOCK(p) do { PROC_LOCK_ASSERT(p, MA_NOTOWNED); (p)->locked = 1; } while (0)
#define PROC_UNLOCK(p) do { PROC_LOCK_ASSERT(p, MA_OWNED); (p)->locked = 0; } while (0)
static void mtx_assert(const int *m, int state) { assert(*m == state); }
static void mtx_unlock(int *m) { mtx_assert(m, MA_OWNED); *m = 0; }
static int copyin(const void *src, void *dst, size_t n) {
    PROC_LOCK_ASSERT(curthread->td_proc, MA_NOTOWNED);
    if (src == (const void *)(uintptr_t)1) return EFAULT;
    memcpy(dst, src, n); return 0;
}
static int copyout(const void *src, void *dst, size_t n) {
    PROC_LOCK_ASSERT(curthread->td_proc, MA_NOTOWNED);
    if (dst == (void *)(uintptr_t)1) return EFAULT;
    memcpy(dst, src, n); return 0;
}
#define bzero(p, n) memset(p, 0, n)
static int host_log(int level __unused, const char *fmt __unused, ...) { return 0; }
#define log host_log
static int ppsratecheck(struct timeval *last __unused, int *curpps __unused,
    int maxpps __unused) { return 1; }
static void ksiginfo_init_trap(ksiginfo_t *ksi) { memset(ksi, 0, sizeof(*ksi)); ksi->ksi_flags = KSI_TRAP; }
static int sce_xi_refused(struct thread *td __unused, int error, uint32_t reason) {
    refusal_reason = reason; return error;
}
static bool lifecycle_gate;
static bool sce_xi_signal_lifecycle_blocked_locked(struct proc *p) {
 PROC_LOCK_ASSERT(p,MA_OWNED);return lifecycle_gate;
}
static int sce_xi_sigadmit(struct thread *td,int sig) {
 (void)sig;return !sce_xi_signal_lifecycle_blocked_locked(td->td_proc);
}
static bool sce_xi_translated(struct proc *p) { translated_checks++; return p->translated; }
static int vm_fault_trap(int *map, uint64_t addr, vm_prot_t prot, int flags,
    int *signo, int *code) {
    struct proc *p = curthread->td_proc;
    PROC_LOCK_ASSERT(p, MA_NOTOWNED);
    mtx_assert(&p->p_sigacts->ps_mtx, MA_NOTOWNED);
    assert(map == &p->p_vmspace->vm_map && flags == VM_FAULT_NORMAL);
    fault_calls++; fault_addr = addr; fault_prot = prot;
    *signo = fault_signo; *code = fault_code; return fault_result;
}
static void trapsignal(struct thread *td, ksiginfo_t *ksi) {
    PROC_LOCK_ASSERT(td->td_proc, MA_NOTOWNED);
    mtx_assert(&td->td_proc->p_sigacts->ps_mtx, MA_NOTOWNED);
    assert(ksi->ksi_flags & KSI_TRAP); assert(probe_trap == (unsigned)trap_calls + 1);
    last_trap = *ksi; trap_calls++;
}
static void sigexit(struct thread *td, int sig) __attribute__((noreturn));
static void sigexit(struct thread *td, int sig) {
    PROC_LOCK_ASSERT(td->td_proc, MA_OWNED);
    mtx_assert(&td->td_proc->p_sigacts->ps_mtx, MA_NOTOWNED);
    assert(probe_contained > 0); exit_signal = sig; longjmp(exit_jmp, 1);
}
static void coredumper_register(struct coredumper *cd) {
    assert(registered_dumper == NULL); registered_dumper = cd; register_count++;
}
static void coredumper_unregister(struct coredumper *cd) {
    assert(registered_dumper == cd); registered_dumper = NULL; unregister_count++;
}
#define SYSINIT(name, sub, order, fn, arg) static void (*host_init)(void *) = fn
#define SYSUNINIT(name, sub, order, fn, arg) static void (*host_uninit)(void *) = fn
#define SDT_PROVIDER_DECLARE(...)
#define SDT_PROBE_DEFINE1(...)
#define SDT_PROBE_DEFINE3(...)
#define SDT_PROBE_DEFINE4(...)
#define SDT_PROBE1(p, m, f, n, code) do { probe_virtual++; last_virtual = (code); } while (0)
#define SDT_PROBE3(p, m, f, n, sig, code, addr) do { \
    (void)(sig); (void)(code); probe_contained++; last_contained_addr = (addr); \
} while (0)
#define SDT_PROBE4(p, m, f, n, form, detail, rip, sig) do { \
    (void)(form); (void)(detail); probe_trap++; last_probe_rip = (rip); \
    last_probe_signo = (sig); \
} while (0)

#define EOPNOTSUPP 45
/* HOST TESTS */
/* XI v3 snapshot/registration boundary for the trap adapter fixture.
 * Guest validation and trap/admission handlers are production functions.
 */
#define SCE_SIGNAL_XI_ADAPTER 1
#include "compat/sce/sce_signal_context.h"
#define PSL_USER 0x202
#define PSL_USERCHANGE 0x254dd5
#define _ucodesel 0x43
#define _udatasel 0x3b
#define _ufssel 0x13
#define _ugssel 0x1b
static const uint32_t cpu_mxcsr_mask=0xffbf;
static struct xi_ctx published;
static struct sce_xi_sigstate trap_state={.ready=true};

static struct sce_xi_sigstate *sce_thread_xi_signal_locked(struct thread *td) {
    PROC_LOCK_ASSERT(td->td_proc,MA_OWNED);
    trap_state.reg.xr_ctx=(uintptr_t)&published;
    return &trap_state;
}
static void sce_xi_signal_fatal(struct thread *td, const char *reason) {
    (void)td;(void)reason;assert(!"unexpected signal admission fatality");
}

static void sce_xi_guest_trapsignal(struct thread *td, struct ksiginfo *ksi,
    uint64_t error, uint64_t addr) {
    trap_state.trap_err=error;trap_state.trap_addr=addr;
    trapsignal(td,ksi);
}
/* These virtualization checks model a registered dispatcher. Internal worker
 * strengthening is exercised by the complete transport fixture. */
static uint64_t sce_thread_xi_ctx(struct thread *td) { (void)td;return 0x1000; }
static int kern_sigprocmask(struct thread *td, int how, sigset_t *mask, sigset_t *old, int flags) {
    (void)td;(void)how;(void)mask;(void)old;(void)flags;assert(0);return EINVAL;
}
/* PRODUCTION */
static unsigned mapping_checks, signal_checks;

static void
mapped(uint32_t form, uint32_t detail, uint64_t addr, uint64_t rip,
    bool dpl3, bool resolved, int signo, int code, int expected_error,
    int expected_signo, int expected_code, int expected_trapno,
    uint64_t expected_addr, uint32_t expected_reason)
{
    struct sce_xi_trap t;
    memset(&t, 0xa5, sizeof(t));
    assert(sce_xi_trap_map(form, detail, addr, rip, dpl3,
        VM_MAXUSER_ADDRESS, resolved, signo, code, &t) == expected_error);
    assert(t.reason == expected_reason);
    if (expected_error == 0) {
        assert(t.signo == expected_signo && t.code == expected_code);
        assert(t.trapno == expected_trapno && t.addr == expected_addr);
    }
    mapping_checks++;
}

static void
test_mapping(void)
{
    const uint64_t rip = 0x401002;
    const struct { uint32_t v; int sig, code, trapno; } exc[] = {
        {0, 8, 2, 18}, {1, 5, 2, 10}, {3, 5, 1, 3},
        {6, 4, 5, 1}, {12, 10, 2, 27}, {13, 10, 3, 9},
    };
    const uint32_t vectors[] = {1, 3, 4, 0x41, 0x44, 0x92};
    for (unsigned dpl = 0; dpl < 2; dpl++) {
        for (unsigned i = 0; i < sizeof(exc) / sizeof(exc[0]); i++)
            mapped(XI_TRAP_EXC, exc[i].v, 0xdead, rip, dpl, false, 0, 0,
                0, exc[i].sig, exc[i].code, exc[i].trapno, rip, 0);
        for (unsigned i = 0; i < sizeof(vectors) / sizeof(vectors[0]); i++) {
            uint32_t v = vectors[i];
            int error = dpl && v != 3 && v != 4 ? EINVAL : 0;
            mapped(XI_TRAP_INTN, v, 0, rip, dpl, false, 0, 0, error,
                !dpl ? 10 : v == 3 ? 5 : 8,
                !dpl ? 3 : 1, !dpl ? 9 : v == 3 ? 3 : 20,
                rip, error ? XI_REFUSE_CTL : 0);
        }
        mapped(XI_TRAP_PRIV, 0, 0, rip, dpl, false, 0, 0, 0, 10, 3, 9, rip, 0);
        mapped(XI_TRAP_NONCANON, 0, VM_MAXUSER_ADDRESS, rip, dpl, false,
            0, 0, 0, 10, 3, 9, rip, 0);
    }
    /* Every other exception vector, including #MF, is explicitly refused. */
    for (uint32_t v = 0; v <= 256; v++) {
        if (v == 0 || v == 1 || v == 3 || v == 6 || v == 12 || v == 13) continue;
        mapped(XI_TRAP_EXC, v, 0, rip, false, false, 0, 0,
            EINVAL, 0, 0, 0, 0, XI_REFUSE_CTL);
    }
    for (uint32_t form = 0; form <= 6; form++) {
        if (form >= 1 && form <= 5) continue;
        mapped(form, 0, 0, rip, false, false, 0, 0,
            EINVAL, 0, 0, 0, 0, XI_REFUSE_CTL);
    }
    mapped(UINT32_MAX, 0, 0, rip, false, false, 0, 0,
        EINVAL, 0, 0, 0, 0, XI_REFUSE_CTL);
    mapped(XI_TRAP_INTN, 256, 0, rip, false, false, 0, 0,
        EINVAL, 0, 0, 0, 0, XI_REFUSE_CTL);
    mapped(XI_TRAP_INTN, UINT32_MAX, 0, rip, true, false, 0, 0,
        EINVAL, 0, 0, 0, 0, XI_REFUSE_CTL);
    /* Check trap- versus fault-address rules and both maxuser boundaries. */
    const uint64_t addrs[] = {0, 0xffff, VM_MAXUSER_ADDRESS - 1,
        VM_MAXUSER_ADDRESS, UINT64_C(0xffff800000000000), UINT64_MAX};
    const int faults[][2] = {{11, 1}, {10, 12}, {10, 3}, {10, 100}, {11, 2}};
    for (unsigned access = 1; access <= 4; access *= 2) {
        for (unsigned i = 0; i < sizeof(addrs) / sizeof(addrs[0]); i++) {
            uint64_t addr = addrs[i];
            for (unsigned j = 0; j < sizeof(faults) / sizeof(faults[0]); j++) {
                bool above = addr >= VM_MAXUSER_ADDRESS;
                mapped(XI_TRAP_PGFLT, access, addr, rip, false, false,
                    faults[j][0], faults[j][1], 0, above ? 11 : faults[j][0],
                    above ? 1 : faults[j][1], 12, addr, 0);
                mapped(XI_TRAP_PGFLT, access, addr, rip, false, true,
                    faults[j][0], faults[j][1], above ? 0 : EINVAL,
                    11, 1, 12, addr, above ? 0 : XI_REFUSE_ACCESSIBLE);
            }
        }
    }
    for (unsigned access = 0; access <= 8; access++) {
        if (access == 1 || access == 2 || access == 4) continue;
        mapped(XI_TRAP_PGFLT, access, 0, rip, false, false, 11, 1,
            EINVAL, 0, 0, 0, 0, XI_REFUSE_CTL);
    }
}

static int
signal_call(unsigned code, void *args)
{
    struct thread *td = curthread;
    struct sigacts saved_acts = *td->td_proc->p_sigacts;
    sigset_t saved_mask = td->td_sigmask;
    stack_t saved_stack = td->td_sigstk;
    struct sysent *sy = sce_xi_native_signal(td, code);
    unsigned before = probe_virtual;
    assert(sy != NULL && sy->sy_thrcnt == SY_THR_STATIC);
    assert(sy->sy_narg == (code == 53 ? 2 : code == 340 || code == 416 ? 3 : 0));
    int error = sy->sy_call(td, args);
    assert(memcmp(&saved_acts, td->td_proc->p_sigacts, sizeof(saved_acts)) == 0);
    assert(memcmp(&saved_mask, &td->td_sigmask, sizeof(saved_mask)) == 0);
    assert(memcmp(&saved_stack, &td->td_sigstk, sizeof(saved_stack)) == 0);
    PROC_LOCK_ASSERT(td->td_proc, MA_NOTOWNED);
    if (code == 416 || code == 340 || code == 53)
        assert(probe_virtual == before + 1 && last_virtual == code);
    else
        assert(probe_virtual == before);
    signal_checks++;
    return error;
}

static void handler(int sig __unused) {}

static void
test_virtual_signals(void)
{
    struct sigaction act = {0}, out, zero = {0};
    struct sigaction_args sa = {SIGUSR1, &act, &out};
    for (int sig = -1; sig <= 129; sig++) {
        sa.sig = sig;
        assert(signal_call(416, &sa) == (sig >= 1 && sig <= 128 ? 0 : EINVAL));
    }
    sa.sig = SIGUSR1;
    /* All allowed flag combinations and every unsupported flag bit. */
    act.sa_handler = handler;
    memset(&act.sa_mask, 0xff, sizeof(act.sa_mask));
    for (unsigned flags = 0; flags < 128; flags++) {
        act.sa_flags = flags;
        assert(signal_call(416, &sa) == 0);
        assert(memcmp(&out, &zero, sizeof(out)) == 0);
    }
    for (unsigned bit = 7; bit < 32; bit++) {
        act.sa_flags = UINT32_C(1) << bit;
        assert(signal_call(416, &sa) == EINVAL);
        act.sa_handler = SIG_DFL;
        assert(signal_call(416, &sa) == 0);
        act.sa_handler = SIG_IGN;
        assert(signal_call(416, &sa) == 0);
        act.sa_handler = handler;
    }
    for (int sig = SIGKILL; sig <= SIGSTOP; sig += SIGSTOP - SIGKILL) {
        sa.sig = sig;
        act.sa_flags = 0;
        assert(signal_call(416, &sa) == EINVAL);
        act.sa_handler = SIG_IGN;
        assert(signal_call(416, &sa) == EINVAL);
        act.sa_handler = SIG_DFL;
        assert(signal_call(416, &sa) == 0);
        sa.act = NULL;
        assert(signal_call(416, &sa) == 0);
        sa.act = &act;
        act.sa_handler = handler;
    }
    sa.sig = SIGUSR1; sa.act = (void *)(uintptr_t)1;
    assert(signal_call(416, &sa) == EFAULT);
    sa.act = NULL; sa.oact = (void *)(uintptr_t)1;
    assert(signal_call(416, &sa) == EFAULT);
    sa.oact = NULL;
    assert(signal_call(416, &sa) == 0);

    sigset_t set = {{0}}, oset;
    struct sigprocmask_args sm = {0, &set, &oset};
    for (int how = -1; how <= 4; how++) {
        sm.how = how;
        sm.set = &set;
        assert(signal_call(340, &sm) == (how >= 1 && how <= 3 ? 0 : EINVAL));
        sm.set = NULL;
        assert(signal_call(340, &sm) == 0);
        assert(memcmp(&oset, &curthread->td_sigmask, sizeof(oset)) == 0);
    }
    sm.how = SIG_BLOCK; sm.set = (void *)(uintptr_t)1;
    assert(signal_call(340, &sm) == EFAULT);
    sm.set = &set; sm.oset = (void *)(uintptr_t)1;
    assert(signal_call(340, &sm) == EFAULT);
    sm.oset = NULL;
    assert(signal_call(340, &sm) == 0);

    stack_t ss = {0}, oss;
    struct sigaltstack_args st = {&ss, &oss};
    for (unsigned flags = 0; flags <= 8; flags++) {
        ss.ss_flags = flags; ss.ss_size = MINSIGSTKSZ;
        assert(signal_call(53, &st) == (flags == 0 || flags == SS_DISABLE ? 0 : EINVAL));
    }
    ss.ss_flags = 0; ss.ss_size = MINSIGSTKSZ - 1;
    assert(signal_call(53, &st) == ENOMEM);
    ss.ss_size = MINSIGSTKSZ;
    assert(signal_call(53, &st) == 0);
    ss.ss_flags = SS_DISABLE; ss.ss_size = 0;
    assert(signal_call(53, &st) == 0);
    assert(oss.ss_sp == NULL && oss.ss_size == 0 && oss.ss_flags == SS_DISABLE);
    st.ss = (void *)(uintptr_t)1;
    assert(signal_call(53, &st) == EFAULT);
    st.ss = NULL; st.oss = (void *)(uintptr_t)1;
    assert(signal_call(53, &st) == EFAULT);
    st.oss = &oss;
    assert(signal_call(53, &st) == 0);
    assert(oss.ss_sp == NULL && oss.ss_size == 0 && oss.ss_flags == SS_DISABLE);
    st.oss = NULL;
    assert(signal_call(53, &st) == 0);

    const unsigned refused[] = {573, 417, 342, 344, 422, 423};
    for (unsigned i = 0; i < sizeof(refused) / sizeof(refused[0]); i++) {
        assert(signal_call(refused[i], NULL) == ENOSYS);
        assert(refusal_reason == XI_REFUSE_NATIVE_SIG);
    }
    for (unsigned code = 0; code <= 700; code++) {
        if (code == 416 || code == 340 || code == 53 || code == 573 ||
            code == 417 || code == 342 || code == 344 || code == 422 || code == 423) continue;
        assert(sce_xi_native_signal(curthread, code) == NULL);
    }
}

/* Runtime publishes exact v3 architectural metadata before CTL3. */
static int
raise_published(syscallarg_t a[3])
{
    published=(struct xi_ctx){.xc_size=sizeof(published),.xc_flags=XI_CTX_FP,
        .xc_rip=guest_rip,.xc_rflags=0x202,.xc_cs=0x43,.xc_ss=0x3b,
        .xc_state_kind=XI_STATE_TRAP,.xc_fault_addr=a[2]};
    published.xc_gpr[4]=0x200000;
    if (a[0] == XI_TRAP_PGFLT) {
        published.xc_trapno=T_PAGEFLT;
        published.xc_err=4 | (a[1]==XI_ACC_WRITE ? 2 : 0) | (a[1]==XI_ACC_EXEC ? 16 : 0);
    } else if (a[0] == XI_TRAP_INTN) {
        bool dpl=a[1]<256 && idt[a[1]].gd_dpl==SEL_UPL;
        published.xc_trapno=!dpl ? T_PROTFLT : a[1]==3 ? T_BPTFLT : T_OFLOW;
    } else if (a[0] == XI_TRAP_EXC) {
        switch(a[1]) {
        case 0: published.xc_trapno=T_DIVIDE; break;
        case 1: published.xc_trapno=T_TRCTRAP; break;
        case 3: published.xc_trapno=T_BPTFLT; break;
        case 6: published.xc_trapno=T_PRIVINFLT; break;
        case 12: published.xc_trapno=T_STKFLT; break;
        default: published.xc_trapno=T_PROTFLT;
        }
    } else published.xc_trapno=T_PROTFLT;
    return sce_xi_raise_trap(curthread,a);
}

static void
test_raise(void)
{
    syscallarg_t a[3] = {XI_TRAP_EXC, 6, 0};
    lifecycle_gate=true;
    int previous_faults=fault_calls,previous_traps=trap_calls;
    struct xi_ctx previous=published;
    assert(sce_xi_raise_trap(curthread,a)==EBUSY && !trap_state.raising);
    assert(fault_calls==previous_faults && trap_calls==previous_traps);
    assert(!memcmp(&previous,&published,sizeof previous));
    lifecycle_gate=false;
    guest_rip = 0x401234;
    assert(raise_published(a) == 0);
    assert(last_trap.ksi_signo == 4 && last_trap.ksi_code == 5);
    assert(last_trap.ksi_trapno == 1 && (uintptr_t)last_trap.ksi_addr == guest_rip);
    assert(last_probe_rip == guest_rip && last_probe_signo == 4);
    a[0] = XI_TRAP_INTN; a[1] = 3; idt[3].gd_dpl = SEL_UPL;
    assert(raise_published(a) == 0);
    assert(last_trap.ksi_signo == 5 && (uintptr_t)last_trap.ksi_addr == guest_rip);
    idt[3].gd_dpl = 0;
    assert(raise_published(a) == 0);
    assert(last_trap.ksi_signo == 10 && (uintptr_t)last_trap.ksi_addr == guest_rip);
    a[1] = 256;
    assert(raise_published(a) == EINVAL);
    assert(refusal_reason == XI_REFUSE_CTL);
    a[0] = XI_TRAP_EXC; a[1] = 16;
    assert(raise_published(a) == EINVAL);
    a[0] = UINT64_C(0x100000001); a[1] = 6;
    assert(raise_published(a) == EINVAL);
    a[0] = XI_TRAP_EXC; a[1] = UINT64_C(0x100000006);
    assert(raise_published(a) == EINVAL);
    a[0] = XI_TRAP_PGFLT;
    for (unsigned access = 1; access <= 4; access *= 2) {
        a[1] = access; a[2] = 0;
        fault_result = 1; fault_signo = 10; fault_code = 12;
        int before = fault_calls;
        assert(raise_published(a) == 0);
        assert(fault_calls == before + 1 && fault_addr == 0 && fault_prot == (int)access);
        assert(last_trap.ksi_signo == 10 && last_trap.ksi_code == 12);
        assert(last_trap.ksi_trapno == 12 && last_trap.ksi_addr == NULL);
        a[2] = VM_MAXUSER_ADDRESS;
        assert(raise_published(a) == 0);
        assert(fault_calls == before + 1);
        assert(last_trap.ksi_signo == 11 && last_trap.ksi_code == 1);
        a[2] = VM_MAXUSER_ADDRESS - 1;
        fault_result = KERN_SUCCESS;
        int before_traps = trap_calls;
        assert(raise_published(a) == EINVAL);
        assert(fault_calls == before + 2 && trap_calls == before_traps);
        assert(refusal_reason == XI_REFUSE_ACCESSIBLE);
    }
    a[1] = 3;
    int before = fault_calls;
    assert(raise_published(a) == EINVAL);
    assert(fault_calls == before && refusal_reason == XI_REFUSE_CTL);
    assert(probe_trap == (unsigned)trap_calls);
    a[0]=XI_TRAP_EXC;a[1]=6;a[2]=0;assert(!raise_published(a));
    int saved_traps=trap_calls;
    published.xc_trapno=T_PAGEFLT;assert(sce_xi_raise_trap(curthread,a)==EINVAL);
    published.xc_trapno=T_PRIVINFLT;published.xc_flags=0;
    assert(sce_xi_raise_trap(curthread,a)==EINVAL);
    published.xc_flags=XI_CTX_FP;published.xc_state_kind=XI_STATE_ASYNC;
    assert(sce_xi_raise_trap(curthread,a)==EINVAL);
    published.xc_state_kind=XI_STATE_TRAP;published.xc_aux[0]=1;
    assert(sce_xi_raise_trap(curthread,a)==EINVAL);
    assert(trap_calls==saved_traps && !trap_state.raising);
}

static void
test_excluded_pgflt(void)
{
    const struct { uint64_t addr; bool excluded; } boundaries[] = {
        {XI_AMD64_HOLE_LO - 1, false},
        {XI_AMD64_HOLE_LO, true},
        {XI_AMD64_HOLE_HI - 1, true},
        {XI_AMD64_HOLE_HI, false},
        {XI_AMD64_BAND_LO - 1, false},
        {XI_AMD64_BAND_LO, true},
        {XI_AMD64_BAND_HI - 1, true},
        {XI_AMD64_BAND_HI, false},
    };
    syscallarg_t a[3] = {XI_TRAP_PGFLT, 0, 0};
    assert(!sce_xi_trap_excluded(0));
    assert(!sce_xi_trap_excluded(UINT64_MAX));
    for (unsigned i = 0; i < sizeof(boundaries) / sizeof(boundaries[0]); i++) {
        bool excluded = boundaries[i].excluded;
        a[2] = boundaries[i].addr;
        assert(sce_xi_trap_excluded(a[2]) == excluded);
        for (unsigned access = 1; access <= 4; access *= 2) {
            a[1] = access;
            /* Translator pages may be accessible or fault with another code.
             * Neither result may affect a guest fault in an excluded range. */
            for (unsigned resolved = 0; resolved < 2; resolved++) {
                fault_result = resolved ? KERN_SUCCESS : 1;
                fault_signo = SIGBUS; fault_code = BUS_OBJERR;
                int before_faults = fault_calls, before_traps = trap_calls;
                int error = raise_published(a);
                assert(fault_calls == before_faults + (excluded ? 0 : 1));
                if (!excluded) {
                    assert(fault_addr == a[2] && fault_prot == (int)access);
                    if (resolved) {
                        assert(error == EINVAL && refusal_reason == XI_REFUSE_ACCESSIBLE);
                        assert(trap_calls == before_traps);
                        continue;
                    }
                }
                assert(error == 0 && trap_calls == before_traps + 1);
                assert(last_trap.ksi_signo == (excluded ? 11 : 10));
                assert(last_trap.ksi_code == (excluded ? 1 : 3));
                assert(last_trap.ksi_trapno == 12);
                assert((uintptr_t)last_trap.ksi_addr == a[2]);
            }
        }
        /* Excluded addresses still require a valid access kind. */
        a[1] = 3;
        int before_faults = fault_calls, before_traps = trap_calls;
        assert(raise_published(a) == EINVAL);
        assert(refusal_reason == XI_REFUSE_CTL);
        assert(fault_calls == before_faults && trap_calls == before_traps);
    }
    /* Reproduce excluded EXEC: RIP is the fetch target, not the jump.
     * CTL3 may report it; the same image must never authorize a 417 resume. */
    for (unsigned i=0;i<2;i++) {
        a[0]=XI_TRAP_PGFLT;a[1]=XI_ACC_EXEC;
        a[2]=guest_rip=i ? XI_AMD64_BAND_LO : XI_AMD64_HOLE_LO;
        assert(raise_published(a)==0);
        unsigned before=probe_trap;
        published.xc_err=XI_PF_ERROR_UNAVAILABLE;
        assert(!sce_xi_raise_trap(curthread,a) && probe_trap==before+1);
        assert(last_probe_rip==a[2] && last_trap.ksi_signo==SIGSEGV);
        /* K alone knows the latched delivery mode. The same unavailable
         * N2 image must be refused without a trap/admission in delivery mode. */
        trap_state.guest_signals=true;
        before=probe_trap;
        assert(sce_xi_raise_trap(curthread,a)==EOPNOTSUPP && probe_trap==before);
        trap_state.guest_signals=false;
        struct sce_signal_xi_policy policy=xi_guest_policy(curthread);
        assert(sce_signal_xi_validate(&published,&policy)==EINVAL);
        published.xc_fault_addr++;
        assert(sce_xi_raise_trap(curthread,a)==EINVAL);
        published.xc_fault_addr=a[2];published.xc_state_kind=XI_STATE_SYSCALL;
        assert(sce_xi_snapshot(curthread,&published,XI_STATE_SYSCALL)==EINVAL);
        published.xc_state_kind=XI_STATE_TRAP;published.xc_gpr[4]=a[2];
        assert(sce_xi_raise_trap(curthread,a)==EINVAL); /* stack still strict */
    }
    assert(probe_trap == (unsigned)trap_calls);
}

static void
test_containment_and_core(void)
{
    struct proc *p = curthread->td_proc;
    ksiginfo_t ksi = {.ksi_signo = SIGCHLD, .ksi_code = 123, .ksi_addr = (void *)0xdead};
    p->translated = false;
    assert(!sce_xi_sendsig_contain(handler, &ksi, &curthread->td_sigmask));
    assert(probe_contained == 0);
    p->translated = true;
    p->locked = p->p_sigacts->ps_mtx = 1;
    if (setjmp(exit_jmp) == 0) {
        sce_xi_sendsig_contain(handler, &ksi, &curthread->td_sigmask);
        assert(false);
    }
    assert(exit_signal == SIGCHLD && last_contained_addr == 0xdead);
    assert(probe_contained == 1 && p->locked && !p->p_sigacts->ps_mtx);
    p->locked = 0;
    host_init(NULL);
    assert(register_count == 1 && registered_dumper == &sce_xi_coredumper);
    PROC_LOCK(p);
    p->p_sysent = &other_sysvec;
    int before = translated_checks;
    assert(registered_dumper->cd_probe(curthread) == COREDUMPER_NOMATCH);
    assert(translated_checks == before);
    p->p_sysent = &sony_sysvec; p->translated = false;
    assert(registered_dumper->cd_probe(curthread) == COREDUMPER_NOMATCH);
    p->translated = true;
    assert(registered_dumper->cd_probe(curthread) == COREDUMPER_HIGH_PRIORITY);
    assert(p->locked);
    assert(registered_dumper->cd_handle(curthread, 0) == EPERM);
    assert(!p->locked);
    host_uninit(NULL);
    assert(unregister_count == 1 && registered_dumper == NULL);
}

int
main(void)
{
    struct sigacts acts = {.sentinel = UINT64_MAX};
    struct vmspace vm = {0};
    struct proc p = {.p_sigacts = &acts, .p_vmspace = &vm, .p_sysent = &sony_sysvec};
    struct thread td = {.td_proc = &p, .td_sigmask = {{0x12345678, 0x87654321, 3, 4}},
        .td_sigstk = {.ss_sp = (void *)0xdead, .ss_size = 8192, .ss_flags = 0}};
    curthread = &td;
    test_mapping();
    test_virtual_signals();
    test_raise();
    test_excluded_pgflt();
    test_containment_and_core();
    printf("xi trap: %u mapping checks, %u signal calls\n", mapping_checks, signal_checks);
    puts("xi trap: mapping signals locks coredumper PASS");
    return 0;
}
