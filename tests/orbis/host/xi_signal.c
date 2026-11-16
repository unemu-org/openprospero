/* SPDX-License-Identifier: BSD-2-Clause
 * Authored host doubles. Production bodies are inserted by test_xi_signal.py.
 * Native layout is checked separately against pinned FreeBSD headers.
 */
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <setjmp.h>
#include <stdarg.h>
#include <sys/time.h>
#undef sa_handler
#define sigaction xi_test_sigaction
#define siginfo_t xi_test_siginfo_t
#define arc4random_buf test_random_buf
#define explicit_bzero(p,n) memset((p),0,(n))
#define sigset_t xi_test_sigset_t
#define ucontext_t xi_test_ucontext_t
#define mcontext_t xi_test_mcontext_t
#define stack_t xi_test_stack_t
#undef __unused
#define __unused __attribute__((unused))
#undef __dead2
#define __dead2 __attribute__((noreturn))
#define MA_OWNED 1
#define MA_NOTOWNED 0
#define PAGE_SIZE 4096UL
#define PAGE_MASK (PAGE_SIZE - 1)
#define VM_MAXUSER_ADDRESS (1UL << 47)
#define VM_PROT_READ 1
#define VM_PROT_WRITE 2
#define VM_PROT_EXECUTE 4
#define VM_PROT_ALL 7
#define MAP_ENTRY_IS_SUB_MAP 2
#define MIN(a,b) ((a) < (b) ? (a) : (b))
#define nitems(a) (sizeof(a)/sizeof((a)[0]))
#define SIGSEGV 11
#define SIGBUS 10
#define SIGILL 4
#define SIGKILL 9
#define SIGSTOP 17
#define SIGCHLD 20
#define PS_NOCLDWAIT 1
#define PS_NOCLDSTOP 2
#define SIGUSR1 30
#define SIGUSR2 31
#define SEGV_MAPERR 1
#define SEGV_ACCERR 2
#define BUS_ADRALN 1
#define T_PAGEFLT 12
#define T_ALIGNFLT 14
#define SEL_RPL_MASK 3
#define SEL_UPL 3
#define KSI_TRAP 1
#define KSI_COPYMASK 0x29
#undef SIG_DFL
#define SIG_DFL ((void (*)(int))0)
#undef SIG_IGN
#define SIG_IGN ((void (*)(int))1)
#undef SA_ONSTACK
#define SA_ONSTACK 1
#undef SA_RESTART
#define SA_RESTART 2
#undef SA_RESETHAND
#define SA_RESETHAND 4
#undef SA_SIGINFO
#define SA_SIGINFO 8
#undef SA_NODEFER
#define SA_NODEFER 16
#undef SA_NOCLDSTOP
#define SA_NOCLDSTOP 32
#undef SA_NOCLDWAIT
#define SA_NOCLDWAIT 64
#undef SS_DISABLE
#define SS_DISABLE 4
#undef MINSIGSTKSZ
#define MINSIGSTKSZ 2048
#define _SIG_IDX(s) ((s) - 1)
#define _SIG_VALID(s) ((s) > 0 && (s) <= 128)
#define SIGISMEMBER(set,s) (((set) & (1UL << (s))) != 0)
#define SIGADDSET(set,s) ((set) |= (1UL << (s)))
#define SIGDELSET(set,s) ((set) &= ~(1UL << (s)))
#define SIGSETOR(a,b) ((a) |= (b))
#define SIGFILLSET(set) ((set) = UINT64_MAX)
#define SIG_CANTMASK(set) ((set) &= ~((1UL << SIGKILL)|(1UL << SIGSTOP)))
#define SIG_BLOCK 1
#define SIG_UNBLOCK 2
#define SIG_SETMASK 3
#define SIGPROCMASK_PROC_LOCKED 1
#define SIGPROCMASK_PS_LOCKED 2
#define TDP_SIGFASTBLOCK 1
#define P_TRACED 1
#define TDF_SIGWAIT 2
#define PSL_T 0x100
#define PSL_D 0x400
#define TF_HASSEGS 1
#define _MC_HASFPXSTATE 4
#define _MC_FLAG_MASK 15
#define EFL_SECURE(a,b) ((((a) ^ (b)) & ~0x40dd5UL) == 0)
#define CS_SECURE(a) (((a) & 3) == 3)
#define PCB_FULL_IRET 1
#define PCB_TLSBASE 2
#define M_WAITOK 1
#define M_ZERO 2
#define MALLOC_DEFINE(...)
#define MALLOC_DECLARE(...)
#define SYSCTL_DECL(...)
#define SYSCTL_INT(...)
#define SYSCTL_ULONG(...)
#define SYS_sigaction 416
#define SYS_sigprocmask 340
#define SYS_sigaltstack 53
#define SDT_PROVIDER_DECLARE(...)
#define SDT_PROBE_DEFINE2(...)
#define SDT_PROBE_DEFINE3(...)
#define SDT_PROBE2(...)
#define SDT_PROBE1(...)
static uint64_t observed_host_epoch;
#define SDT_PROBE3(p,m,f,n,a,b,c) do { \
    if (!strcmp(#n,"m3__host")) { assert((uint64_t)(a) && (uint64_t)(c)); \
        observed_host_epoch=(uint64_t)(c); } \
} while (0)
#define LOG_WARNING 1
#define EJUSTRETURN (-2)
#define ERESTART (-1)
#define PRIV_SCHED_SETPOLICY 1
#define RTP_PRIO_FIFO 10
#define RTP_PRIO_REALTIME 2
#define RTP_PRIO_NORMAL 3
#define RTP_PRIO_MAX 31
#define THR_SUSPENDED 1
#define PWAIT 0
#define PCATCH 1
#define MAX(a,b) ((a) > (b) ? (a) : (b))
typedef uint64_t sigset_t;
typedef uint64_t syscallarg_t;
typedef unsigned int u_int;
typedef unsigned long u_long;
typedef int vm_prot_t;
typedef void (*sig_t)(int);
struct sigaction { sig_t sa_handler; sigset_t sa_mask; int sa_flags; };
typedef struct { int si_signo, si_code, si_trapno; uint64_t si_addr; } siginfo_t;
struct sigaction_args { int sig; struct sigaction *act, *oact; };
struct sigprocmask_args { int how; sigset_t *set, *oset; };
struct ksiginfo { siginfo_t ksi_info; unsigned ksi_flags; void *queue_link; };
typedef struct ksiginfo ksiginfo_t;
#define ksi_signo ksi_info.si_signo
#define ksi_code ksi_info.si_code
#define ksi_trapno ksi_info.si_trapno
#define ksi_addr ksi_info.si_addr
#define ksiginfo_copy(src,dst) do { (dst)->ksi_info=(src)->ksi_info; (dst)->ksi_flags=(src)->ksi_flags & KSI_COPYMASK; } while (0)
struct sigacts {
    int ps_mtx, ps_flag;
    sig_t ps_sigact[32];
    sigset_t ps_catchmask[32], ps_siginfo, ps_sigonstack, ps_signodefer;
    sigset_t ps_sigreset, ps_sigintr, ps_sigcatch, ps_sigignore;
};
/* The prefix deliberately uses the native source's contiguous field relation.
 * Real sizeof/offsetof assertions are compiled against the FreeBSD headers. */
#define HOST_REGS(F) F(rdi) F(rsi) F(rdx) F(rcx) F(r8) F(r9) F(rax) F(rbx) \
    F(rbp) F(r10) F(r11) F(r12) F(r13) F(r14) F(r15) F(trapno) F(fs) F(gs) \
    F(addr) F(flags) F(es) F(ds) F(err) F(rip) F(cs) F(rflags) F(rsp) F(ss)
#define TF_FIELD(n) uint64_t tf_##n;
struct trapframe { HOST_REGS(TF_FIELD) };
#undef TF_FIELD
#define MC_FIELD(n) uint64_t mc_##n;
typedef struct { uint64_t mc_onstack; HOST_REGS(MC_FIELD)
    uint64_t mc_len, mc_fpformat, mc_ownedfp;
    uint8_t mc_fpstate[512];
    uint64_t mc_fsbase, mc_gsbase, mc_xfpustate, mc_xfpustate_len;
    uint64_t mc_spare[4];
} mcontext_t;
#undef MC_FIELD
struct savefpu { uint8_t bytes[512]; };
typedef struct { void *ss_sp; uint64_t ss_size; int ss_flags; } stack_t;
typedef struct { sigset_t uc_sigmask; mcontext_t uc_mcontext;
    stack_t uc_stack; uint64_t reserved[4]; } ucontext_t;
struct sigframe { union { sig_t sf_handler; } sf_ahu;
    ucontext_t sf_uc; siginfo_t sf_si; };
struct sigaltstack_args { stack_t *ss, *oss; };
struct pcb { uint64_t pcb_fsbase, pcb_gsbase, pcb_tlsbase, pcb_flags; };
struct vm_map_entry { uint64_t start, end; int protection, eflags;
    struct vm_map_entry *next; unsigned char *bytes; };
typedef struct vm_map_entry *vm_map_entry_t;
struct vm_map { struct vm_map_entry header; };
typedef struct vm_map *vm_map_t;
struct vmspace { struct vm_map vm_map; };
struct sce_proc;
struct thread;
struct sysentvec { void (*sv_sendsig)(sig_t, ksiginfo_t *, sigset_t *);
    int (*sv_trapsignal)(struct thread *, struct ksiginfo *);
    void (*sv_sigpost)(struct thread *);
    int (*sv_sigadmit)(struct thread *, int); };
struct proc { struct sce_proc *p_emuldata; struct sigacts *p_sigacts;
    struct vmspace *p_vmspace; struct sysentvec *p_sysent;
    int p_pid, p_flag, p_sig; const char *p_comm; };
struct sx { int owned; };
struct rtprio { unsigned short type, prio; };
struct thr_param { void *start_func, *arg, *stack_base, *tls_base;
    uint64_t stack_size; long *child_tid, *parent_tid; int flags; };
struct thread { struct proc *td_proc; struct trapframe *td_frame; struct pcb *td_pcb;
    struct sce_xi_sigstate *signal; uint64_t ctx, td_tid;
    uint64_t td_sigmask, td_oldsigmask, td_sigblock_val, td_pflags;
    unsigned td_flags;
    uint64_t td_retval[2]; int td_errno;
    struct { uint64_t ru_nsignals; } td_ru;
    bool record;
};
static struct thread *curthread;
static bool proc_owned, ps_owned, map_owned;
#define PROC_LOCK(p) do { (void)(p); assert(!proc_owned); proc_owned=true; } while (0)
#define PROC_UNLOCK(p) do { (void)(p); assert(proc_owned); proc_owned=false; } while (0)
#define PROC_LOCK_ASSERT(p,v) do { (void)(p); assert(proc_owned == (bool)(v)); } while (0)
#define KASSERT(test,msg) do { if (!(test)) { fprintf(stderr,"KASSERT at %d\n",__LINE__); abort(); } } while (0)
static void mtx_lock(int *m) { (void)m; assert(proc_owned && !ps_owned); ps_owned=true; }
static void mtx_unlock(int *m) { (void)m; assert(proc_owned && ps_owned); ps_owned=false; }
static void mtx_assert(int *m, int v) { (void)m; assert(ps_owned == (bool)v); }
static void vm_map_lock_read(vm_map_t map) { (void)map; assert(!proc_owned && !ps_owned && !map_owned); map_owned=true; }
static void vm_map_unlock_read(vm_map_t map) { (void)map; assert(map_owned); map_owned=false; }
static bool vm_map_lookup_entry(vm_map_t map, uint64_t lo, vm_map_entry_t *out) {
    assert(map_owned);
    for (*out=map->header.next; *out != &map->header; *out=(*out)->next)
        if ((*out)->start <= lo && lo < (*out)->end) return true;
    return false;
}
#define vm_map_entry_succ(e) ((e)->next)
static unsigned allocations, copyins, copyouts, fail_copyin, fail_copyout;
/* K request double; a copyout hook deterministically races remote admission. */
static uint64_t suspend_request, replacement_request;
static bool replace_on_copyout, freeze_on_copyout;
static uint64_t freeze_epoch;
static int freeze_result;
static void *host_malloc(size_t n, int flags) {
    assert(!proc_owned && !ps_owned && !map_owned && (flags & M_WAITOK));
    allocations++; void *p=calloc(1,n); assert(p); return p;
}
static void host_free(void *p) { if (p) { assert(allocations); allocations--; free(p); } }
#define malloc(n,t,f) host_malloc((n),(f))
#define free(p,t) host_free(p)
static int transfer(void *buffer, uint64_t address, size_t n, bool write) {
    struct vm_map *map=&curthread->td_proc->p_vmspace->vm_map;
    for (struct vm_map_entry *e=map->header.next;e!=&map->header;e=e->next) {
        if (address >= e->start && address <= e->end && n <= e->end-address &&
            (e->protection & (write ? VM_PROT_WRITE : VM_PROT_READ))) {
            if (write) memcpy(e->bytes+address-e->start,buffer,n);
            else memcpy(buffer,e->bytes+address-e->start,n);
            return 0;
        }
    }
    return EFAULT;
}
static int copyin(const void *src, void *dst, size_t n) {
    assert(!proc_owned && !ps_owned && !map_owned);
    if (++copyins == fail_copyin) return EFAULT;
    return transfer(dst,(uint64_t)src,n,false);
}
static void assert_building(struct thread *);
int sce_xi_signal_lifecycle_freeze_locked(struct proc *,uint64_t);
static int copyout(const void *src, void *dst, size_t n) {
    assert(!proc_owned && !ps_owned && !map_owned);
    if (++copyouts == fail_copyout) return EFAULT;
    int error=transfer((void *)src,(uint64_t)dst,n,true);
    if (freeze_on_copyout) {
        freeze_on_copyout=false;
        PROC_LOCK(curthread->td_proc);
        assert_building(curthread);
        freeze_result=sce_xi_signal_lifecycle_freeze_locked(curthread->td_proc,freeze_epoch);
        PROC_UNLOCK(curthread->td_proc);
    }
    if (replace_on_copyout) {
        replace_on_copyout=false;
        PROC_LOCK(curthread->td_proc);
        suspend_request=replacement_request;
        PROC_UNLOCK(curthread->td_proc);
    }
    return error;
}
static void atomic_add_long(u_long *p, int n) { *p += n; }
static void arc4random_buf(void *p, size_t n) { static uint64_t v=1000; assert(n==8); v+=31; memcpy(p,&v,n); }
static void host_log(int level, const char *fmt, ...) { (void)level; (void)fmt; }
#define log host_log
static jmp_buf death;
static int died;
void trapsignal(struct thread *, ksiginfo_t *);
static void sigexit(struct thread *td, int sig) { (void)td; assert(proc_owned && !ps_owned); died=sig; longjmp(death,1); }
static void panic(const char *msg) __dead2;
static void panic(const char *msg) { fprintf(stderr,"%s\n",msg); abort(); }
static bool ppsratecheck(struct timeval *t, int *p, int n) { (void)t;(void)p;(void)n;return false; }
static uint64_t cpu_max_ext_state_size=768;
static const uint64_t _ucodesel=0x43, _udatasel=0x3b, _ufssel=0x13, _ugssel=0x1b;
static uint8_t live_fx[512], live_extra[256];
static unsigned dropped, restored;
static void get_fpcontext(struct thread *td, mcontext_t *mc, char **x, size_t *n) {
    assert(!proc_owned && !ps_owned); (void)td;
    mc->mc_fpformat=0x10002;mc->mc_ownedfp=0x20002;
    memcpy(mc->mc_fpstate,live_fx,512);mc->mc_flags |= _MC_HASFPXSTATE;
    *x=(char *)live_extra;*n=256;mc->mc_xfpustate_len=256;
}
static int set_fpcontext(struct thread *td, mcontext_t *mc, char *x, size_t n) {
    assert(proc_owned && !ps_owned && n==256);(void)td;
    restored++;memcpy(live_fx,mc->mc_fpstate,512);memcpy(live_extra,x,n);return 0;
}
static void fpstate_drop(struct thread *td) { (void)td; assert(!proc_owned);dropped++;memset(live_fx,0,512); }
static void update_pcb_bases(struct pcb *pcb) { (void)pcb; }
static void set_pcb_flags(struct pcb *pcb, int flags) { pcb->pcb_flags |= flags; }
static void clear_pcb_flags(struct pcb *pcb, int flags) { pcb->pcb_flags &= ~flags; }
static void sx_xlock(struct sx *s) { assert(!s->owned && !proc_owned);s->owned=1; }
static void sx_xunlock(struct sx *s) { assert(s->owned && !proc_owned);s->owned=0; }
static void wakeup(void *p) { (void)p; }
static void pri_to_rtp(struct thread *td, struct rtprio *r) { (void)td;assert(proc_owned);*r=(struct rtprio){RTP_PRIO_NORMAL,0}; }
static int rtp_to_pri(struct rtprio *r, struct thread *td) { (void)r;(void)td;assert(proc_owned);return 0; }
static int priv_check(struct thread *td, int p) { (void)td;(void)p;return 0; }
static int suword(void *p, long v) { return copyout(&v,p,sizeof(v)) ? -1 : 0; }
static int fueword64(const void *p, int64_t *v) { return copyin(p,v,8) ? -1 : 0; }
static int sx_sleep(void *, struct sx *, int, const char *, int);
static int hz=100;
/* PRIVATE TYPES */
/* GLUE */
struct sce_proc { struct sce_xi_proc xi; struct sx lock; uint64_t xi_image_epoch;
    struct xi_prepared *xi_prepared; struct sce_xi_sigstate *xi_signals; };
static struct sce_proc sp;
static struct sigacts actions;
static struct vmspace vm;
static struct proc process={.p_emuldata=&sp,.p_sigacts=&actions,.p_vmspace=&vm,.p_pid=7,.p_comm="fixture"};
static struct trapframe frames[2];
static struct pcb pcbs[2];
static struct thread main_td={.td_proc=&process,.td_frame=&frames[0],.td_pcb=&pcbs[0],.td_tid=1,.record=true};
static struct thread child_td={.td_proc=&process,.td_frame=&frames[1],.td_pcb=&pcbs[1],.td_tid=2};
struct sce_xi_sigstate *sce_thread_xi_signal_locked(struct thread *td) {
    assert(proc_owned);return td->signal;
}
int sce_thread_xi_signal_set_locked(struct thread *td, struct sce_xi_sigstate *ss) {
    assert(proc_owned);if (!td->record)return EINVAL;td->signal=ss;td->ctx=ss?ss->reg.xr_ctx:0;return 0;
}
static bool sce_xi_translated(struct proc *p) { return p->p_emuldata && p->p_emuldata->xi.translated; }
static bool sce_thread_has_record(struct thread *td) { assert(!proc_owned);return td->record; }
static bool sce_thread_has_record_locked(struct thread *td) { assert(proc_owned);return td->record; }
uint64_t sce_thread_context_pending_locked(struct thread *td) {
    assert(proc_owned);
    struct sce_xi_sigstate *ss=td->signal;
    return td->record && ss && ss->ready && ss->owner==td && ss->generation ? suspend_request : 0;
}
bool sce_thread_context_service_locked(struct thread *td) {
    return sce_thread_context_pending_locked(td) != 0;
}
static uint64_t sce_thread_xi_ctx(struct thread *td) { assert(!proc_owned);return td->ctx; }
#define FOREACH_THREAD_IN_PROC(p,t) for ((void)(p),(t)=&main_td;(t);(t)=(t)==&main_td?&child_td:NULL)
void sce_thread_context_lifecycle_kick_locked(struct thread *td) {
    assert(proc_owned && td->signal && td->signal->ready);
}
static void signotify(struct thread *td) { assert(proc_owned && td->signal && td->signal->ready); }
static int sce_xi_refused(struct thread *td, int error, uint32_t reason) { (void)td;(void)reason;return error; }
static void install(struct thread *td, void *arg, uint64_t ctx) { (void)arg;assert(sp.lock.owned);td->record=true;td->ctx=ctx; }
int sce_xi_thr_adopt(struct thread *, struct rtprio *, struct thr_param *,
    void (*)(struct thread *, void *, uint64_t), void *);
static struct thr_param child_param;
static unsigned sleep_mode;
static void check_pending_alias(struct xi_prepared *);
static const unsigned sce_thread_slot=1;
static void osd_thread_del(struct thread *td, unsigned slot) {
    assert(proc_owned && slot==sce_thread_slot && !td->signal);
    td->record=false;td->ctx=0;
}
static void sce_thread_context_exec(struct thread *td) { assert(!proc_owned);(void)td; }
static void sce_thread_context_exit(struct thread *td) { assert(proc_owned);(void)td; }
static void sce_proc_free(struct proc *p) {
    assert(!proc_owned && p->p_emuldata==&sp && !sp.xi_signals);
    assert(!main_td.signal && !child_td.signal && !main_td.ctx && !child_td.ctx && !allocations);
    p->p_emuldata=NULL;
}
static void exec_onexec_old(struct thread *td) { assert(!proc_owned && !td->td_proc->p_emuldata); }
static uint64_t xi_lc_image(void) { return 1; }
static bool xi_lifecycle_gate(struct thread *td) { (void)td; return false; }
void sce_xi_lifecycle_detach_locked(struct thread *td) { (void)td; }
void sce_xi_lifecycle_proc_exit(struct proc *p) { (void)p; }

/* NATIVE DOUBLES */
void sce_xi_lifecycle_progress_locked(struct proc *p) { assert(proc_owned); (void)p; }
static void sce_xi_exec_commit(struct thread *td) { (void)td; }

static unsigned native_sends, native_posted;
static sigset_t fastblock_mask;
static int kern_forcesigexit=1;
static void sigfastblock_fetch(struct thread *td) { (void)td;assert(!proc_owned); }
static void sigdflt(struct sigacts *ps, int sig) {
    assert(proc_owned && ps_owned);ps->ps_sigact[_SIG_IDX(sig)]=SIG_DFL;
    SIGDELSET(ps->ps_sigcatch,sig);SIGDELSET(ps->ps_sigreset,sig);
}
static int kern_sigprocmask(struct thread *td, int how, sigset_t *mask, sigset_t *old, int flags) {
    assert(how==SIG_BLOCK);
    if (flags==3) assert(proc_owned && ps_owned && !old);
    else { assert(!proc_owned && !ps_owned && flags==0); if(old) *old=td->td_sigmask; }
    td->td_sigmask |= *mask;SIG_CANTMASK(td->td_sigmask);
    return 0;
}
static void tdsendsignal(struct proc *p, struct thread *td, int sig, ksiginfo_t *ksi) {
    (void)p;(void)td;(void)sig;(void)ksi;assert(proc_owned && !ps_owned);native_posted++;
}
/* PRODUCTION */
static void assert_building(struct thread *td) {
    assert(proc_owned && sce_xi_host_lifecycle(td->signal)->building);
}
static int reserved_host_build(struct thread *td, struct sce_xi_sigstate *ss,
    uint32_t reason, const ksiginfo_t *ksi) {
    PROC_LOCK(td->td_proc);
    sce_xi_host_lifecycle(ss)->building=true;
    PROC_UNLOCK(td->td_proc);
    return sce_xi_host_build(td,ss,reason,ksi);
}
static int sx_sleep(void *node, struct sx *lock, int pri, const char *name, int ticks) {
    (void)pri;(void)name;(void)ticks;assert(lock->owned && !proc_owned);
    if (sleep_mode==1)return EINTR;
    struct xi_prepared *h=node;assert(h->td==&child_td);
    if (sleep_mode==2) { check_pending_alias(h);return EINTR; }
    lock->owned=0;curthread=&main_td;
    assert(sce_xi_thr_adopt(&main_td,NULL,&child_param,install,NULL)==0);
    curthread=&child_td;lock->owned=1;
    return EINTR; /* completed adoption must win this concurrent interrupt */
}
static void native_send(sig_t catcher, ksiginfo_t *ksi, sigset_t *mask) {
    native_sends++;
    if (sce_xi_translated(&process))assert(sce_xi_sendsig_contain(catcher,ksi,mask));
}
static struct sysentvec vector={native_send,sce_xi_trapsignal,sce_xi_sigpost,sce_xi_sigadmit};
static struct vm_map_entry regions[32];
static unsigned nregions;
static void map_region(uint64_t lo, size_t n, int prot) {
    assert(nregions<nitems(regions));struct vm_map_entry *e=&regions[nregions++];
    *e=(struct vm_map_entry){.start=lo,.end=lo+n,.protection=prot};
    e->bytes=calloc(1,n);assert(e->bytes);
    struct vm_map_entry **link=&vm.vm_map.header.next;
    while (*link!=&vm.vm_map.header && (*link)->start<lo)link=&(*link)->next;
    e->next=*link;*link=e;
}
static void put(uint64_t where, const void *p, size_t n) { assert(transfer((void *)p,where,n,true)==0); }
static void get(uint64_t where, void *p, size_t n) { assert(transfer(p,where,n,false)==0); }
static struct xi_registration reg[3];
static uint64_t desc[3], start_out[3];
static void setup_resources(unsigned i) {
    uint64_t base=XI_AMD64_BAND_LO+0x100000UL+i*0x100000;
    reg[i]=(struct xi_registration){.xr_size=128,.xr_version=XI_VERSION,
        .xr_ctx=base,.xr_slot=base+4096,.xr_upcall=XI_AMD64_HOLE_LO+0x1000,
        .xr_trampoline=XI_AMD64_HOLE_LO+0x1100,.xr_host_stack_lo=base+0x10000,
        .xr_host_stack_size=65536,.xr_slot_size=64};
    desc[i]=base+0x3000;start_out[i]=base+0x4000;
    map_region(base,1024,3);map_region(base+4096,120,3);
    map_region(desc[i],128,3);map_region(start_out[i],120,3);
    map_region(reg[i].xr_host_stack_lo-4096,4096,0);
    map_region(reg[i].xr_host_stack_lo,65536,3);
    map_region(reg[i].xr_host_stack_lo+65536,4096,0);
    struct xi_ctx ctx={.xc_size=1024};put(base,&ctx,sizeof(ctx));
    put(desc[i],&reg[i],sizeof(reg[i]));
}
static void seed_host(struct thread *td) {
    unsigned v=10;
#define SEED(n) td->td_frame->tf_##n=v++;
    HOST_REGS(SEED)
#undef SEED
    td->td_frame->tf_cs=_ucodesel;td->td_frame->tf_ss=_udatasel;
    td->td_frame->tf_rflags=0x202;td->td_frame->tf_flags=TF_HASSEGS;
    td->td_frame->tf_rip=XI_AMD64_HOLE_LO+0x1200;
    td->td_frame->tf_rsp=XI_AMD64_HOLE_HI-0x10000;
    td->td_pcb->pcb_tlsbase=0x54321;td->td_pcb->pcb_flags |= PCB_TLSBASE;
    td->td_pcb->pcb_fsbase=0x123456;td->td_pcb->pcb_gsbase=0xabcdef;
    memset(live_fx,0xa7,512);memset(live_extra,0xb3,256);
}
static void check_registration(void) {
    syscallarg_t a[]={XI_VERSION,start_out[0],120,UINT64_MAX};
    const uint64_t wrong_versions[]={0,1,2,3,4,6,UINT64_MAX,(1ULL<<32)|XI_VERSION};
    for (unsigned i=0;i<nitems(wrong_versions);i++) {
        a[0]=wrong_versions[i];
        unsigned before=copyins;
        assert(xi_register_process(&main_td,a)==EINVAL && copyins==before);
        assert(!main_td.signal && !sp.xi.registered);
    }
    a[0]=XI_VERSION;a[3]=desc[0];
    struct xi_registration bad=reg[0];bad.xr_reserved[7]=1;put(desc[0],&bad,128);
    assert(xi_register_process(&main_td,a)==EINVAL && !main_td.signal && !sp.xi.registered);
    bad=reg[0];bad.xr_slot=bad.xr_ctx;put(desc[0],&bad,128);
    assert(xi_register_process(&main_td,a)==EINVAL);
    bad=reg[0];bad.xr_host_stack_lo=UINT64_MAX-4095;put(desc[0],&bad,128);
    assert(xi_register_process(&main_td,a)==EINVAL);
    bad=reg[0];bad.xr_upcall=0x400000;put(desc[0],&bad,128);
    assert(xi_register_process(&main_td,a)==EINVAL);
    for (unsigned i=0;i<nitems(wrong_versions);i++) {
        bad=reg[0];bad.xr_version=(uint32_t)wrong_versions[i];
        if (bad.xr_version==XI_VERSION) continue;
        put(desc[0],&bad,128);
        assert(xi_register_process(&main_td,a)==EINVAL);
        assert(!main_td.signal && !sp.xi.registered);
    }
    bad=reg[0];bad.xr_size=120;put(desc[0],&bad,128);
    assert(xi_register_process(&main_td,a)==EINVAL);
    put(desc[0],&reg[0],128);
    uint32_t short_ctx=960;put(reg[0].xr_ctx,&short_ctx,4);
    assert(xi_register_process(&main_td,a)==EINVAL);
    short_ctx=1024;put(reg[0].xr_ctx,&short_ctx,4);
    regions[0].protection=1;assert(xi_register_process(&main_td,a)==EFAULT);regions[0].protection=5;
    regions[7].protection=3; /* first upper guard */
    assert(xi_register_process(&main_td,a)==EFAULT);regions[7].protection=0;
    cpu_max_ext_state_size=70000;
    assert(xi_register_process(&main_td,a)==ENOMEM && allocations==0);
    cpu_max_ext_state_size=768;
    fail_copyout=copyouts+1;
    assert(xi_register_process(&main_td,a)==EFAULT && allocations==0 && !sp.xi_signals);
    fail_copyout=0;
    assert(xi_register_process(&main_td,a)==0 && main_td.signal->ready && sp.xi.registered);
    assert(allocations==2 && xi_register_process(&main_td,a)==EBUSY);
    struct xi_start xs;get(start_out[0],&xs,sizeof(xs));
    assert(xs.xs_tid==1 && xs.xs_size==120 && xs.xs_version==5);
    struct sce_xi_sigstate *other;
    curthread=&child_td;
    put(desc[1],&reg[0],128);
    assert(sce_xi_signal_reserve(&child_td,desc[1],start_out[1],&other)==EBUSY && !other);
    put(desc[1],&reg[1],128);curthread=&main_td;
    puts("registration: version resources guards aliases frame-fit copyout rollback PASS");
}
static void admit(int sig, int code, sigset_t returned) {
    ksiginfo_t ksi={.ksi_signo=sig,.ksi_code=code,.ksi_addr=0x8765,.queue_link=(void *)1};
    PROC_LOCK(&process);mtx_lock(&actions.ps_mtx);
    assert(sce_xi_sendsig_contain(actions.ps_sigact[_SIG_IDX(sig)],&ksi,&returned));
    assert(proc_owned && ps_owned);
    ksi.ksi_code=999; /* prove the record owns its copy */
    postsig_done(sig,curthread,&actions);sce_xi_sigpost(curthread);
    assert(proc_owned && ps_owned);mtx_unlock(&actions.ps_mtx);PROC_UNLOCK(&process);
}
static void return_host(struct thread *td, uint64_t token, uint64_t context) {
    syscallarg_t a[]={token,context};assert(sce_xi_host_sigreturn(td,a)==EJUSTRETURN);
    assert(!td->signal->token && !td->signal->host_context);
    assert(sce_xi_host_sigreturn(td,a)==EINVAL);
}
static void check_publication(void) {
    struct xi_ctx ctx={.xc_size=1024,.xc_flags=XI_CTX_FP,.xc_state_kind=XI_STATE_TRAP};
    struct xi_ctx out;
    put(reg[0].xr_ctx,&ctx,sizeof(ctx));
    assert(sce_xi_signal_snapshot(&main_td,&out,XI_STATE_TRAP)==0);
    assert(sce_xi_signal_snapshot(&main_td,&out,XI_STATE_ASYNC)==EINVAL);
    ctx.xc_flags=0;put(reg[0].xr_ctx,&ctx,sizeof(ctx));
    assert(sce_xi_signal_snapshot(&main_td,&out,0)==EINVAL);
    ctx.xc_flags=XI_CTX_FP;ctx.xc_xstate_bv=8;put(reg[0].xr_ctx,&ctx,sizeof(ctx));
    assert(sce_xi_signal_snapshot(&main_td,&out,0)==EINVAL);
    ctx.xc_xstate_bv=0;ctx.xc_reserved=1;put(reg[0].xr_ctx,&ctx,sizeof(ctx));
    assert(sce_xi_signal_snapshot(&main_td,&out,0)==EINVAL);
    ctx.xc_reserved=0;ctx.xc_state_kind=7;put(reg[0].xr_ctx,&ctx,sizeof(ctx));
    assert(sce_xi_signal_snapshot(&main_td,&out,0)==EINVAL);
    ctx.xc_state_kind=XI_STATE_ASYNC;ctx.xc_ret=XI_RET_CONTEXT;put(reg[0].xr_ctx,&ctx,sizeof(ctx));
    assert(sce_xi_signal_snapshot(&main_td,&out,0)==EINVAL);
    ctx.xc_ret=0;put(reg[0].xr_ctx,&ctx,sizeof(ctx));
    fail_copyin=copyins+1;assert(sce_xi_signal_snapshot(&main_td,&out,0)==EFAULT);fail_copyin=0;
    assert(sce_xi_signal_snapshot(&main_td,&out,0)==0); /* absent xstate components are legal */
    puts("publication: exact FP kind reserved return bits and component mask PASS");
}
static void check_virtual(void) {
    struct sigaction act={.sa_handler=(sig_t)0x9999,.sa_flags=SA_RESTART};
    put(desc[1],&act,sizeof(act));
    struct sigaction_args sa={32,(void *)desc[1],(void *)(desc[1]+64)};
    assert(xi_sigaction(&main_td,&sa)==0);
    struct sigaction old;get(desc[1]+64,&old,sizeof(old));
    assert(old.sa_handler==SIG_DFL && old.sa_flags==0 && old.sa_mask==0);
    assert(actions.ps_sigcatch==0 && actions.ps_sigact[31]==SIG_DFL);
    act.sa_flags=0x4000;put(desc[1],&act,sizeof(act));
    assert(xi_sigaction(&main_td,&sa)==EINVAL);
    act.sa_handler=SIG_IGN;put(desc[1],&act,sizeof(act));
    assert(xi_sigaction(&main_td,&sa)==0); /* flags ignored for IGN */
    sigset_t mask=0x444;put(desc[1],&mask,sizeof(mask));main_td.td_sigmask=0x333;
    struct sigprocmask_args sm={SIG_SETMASK,(void *)desc[1],(void *)(desc[1]+64)};
    assert(xi_sigprocmask(&main_td,&sm)==0 && main_td.td_sigmask==0x333);
    get(desc[1]+64,&mask,sizeof(mask));assert(mask==0x333);
    /* Registered guest dispatchers cannot change native masks, even BLOCK. */
    sm.how=SIG_BLOCK;assert(xi_sigprocmask(&main_td,&sm)==0 && main_td.td_sigmask==0x333);
    /* The exec/bootstrap guest has a record before registering xi_ctx. A
     * host libthr BLOCK/SETMASK pair must preserve its original guest mask. */
    uint64_t saved_ctx=main_td.ctx;main_td.ctx=0;
    mask=~(sigset_t)0;put(desc[1],&mask,sizeof(mask));
    assert(main_td.record);
    assert(xi_sigprocmask(&main_td,&sm)==0 && main_td.td_sigmask==0x333);
    sm.how=SIG_SETMASK;sm.set=(void *)(desc[1]+64);sm.oset=NULL;
    assert(xi_sigprocmask(&main_td,&sm)==0 && main_td.td_sigmask==0x333);
    /* Internal compiler setup can only add blocked signals, never clear them. */
    main_td.record=false;sm.how=SIG_BLOCK;sm.set=(void *)desc[1];sm.oset=(void *)(desc[1]+64);
    mask=0x444;put(desc[1],&mask,sizeof(mask));
    assert(xi_sigprocmask(&main_td,&sm)==0);
    sigset_t expected=0x333|0x444;SIG_CANTMASK(expected);
    assert(main_td.td_sigmask==expected);
    get(desc[1]+64,&mask,sizeof(mask));assert(mask==0x333);
    mask=main_td.td_sigmask;sm.how=SIG_UNBLOCK;
    assert(xi_sigprocmask(&main_td,&sm)==0 && main_td.td_sigmask==mask);
    sm.how=SIG_SETMASK;assert(xi_sigprocmask(&main_td,&sm)==0 && main_td.td_sigmask==mask);
    main_td.ctx=saved_ctx;main_td.record=true;
    sm.how=77;assert(xi_sigprocmask(&main_td,&sm)==EINVAL);
    stack_t stk={.ss_sp=(void *)0x888,.ss_size=4096};put(desc[1],&stk,sizeof(stk));
    struct sigaltstack_args st={(void *)desc[1],(void *)(desc[1]+64)};
    assert(xi_sigaltstack(&main_td,&st)==0);
    get(desc[1]+64,&stk,sizeof(stk));assert(stk.ss_flags==SS_DISABLE && !stk.ss_sp);
    put(desc[1],&reg[1],128);
    puts("native virtualization: SIGTHR action mask and altstack stay stateless PASS");
}
static void check_admission(void) {
    struct sce_xi_sigstate *ss=main_td.signal;struct sce_xi_event e;
    ss->guest_signals=true;sce_xi_signal_enter(&main_td,true);main_td.td_sigmask=2;
    actions.ps_sigact[29]=(sig_t)0x4567;actions.ps_catchmask[29]=4;
    actions.ps_siginfo=actions.ps_sigonstack=actions.ps_sigreset=1UL<<SIGUSR1;
    admit(SIGUSR1,0x10001,0x7788);
    assert(main_td.td_sigmask==(6|(1UL<<SIGUSR1)) && actions.ps_sigact[29]==SIG_DFL);
    assert(sce_xi_signal_peek(&main_td,999,&e)==EINVAL && ss->count==1);
    assert(sce_xi_signal_peek(&main_td,0,&e)==0 && e.sequence==1);
    assert(e.ksi.ksi_code==0x10001 && !e.ksi.queue_link && e.returnmask==0x7788);
    assert(e.action.sa_handler==(sig_t)0x4567 && (e.action.sa_flags & SA_RESETHAND));
    assert(e.effective_mask==main_td.td_sigmask);
    actions.ps_sigact[29]=SIG_IGN; /* pending deletion never cancels admitted events */
    assert(sce_xi_signal_peek(&main_td,1,&e)==0 && e.action.sa_handler==(sig_t)0x4567);
    actions.ps_sigact[30]=(sig_t)0x5678;actions.ps_signodefer=1UL<<SIGUSR2;
    sigset_t predecessor=main_td.td_sigmask;
    admit(SIGUSR2,0x10007,predecessor);
    assert(ss->count==2 && main_td.td_sigmask==predecessor && main_td.td_ru.ru_nsignals==2);
    assert(sce_xi_signal_commit(&main_td,2)==EINVAL);
    assert(sce_xi_signal_commit(&main_td,1)==0);
    assert(sce_xi_signal_peek(&main_td,0,&e)==0 && e.sequence==2 && e.returnmask==predecessor);
    /* Tagged return drains without rewriting saved admission masks. */
    main_td.td_sigmask=0x123; sce_xi_signal_return(&main_td);
    assert(!ss->token && !ss->dispatcher);
    assert(sce_xi_signal_peek(&main_td,2,&e)==0 && e.effective_mask==predecessor);
    assert(sce_xi_signal_commit(&main_td,2)==0);
    assert(sce_xi_signal_peek(&main_td,0,&e)==ENOENT);
    assert(sce_xi_signal_peek(&main_td,2,&e)==EINVAL);
    /* Native NODEFER still applies the explicit same-number catchmask. */
    ss->dispatcher=true;actions.ps_catchmask[30]=1UL<<SIGUSR2;
    admit(SIGUSR2,0,0x123);assert(SIGISMEMBER(main_td.td_sigmask,SIGUSR2));
    assert(sce_xi_signal_commit(&main_td,3)==0);actions.ps_catchmask[30]=0;
    /* Guest exception metadata is owned by the admission, separately from
     * signal-specific si_addr and subsequent runtime publications. */
    ksiginfo_t trap={.ksi_signo=SIGUSR2,.ksi_flags=KSI_TRAP,
        .ksi_trapno=T_PAGEFLT,.ksi_addr=0x1111};
    sigset_t returned=0x4321;
    ss->trap_err=7;ss->trap_addr=0x2222;
    PROC_LOCK(&process);mtx_lock(&actions.ps_mtx);
    assert(sce_xi_sendsig_contain((sig_t)0x5678,&trap,&returned));
    postsig_done(SIGUSR2,&main_td,&actions);sce_xi_sigpost(&main_td);
    mtx_unlock(&actions.ps_mtx);PROC_UNLOCK(&process);
    ss->trap_err=ss->trap_addr=0;
    assert(!sce_xi_signal_peek(&main_td,4,&e));
    assert(e.guest_trap && e.err==7 && e.fault_addr==0x2222 && e.ksi.ksi_addr==0x1111);
    assert(!sce_xi_signal_commit(&main_td,4));
    puts("admission: owned copies oldmask native reset masks order reuse PASS");
}
static void check_host(void) {
    struct sce_xi_sigstate *ss=main_td.signal;
    seed_host(&main_td);struct trapframe original=*main_td.td_frame;
    ss->dispatcher=false;main_td.td_sigmask=0x99;
    admit(SIGUSR2,0x10007,0x99);
    assert(ss->token && dropped && !memcmp(live_fx,(uint8_t[512]){0},512));
    struct xi_host_event event;get(((struct xi_native_host *)ss->host)->event,&event,64);
    assert(event.xh_size==64 && event.xh_version==5);
    assert(event.xh_reason==XI_HOST_ASYNC && event.xh_signo==0 && event.xh_tid==1);
    assert(event.xh_token==ss->token && event.xh_host_context==ss->host_context);
    assert(main_td.td_frame->tf_rip==reg[0].xr_trampoline && !(main_td.td_frame->tf_rsp & 15));
    uint64_t token=ss->token, context=ss->host_context;
    unsigned before=copyouts;admit(SIGUSR2,0x10007,0x99);assert(copyouts==before);
    ucontext_t uc;get(context,&uc,sizeof(uc));
    uc.uc_mcontext.mc_rax++;put(context,&uc,sizeof(uc));
    syscallarg_t a[]={token,context};assert(sce_xi_host_sigreturn(&main_td,a)==EINVAL && ss->token==token);
    uc.uc_mcontext.mc_rax--;put(context,&uc,sizeof(uc));
    uc.uc_mcontext.mc_fsbase++;put(context,&uc,sizeof(uc));
    assert(sce_xi_host_sigreturn(&main_td,a)==EINVAL);uc.uc_mcontext.mc_fsbase--;
    uc.uc_mcontext.mc_cs=0;put(context,&uc,sizeof(uc));
    assert(sce_xi_host_sigreturn(&main_td,a)==EINVAL);uc.uc_mcontext.mc_cs=_ucodesel;
    uc.uc_mcontext.mc_rflags^=0x3000;put(context,&uc,sizeof(uc));
    assert(sce_xi_host_sigreturn(&main_td,a)==EINVAL);uc.uc_mcontext.mc_rflags^=0x3000;
    uc.uc_mcontext.mc_fpstate[17]^=1;put(context,&uc,sizeof(uc));
    assert(sce_xi_host_sigreturn(&main_td,a)==EINVAL);uc.uc_mcontext.mc_fpstate[17]^=1;
    put(context,&uc,sizeof(uc));
    uint8_t byte=7;put(uc.uc_mcontext.mc_xfpustate,&byte,1);
    assert(sce_xi_host_sigreturn(&main_td,a)==EINVAL && ss->token==token);
    byte=0xb3;put(uc.uc_mcontext.mc_xfpustate,&byte,1);
    fail_copyin=copyins+2;assert(sce_xi_host_sigreturn(&main_td,a)==EFAULT);fail_copyin=0;
    uint64_t epoch=ss->generation;ss->generation=0;
    assert(sce_xi_host_sigreturn(&main_td,a)==EINVAL);ss->generation=epoch;
    a[1]++;assert(sce_xi_host_sigreturn(&main_td,a)==EINVAL);a[1]--;
    a[0]++;assert(sce_xi_host_sigreturn(&main_td,a)==EINVAL);a[0]--;
    fail_copyin=copyins+1;assert(sce_xi_host_sigreturn(&main_td,a)==EFAULT && ss->token);fail_copyin=0;
    main_td.td_sigmask=0x13579;pcbs[0].pcb_tlsbase=0;pcbs[0].pcb_flags &= ~PCB_TLSBASE;
    return_host(&main_td,token,context);
    assert(main_td.td_sigmask==0x13579 && !memcmp(main_td.td_frame,&original,sizeof(original)));
    assert(live_fx[0]==0xa7 && live_extra[0]==0xb3 && restored);
    assert(pcbs[0].pcb_fsbase==0x123456 && pcbs[0].pcb_gsbase==0xabcdef);
    assert(pcbs[0].pcb_tlsbase==0x54321 && (pcbs[0].pcb_flags & PCB_TLSBASE));
    /* Host fault bypasses a masked guest SEGV without guest observations. */
    ksiginfo_t ksi={.ksi_signo=SIGSEGV,.ksi_code=SEGV_MAPERR,.ksi_trapno=T_PAGEFLT,.ksi_flags=KSI_TRAP,.ksi_addr=0x8888};
    uint64_t mask=main_td.td_sigmask|(1UL<<SIGSEGV),count=main_td.td_ru.ru_nsignals;
    main_td.td_sigmask=mask;unsigned pending=native_posted;
    main_td.td_frame->tf_trapno=T_PAGEFLT;trapsignal(&main_td,&ksi);assert(ss->token);
    assert(main_td.td_sigmask==mask && main_td.td_ru.ru_nsignals==count && native_posted==pending);
    token=ss->token;context=ss->host_context;get(context,&uc,sizeof(uc));
    uc.uc_mcontext.mc_rip=0x400000;put(context,&uc,sizeof(uc));
    a[0]=token;a[1]=context;assert(sce_xi_host_sigreturn(&main_td,a)==EINVAL && ss->token);
    uc.uc_mcontext.mc_rip=XI_AMD64_HOLE_LO+0x1300;uc.uc_mcontext.mc_rsp-=32;
    uc.uc_mcontext.mc_rbp+=3;uc.uc_mcontext.mc_rbx+=4;uc.uc_mcontext.mc_r11+=5;
    uc.uc_mcontext.mc_r12+=6;uc.uc_mcontext.mc_r13+=7;uc.uc_mcontext.mc_r14+=8;uc.uc_mcontext.mc_r15+=9;
    put(context,&uc,sizeof(uc));return_host(&main_td,token,context);
    assert(main_td.td_frame->tf_r11==original.tf_r11+5 && main_td.td_sigmask==mask);
    assert(main_td.td_frame->tf_rip==XI_AMD64_HOLE_LO+0x1300);
    puts("host: async coalescing tokens exact returns fault edits FP TLS live mask PASS");
}
static void check_native_policy(void) {
    struct sce_xi_sigstate *ss=main_td.signal;
    ksiginfo_t ksi={.ksi_signo=SIGSEGV,.ksi_code=0x10007};
    assert(!sce_xi_trapsignal(&main_td,&ksi));
    /* Closed delivery gate retains native host containment without recovery. */
    ksi.ksi_flags=KSI_TRAP;ksi.ksi_code=SEGV_MAPERR;ksi.ksi_trapno=T_PAGEFLT;
    ss->guest_signals=false;
    assert(!sce_xi_trapsignal(&main_td,&ksi) && !ss->token);
    ss->guest_signals=true;
    /* The lazy miss is a guest BUS trap during a host syscall. Its trap
     * number need not match the host frame; it must not enter recovery. */
    ksi.ksi_signo=10;ksi.ksi_code=3;ksi.ksi_trapno=9;
    main_td.td_frame->tf_trapno=T_PAGEFLT;
    unsigned posted=native_posted;ss->dispatcher=true;
    sce_xi_guest_trapsignal(&main_td,&ksi,0,0);
    assert(native_posted==posted+1 && !ss->token && !ss->raising);
    assert(!ss->trap_err && !ss->trap_addr);
    ksi.ksi_signo=SIGSEGV;
    ksi.ksi_flags=KSI_TRAP;ksi.ksi_code=SEGV_MAPERR;ksi.ksi_trapno=T_PAGEFLT;
    ss->raising=true;ss->dispatcher=true;
    main_td.td_sigmask=1UL<<SIGSEGV;actions.ps_sigact[10]=SIG_IGN;
    trapsignal(&main_td,&ksi);
    assert(!SIGISMEMBER(main_td.td_sigmask,SIGSEGV) && actions.ps_sigact[10]==SIG_DFL && native_posted);
    ss->raising=false;
    /* No callback, and callback returning false, retain native caught path. */
    sp.xi.translated=false;vector.sv_trapsignal=NULL;vector.sv_sigpost=NULL;
    ksi.ksi_flags=0;ksi.ksi_signo=SIGUSR1;ksi.ksi_code=0;
    actions.ps_sigcatch|=1UL<<SIGUSR1;actions.ps_sigact[29]=(sig_t)0x1010;
    main_td.td_sigmask=0;unsigned before=native_sends;trapsignal(&main_td,&ksi);
    assert(native_sends==before+1 && SIGISMEMBER(main_td.td_sigmask,SIGUSR1));
    vector.sv_trapsignal=sce_xi_trapsignal;vector.sv_sigpost=sce_xi_sigpost;
    main_td.td_sigmask=0;trapsignal(&main_td,&ksi);assert(native_sends==before+2);
    sp.xi.translated=true;
    puts("native policy: raw/user origin masked ignored no callback unconsumed PASS");
}
static void check_mode_latch(void) {
    struct sce_xi_sigstate *ss=main_td.signal,*child;
    assert(!ss->guest_signals);
    ksiginfo_t ksi={.ksi_signo=SIGSEGV,.ksi_code=SEGV_MAPERR,
        .ksi_trapno=T_PAGEFLT,.ksi_flags=KSI_TRAP};
    main_td.td_frame->tf_trapno=T_PAGEFLT;
    assert(!sce_xi_trapsignal(&main_td,&ksi) && !ss->token);
    /* Flip precisely between raw-trap classification and sendsig. */
    xi_guest_signals=1;
    main_td.signal=NULL; /* internal thread: inherit the same live process mode */
    assert(!sce_xi_trapsignal(&main_td,&ksi));main_td.signal=ss;
    sigset_t mask=0;
    PROC_LOCK(&process);mtx_lock(&actions.ps_mtx);
    if (!setjmp(death)) { sce_xi_sendsig_contain((sig_t)0x1234,&ksi,&mask);abort(); }
    assert(died==SIGSEGV && !ss->count && !ss->token);
    proc_owned=ps_owned=false;
    assert(!sce_xi_signal_reserve(&child_td,desc[1],start_out[1],&child));
    assert(!child->guest_signals); /* new siblings inherit the process mode */
    PROC_LOCK(&process);sce_xi_signal_release_locked(child);
    sce_xi_signal_revoke_locked(&main_td);PROC_UNLOCK(&process);
    sp.xi.registered=false; /* new registration epoch, no live resources */
    syscallarg_t a[]={XI_VERSION,start_out[0],120,desc[0]};
    assert(!xi_register_process(&main_td,a));ss=main_td.signal;
    assert(ss->guest_signals);
    xi_guest_signals=0;
    assert(sce_xi_trapsignal(&main_td,&ksi)==1 && ss->token && !ss->count);
    return_host(&main_td,ss->token,ss->host_context);
    ss->dispatcher=true;
    admit(SIGUSR1,0,0);assert(ss->count==1);
    assert(!sce_xi_signal_reserve(&child_td,desc[1],start_out[1],&child));
    assert(child->guest_signals);
    PROC_LOCK(&process);sce_xi_signal_release_locked(child);PROC_UNLOCK(&process);
    puts("mode: both sysctl flips keep trap, admission and siblings in registration mode PASS");
}
static void check_prepare(void) {
    struct sce_xi_sigstate *ss=main_td.signal;
    struct xi_ctx ctx={.xc_size=1024};ctx.xc_aux[0]=2;put(reg[0].xr_ctx,&ctx,sizeof(ctx));
    syscallarg_t a[]={desc[1],start_out[1],120};
    child_param=(struct thr_param){.start_func=(void *)0x4444,.arg=(void *)0x5555,
        .stack_base=(void *)reg[1].xr_host_stack_lo,.stack_size=4096,.tls_base=(void *)0x7777};
    unsigned oldalloc=allocations;
    curthread=&child_td;sleep_mode=1;
    assert(xi_thr_prepare(&child_td,a)==ECANCELED && !child_td.record && allocations==oldalloc);
    sleep_mode=0;main_td.td_sigmask=0x55;
    assert(xi_thr_prepare(&child_td,a)==0 && child_td.record && child_td.signal->ready);
    assert(child_td.td_sigmask==0x55 && child_td.ctx==reg[1].xr_ctx);
    curthread=&main_td;seed_host(&main_td);
    assert(reserved_host_build(&main_td,ss,XI_HOST_ASYNC,NULL)==0);
    assert(observed_host_epoch==ss->generation);
    syscallarg_t badtoken[]={ss->token,ss->host_context};
    curthread=&child_td;
    assert(sce_xi_host_sigreturn(&child_td,badtoken)==EINVAL);
    curthread=&main_td;return_host(&main_td,badtoken[0],badtoken[1]);
    PROC_LOCK(&process);sce_xi_signal_revoke_locked(&child_td);sce_xi_signal_revoke_locked(&child_td);PROC_UNLOCK(&process);
    assert(!child_td.signal && allocations==oldalloc);curthread=&main_td;
    puts("lifecycle: PREPARE cancellation adoption-before-unmask cross-thread teardown PASS");
}
static void check_fatal(void) {
    struct sce_xi_sigstate *ss=main_td.signal;
    while(ss->count)assert(sce_xi_signal_commit(&main_td,ss->events[ss->head].sequence)==0);
    ss->guest_signals=false;
    if (!setjmp(death)) { admit(SIGUSR2,0,0);abort(); }
    assert(died==SIGUSR2 && !ss->count && !xi_signal_faults);proc_owned=ps_owned=false;
    ss->guest_signals=true;ss->dispatcher=true;
    for(unsigned i=0;i<32;i++)admit(SIGUSR2,0,0);
    assert(ss->count==32);
    if (!setjmp(death)) { admit(SIGUSR2,0,0);abort(); }
    assert(died==SIGILL && xi_admission_overflows==1 && ss->count==32);
    proc_owned=ps_owned=false;
    while(ss->count)assert(sce_xi_signal_commit(&main_td,ss->events[ss->head].sequence)==0);
    ksiginfo_t ksi={.ksi_signo=SIGSEGV,.ksi_code=1,.ksi_trapno=12,.ksi_flags=KSI_TRAP};
    main_td.td_frame->tf_trapno=T_PAGEFLT;ss->token=123;
    if (!setjmp(death)) { sce_xi_trapsignal(&main_td,&ksi);abort(); }
    assert(died==SIGILL && xi_signal_faults==2);proc_owned=false;ss->token=0;
    ksi.ksi_code=0x10007;
    if (!setjmp(death)) { sce_xi_trapsignal(&main_td,&ksi);abort(); }
    assert(xi_signal_faults==3);proc_owned=false;
    ksi.ksi_code=SEGV_ACCERR;fail_copyout=copyouts+1;
    if (!setjmp(death)) { sce_xi_trapsignal(&main_td,&ksi);abort(); }
    assert(xi_signal_faults==4);proc_owned=false;fail_copyout=0;
    /* Gate changed after CTL3 validation: unavailable metadata must still
     * never be queued into a frame once delivery becomes enabled. */
    ss->trap_err=XI_PF_ERROR_UNAVAILABLE;ksi.ksi_flags=KSI_TRAP;
    sigset_t mask=0;
    if (!setjmp(death)) {
        PROC_LOCK(&process);mtx_lock(&actions.ps_mtx);
        sce_xi_sendsig_contain((sig_t)0x1010,&ksi,&mask);abort();
    }
    assert(died==SIGILL && xi_signal_faults==5 && !ss->count);
    proc_owned=ps_owned=false;ss->trap_err=0;
    sce_xi_signal_proc_exit(&process);assert(!main_td.signal && !sp.xi_signals && allocations==0);
    puts("fatal: admission limit recursion not-ours host-copyout process teardown PASS");
}
static void check_pending_alias(struct xi_prepared *h) {
    /* Run while the real PREPARE waiter is published but not yet adopted. */
    assert(h->signal && !h->signal->ready && !child_td.signal && !child_td.record);
    struct thread contender={.td_proc=&process,.td_tid=3};
    struct sce_xi_sigstate *ss=NULL;
    unsigned before=allocations, outputs=copyouts;
    struct xi_ctx ctx;get(reg[2].xr_ctx,&ctx,sizeof(ctx));
    assert(ctx.xc_size==sizeof(ctx));
    assert(sce_xi_signal_reserve(&contender,desc[2],start_out[2],&ss)==EBUSY && !ss);
    assert(allocations==before && copyouts==outputs && sp.xi_prepared==h);
    struct xi_ctx after;get(reg[2].xr_ctx,&after,sizeof(after));
    assert(!memcmp(&ctx,&after,sizeof(ctx)));
}
static void check_pending_start(void) {
    /* An earlier start_out must exclude every later writable resource kind. */
    uint64_t aliases[]={reg[2].xr_ctx,reg[2].xr_slot,
        reg[2].xr_host_stack_lo,start_out[2]};
    unsigned before=allocations;
    sleep_mode=2;curthread=&child_td;
    for (unsigned i=0;i<nitems(aliases);i++) {
        syscallarg_t args[]={desc[1],aliases[i],sizeof(struct xi_start)};
        assert(xi_thr_prepare(&child_td,args)==ECANCELED);
        assert(allocations==before && !child_td.signal && !sp.xi_prepared);
    }
    /* Once cancellation releases the start_out reservation, reuse is legal. */
    struct sce_xi_sigstate *ss;
    assert(sce_xi_signal_reserve(&child_td,desc[2],start_out[2],&ss)==0);
    PROC_LOCK(&process);sce_xi_signal_release_locked(ss);PROC_UNLOCK(&process);
    assert(allocations==before);curthread=&main_td;
    sce_xi_signal_proc_exit(&process);assert(!allocations);
    puts("reservations: pending start_out excludes context slot stack start and cancellation releases PASS");
}
static void check_exec(void) {
    /* Old-image hook runs with siblings suspended at SINGLE_BOUNDARY. Their
     * exit callbacks follow replacement, when post_execve uses SINGLE_EXIT. */
    for (unsigned native=0;native<2;native++) for (unsigned caller=0;caller<2;caller++) {
        process.p_emuldata=&sp;main_td.record=child_td.record=true;
        struct thread *threads[]={&main_td,&child_td};
        for (unsigned i=0;i<nitems(threads);i++) {
            struct sce_xi_sigstate *ss;
            assert(sce_xi_signal_reserve(threads[i],desc[i],start_out[i],&ss)==0);
            PROC_LOCK(&process);
            assert(sce_thread_xi_signal_set_locked(threads[i],ss)==0);
            ss->ready=true;ss->token=123;ss->host_context=456;ss->count=1;
            PROC_UNLOCK(&process);
        }
        assert(allocations==4);
        curthread=threads[caller];orbis_onexec_old(curthread);
        assert(!process.p_emuldata && !allocations && !sp.xi_signals);
        struct sce_proc replacement={0};
        if (!native) {
            process.p_emuldata=&replacement;
            curthread->record=true;
            struct sce_xi_sigstate *ss;
            assert(sce_xi_signal_reserve(curthread,desc[caller],start_out[caller],&ss)==0);
            PROC_LOCK(&process);
            assert(sce_thread_xi_signal_set_locked(curthread,ss)==0);
            ss->ready=true;
            PROC_UNLOCK(&process);
        }
        struct sce_xi_sigstate *new_signal=curthread->signal;
        unsigned before=allocations;
        PROC_LOCK(&process);sce_thread_exit(threads[!caller]);PROC_UNLOCK(&process);
        assert(allocations==before && curthread->signal==new_signal);
        if (!native) {
            assert(replacement.xi_signals==new_signal);
            sce_xi_signal_proc_exit(&process);
        }
        assert(!allocations && !main_td.signal && !child_td.signal);
    }
    process.p_emuldata=&sp;curthread=&main_td;
    puts("exec: all registrations revoked before old state freed; late sibling exit with Sony/native destinations PASS");
}
static void check_tls_entry(void) {
    struct sce_xi_sigstate *ss=main_td.signal;
    unsigned reasons[]={XI_HOST_ASYNC,XI_HOST_FAULT};
    for (unsigned enabled=0;enabled<2;enabled++) {
        for (unsigned i=0;i<nitems(reasons);i++) {
            unsigned reason=reasons[i];
            seed_host(&main_td);
            struct trapframe original=*main_td.td_frame;
            if (!enabled)clear_pcb_flags(&pcbs[0],PCB_TLSBASE);
            uint64_t original_fs=pcbs[0].pcb_fsbase, tls=pcbs[0].pcb_tlsbase;
            assert(original_fs!=tls);
            /* Failed publication must leave the interrupted TLS untouched. */
            fail_copyout=copyouts+1;
            assert(reserved_host_build(&main_td,ss,reason,NULL)==EFAULT);
            assert(pcbs[0].pcb_fsbase==original_fs && !memcmp(&original,main_td.td_frame,sizeof(original)));
            fail_copyout=0;ss->token=ss->host_context=0;
            assert(reserved_host_build(&main_td,ss,reason,NULL)==0);
            assert(pcbs[0].pcb_fsbase==(enabled ? tls : original_fs));
            ucontext_t uc;get(ss->host_context,&uc,sizeof(uc));
            assert(uc.uc_mcontext.mc_fsbase==original_fs);
            assert(pcbs[0].pcb_tlsbase==tls && !!(pcbs[0].pcb_flags & PCB_TLSBASE)==enabled);
            /* Callback changes must not alter CTL5's captured TLS image. */
            pcbs[0].pcb_fsbase=0x998877;pcbs[0].pcb_tlsbase=0x112233;
            pcbs[0].pcb_flags ^= PCB_TLSBASE;
            return_host(&main_td,ss->token,ss->host_context);
            assert(pcbs[0].pcb_fsbase==original_fs && pcbs[0].pcb_tlsbase==tls);
            assert(!!(pcbs[0].pcb_flags & PCB_TLSBASE)==enabled);
            assert(!memcmp(&original,main_td.td_frame,sizeof(original)));
        }
    }
    sce_xi_signal_proc_exit(&process);assert(!allocations);
    puts("TLS: async/fault callback selects runtime base, CTL5 restores interrupted base and TLS flag PASS");
}

static void arm_suspend(uint64_t generation) {
    PROC_LOCK(&process);suspend_request=generation;PROC_UNLOCK(&process);
}

static void finish_suspend_hint(struct trapframe *original) {
    struct sce_xi_sigstate *ss=main_td.signal;
    uint64_t token=ss->token, context=ss->host_context, sequence=ss->host_sequence;
    assert(token && ss->host_reason==XI_HOST_ASYNC);
    /* Model SIG constructing a frame before MOD3 in the same AST pass. */
    sce_xi_suspend_notify(&main_td);
    assert(ss->token==token && ss->host_sequence==sequence);
    return_host(&main_td,token,context);
    assert(!memcmp(main_td.td_frame,original,sizeof(*original)));
    /* Final CTL5 retval and repeated MOD3 must permit normal host progress,
     * even though the target has not acknowledged its stop at CHECKPOINT. */
    sce_xi_signal_return(&main_td);
    for (unsigned i=0;i<3;i++)sce_xi_suspend_notify(&main_td);
    assert(!ss->token && ss->host_sequence==sequence);
}

static void check_suspend_notifications(void) {
    struct sce_xi_sigstate *ss=main_td.signal;
    struct xi_ctx untouched, after;
    memset(&untouched,0xa5,sizeof(untouched));put(reg[0].xr_ctx,&untouched,sizeof(untouched));
    main_td.td_sigmask=UINT64_MAX; /* Notification is independent of masks. */
    uint64_t mask=main_td.td_sigmask, signals=main_td.td_ru.ru_nsignals;
    unsigned posted=native_posted, sends=native_sends, alloc=allocations;
    uint64_t guest_sequence=ss->sequence;
    struct sigacts initial_actions=actions;
    assert(!ss->guest_signals && !ss->count);
    for (uint64_t generation=1;generation<=1000;generation++) {
        seed_host(&main_td);
        /* Authored compiler/helper/native-call-shaped interrupted PCs, not
         * evidence that a real compiler guard or engine tier was exercised. */
        main_td.td_frame->tf_rip+=16*(generation%3);
        struct trapframe original=*main_td.td_frame;
        ss->dispatcher=(generation%2)==0;
        arm_suspend(generation);
        sce_xi_suspend_notify(&main_td);
        assert(ss->suspend_notified_generation==generation);
        assert(observed_host_epoch==ss->generation);
        struct xi_host_event event;
        get(((struct xi_native_host *)ss->host)->event,&event,sizeof(event));
        assert(event.xh_reason==XI_HOST_ASYNC && !event.xh_signo && !event.xh_code &&
            !event.xh_flags && !event.xh_addr);
        finish_suspend_hint(&original);
        assert(live_fx[0]==0xa7 && live_extra[0]==0xb3 &&
            pcbs[0].pcb_fsbase==0x123456 && pcbs[0].pcb_gsbase==0xabcdef &&
            pcbs[0].pcb_tlsbase==0x54321 && (pcbs[0].pcb_flags & PCB_TLSBASE));
        assert(main_td.td_sigmask==mask && main_td.td_ru.ru_nsignals==signals &&
            !ss->count && ss->sequence==guest_sequence && native_posted==posted &&
            native_sends==sends && allocations==alloc);
        assert(!memcmp(&initial_actions,&actions,sizeof(actions)));
        get(reg[0].xr_ctx,&after,sizeof(after));
        assert(!memcmp(&untouched,&after,sizeof(after))); /* never snapshots host state */
        arm_suspend(0);sce_xi_suspend_notify(&main_td);assert(!ss->token);
    }

    /* A canceled reason is never sent; changing identity during construction
     * cannot let an old frame cover its successor. */
    arm_suspend(1001);arm_suspend(0);
    uint64_t sequence=ss->host_sequence;
    sce_xi_suspend_notify(&main_td);assert(ss->host_sequence==sequence);
    seed_host(&main_td);struct trapframe original=*main_td.td_frame;
    arm_suspend(1002);replacement_request=1003;replace_on_copyout=true;
    sce_xi_suspend_notify(&main_td);
    assert(suspend_request==1003 && ss->suspend_notified_generation!=1003);
    return_host(&main_td,ss->token,ss->host_context);
    sce_xi_signal_return(&main_td); /* one fresh hint for uncovered successor */
    assert(ss->token && ss->suspend_notified_generation==1003);
    finish_suspend_hint(&original);arm_suspend(0);

    /* Cancellation while an old ASYNC is still in flight is harmless. */
    arm_suspend(1004);sce_xi_suspend_notify(&main_td);arm_suspend(0);
    finish_suspend_hint(&original);
    arm_suspend(1005);replacement_request=0;replace_on_copyout=true;
    sce_xi_suspend_notify(&main_td);
    assert(!suspend_request && ss->suspend_notified_generation!=1005);
    finish_suspend_hint(&original);

    /* FAULT never covers an exit hint, in either admission order. */
    for (unsigned order=0;order<2;order++) {
        seed_host(&main_td);original=*main_td.td_frame;
        if (order)arm_suspend(1006+order);
        assert(!reserved_host_build(&main_td,ss,XI_HOST_FAULT,NULL));
        uint64_t token=ss->token, context=ss->host_context;
        if (!order)arm_suspend(1006+order);
        sce_xi_suspend_notify(&main_td);assert(ss->token==token);
        return_host(&main_td,token,context);
        sce_xi_signal_return(&main_td);
        assert(ss->token && ss->host_reason==XI_HOST_ASYNC);
        finish_suspend_hint(&original);arm_suspend(0);
    }

    /* Real caught admission then same-pass MOD3; only the admission changes
     * native mask/count/queue/guest sequence. No synthetic signal for stop. */
    ss->guest_signals=true;ss->dispatcher=false;main_td.td_sigmask=0;
    actions.ps_sigact[30]=(sig_t)0x5678;
    seed_host(&main_td);original=*main_td.td_frame;
    admit(SIGUSR2,0,0);
    uint64_t token=ss->token, context=ss->host_context;
    assert(token && ss->count==1);
    mask=main_td.td_sigmask;signals=main_td.td_ru.ru_nsignals;guest_sequence=ss->sequence;
    posted=native_posted;sends=native_sends;
    arm_suspend(1008);sce_xi_suspend_notify(&main_td);assert(ss->token==token);
    return_host(&main_td,token,context);sce_xi_signal_return(&main_td);
    assert(ss->token && ss->suspend_notified_generation==1008);
    finish_suspend_hint(&original);
    assert(ss->count==1 && ss->sequence==guest_sequence &&
        main_td.td_sigmask==mask && main_td.td_ru.ru_nsignals==signals &&
        native_posted==posted && native_sends==sends);
    assert(!sce_xi_signal_commit(&main_td,guest_sequence));arm_suspend(0);

    /* Reverse overlap: a caught signal admitted during a suspend ASYNC gets
     * its own fresh exit hint after CTL5, without rearming the covered stop. */
    seed_host(&main_td);original=*main_td.td_frame;
    arm_suspend(1009);sce_xi_suspend_notify(&main_td);
    token=ss->token;context=ss->host_context;sequence=ss->host_sequence;
    admit(SIGUSR2,0,main_td.td_sigmask);
    assert(ss->token==token && ss->host_sequence==sequence && ss->count==1);
    return_host(&main_td,token,context);sce_xi_signal_return(&main_td);
    assert(ss->token && ss->host_sequence==sequence+1 &&
        ss->suspend_notified_generation==1009);
    finish_suspend_hint(&original);
    assert(!sce_xi_signal_commit(&main_td,ss->sequence));arm_suspend(0);

    /* New epochs have zero coverage, and unadopted/revoked records cannot
     * acquire a host frame from a delayed MOD3. */
    arm_suspend(1010);sequence=ss->host_sequence;
    ss->ready=false;sce_xi_suspend_notify(&main_td);ss->ready=true;
    uint64_t epoch=ss->generation;
    ss->generation=0;sce_xi_suspend_notify(&main_td);ss->generation=epoch;
    ss->owner=&child_td;sce_xi_suspend_notify(&main_td);ss->owner=&main_td;
    main_td.record=false;sce_xi_suspend_notify(&main_td);main_td.record=true;
    assert(!ss->token && ss->host_sequence==sequence);
    sce_xi_suspend_notify(&main_td);
    syscallarg_t badreturn[]={ss->token+1,ss->host_context};
    assert(sce_xi_host_sigreturn(&main_td,badreturn)==EINVAL);
    assert(ss->token && ss->suspend_notified_generation==1010);
    finish_suspend_hint(&original);arm_suspend(0);
    PROC_LOCK(&process);sce_xi_signal_revoke_locked(&main_td);PROC_UNLOCK(&process);
    sp.xi.registered=false;
    struct xi_ctx initial={.xc_size=sizeof(initial)};
    put(reg[0].xr_ctx,&initial,sizeof(initial));
    syscallarg_t registration[]={XI_VERSION,start_out[0],120,desc[0]};
    assert(!xi_register_process(&main_td,registration));ss=main_td.signal;
    assert(ss->generation!=epoch && !ss->suspend_notified_generation);
    arm_suspend(1011);sce_xi_suspend_notify(&main_td);finish_suspend_hint(&original);
    sce_xi_signal_proc_exit(&process);sce_xi_suspend_notify(&main_td);
    assert(!allocations && !main_td.signal);
    puts("suspend: 1000 masked delivery-disabled generations; token overlap replacement cancellation and normal host return PASS");
}

static void check_lifecycle(void) {
    struct sce_xi_sigstate *ss=main_td.signal;
    struct sce_xi_signal_lifecycle *ls=sce_xi_host_lifecycle(ss);
    struct trapframe original=frames[0];
    ksiginfo_t ksi={.ksi_signo=SIGUSR1,.ksi_flags=KSI_TRAP};
    unsigned outputs=copyouts;
    uint64_t epoch=77;
    PROC_LOCK(&process);
    ss->count=1;
    assert(sce_xi_signal_lifecycle_begin_locked(&main_td,epoch)==EAGAIN && !ls->epoch);
    ss->count=0;ss->raising=true;
    assert(sce_xi_signal_lifecycle_begin_locked(&main_td,epoch)==EBUSY && !ls->epoch);
    ss->raising=false;ls->building=true;
    assert(sce_xi_signal_lifecycle_begin_locked(&main_td,epoch)==EBUSY);
    ls->building=false;
    assert(!sce_xi_signal_lifecycle_begin_locked(&main_td,epoch));
    assert(sce_xi_signal_lifecycle_begin_locked(&main_td,epoch)==EBUSY);
    assert(sce_xi_signal_lifecycle_service_locked(&main_td)==epoch);
    mtx_lock(&actions.ps_mtx);assert(!sce_xi_sigadmit(&main_td,SIGUSR1));mtx_unlock(&actions.ps_mtx);
    assert(sce_xi_signal_lifecycle_freeze_locked(&process,epoch)==EBUSY);
    assert(sce_xi_signal_lifecycle_ack_locked(&main_td,epoch+1)==ESTALE);
    PROC_UNLOCK(&process);
    assert(!memcmp(&original,&frames[0],sizeof original) && outputs==copyouts);
    sigset_t saved_mask=main_td.td_sigmask;
    uint64_t saved_ru=main_td.td_ru.ru_nsignals;
    unsigned posted=native_posted;
    actions.ps_sigact[_SIG_IDX(SIGUSR1)]=(sig_t)0x1010;
    SIGADDSET(actions.ps_sigcatch,SIGUSR1);SIGADDSET(actions.ps_sigreset,SIGUSR1);
    ksiginfo_t caught={.ksi_signo=SIGUSR1};
    trapsignal(&main_td,&caught);
    assert(native_posted==posted+1 && !ss->count && !ss->sequence);
    assert(saved_mask==main_td.td_sigmask && saved_ru==main_td.td_ru.ru_nsignals &&
        actions.ps_sigact[_SIG_IDX(SIGUSR1)]==(sig_t)0x1010 &&
        SIGISMEMBER(actions.ps_sigreset,SIGUSR1));
    assert(sce_xi_guest_trapsignal_checked(&main_td,&ksi,3,4)==EBUSY);
    assert(!ss->raising && !ss->count && !ss->trap_addr);
    /* Begin freezes caught admission, but attention must still reach engine.
     * The frame build race is rejected even before token publication. */
    freeze_epoch=epoch;freeze_on_copyout=true;
    sce_xi_suspend_notify(&main_td);
    assert(freeze_result==EBUSY && ss->token && ls->notified_epoch==epoch && !ls->building);
    for(unsigned i=0;i<1000;i++)sce_xi_suspend_notify(&main_td);
    uint64_t sequence=ss->host_sequence;
    syscallarg_t ret[]={ss->token,ss->host_context};
    assert(sce_xi_host_sigreturn(&main_td,ret)==EJUSTRETURN);
    for(unsigned i=0;i<1000;i++)sce_xi_suspend_notify(&main_td);
    assert(ss->host_sequence==sequence && !ss->token && ls->notified_epoch==epoch);
    PROC_LOCK(&process);
    assert(!sce_xi_signal_lifecycle_ack_locked(&main_td,epoch));
    assert(!sce_xi_signal_lifecycle_service_locked(&main_td));
    assert(sce_xi_signal_lifecycle_release_locked(&process,epoch+1)==ESTALE);
    assert(!sce_xi_signal_lifecycle_freeze_locked(&process,epoch) && ls->frozen);
    PROC_UNLOCK(&process);
    for(unsigned i=0;i<1000;i++)sce_xi_suspend_notify(&main_td);
    assert(!ss->token && ss->host_sequence==sequence);
    assert(!memcmp(&original,&frames[0],sizeof original));
    PROC_LOCK(&process);
    /* ABORT_REQUEST intentionally does not call release. */
    assert(sce_xi_signal_lifecycle_blocked_locked(&process));
    assert(!sce_xi_signal_lifecycle_release_locked(&process,epoch));
    assert(!ls->frozen && !ls->epoch);
    assert(!sce_xi_signal_lifecycle_blocked_locked(&process));
    PROC_UNLOCK(&process);
    /* A fault token never covers lifecycle attention, in either arrival order. */
    for(unsigned order=0;order<2;order++) {
        epoch++;
        PROC_LOCK(&process);
        if(!order)assert(!sce_xi_signal_lifecycle_begin_locked(&main_td,epoch));
        PROC_UNLOCK(&process);
        assert(!reserved_host_build(&main_td,ss,XI_HOST_FAULT,NULL));
        if(order) {
            PROC_LOCK(&process);
            /* Caller tokens reject BEGIN; a peer token would be drainable. */
            assert(sce_xi_signal_lifecycle_begin_locked(&main_td,epoch)==EBUSY);
            PROC_UNLOCK(&process);
        }
        uint64_t token=ss->token;
        sce_xi_suspend_notify(&main_td);assert(ss->token==token);
        syscallarg_t fault_ret[]={token,ss->host_context};
        assert(sce_xi_host_sigreturn(&main_td,fault_ret)==EJUSTRETURN);
        if(order) {PROC_LOCK(&process);assert(!sce_xi_signal_lifecycle_begin_locked(&main_td,epoch));PROC_UNLOCK(&process);}
        sce_xi_suspend_notify(&main_td);assert(ss->token && ss->host_reason==XI_HOST_ASYNC);
        syscallarg_t async_ret[]={ss->token,ss->host_context};
        assert(sce_xi_host_sigreturn(&main_td,async_ret)==EJUSTRETURN);
        PROC_LOCK(&process);
        assert(!sce_xi_signal_lifecycle_ack_locked(&main_td,epoch));
        assert(!sce_xi_signal_lifecycle_freeze_locked(&process,epoch));
        assert(!sce_xi_signal_lifecycle_release_locked(&process,epoch));
        PROC_UNLOCK(&process);
    }
    /* A peer can own a FAULT before BEGIN or acquire one while quiescing.
     * Neither case covers the lifecycle reason; parent admission is atomic. */
    struct sce_xi_sigstate *peer;
    assert(!sce_xi_signal_reserve(&child_td,desc[1],start_out[1],&peer));
    child_td.record=true;
    PROC_LOCK(&process);assert(!sce_thread_xi_signal_set_locked(&child_td,peer));peer->ready=true;PROC_UNLOCK(&process);
    for(unsigned order=0;order<2;order++) {
        epoch++;curthread=&child_td;seed_host(&child_td);
        if(!order)assert(!reserved_host_build(&child_td,peer,XI_HOST_FAULT,NULL));
        PROC_LOCK(&process);
        assert(!sce_xi_signal_lifecycle_begin_locked(&main_td,epoch));
        assert(!sce_xi_signal_lifecycle_ack_locked(&main_td,epoch));
        PROC_UNLOCK(&process);
        if(order)assert(!reserved_host_build(&child_td,peer,XI_HOST_FAULT,NULL));
        assert(!sce_xi_host_lifecycle(peer)->notified_epoch);
        uint64_t fault=peer->token;
        sce_xi_suspend_notify(&child_td);assert(peer->token==fault);
        PROC_LOCK(&process);assert(sce_xi_signal_lifecycle_freeze_locked(&process,epoch)==EBUSY);PROC_UNLOCK(&process);
        return_host(&child_td,peer->token,peer->host_context);
        sce_xi_suspend_notify(&child_td);assert(peer->token && peer->host_reason==XI_HOST_ASYNC);
        assert(sce_xi_host_lifecycle(peer)->notified_epoch==epoch);
        return_host(&child_td,peer->token,peer->host_context);
        PROC_LOCK(&process);
        assert(!sce_xi_signal_lifecycle_ack_locked(&child_td,epoch));
        assert(!sce_xi_signal_lifecycle_freeze_locked(&process,epoch));
        assert(!sce_xi_signal_lifecycle_release_locked(&process,epoch));
        PROC_UNLOCK(&process);
    }
    curthread=&main_td;
    PROC_LOCK(&process);sce_xi_signal_revoke_locked(&child_td);PROC_UNLOCK(&process);
    uint64_t old_generation=ss->generation, old_token=ret[0];
    sce_xi_signal_proc_exit(&process);sp.xi.registered=false;
    PROC_LOCK(&process);
    mtx_lock(&actions.ps_mtx);assert(!sce_xi_sigadmit(&main_td,SIGUSR1));mtx_unlock(&actions.ps_mtx);
    PROC_UNLOCK(&process);
    /* Fresh child resources keep the inherited policy despite sysctl change.
     * Active frame provenance lives in guest memory, never in this queue. */
    xi_guest_signals=0;
    assert(!sce_xi_signal_reserve_child(&main_td,desc[0],start_out[0],true,&ss));
    assert(ss->guest_signals && ss->generation!=old_generation && !ss->sequence &&
        !ss->host_sequence && !ss->token && !ss->count);
    PROC_LOCK(&process);assert(!sce_thread_xi_signal_set_locked(&main_td,ss));ss->ready=true;sp.xi.registered=true;PROC_UNLOCK(&process);
    syscallarg_t stale[]={old_token,ret[1]};
    assert(sce_xi_host_sigreturn(&main_td,stale)==EINVAL);
    sce_xi_signal_proc_exit(&process);
    puts("lifecycle: gate build token overlap coalescing rollback child policy PASS");
}

static void check_service_word(void) {
    uint32_t word;
    struct sce_xi_sigstate *ss=main_td.signal;
    uint64_t address=ss->reg.xr_slot+XI_SERVICE_WORD_OFFSET;
    sce_xi_signal_return(&main_td);get(address,&word,sizeof word);assert(!word);
    arm_suspend(77);
    sce_xi_signal_return(&main_td);get(address,&word,sizeof word);assert(word);
    /* Notification coverage does not consume service. */
    assert(ss->token && ss->suspend_notified_generation==77);
    return_host(&main_td,ss->token,ss->host_context);
    sce_xi_signal_return(&main_td);get(address,&word,sizeof word);assert(word);
    arm_suspend(0);
    sce_xi_signal_return(&main_td);get(address,&word,sizeof word);assert(!word);
    /* An admission AFTER a zero snapshot must still notify normally. */
    arm_suspend(78);sce_xi_suspend_notify(&main_td);assert(ss->token);
    return_host(&main_td,ss->token,ss->host_context);
    sce_xi_signal_return(&main_td);get(address,&word,sizeof word);assert(word);
    arm_suspend(0);
    PROC_LOCK(&process);
    assert(!sce_xi_signal_lifecycle_begin_locked(&main_td,99));
    PROC_UNLOCK(&process);
    sce_xi_signal_return(&main_td);get(address,&word,sizeof word);assert(word);
    assert(ss->token);return_host(&main_td,ss->token,ss->host_context);
    PROC_LOCK(&process);
    assert(!sce_xi_signal_lifecycle_ack_locked(&main_td,99));
    PROC_UNLOCK(&process);
    /* ACK alone cannot permit execution before release/reconstruction. */
    sce_xi_signal_return(&main_td);get(address,&word,sizeof word);assert(word);
    PROC_LOCK(&process);
    assert(!sce_xi_signal_lifecycle_release_locked(&process,99));
    PROC_UNLOCK(&process);
    sce_xi_signal_return(&main_td);get(address,&word,sizeof word);assert(!word);
    ss->count=1;ss->sequence++;
    sce_xi_signal_return(&main_td);get(address,&word,sizeof word);assert(word);
    ss->count=0;
    sce_xi_signal_return(&main_td);get(address,&word,sizeof word);assert(!word);
    sce_xi_signal_proc_exit(&process);assert(!allocations);
    puts("return-published service word: suspend signal lifecycle late-admission PASS");
}

int main(int argc, char **argv) {
    assert(argc==2);
    assert(xi_start_flags_valid(XI_START_PUBLISH_FP));
    vm.vm_map.header.next=&vm.vm_map.header;process.p_sysent=&vector;
    curthread=&main_td;sp.xi.translated=true;
    sp.xi.start=(struct xi_start){.xs_size=120,.xs_version=XI_VERSION};
    map_region(XI_AMD64_HOLE_LO+4096,4096,5);
    setup_resources(0);setup_resources(1);setup_resources(2);seed_host(&main_td);
    if (!strcmp(argv[1],"exec"))check_exec();
    else {
        if (!strcmp(argv[1],"mode")) {
            ksiginfo_t raw={.ksi_signo=SIGSEGV,.ksi_code=SEGV_MAPERR,
                .ksi_trapno=T_PAGEFLT,.ksi_flags=KSI_TRAP};
            assert(!sp.xi_signals && !xi_guest_signals);
            if (!setjmp(death)) { sce_xi_trapsignal(&main_td,&raw);abort(); }
            assert(died==SIGILL);proc_owned=false; /* unregistered raw fault is terminal */
        }
        check_registration();
        if (!strcmp(argv[1],"reservations"))check_pending_start();
        else if (!strcmp(argv[1],"tls"))check_tls_entry();
        else if (!strcmp(argv[1],"mode"))check_mode_latch();
        else if (!strcmp(argv[1],"suspend"))check_suspend_notifications();
        else if (!strcmp(argv[1],"lifecycle"))check_lifecycle();
        else if (!strcmp(argv[1],"service"))check_service_word();
        else {
            assert(!strcmp(argv[1],"transport"));
            check_publication();check_virtual();check_admission();check_host();check_native_policy();check_prepare();check_fatal();
        }
    }
    for(unsigned i=0;i<nregions;i++) { (free)(regions[i].bytes); }
    puts("xi signal production transport PASS");
}
