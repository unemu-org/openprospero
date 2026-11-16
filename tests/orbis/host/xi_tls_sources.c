/* SPDX-License-Identifier: BSD-2-Clause
 * Production exec/thread start and guest165 entry functions are inserted by
 * test_xi_shared.py. Native host TLS remains a separate sentinel throughout.
 */
#include <assert.h>
#include <stdint.h>
#include <stdbool.h>
#include <string.h>
#include <errno.h>
#include <compat/sce/sce_xi.h>
#define KASSERT(c, msg) assert(c)
#define XI_X86_USER 0x202
#define THR_SUSPENDED 1
#define RTP_PRIO_REALTIME 2
#define RTP_PRIO_FIFO 10
#define RTP_PRIO_NORMAL 3
#define RTP_PRIO_MAX 31
#define PRIV_SCHED_SETPOLICY 1
#define VM_MAXUSER_ADDRESS (1ULL << 47)
#define RLIMIT_DATA 0
#define PAGE_SIZE 4096
#define round_page(v) (((v) + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1))
typedef uint64_t vm_offset_t;
struct map { uint64_t min, max; };
struct vmspace { struct map vm_map; void *vm_daddr; };
typedef struct map *vm_map_t;
#define vm_map_min(m) ((m)->min)
#define vm_map_max(m) ((m)->max)
struct sce_thread {
 uint64_t xi_ctx; struct xi_ctx xi_entry;
 bool xi_call_active, xi_context_ready;
};
struct sce_proc { struct sce_xi_proc xi; int lock; };
struct proc { struct sce_proc *p_emuldata; struct vmspace *p_vmspace; void *p_sysent; bool locked; };
struct trapframe { uint64_t tf_rip, tf_rsp, tf_rflags, tf_elr, tf_lr, tf_sp, tf_x[8], args[8]; };
struct thread {
 struct proc *td_proc; struct trapframe *td_frame; struct sce_thread *record;
 uint64_t td_tid, td_sigmask, host_tls;
};
#undef XI_HOST_ARGS
#define XI_HOST_ARGS(tf) ((tf)->args)
#undef XI_GUEST_LIMIT
#define XI_GUEST_LIMIT(sv) (1ULL << 47)
#define PROC_LOCK(p) do { assert(!(p)->locked); (p)->locked=true; } while(0)
#define PROC_UNLOCK(p) do { assert((p)->locked); (p)->locked=false; } while(0)
struct rtprio { unsigned short type, prio; };
struct thr_param {
 void (*start_func)(void *); void *arg, *stack_base; uint64_t stack_size;
 void *tls_base; uint64_t tls_size; long *child_tid, *parent_tid; int flags;
};
struct sce_xi_sigstate { bool ready, dispatcher; };
struct xi_prepared {
 struct thread *td; struct xi_ctx *ctx; struct xi_start *user_start;
 struct sce_xi_sigstate *signal; int error; bool done;
};
static struct xi_prepared prepared;
static int sce_thread_slot;
static uint64_t lim_max(struct thread *td, int which) { (void)td; assert(which==RLIMIT_DATA); return 0x1000; }
static struct sce_thread *osd_thread_get(struct thread *td, int slot) {
 assert(td->td_proc->locked && slot==sce_thread_slot); return td->record;
}
static void sce_thread_context_prepare(struct thread *td) { assert(!td->td_proc->locked); }
static int sce_thread_context_xi_enter_locked(struct thread *td, const struct xi_ctx *ctx) {
 assert(td->td_proc->locked && ctx); return 0;
}
static void sce_thread_context_xi_leave_locked(struct thread *td) { assert(td->td_proc->locked); }
static void sx_xlock(int *lock) { assert(!*lock); *lock=1; }
static void sx_xunlock(int *lock) { assert(*lock); *lock=0; }
static bool xi_lifecycle_gate(struct thread *td) { (void)td; return false; }
static struct xi_prepared *xi_thr_find(struct thread *td, struct sce_proc *sp, uint64_t tid, bool wait) {
 assert(sp->lock && td!=prepared.td && tid==prepared.td->td_tid && wait); return &prepared;
}
static uint64_t xi_thr_tid(struct thread *td) { (void)td; return prepared.td->td_tid; }
static int sce_xi_refused(struct thread *td, int error, uint32_t reason) {
 (void)td; assert(reason==XI_REFUSE_ESCAPE); return error;
}
static int priv_check(struct thread *td, int priv) { (void)td; assert(priv==PRIV_SCHED_SETPOLICY); return 0; }
static int suword(void *p, long value) { memcpy(p,&value,8); return 0; }
static int copyin(const void *p, void *out, size_t n) { memcpy(out,p,n); return 0; }
static int copyout(const void *p, void *out, size_t n) { memcpy(out,p,n); return 0; }
static void pri_to_rtp(struct thread *td, struct rtprio *rtp) { assert(td->td_proc->locked); *rtp=(struct rtprio){RTP_PRIO_NORMAL,0}; }
static int rtp_to_pri(struct rtprio *rtp, struct thread *td) { (void)rtp; assert(td->td_proc->locked); return 0; }
static int sce_thread_xi_signal_set_locked(struct thread *td, struct sce_xi_sigstate *ss) {
 assert(td->td_proc->locked && td==prepared.td && ss==prepared.signal); return 0;
}
static void signotify(struct thread *td) { assert(td->td_proc->locked); }
static void wakeup(void *p) { assert(p==&prepared && prepared.done); }
static void install(struct thread *td, void *arg, uint64_t ctx) {
 assert(td==prepared.td && arg==&prepared && !td->td_proc->locked);
 td->record->xi_ctx=ctx;
}
/* PRODUCTION */
int main(void) {
 struct sce_proc sp={0};
 struct vmspace vm={.vm_map={0,1ULL<<47}};
 struct proc p={.p_emuldata=&sp,.p_vmspace=&vm};
 struct trapframe tf={.tf_rip=0x1000,.tf_rsp=0x8000,.tf_rflags=0x202,
  .tf_elr=0x1000,.tf_x={0x8000},.args={0x8000}};
 struct sce_thread main_record={.xi_ctx=1},thread_record={0};
 struct thread main_td={&p,&tf,&main_record,1,0x1234,0xdead000},
               worker={&p,NULL,&thread_record,2,0,0xbeef000};
 /* Production exec has no PT_TLS initializer; even old start TLS is cleared. */
 sp.xi.start.xs_fsbase=0x9999;
 sce_xi_setregs(&main_td,0x1f80,0x37f);
 assert(sp.xi.start.xs_fsbase==0);
 struct xi_ctx live={.xc_fsbase=sp.xi.start.xs_fsbase,.xc_gsbase=0},result;
 uint64_t got=1; bool complete;
 assert(!sce_thread_xi_enter(&main_td,&live));
 assert(!sce_xi_sysarch_fsbase(&main_td,SCE_SYSARCH_GET_FSBASE,&got) && got==0);
 assert(sce_thread_xi_leave(&main_td,&result,&complete));
 _Alignas(16) uint64_t stack[8];
 struct xi_start start;
 struct sce_xi_sigstate signal;
 long child_tid=0,parent_tid=0;
 for(unsigned flags=0;flags<=4;flags+=4) {
  signal=(struct sce_xi_sigstate){0};
  prepared=(struct xi_prepared){.td=&worker,.ctx=&live,.user_start=&start,.signal=&signal};
  struct thr_param param={.start_func=(void *)0x1000,.arg=(void *)0x77,
   .stack_base=stack,.stack_size=sizeof(stack),.tls_base=(void *)0x4000,
   .child_tid=&child_tid,.parent_tid=&parent_tid,.flags=(int)flags};
  assert(!sce_xi_thr_adopt(&main_td,NULL,&param,install,&prepared));
  assert(prepared.done && !prepared.error && signal.ready && signal.dispatcher);
  assert(start.xs_fsbase==(uintptr_t)param.tls_base && start.xs_tid==worker.td_tid);
  assert(start.xs_rip==0x1000 && start.xs_rdi==0x77 && start.xs_rsp==(uintptr_t)&stack[7]);
  assert(child_tid==2 && parent_tid==2 && stack[7]==0);
  /* Runtime start_thread/publish are tested in Rust with this start input.
   * Feed their FS/GS image through the real kernel per-thread GET route. */
  live=(struct xi_ctx){.xc_fsbase=start.xs_fsbase,.xc_gsbase=0x6000};
  assert(!sce_thread_xi_enter(&worker,&live));
  assert(!sce_xi_sysarch_fsbase(&worker,SCE_SYSARCH_GET_FSBASE,&got) && got==0x4000);
  assert(sce_thread_xi_leave(&worker,&result,&complete) && !complete);
  assert(result.xc_fsbase==0x4000 && result.xc_gsbase==0x6000);
  uint64_t bases[]={0x5000,0};
  for(unsigned i=0;i<2;i++) {
   assert(!sce_thread_xi_enter(&worker,&live));
   assert(!sce_xi_sysarch_fsbase(&worker,SCE_SYSARCH_SET_FSBASE,&bases[i]));
   assert(!sce_xi_sysarch_fsbase(&worker,SCE_SYSARCH_GET_FSBASE,&got) && got==bases[i]);
   assert(sce_thread_xi_leave(&worker,&result,&complete)); live=result;
  }
  assert(main_td.host_tls==0xdead000 && worker.host_tls==0xbeef000);
 }
 return 0;
}
