/* Kernel/VM/notification services are doubles; transitions and adapters below
 * are production code. All numbers here describe authored host test objects. */
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <stdio.h>
#include <string.h>
#include <errno.h>
#include <setjmp.h>
#include "compat/sce/sce_xi.h"
#define RFPROC 0x10
#define RFMEM 0x20
#define RFFDG 4
#define RFCFDG 0x1000
#define ERESTART 85
#define EJUSTRETURN (-2)
#define SCE_HOST_AMD64 1
#define SYSINIT(...)
#include "compat/sce/sce_xi_signal_lifecycle.h"
#ifndef EPROTO
#define EPROTO 92
#endif
#ifndef __unused
#define __unused __attribute__((unused))
#endif
typedef uint64_t syscallarg_t;
#define KASSERT(c,msg) assert(c)
#define MALLOC_DECLARE(x)
#define SDT_PROBE_DEFINE5(...)
#define SDT_PROBE_DEFINE4(...)
static unsigned witness_reports;
static uint64_t witness_ids[2], witness_values[4];
#define SDT_PROBE5(a,b,c,d,e,f,g,h,i) do { \
 if (!strcmp(#d,"m3t3__runtime")) { \
  witness_reports++; witness_ids[0]=((uint64_t *)(uintptr_t)(i))[0]; \
  witness_ids[1]=((uint64_t *)(uintptr_t)(i))[1]; \
  witness_values[0]=(e); witness_values[1]=(f); witness_values[2]=(g); witness_values[3]=(h); \
 } else { (void)(e); (void)(f); (void)(g); (void)(h); (void)(i); } \
} while(0)
#define SDT_PROBE4(a,b,c,d,e,f,g,h) ((void)(e),(void)(f),(void)(g),(void)(h))
#define M_SCE_DYNLIB 0
#define M_WAITOK 1
#define M_ZERO 2
#define MA_OWNED 1
#define PWAIT 0
#define PCATCH 1
#define P_WEXIT 1
#define SIGILL 4
#define LOG_WARNING 4
#define log(level, message) ((void)(level), (void)(message))
#define PAGE_SIZE 4096ULL
#define VM_MAXUSER_ADDRESS UINT64_MAX
static int hz = 100;
struct thread;
struct sce_xi_sigstate {
 struct sce_xi_sigstate *next;
 struct xi_registration reg;
 struct thread *owner;
 unsigned count;
 struct sce_xi_signal_lifecycle lifecycle;
 uint64_t start_out, generation, token;
 bool raising;
 bool guest_signals, ready, dispatcher;
};
struct sx { bool held; };
struct sce_proc {
 struct sce_xi_proc xi;
 struct sx lock;
 uint64_t xi_image_epoch;
 struct sce_xi_lifecycle *xi_lifecycle;
 void *xi_prepared, *xi_child_pending;
 struct sce_xi_sigstate *xi_signals;
};
struct proc {
 struct sce_proc *p_emuldata;
 struct thread *threads;
	int p_numthreads, p_pid, p_mtx, p_flag;
 bool locked;
};
struct thread {
 struct proc *td_proc;
 struct thread *next;
 uint64_t td_tid, generation;
 struct { uint32_t code; uint64_t args[6]; } td_sa;
 uint64_t td_retval[2];
 struct sce_xi_sigstate *ss;
};
#define FOREACH_THREAD_IN_PROC(p,t) for ((t)=(p)->threads;(t)!=NULL;(t)=(t)->next)
#define FIRST_THREAD_IN_PROC(p) ((p)->threads)
#define PROC_LOCK_ASSERT(p,f) assert((p)->locked)
#define PROC_LOCK(p) do { assert(!(p)->locked); (p)->locked=true; } while (0)
#define PROC_UNLOCK(p) do { assert((p)->locked); (p)->locked=false; } while (0)
static void sx_xlock(struct sx *s) { assert(!s->held); s->held=true; }
static void sx_xunlock(struct sx *s) { assert(s->held); s->held=false; }
static void *kalloc(size_t n,int type,int flags) {
 (void)type; void *p=(flags & M_ZERO)?calloc(1,n):malloc(n); assert(p); return p;
}
static void kfree(void *p,int type) { (void)type; free(p); }
#define malloc kalloc
#define free kfree
static int copyins, copyouts, fail_out, fail_in;
static void (*copy_hook)(void);
static int copyin(const void *a,void *b,size_t n) {
 copyins++; if(fail_in) return EFAULT; memcpy(b,a,n); return 0;
}
static int copyout(const void *a,void *b,size_t n) {
 copyouts++; if(copy_hook) { void (*f)(void)=copy_hook;copy_hook=NULL;f(); }
 if(fail_out) return EFAULT; memcpy(b,a,n); return 0;
}
static uint64_t atomic_load_acq_64(uint64_t *p) {return *p;}
static bool atomic_cmpset_64(uint64_t *p,uint64_t old,uint64_t n) {
 if(*p!=old) return false; *p=n;return true;
}
static void panic(const char *s) __attribute__((noreturn));
static void panic(const char *s) {(void)s;abort();}
static void sigexit(struct thread *td, int sig) __attribute__((noreturn));
static void sigexit(struct thread *td, int sig) {(void)td;(void)sig;abort();}
static void wakeup(void *p) {(void)p;}
static int sleep_error;
static int msleep(void *p,void *m,int flags,const char *name,int ticks) {
 (void)p;(void)m;(void)flags;(void)name;(void)ticks;return sleep_error;
}
static uint64_t sce_thread_xi_epoch_locked(struct thread *td) {
 assert(td->td_proc->locked);return td->generation;
}
static struct sce_xi_sigstate *sce_thread_xi_signal_locked(struct thread *td) {
 assert(td->td_proc->locked);return td->ss;
}
static int sce_thread_xi_signal_set_locked(struct thread *td,struct sce_xi_sigstate *ss) {
 assert(td->td_proc->locked);td->ss=ss;td->generation=ss->generation;return 0;
}
static bool gated_notification, transport_drained=true, local_ack_drained=true;
static int admission_error, notifications, releases;
static int admit(struct thread *td, uint64_t epoch) {
 assert(epoch);
 assert(td->td_proc->locked);
 if(admission_error) return admission_error;
 gated_notification=true;return 0;
}
static bool drained(struct proc *p) {assert(p->locked);return transport_drained;}
static int member_ack(struct thread *td,uint64_t e) {assert(td->td_proc->locked && e);return local_ack_drained ? 0 : EBUSY;}
static int freeze(struct proc *p,uint64_t e) {assert(p->locked && e);notifications++;return transport_drained ? 0 : EBUSY;}
static int release(struct proc *p,uint64_t e) {assert(p->locked && e);gated_notification=false;releases++;return 0;}
static void signotify(struct thread *td) {assert(td->td_proc->locked);}
static bool sce_thread_xi_active_call_locked(struct thread *td) {assert(td->td_proc->locked);return td->td_tid==2 || td->td_sa.code==59;}
struct sce_xi_lifecycle_ops {
 int (*admit)(struct thread *,uint64_t);
 int (*ack)(struct thread *,uint64_t);
 bool (*drained)(struct proc *);
 int (*freeze)(struct proc *,uint64_t);
 int (*release)(struct proc *,uint64_t);
};
static const struct sce_xi_lifecycle_ops ops={admit,member_ack,drained,freeze,release};
#include "compat/sce/sce_xi_signal_lifecycle.h"
#include "compat/sce/sce_xi_exec.h"
const struct sce_xi_exec_lifecycle_ops *sce_xi_exec_lifecycle_ops;
struct sce_xi_signal_lifecycle *sce_xi_host_lifecycle(struct sce_xi_sigstate *s) {return &s->lifecycle;}
static bool sce_xi_translated(struct proc *p) {return p->p_emuldata->xi.translated;}
void sce_thread_context_lifecycle_kick_locked(struct thread *td) {assert(td->td_proc->locked);}
static struct xi_ctx publication, completion;
static int published, entries, leaves;
static int sce_xi_snapshot(struct thread *td,struct xi_ctx *c,uint32_t kind) {
 assert(!td->td_proc->locked && kind==XI_STATE_SYSCALL);*c=publication;return 0;
}
static int sce_xi_publish(struct thread *td,const struct xi_ctx *c,uint32_t ret) {
 assert(!td->td_proc->locked && ret==c->xc_ret);completion=*c;published++;return 0;
}
static void sce_thread_context_prepare(struct thread *td) {assert(!td->td_proc->locked);}
static int sce_thread_context_xi_enter_locked(struct thread *td,const struct xi_ctx *c) {
 assert(td->td_proc->locked && c->xc_rip);entries++;return 0;
}
static void sce_thread_context_xi_leave_locked(struct thread *td) {assert(td->td_proc->locked);leaves++;}
static struct sce_xi_sigstate child_signal;
static int reserve_error;
int sce_xi_signal_reserve_child(struct thread *td,uint64_t descriptor,uint64_t start,
 bool guest_signals, struct sce_xi_sigstate **out) {
 assert(!td->td_proc->locked);(void)descriptor;(void)start;
 if(reserve_error) return reserve_error;
 child_signal=(struct sce_xi_sigstate){.generation=999,.reg.xr_ctx=0x900000,
 .reg.xr_slot=0xa00000,.reg.xr_host_stack_lo=0xb00000};
 child_signal.guest_signals=guest_signals;
 td->td_proc->p_emuldata->xi_signals=&child_signal;*out=&child_signal;return 0;
}
static void sce_xi_signal_release_locked(struct sce_xi_sigstate *s) {(void)s;}
static jmp_buf fatal_return;
static const char *fatal_reason;
static void sce_xi_signal_fatal(struct thread *td,const char *reason) __attribute__((noreturn));
static void sce_xi_signal_fatal(struct thread *td,const char *reason) {
 assert(td->td_proc->locked);td->td_proc->locked=false;fatal_reason=reason;longjmp(fatal_return,1);
}
static int sce_xi_refused(struct thread *td,int error,uint32_t reason) {
 (void)td;assert(reason==XI_REFUSE_NATIVE_PROC);return error;
}
static bool sce_unsupported(struct thread *td,const char *what,const char *fmt,...) {
 (void)td;(void)fmt;assert(!strcmp(what,"XI_LIFECYCLE_SHARED_VM"));return true;
}
static bool xi_lifecycle_gate(struct thread *td);
static int sys_thr_new(struct thread *td,void *args) {(void)td;(void)args;return 0;}
static int sce_xi_fork_copy(struct thread *td,int flags);
/* PRODUCTION */
static bool xi_lifecycle_gate(struct thread *td) {
 PROC_LOCK(td->td_proc);bool b=sce_xi_lifecycle_gated_locked(td->td_proc);PROC_UNLOCK(td->td_proc);return b;
}
static struct sce_proc sp,child_sp;
static struct proc proc={.p_emuldata=&sp,.p_numthreads=2,.p_pid=40};
static struct proc child={.p_emuldata=&child_sp,.p_numthreads=1,.p_pid=41};
static struct thread peer={.td_proc=&proc,.td_tid=2,.generation=102};
static struct thread caller={.td_proc=&proc,.td_tid=1,.generation=101,.next=&peer};
static struct thread survivor={.td_proc=&child,.td_tid=3};
static struct sce_xi_sigstate caller_signal={.generation=101,.guest_signals=true,.ready=true};
static int native_error,native_calls;
static int sce_xi_fork_copy(struct thread *td,int flags) {
 assert(td==&caller && (flags==0x14 || flags==0x1010) && !proc.locked);
 native_calls++;
 if(native_error) return native_error;
 sce_xi_lifecycle_fork(td,&child,&child_sp);
 caller.td_retval[0]=child.p_pid;caller.td_retval[1]=0;return 0;
}
static struct xi_lifecycle blank(void) {
 return (struct xi_lifecycle){.xl_size=sizeof(struct xi_lifecycle),.xl_version=XI_VERSION};
}
static int ctl(struct thread *td,uint32_t op,struct xi_lifecycle *q) {
 td->td_sa.code=op;uint64_t a[]={XI_VERSION,(uintptr_t)q,sizeof(*q)};
 return xi_lifecycle_ctl(td,a);
}
static struct xi_lifecycle discover(struct thread *td) {
 struct xi_lifecycle q=blank();assert(!ctl(td,XI_CTL_LIFECYCLE_QUIESCE,&q));return q;
}
static struct xi_lifecycle request(struct xi_lifecycle v) {
 struct xi_lifecycle q=blank();q.xl_image_epoch=v.xl_image_epoch;
 q.xl_lifecycle_epoch=v.xl_lifecycle_epoch;q.xl_coordinator_tid=v.xl_coordinator_tid;
 q.xl_coordinator_generation=v.xl_coordinator_generation;q.xl_phase=v.xl_phase;return q;
}
static void reset(void) {
 assert(!proc.locked && !child.locked);
 sce_xi_lifecycle_proc_exit(&proc);sce_xi_lifecycle_proc_exit(&child);
 sp=(struct sce_proc){.xi.translated=true,.xi.registered=true,.xi_signals=&caller_signal};
 sp.xi_image_epoch=xi_lc_image();
 child_sp=(struct sce_proc){0};proc.threads=&caller;child.threads=&survivor;
 caller.ss=&caller_signal;caller.generation=101;peer.generation=102;
 peer.next=NULL;native_calls=native_error=reserve_error=admission_error=0;
 fail_out=fail_in=0;copy_hook=NULL;transport_drained=true;local_ack_drained=true;gated_notification=false;
 publication=(struct xi_ctx){.xc_rip=0x1002,.xc_rflags=0x202,.xc_flags=XI_CTX_FP,.xc_state_kind=XI_STATE_SYSCALL};
 publication.xc_gpr[0]=2;publication.xc_gpr[11]=publication.xc_rflags;
 xi_lc_install(NULL);assert(sce_xi_exec_lifecycle_ops==&xi_lc_exec_ops);
 sce_xi_lifecycle_ops=&ops;
}
static struct xi_lifecycle begin(void) {
 struct xi_lifecycle v=discover(&caller),q=blank();q.xl_kind=XI_LIFECYCLE_KIND_FORK;
 q.xl_guest_number=2;q.xl_image_epoch=v.xl_image_epoch;
 assert(!ctl(&caller,XI_CTL_LIFECYCLE_BEGIN,&q));assert(q.xl_phase==LC_PHASE(QUIESCING));return q;
}
static void ack(struct thread *td,uint32_t state) {
 struct xi_lifecycle q=request(discover(td));q.xl_command=XI_LIFECYCLE_QUIESCE_ACK;
 q.xl_participant_tid=td->td_tid;q.xl_participant_generation=td->generation;
 q.xl_participant_state=state;q.xl_continuation_id=1000+td->td_tid;
 q.xl_flags=LC_F(SAVED)|LC_F(ENGINE_INDEPENDENT)|LC_F(TOKENS_DRAINED);
 assert(!ctl(td,XI_CTL_LIFECYCLE_QUIESCE,&q));
}
static void rebound(struct thread *td) {
 struct xi_lifecycle q=request(discover(td));q.xl_command=XI_LIFECYCLE_QUIESCE_REBOUND;
 q.xl_participant_tid=td->td_tid;q.xl_participant_generation=td->generation;
 q.xl_participant_state=LC_PART(REBOUND);q.xl_continuation_id=1000+td->td_tid;
 q.xl_flags=LC_F(REBUILT)|LC_F(ENGINE_INDEPENDENT);
 assert(!ctl(td,XI_CTL_LIFECYCLE_QUIESCE,&q));
}
static void arm(void) {
 struct xi_lifecycle q=request(discover(&caller));q.xl_flags=15;
 assert(!ctl(&caller,XI_CTL_LIFECYCLE_ARM,&q));assert(q.xl_phase==LC_PHASE(ARMED));
}
static void finish(struct thread *td,bool rollback) {
 struct xi_lifecycle q=request(discover(td));q.xl_flags=20;q.xl_command=rollback;
 if(td==&survivor) {q.xl_registration_ptr=0x800000;q.xl_participant_tid=td->td_tid;q.xl_participant_generation=q.xl_coordinator_generation;}
 assert(!ctl(td,XI_CTL_LIFECYCLE_FINISH,&q));assert(q.xl_phase==LC_PHASE(RELEASED));
}
static void detach_peer(void) {PROC_LOCK(&proc);sce_xi_lifecycle_detach_locked(&peer);peer.generation=0;PROC_UNLOCK(&proc);}
static void test_copy(void) {
 reset();begin();ack(&caller,LC_PART(SAVED));ack(&peer,LC_PART(ACTIVE_CALL));arm();
 assert(!xi_lifecycle_native_fork(&caller,NULL));assert(native_calls==1);
 assert(xi_lifecycle_native_fork(&caller,NULL)!=0 && native_calls==1);
 assert(child_sp.xi.translated && !child_sp.xi.registered && !child_sp.xi_signals);
 struct xi_lifecycle child_v=discover(&survivor);
 assert(child_v.xl_phase==LC_PHASE(CHILD_BOOTSTRAP) && child_v.xl_child_pid==41);
 assert(child_v.xl_image_epoch!=sp.xi_image_epoch && child_v.xl_coordinator_generation!=101);
 /* Child can die before parent reconstruction; parent owns the real PID. */
 sce_xi_lifecycle_proc_exit(&child);
 rebound(&caller);rebound(&peer);finish(&caller,false);
 assert(completion.xc_gpr[0]==41 && completion.xc_gpr[2]==0 && !(completion.xc_rflags&1));
 assert(discover(&caller).xl_child_pid==41);
 struct xi_lifecycle q=request(discover(&caller));q.xl_flags=20;
 assert(ctl(&caller,XI_CTL_LIFECYCLE_FINISH,&q)==EALREADY);
 reset();begin();ack(&caller,LC_PART(SAVED));ack(&peer,LC_PART(SAVED));arm();
 assert(!xi_lifecycle_native_fork(&caller,NULL));
 finish(&survivor,false);
 assert(child_sp.xi.registered && survivor.ss->guest_signals);
 assert(completion.xc_gpr[0]==0 && completion.xc_gpr[2]==1 && !(completion.xc_rflags&1));
 assert(completion.xc_rip==publication.xc_rip);
}
static void test_errors(void) {
 reset();struct xi_lifecycle q=blank();uint64_t bad[]={4,1,sizeof(q)};
 int n=copyins;assert(xi_lifecycle_ctl(&caller,bad)==EINVAL && copyins==n);
 sce_xi_lifecycle_ops=NULL;q=discover(&caller);q=blank();q.xl_kind=1;q.xl_guest_number=2;q.xl_image_epoch=sp.xi_image_epoch;
 assert(ctl(&caller,XI_CTL_LIFECYCLE_BEGIN,&q)==ENOSYS);
 sce_xi_lifecycle_ops=&ops;fail_out=1;assert(ctl(&caller,XI_CTL_LIFECYCLE_BEGIN,&q)==EFAULT);
 fail_out=0;assert(!sp.xi_lifecycle && !gated_notification);
 admission_error=EAGAIN;int before=published;assert(!ctl(&caller,XI_CTL_LIFECYCLE_BEGIN,&q));
 assert(published==before+1 && completion.xc_ret==(XI_RET_CONTEXT|XI_RET_RESTART) && !sp.xi_lifecycle);
 admission_error=0;q=begin();struct xi_lifecycle v=q;
 q=request(v);q.xl_flags=15;assert(ctl(&caller,XI_CTL_LIFECYCLE_ARM,&q)==EPROTO);
 q=request(v);q.xl_coordinator_generation++;assert(ctl(&caller,XI_CTL_LIFECYCLE_ARM,&q)==ESTALE);
 q=request(v);q.xl_reserved[3]=1;assert(ctl(&caller,XI_CTL_LIFECYCLE_ABORT,&q)==EINVAL);
 q=request(v);q.xl_command=1;q.xl_participant_tid=peer.td_tid;q.xl_participant_generation=peer.generation;
 q.xl_participant_state=LC_PART(SAVED);q.xl_continuation_id=8;q.xl_flags=3;
 assert(ctl(&caller,XI_CTL_LIFECYCLE_QUIESCE,&q)==EPROTO); /* forged peer save */
 ack(&caller,LC_PART(SAVED));q=request(discover(&caller));q.xl_flags=0;q.xl_status=1;
 fail_out=1;assert(ctl(&caller,XI_CTL_LIFECYCLE_ABORT,&q)==EFAULT);fail_out=0;
 assert(sp.xi_lifecycle->spent && xi_lifecycle_gate(&caller));
 q=request(discover(&caller));q.xl_flags=20;q.xl_command=1;
 assert(ctl(&caller,XI_CTL_LIFECYCLE_FINISH,&q)==EPROTO);
 rebound(&caller);rebound(&peer);finish(&caller,true);
 assert(completion.xc_gpr[0]==ENOMEM && (completion.xc_rflags&1));

}
static void test_faults_and_native_errors(void) {
 for(int which=0;which<3;which++) {
  reset();begin();ack(&caller,LC_PART(SAVED));ack(&peer,LC_PART(SAVED));
  struct xi_lifecycle q=request(discover(&caller));q.xl_flags=15;
  fail_out=1;assert(ctl(&caller,XI_CTL_LIFECYCLE_ARM,&q)==EFAULT);fail_out=0;
  assert(sp.xi_lifecycle->value.xl_phase==LC_PHASE(FROZEN) && !sp.xi_lifecycle->spent);
  arm();native_error=which==0?ERESTART:which==1?EBUSY:ENOMEM;
  assert(xi_lifecycle_native_fork(&caller,NULL)==(which==0?EINTR:native_error));
  assert(native_calls==1 && !sp.xi_lifecycle->committed);
  rebound(&caller);rebound(&peer);finish(&caller,false);
  if(which==0) assert(completion.xc_rip==publication.xc_rip-2 && completion.xc_gpr[0]==2);
  else assert(completion.xc_gpr[0]==(uint64_t)native_error && (completion.xc_rflags&1));
 }
 reset();begin();ack(&caller,LC_PART(SAVED));
 struct xi_lifecycle q=request(discover(&peer));q.xl_command=1;
 q.xl_participant_tid=2;q.xl_participant_generation=102;q.xl_participant_state=LC_PART(SAVED);
 q.xl_continuation_id=1002;q.xl_flags=3;fail_out=1;
 assert(ctl(&peer,XI_CTL_LIFECYCLE_QUIESCE,&q)==EFAULT);fail_out=0;
 assert(sp.xi_lifecycle->value.xl_quiescent_count==1);
 ack(&peer,LC_PART(SAVED));arm();assert(!xi_lifecycle_native_fork(&caller,NULL));
 rebound(&caller);rebound(&peer);q=request(discover(&caller));q.xl_flags=20;
 fail_out=1;if(!setjmp(fatal_return)) {ctl(&caller,XI_CTL_LIFECYCLE_FINISH,&q);assert(0);}
 assert(!strcmp(fatal_reason,"XI_LIFECYCLE_COMPLETION"));fail_out=0;
 /* Terminal death frees userspace and process-owned kernel transaction. */
 reset();begin();ack(&caller,LC_PART(SAVED));
 transport_drained=false;ack(&peer,LC_PART(SAVED));
 assert(discover(&caller).xl_phase==LC_PHASE(QUIESCING));
 transport_drained=true;PROC_LOCK(&proc);sce_xi_lifecycle_progress_locked(&proc);PROC_UNLOCK(&proc);
 assert(discover(&caller).xl_phase==LC_PHASE(FROZEN));
 q=request(discover(&caller));q.xl_flags=15;copy_hook=detach_peer;
 assert(ctl(&caller,XI_CTL_LIFECYCLE_ARM,&q)==ESTALE);
 assert(sp.xi_lifecycle->value.xl_phase==LC_PHASE(FROZEN));
}
static void token_during_output(void) {transport_drained=false;local_ack_drained=false;}
static void test_protocol_matrix(void) {
 for(uint32_t phase=0;phase<=LC_PHASE(CHILD_BOOTSTRAP);phase++) {
  reset();begin();struct sce_xi_lifecycle *lc=sp.xi_lifecycle;
  lc->value.xl_phase=phase;
  struct xi_lifecycle q=request(lc->value);q.xl_flags=15;
  /* No phase may ARM without the complete accepted member set. */
  assert(ctl(&caller,XI_CTL_LIFECYCLE_ARM,&q)!=0);
  assert(lc->value.xl_phase==phase && !lc->spent);
 }
 reset();struct xi_lifecycle v=discover(&caller),q=blank();
 q.xl_image_epoch=v.xl_image_epoch;q.xl_kind=1;q.xl_guest_number=2;
 sp.xi_prepared=(void *)1;assert(ctl(&caller,XI_CTL_LIFECYCLE_BEGIN,&q)==EBUSY);
 sp.xi_prepared=NULL;admission_error=EBUSY;
 assert(ctl(&caller,XI_CTL_LIFECYCLE_BEGIN,&q)==EBUSY && !sp.xi_lifecycle);
 for(unsigned i=0;i<4;i++) {
  reset();v=discover(&caller);q=blank();q.xl_image_epoch=v.xl_image_epoch;
  q.xl_kind=2;q.xl_guest_number=251;
  q.xl_guest_args[0]=i==0?0x14:i==1?0x1010:i==2?(RFPROC|RFMEM):0;
  publication.xc_gpr[0]=251;publication.xc_gpr[7]=q.xl_guest_args[0];
  assert(!ctl(&caller,XI_CTL_LIFECYCLE_BEGIN,&q));
  if(i<2) assert(sp.xi_lifecycle && sp.xi_lifecycle->fork_flags==(int)q.xl_guest_args[0]);
  else assert(!sp.xi_lifecycle && q.xl_outcome==LC_OUT(GUEST_FAILED) &&
   completion.xc_gpr[0]==(uint64_t)(i==2?ENOSYS:EINVAL));
 }
 reset();begin();ack(&caller,LC_PART(SAVED));
 q=request(discover(&peer));q.xl_command=1;q.xl_flags=3;
 q.xl_participant_tid=2;q.xl_participant_generation=102;
 q.xl_participant_state=LC_PART(SAVED);q.xl_continuation_id=1002;
 copy_hook=token_during_output;
 assert(ctl(&peer,XI_CTL_LIFECYCLE_QUIESCE,&q)==EBUSY);
 assert(sp.xi_lifecycle->value.xl_quiescent_count==1 && !sp.xi_lifecycle->transport_frozen);
 transport_drained=true;local_ack_drained=true;ack(&peer,LC_PART(SAVED));
 assert(sp.xi_lifecycle->transport_frozen);
 q=request(discover(&peer));q.xl_command=2;sleep_error=ERESTART;
 assert(ctl(&peer,XI_CTL_LIFECYCLE_QUIESCE,&q)==EINTR);
 sleep_error=0;
}
static void test_terminal_exec_wiring(void) {
 int errors[]={ENOENT,ENOEXEC,EFAULT,ERESTART};
 for(unsigned i=0;i<sizeof(errors)/sizeof(errors[0]);i++) {
  reset();publication.xc_gpr[0]=59;
  struct xi_lifecycle q=blank();q.xl_kind=XI_LIFECYCLE_KIND_EXEC;
  q.xl_guest_number=59;q.xl_image_epoch=sp.xi_image_epoch;
  assert(!ctl(&caller,XI_CTL_LIFECYCLE_BEGIN,&q));
  assert(q.xl_phase==LC_PHASE(PREPARING) && !q.xl_participant_count && gated_notification);
  q=request(q);q.xl_flags=XI_LIFECYCLE_F_EXEC_TERMINAL;
  fail_out=1;assert(ctl(&caller,XI_CTL_LIFECYCLE_ARM,&q)==EFAULT);fail_out=0;
  assert(discover(&caller).xl_phase==LC_PHASE(PREPARING));
  assert(!ctl(&caller,XI_CTL_LIFECYCLE_ARM,&q));
  // A terminal intent must never authorize the copying native fork route.
  assert(xi_lifecycle_native_fork(&caller,NULL)!=0 && !native_calls);
  caller.td_sa.code=59;memset(caller.td_sa.args,0,sizeof(caller.td_sa.args));
  caller.td_sa.args[0]=1;
  assert(sce_xi_exec_lifecycle_ops->enter(&caller)==EPROTO);
  caller.td_sa.args[0]=0;
  assert(!sce_xi_exec_lifecycle_ops->enter(&caller));
  assert(sce_xi_exec_lifecycle_ops->enter(&caller)!=0);
  assert(discover(&caller).xl_phase==LC_PHASE(EXECUTING));
  int before=published;
  // Model E's authoritative retval publication BEFORE the failed callback.
  sce_signal_xi_complete(&publication,errors[i],0,0,ERESTART);
  sce_xi_publish(&caller,&publication,publication.xc_ret);
  sce_xi_exec_lifecycle_ops->failed(&caller,errors[i]);
  assert(published==before+1 && !gated_notification);
  assert(discover(&caller).xl_phase==LC_PHASE(RELEASED));
  assert(discover(&caller).xl_native_error==errors[i]);
  caller.td_sa.code=0;
 }
 // Pre-consume abort retains the engine and needs only explicit ROLLBACK.
 reset();publication.xc_gpr[0]=59;
 struct xi_lifecycle q=blank();q.xl_kind=3;q.xl_guest_number=59;q.xl_image_epoch=sp.xi_image_epoch;
 assert(!ctl(&caller,XI_CTL_LIFECYCLE_BEGIN,&q));
 q=request(q);q.xl_status=1;assert(!ctl(&caller,XI_CTL_LIFECYCLE_ABORT,&q));
 assert(gated_notification);finish(&caller,true);assert(!gated_notification);
 // Terminal replacement detaches the intent without any userspace FINISH.
 reset();publication.xc_gpr[0]=59;
 q=blank();q.xl_kind=3;q.xl_guest_number=59;q.xl_image_epoch=sp.xi_image_epoch;
 assert(!ctl(&caller,XI_CTL_LIFECYCLE_BEGIN,&q));
 sce_xi_exec_lifecycle_ops->revoke(&proc);assert(!sp.xi_lifecycle);
}
static void test_signal_adapter_wiring(void) {
 reset();
 struct sce_xi_sigstate peer_signal={.generation=102,.ready=true,.owner=&peer};
 caller_signal=(struct sce_xi_sigstate){.generation=101,.ready=true,.owner=&caller,
 .guest_signals=true,.next=&peer_signal};
 caller.ss=&caller_signal;peer.ss=&peer_signal;
 xi_lc_install(NULL);
 struct xi_lifecycle q=begin();uint64_t epoch=q.xl_lifecycle_epoch;
 assert(caller_signal.lifecycle.epoch==epoch && peer_signal.lifecycle.epoch==epoch);
 ack(&caller,LC_PART(SAVED));assert(caller_signal.lifecycle.serviced_epoch==epoch);
 peer_signal.token=91;
 q=request(discover(&peer));q.xl_command=1;q.xl_participant_tid=2;q.xl_participant_generation=102;
 q.xl_participant_state=LC_PART(SAVED);q.xl_continuation_id=1002;q.xl_flags=7;
 assert(ctl(&peer,XI_CTL_LIFECYCLE_QUIESCE,&q)==EBUSY);
 assert(discover(&caller).xl_phase==LC_PHASE(QUIESCING));
 peer_signal.token=0;ack(&peer,LC_PART(SAVED));
 assert(discover(&caller).xl_phase==LC_PHASE(FROZEN));
 assert(caller_signal.lifecycle.frozen && peer_signal.lifecycle.frozen);
 arm();assert(!xi_lifecycle_native_fork(&caller,NULL));
 rebound(&caller);rebound(&peer);finish(&caller,false);
 assert(!caller_signal.lifecycle.epoch && !peer_signal.lifecycle.epoch);
 assert(!caller_signal.lifecycle.frozen && !peer_signal.lifecycle.frozen);
 finish(&survivor,false);assert(survivor.ss->guest_signals);
 // EXEC admits while a sibling owns a token, without freezing that transport.
 publication.xc_gpr[0]=59;
 peer_signal.token=91;
 q=blank();q.xl_kind=3;q.xl_guest_number=59;q.xl_image_epoch=sp.xi_image_epoch;
 assert(!ctl(&caller,XI_CTL_LIFECYCLE_BEGIN,&q));
 q=request(q);q.xl_flags=XI_LIFECYCLE_F_EXEC_TERMINAL;
 assert(!ctl(&caller,XI_CTL_LIFECYCLE_ARM,&q));
 caller.td_sa.code=59;
 assert(!sce_xi_exec_lifecycle_ops->enter(&caller));
 sce_signal_xi_complete(&publication,ENOENT,0,0,ERESTART);
 sce_xi_publish(&caller,&publication,publication.xc_ret);
 sce_xi_exec_lifecycle_ops->failed(&caller,ENOENT);
 assert(!caller_signal.lifecycle.epoch && !peer_signal.lifecycle.epoch && peer_signal.token==91);
 caller.td_sa.code=0;caller_signal.next=NULL;peer.ss=NULL;
 // Reset before the stack-owned peer reservation leaves scope.
 sp.xi_signals=&caller_signal;reset();
}
static void test_flags(void) {
 int flags;
 for(uint32_t f=0;f<0x2000;f++) {
  int e=xi_lc_fork_flags(2,f,&flags);
  if(!e) assert(f==0x14 || f==0x1010);
  if(f==0x14 || f==0x1010) assert(!e && flags==(int)f);
 }
 assert(xi_lc_fork_flags(2,RFPROC|RFMEM,&flags)==ENOSYS);
 assert(xi_lc_fork_flags(2,RFPROC|RFMEM|RFFDG|RFCFDG,&flags)==EINVAL);
 assert(xi_lc_fork_flags(2,UINT64_MAX,&flags)==EINVAL);
}
static void test_witness_bridge(void) {
 reset();
 syscallarg_t args[]={XI_REPORT_M3T3_BASE+19,1,0,0};
 assert(xi_m3t3_report(&caller,args)==EINVAL && !witness_reports);
 sp.xi.start.xs_flags=XI_START_M3_WITNESS;
 assert(!xi_m3t3_report(&caller,args) && witness_reports==1);
 assert(witness_values[0]==19 && witness_values[1]==1 && !witness_ids[1]);
 args[0]=XI_REPORT_M3T3_BASE+13;
 assert(!xi_m3t3_report(&caller,args) && witness_reports==1); /* no lifecycle */
 args[0]=XI_REPORT_M3T3_LAST+1;
 assert(xi_m3t3_report(&caller,args)==EINVAL && witness_reports==1);
 /* Post-FINISH observations retain the current epoch but never create one.
  * The old disposal reports remain suppressed once the transaction releases. */
 args[0]=XI_REPORT_M3T3_BASE+25;
 assert(!xi_m3t3_report(&caller,args) && witness_reports==1);
 begin();
 args[0]=XI_REPORT_M3T3_BASE+24;
 assert(!xi_m3t3_report(&caller,args) && witness_reports==2);
 sp.xi_lifecycle->value.xl_phase=LC_PHASE(RELEASED);
 for(unsigned stage=4;stage<=5;stage++) {
  args[0]=XI_REPORT_M3T3_BASE+stage;
  assert(!xi_m3t3_report(&caller,args) && witness_reports==stage-1);
 }
 args[0]=XI_REPORT_M3T3_BASE+25;
 assert(!xi_m3t3_report(&caller,args) && witness_reports==5);
 assert(witness_values[0]==25 && witness_ids[1]>0);
 args[0]=XI_REPORT_M3T3_BASE+13;
 assert(!xi_m3t3_report(&caller,args) && witness_reports==5);
 reset();
}
int main(void) {
 test_witness_bridge();
 test_copy();test_errors();test_faults_and_native_errors();test_protocol_matrix();test_terminal_exec_wiring();test_signal_adapter_wiring();test_flags();reset();
 assert(copyouts>0 && notifications>0 && releases>0 && entries>0 && leaves>0);
 sce_xi_lifecycle_proc_exit(&proc);sce_xi_lifecycle_proc_exit(&child);
 puts("xi lifecycle: production admission ticket bootstrap abort faults and results PASS");
}
