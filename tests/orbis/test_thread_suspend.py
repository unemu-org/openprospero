"""Compile the actual adapter under ASan/UBSan; VM tests exercise real ASTs.

Retail error assertions follow tests/experiments/t2_thread_suspend.expected.
The small deterministic sleep shim controls acknowledgement, interruption,
exit, and TID/state replacement. It does not claim to emulate the scheduler.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

import build
import run
from test_xi_skeleton import amd64_md

REPO = Path(__file__).resolve().parents[2]
SHIM = r'''
#define SCE_HOST_AMD64 1
#include <assert.h>
#include <errno.h>
#include <limits.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#include <sys/queue.h>
#include "compat/sce/sce_xi.h"
#include "compat/sce/sce_thread_context.h"
#define SCE_SIGNAL_XI_ADAPTER 1
#include "compat/sce/sce_signal_context.h"
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define MALLOC_DEFINE(a,b,c)
#define SDT_PROVIDER_DECLARE(a)
#define SDT_PROBE_DEFINE3(...)
#define SDT_PROBE_DEFINE4(...)
#define SDT_PROBE_DEFINE5(...)
#define SDT_PROBE3(p,m,f,n,a,b,c) ((void)(a),(void)(b),(void)(c))
#define SDT_PROBE4(p,m,f,n,a,b,c,d) ((void)(a),(void)(b),(void)(c),(void)(d))
#define SDT_PROBE5(p,m,f,n,a,b,c,d,e) ((void)(a),(void)(b),(void)(c),(void)(d),(void)(e))
typedef long lwpid_t;
#define SYSINIT(a,b,c,d,e)
#define SYSUNINIT(a,b,c,d,e)
#define SI_SUB_EXEC 0
#define SI_ORDER_FIRST 0
#define M_WAITOK 0
#define M_ZERO 0
#define PWAIT 0
#define PCATCH 1
#define P_WEXIT 1
#define P2_WEXIT 2
#define P_ASYNC_EXIT 4
#define P_SINGLE_EXIT 8
#define MA_OWNED 1
#define TDA_MOD3 24
#define TDA_ASYNC_EXIT 25
#define ASTR_ASTF_REQUIRED 1
#define SMP 1
#define ERESTART 1000
#define MAX(a,b) ((a)>(b)?(a):(b))
static int hz=100, allocations, kicks, scheduled, aborted, wait_mode, waits;
static int native_stop, stop_checks, last_ast, native_captures, notifications;
static bool translated;
struct thread;
uint64_t sce_xi_signal_lifecycle_service_locked(struct thread *);
static uint32_t cpu_mxcsr_mask=0xffbf;
static uint64_t atomic_load_acq_64(volatile uint64_t *p) {return *p;}
static bool atomic_fcmpset_64(volatile uint64_t *p,uint64_t *old,uint64_t v) {
 if(*p!=*old){*old=*p;return false;}*p=v;return true;
}
#define KASSERT(expr,msg) assert(expr)
static int locked;
static void *allocate(size_t n) { allocations++;return calloc(1,n); }
static void release(void *p) { if(p) {allocations--;free(p);} }
#define malloc(n,t,f) allocate(n)
#define free(p,t) release(p)
struct trapframe { unsigned tf_trapno;uint64_t tf_addr,tf_err; };
struct host_mc {
 uint64_t mc_onstack,mc_rdi,mc_rsi,mc_rdx,mc_rcx,mc_r8,mc_r9,mc_rax,mc_rbx,mc_rbp;
 uint64_t mc_r10,mc_r11,mc_r12,mc_r13,mc_r14,mc_r15;
 uint16_t mc_fs,mc_gs,mc_es,mc_ds;
 uint64_t mc_rip,mc_cs,mc_rflags,mc_rsp,mc_ss,mc_fpformat,mc_ownedfp;
 unsigned char mc_fpstate[512];
};
#define mcontext_t struct host_mc
struct proc { int p_mtx,p_flag,p_flag2;void *p_sysent; };
struct thread {
 struct proc *td_proc;long td_tid;void *osd,*record;int pending,sleeping,td_errno;
 struct trapframe *td_frame;uint32_t td_sigmask[4];struct host_mc mc;
 long td_retval[2];
 struct {unsigned code;unsigned long args[6];} td_sa;
};
uint64_t sce_xi_signal_lifecycle_service_locked(struct thread *td) {
 (void)td;return 0;
}
static int vector;
static void *sce_exec_sysvec=&vector;
static struct proc process={.p_sysent=&vector};
static struct trapframe frame={7,0x12345000,2};
static struct thread caller={.td_proc=&process,.td_tid=1,.td_frame=&frame};
static struct thread target={.td_proc=&process,.td_tid=2,.td_frame=&frame};
static struct thread other={.td_proc=&process,.td_tid=3,.td_frame=&frame};
static struct thread *threads[]={&caller,&target,NULL};
#define FOREACH_THREAD_IN_PROC(p,t) \
 for(int ti=((void)(p),0);ti<3 && ((t)=threads[ti])!=NULL;ti++)
#define PROC_LOCK(p) do {assert(!locked);locked=1;} while(0)
#define PROC_UNLOCK(p) do {assert(locked);locked=0;} while(0)
#define PROC_LOCK_ASSERT(p,f) assert(locked)
#define PROC_LOCKED(p) (locked)
#define thread_lock(td) ((void)(td))
#define thread_unlock(td) ((void)(td))
#define TD_IS_INHIBITED(td) ((td)->sleeping)
#define TD_IS_RUNNING(td) (!(td)->sleeping)
static void (*destructor)(void *);
static unsigned osd_thread_register(void (*f)(void *)) {destructor=f;return 1;}
static void *osd_thread_get(struct thread *td,unsigned slot) {assert(locked);return slot==1?td->osd:td->record;}
static void **osd_reserve(unsigned slot) {(void)slot;return calloc(1,sizeof(void *));}
static void osd_free_reserved(void **p) {(free)(p);}
static void osd_thread_set_reserved(struct thread *td,unsigned s,void **r,void *v) {
 (void)s;assert(!td->osd && locked);td->osd=v;(free)(r);
}
static void osd_thread_del(struct thread *td,unsigned slot) {
 (void)slot;if(td->osd){void *v=td->osd;td->osd=NULL;destructor(v);}
}
static void osd_thread_deregister(unsigned slot) {
 osd_thread_del(&caller,slot);osd_thread_del(&target,slot);osd_thread_del(&other,slot);
}
static void refcount_init(unsigned *r,unsigned n) {*r=n;}
static void refcount_acquire(unsigned *r) {assert(*r>0);++*r;}
static bool refcount_release(unsigned *r) {assert(*r>0);return --*r==0;}
static void ast_register(int n,int f,int d,void (*cb)(struct thread *,int)) {
 (void)n;(void)f;(void)d;(void)cb;
}
static void ast_deregister(int n) {(void)n;}
static void ast_sched(struct thread *td,int n) {last_ast=n;td->pending=1;scheduled++;}
static void ast_sched_locked(struct thread *td,int n) {ast_sched(td,n);}
static void ast_unsched_locked(struct thread *td,int n) {(void)n;td->pending=0;}
static void forward_signal(struct thread *td) {assert(td==&target);kicks++;}
static int get_mcontext(struct thread *td,struct host_mc *mc,int flags) {
 assert(!locked && flags==0 && !translated);native_captures++;*mc=td->mc;return 0;
}
static bool sce_xi_translated(struct proc *p) {(void)p;return translated;}
static void sce_xi_suspend_notify(struct thread *td) {(void)td;assert(!locked);notifications++;}
static struct xi_ctx publication;
static int copy_fault;
static void (*copy_hook)(void);
static int copyin(const void *p,void *to,size_t n) {
 assert(!locked && n==sizeof publication);
 if(copy_fault || p!=&publication)return EFAULT;
 memcpy(to,p,n);if(copy_hook)copy_hook();return 0;
}
void sce_thread_context_prepare(struct thread *);
int sce_thread_context_xi_enter_locked(struct thread *,const struct xi_ctx *);
void sce_thread_context_xi_leave_locked(struct thread *);
uint64_t sce_thread_context_pending_locked(struct thread *);
void sce_thread_context_exit(struct thread *);
/* XI OWNER DOUBLES */
static uint64_t sce_thread_xi_epoch_locked(struct thread *td) {(void)td;assert(locked);return 0;}
static bool sce_thread_xi_checkpoint_locked(struct thread *td,uint64_t *a,uint64_t *e) {
 (void)td;assert(locked);*a=*e=0;return false;
}
static bool sce_thread_xi_onstack_locked(struct thread *td,uint64_t rsp) {
 (void)td;(void)rsp;assert(locked);return false;
}
/* XI OWNER END */
static void wakeup(void *p) {(void)p;}
static void thread_suspend_check(int n) {assert(!n && locked);stop_checks++;}
static int thread_suspend_check_needed(void) {assert(locked);return native_stop;}
static int msleep(void *,int *,int,const char *,int);
static struct sce_thread_context output;
static int copyout(const void *p,void *to,size_t n) {
 assert(!locked);if(to!=&output)return EFAULT;
 assert(n==sizeof output);memcpy(to,p,n);return 0;
}
struct orbis_thr_suspend_ucontext_args {long tid;};
struct orbis_thr_resume_ucontext_args {long tid;};
struct orbis_thr_get_ucontext_args {long tid;void *context;};
enum { ACK,INTERRUPT,EXIT,REPLACE,CANCEL,NEW_REQUEST,TIMEOUT_ACK,AST_RESUME,AST_SIGNAL,AST_EXIT,WAIT_EXIT,DUPLICATE,ENTER_ACK,RETURN_ACK,NATIVE_EXIT };
'''
CASES = r'''
static int suspend(long);
static int msleep(void *p,int *m,int flags,const char *name,int ticks) {
 struct sce_suspend *st=p;
 assert(locked && m==&process.p_mtx && flags==PCATCH && ticks>0);
 waits++;locked=0;
 if(!strcmp(name,"sceuctx")) {
  assert(st->parked && st->in_ast && st->context.rip==target.mc.mc_rip);
  if(wait_mode==AST_SIGNAL) {locked=1;return EINTR;}
  if(wait_mode==AST_EXIT) {process.p_flag=P_ASYNC_EXIT;locked=1;return EINTR;}
  assert(wait_mode==AST_RESUME);
  locked=1;sce_suspend_cancel(LIST_FIRST(&st->incoming),ECANCELED);locked=0;
 } else {
  assert(!strcmp(name,"scesusp"));
  if(wait_mode==ENTER_ACK || wait_mode==RETURN_ACK) {
   if(wait_mode==ENTER_ACK) sce_thread_context_syscall_enter(&target);
   else {
    locked=1;st->in_syscall=true;st->entry.rip=target.mc.mc_rip;locked=0;
    sce_thread_context_syscall_leave(&target);
   }
   assert(st->ready);locked=1;return 0;
  }
  if(wait_mode==NATIVE_EXIT) {
   process.p_flag=P_SINGLE_EXIT;native_stop=1;locked=1;return 0;
  }
  if(wait_mode==DUPLICATE) {
   assert(suspend(2)==EINVAL);
   struct orbis_thr_suspend_ucontext_args a={2};
   assert(sys_orbis_thr_suspend_ucontext(&other,&a)==EINVAL);
   st->ready=true;st->parked=true;locked=1;return 0;
  }
  if(wait_mode==INTERRUPT) {locked=1;return EINTR;}
  if(wait_mode==WAIT_EXIT) {process.p_flag2=P2_WEXIT;locked=1;return 0;}
  if(wait_mode==EXIT || wait_mode==REPLACE) {
   locked=1;sce_thread_context_exit(&target);osd_thread_del(&target,1);locked=0;
   if(wait_mode==EXIT)threads[1]=NULL;
   else target.osd=sce_suspend_new();
  } else if(wait_mode==CANCEL || wait_mode==NEW_REQUEST) {
   locked=1;sce_suspend_cancel(LIST_FIRST(&st->incoming),ECANCELED);locked=0;
   if(wait_mode==NEW_REQUEST) {wait_mode=ACK;assert(!suspend(2));}
  } else if(wait_mode==TIMEOUT_ACK && waits==1) {locked=1;return EWOULDBLOCK;}
  else {assert(wait_mode==ACK || wait_mode==TIMEOUT_ACK);st->ready=true;st->parked=true;st->context.rip=target.mc.mc_rip;}
 }
 locked=1;return 0;
}
static int suspend(long tid) {
 struct orbis_thr_suspend_ucontext_args a={tid};return sys_orbis_thr_suspend_ucontext(&caller,&a);
}
static int resume(long tid) {
 struct orbis_thr_resume_ucontext_args a={tid};return sys_orbis_thr_resume_ucontext(&caller,&a);
}
static int get(long tid,void *p) {
 struct orbis_thr_get_ucontext_args a={tid,p};return sys_orbis_thr_get_ucontext(&caller,&a);
}
int main(int argc,char **argv) {
 assert(argc==2);sce_suspend_init(NULL);int which=atoi(argv[1]);
 target.mc.mc_rip=0x800012345;target.mc.mc_rsp=0x7fffffffe000;
 target.mc.mc_rbp=0x7fffffffe100;target.mc.mc_rax=0x101;target.mc.mc_r15=0x115;
 for(unsigned i=0;i<512;i++)target.mc.mc_fpstate[i]=(unsigned char)i;
 if(which==0) {
  assert(suspend(1)==EDEADLK && suspend(-1)==ESRCH && suspend(0)==ESRCH);
  assert(suspend(3)==ESRCH && resume(3)==ESRCH && get(3,&output)==ESRCH);
  assert(resume(2)==EINVAL && get(2,&output)==EINVAL && allocations==0);
  assert(!suspend(2));struct sce_suspend *st=target.osd;
  assert(st->suspended && st->refs==2 && st->parked && allocations==3);
  /* MEASURED retail cases 1-10: duplicate failure preserves the one stop. */
  assert(suspend(2)==EINVAL && st->suspended && st->refs==2 && waits==1 && allocations==3);
  assert(get(2,(void *)1)==EFAULT && st->suspended && st->parked);
  assert(!get(2,&output) && output.rip==target.mc.mc_rip);
  assert(!resume(2) && !st->suspended && !st->parked && resume(2)==EINVAL && st->refs==1);
 } else if(which==1) {
  wait_mode=INTERRUPT;assert(suspend(2)==EINTR);
  struct sce_suspend *st=target.osd;assert(!st->suspended && st->refs==1 && allocations==2);
  wait_mode=ACK;assert(!suspend(2) && st->suspended && st->refs==2);
 } else if(which==2 || which==3) {
  wait_mode=which==2?EXIT:REPLACE;assert(suspend(2)==ESRCH);
  assert(allocations==(which==2?1:2));
 } else if(which==4) {
  wait_mode=CANCEL;assert(suspend(2)==ECANCELED);
  wait_mode=NEW_REQUEST;assert(suspend(2)==ECANCELED);
  struct sce_suspend *st=target.osd;
  assert(st->suspended && st->parked && st->refs==2 && allocations==3);
 } else if(which==5) {
  /* Generic syscall sleepers: no wait whitelist, abort, retval mutation or
   * target acknowledgement. Include an unknown and a lock-inhibited wait. */
  unsigned codes[]={3,622,542,553,454,363,240,9999};
  for(unsigned i=0;i<sizeof codes/sizeof *codes;i++) {
   target.mc.mc_rax=codes[i];sce_thread_context_syscall_enter(&target);
   target.sleeping=i%2;int before=waits;
   assert(!suspend(2) && waits==before && !aborted && target.pending);
   struct sce_suspend *st=target.osd;
   assert(st->ready && !st->parked && st->in_syscall);
   assert(!get(2,&output) && output.rax==codes[i]);
   sce_thread_context_syscall_leave(&target);
   target.sleeping=0;target.mc.mc_rax=123;
   assert(!get(2,&output) && output.rax==codes[i]);
   /* Completed syscall parks on the existing entry snapshot. */
   wait_mode=AST_RESUME;sce_suspend_ast(&target,0);
   assert(!st->suspended && !st->ready && !st->in_syscall && !st->in_ast);
   assert(st->context.rax==codes[i]);
  }
 } else if(which==6 || which==7) {
  assert(!suspend(2));target.td_sigmask[0]=0x123;
  ((struct sce_suspend *)target.osd)->ready=false;
  wait_mode=which==6?AST_RESUME:AST_SIGNAL;
  sce_suspend_ast(&target,0);struct sce_suspend *st=target.osd;
  assert(!st->parked && !st->in_ast && stop_checks>0);
  assert(st->context.rip==target.mc.mc_rip && st->context.rsp==target.mc.mc_rsp);
  assert(st->context.rbp==target.mc.mc_rbp && st->context.rax==0x101 && st->context.r15==0x115);
  assert(!st->context.trapno && !st->context.addr && !st->context.err);
  assert(st->context.sigmask[0]==0x123 && st->context.len==0x480);
  assert(!memcmp(st->context.fpstate,target.mc.mc_fpstate,512));
  for(unsigned i=0;i<sizeof st->context.tail;i++)assert(!st->context.tail[i]);
  assert(st->suspended==(which==7));
 } else if(which==8) {
  assert(!suspend(2));sce_thread_context_exec(&target);
  assert(!target.osd && !target.pending && allocations==1);
  assert(resume(2)==EINVAL && get(2,&output)==EINVAL);
  process.p_sysent=NULL;assert(suspend(2)==ESRCH);
 } else if(which==9) {
  assert(!suspend(2));process.p_flag=P_WEXIT;assert(suspend(2)==ESRCH);
  process.p_flag=0;process.p_flag2=P2_WEXIT;assert(get(2,&output)==ESRCH);
 } else if(which==10) {
  assert(!suspend(2) && suspend(2)==EINVAL);struct sce_suspend *st=target.osd;
  locked=1;sce_thread_context_exit(&caller);locked=0;
  assert(!st->suspended && !st->parked && st->refs==1 && allocations==2);
 } else if(which==11) {
  assert(!suspend(2));struct sce_suspend *st=target.osd;
  struct orbis_thr_suspend_ucontext_args a={2};
  assert(sys_orbis_thr_suspend_ucontext(&other,&a)==EINVAL && st->suspended);
  locked=1;sce_thread_context_exit(&other);locked=0;
  assert(st->suspended && st->parked && allocations==3 && st->refs==2);
  struct orbis_thr_resume_ucontext_args r={2};
  assert(!sys_orbis_thr_resume_ucontext(&other,&r) && !st->suspended && !st->parked);
  assert(sys_orbis_thr_resume_ucontext(&other,&r)==EINVAL);
 } else if(which==12) {
  assert(!suspend(2));wait_mode=AST_EXIT;int before=scheduled;
  sce_suspend_ast(&target,0);struct sce_suspend *st=target.osd;
  assert(st->dead && !st->suspended && !st->parked && !st->in_ast);
  assert(last_ast==TDA_ASYNC_EXIT && scheduled==before+1 && stop_checks>=2);
 } else if(which==13) {
  wait_mode=WAIT_EXIT;assert(suspend(2)==ESRCH);
  assert(!((struct sce_suspend *)target.osd)->suspended);
 } else if(which==14) {
  sce_thread_context_syscall_enter(&target);target.sleeping=1;
  assert(!suspend(2) && suspend(2)==EINVAL && !waits);
  struct sce_suspend *st=target.osd;
  locked=1;sce_thread_context_exit(&caller);locked=0;
  assert(!st->suspended && !st->ready && st->in_syscall && !aborted);
  sce_thread_context_syscall_leave(&target);assert(!st->in_syscall);
 } else if(which==15) {
  native_stop=1;assert(suspend(2)==ERESTART && !waits);
  struct sce_suspend *st=target.osd;assert(!st->suspended && !st->ready);
 } else if(which==16) {
  /* An inhibited target without a published syscall entry must still
   * acknowledge on its own boundary; never export zero/stale context. */
  target.sleeping=1;wait_mode=TIMEOUT_ACK;
  assert(!suspend(2) && waits==2 && !aborted);
 } else if(which==17) {
  wait_mode=DUPLICATE;assert(!suspend(2) && waits==1);
  struct sce_suspend *st=target.osd;
  assert(st->suspended && st->refs==2 && allocations==3);
  assert(!resume(2) && resume(2)==EINVAL);
 } else if(which==18 || which==19) {
  wait_mode=which==18?ENTER_ACK:RETURN_ACK;
  assert(!suspend(2) && waits==1 && !aborted);
  struct sce_suspend *st=target.osd;
  assert(st->ready && !st->parked && st->in_syscall==(which==18));
  assert(!get(2,&output) && output.rip==target.mc.mc_rip);
 } else if(which==20) {
  wait_mode=NATIVE_EXIT;assert(suspend(2)==EINTR && waits==1);
  struct sce_suspend *st=target.osd;
  assert(!st->suspended && LIST_EMPTY(&st->incoming) && st->refs==1);
 } else if(which==21) {
  sce_thread_context_syscall_enter(&target);
  locked=1;sce_thread_context_syscall_leave(&target);locked=0;
  assert(((struct sce_suspend *)target.osd)->in_syscall);
  target.sleeping=1;assert(!suspend(2) && !waits);
 } else assert(0);
 assert(kicks>=0 && scheduled>=0 && native_captures>=0 && !notifications);
 locked=1;sce_thread_context_exit(&caller);sce_thread_context_exit(&target);sce_thread_context_exit(&other);locked=0;
 sce_suspend_fini(NULL);assert(allocations==0 && !locked);return 0;
}

'''


class ThreadSuspend(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-suspend-")
        cls.addClassCleanup(cls.tmp.cleanup)
        cls.exe = Path(cls.tmp.name, "adapter")
        source = (REPO / "kernel/sys/compat/sce/sce_thread_suspend.c").read_text()
        source = re.sub(r"^#include[^\n]*\n", "", source, flags=re.M)
        cfile = Path(cls.tmp.name, "adapter.c")
        cfile.write_text(SHIM + amd64_md() + source + CASES)
        subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-std=gnu17",
                        "-Wall", "-Wextra", "-Werror", "-fsanitize=address,undefined",
                        "-I", str(REPO / "kernel/sys"), str(cfile), "-o", cls.exe], check=True)

    def test_actual_adapter_state_lifetime_errors_snapshot_signals_and_passive_syscall_suspension(self):
        for case in range(22):
            with self.subTest(case=case):
                subprocess.run([self.exe, str(case)], check=True)

    def test_guest_compiles_and_selects_by_all_three_syscalls(self):
        llvm = build.llvm_bin()
        build.build_image(llvm + "/clang", llvm + "/ld.lld", "thread_suspend",
                          [str(Path(build.IMAGES, n)) for n in ("sce_crt.S", "thread_suspend.c")],
                          self.tmp.name)
        build.build_native(llvm + "/clang", llvm + "/ld.lld", "thread_suspend_debug_native",
                           [str(Path(build.IMAGES, n)) for n in ("native_crt.S", "thread_suspend_debug_native.c")],
                           self.tmp.name)
        plan = run.make_plan({"self": {"refused": {}}})
        records = run.contracts.load_toml(str(REPO / "contracts/orbis/syscalls.toml"), "syscall")
        for selector in ("632", "633", "634", "thread_suspend", "thread_suspend.c"):
            # M3t-3 also invokes this fixture and claims its contract anchors;
            # all aliases select every caller, as the normal harness requires.
            expected = {"setup", "thread_suspend", "m3t3"}
            self.assertEqual(run.select_groups([selector], plan, records), expected)

# Compile the guest's actual admission/diagnostic helpers with a controlled
# scheduler. stage=1 can precede syscall entry; real suspension errors and
# post-admission failures must never be converted into another attempt.
WAIT_ADMISSION_SHIM = r'''
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include "compat/sce/sce_thread_context.h"
typedef long i64;
typedef unsigned long u64;
static volatile i64 wait_stage=1,done,gc_errors;
static i64 wait_result=-999,tid=42,wait_id=17;
static unsigned wait_word,wait_sem,gc_cond;
static const i64 wait_timeout[2]={0,400000000};
static int scenario,kind,suspends,resumes,snapshots,ticks,held;
static unsigned char instruction[]={0x0f,0x05,0x90,0x90};
static i64 load(volatile i64 *p) { return *p; }
static void out(const char *s) { fputs(s,stdout); }
static void tick(void) { ticks++; }
static i64 call(i64 nr,i64 id,i64 ptr,i64 zero)
{
    assert(id==tid && !zero);
    if (nr==632) {
        assert(!held); suspends++;
        if (scenario==1) return -22;
        held=1;return 0;
    }
    assert(held);
    if (nr==633) { resumes++;held=0;return scenario==7 ? -22 : 0; }
    assert(nr==634); snapshots++;
    if (scenario==5) return -14;
    struct sce_thread_context *c=(void *)ptr;
    *c=(struct sce_thread_context){.rip=(u64)(instruction+2)};
    static const int numbers[]={622,542,553,454,363,240,454,454};
    c->rax=numbers[kind];
    switch (kind) {
    case 0: c->rdi=0x201;c->rsi=wait_id;break;
    case 1: c->rdi=wait_id;c->rsi=8;break;
    case 2: c->rdi=wait_id;c->rsi=1;break;
    case 3: c->rdi=(u64)&gc_cond;c->rsi=8;break;
    case 4: c->rdi=wait_id;break;
    case 5: c->rdi=(u64)wait_timeout;break;
    case 6: c->rdi=(u64)&wait_sem;c->rsi=19;break;
    case 7: c->rdi=(u64)&wait_word;c->rsi=15;break;
    }
    if (scenario==8 || (snapshots==1 && scenario!=9)) {
        if (scenario==2) c->rsi=5; /* Same umtx syscall, wrong operation. */
        else if (scenario==3) c->rip=(u64)(instruction+4);
        else if (scenario==4) c->rdi=123; /* Same syscall/selector, wrong object. */
        else c->rax=999;
    }
    if (scenario==6) wait_stage=2;
    return 0;
}
'''

WAIT_ADMISSION_CASES = r'''
int main(int argc,char **argv)
{
    assert(argc==3);scenario=atoi(argv[1]);kind=atoi(argv[2]);
    struct sce_thread_context c;
    int ok=wait_suspend_entry(kind,23,&c);
    if (scenario==1) assert(!ok && suspends==1 && !resumes && !snapshots);
    else if (scenario==5 || scenario==6 || scenario==7)
        assert(!ok && suspends==1 && snapshots==1 && resumes==1 && !held);
    else if (scenario==8)
        assert(!ok && suspends>1 && suspends<10000 && resumes==suspends && !held);
    else {
        assert(ok && held && wait_entry_context(kind,&c));
        assert(suspends==(scenario==9 ? 1 : 2) && resumes==suspends-1);
        struct sce_thread_context changed=c;
        changed.fpstate[7]=1;
        assert(!wait_same(kind,23,"held",&c,&changed));
        assert(!wait_eq(kind,23,"duplicate","suspend rc",0,-22));
    }
    assert(ticks<=resumes);
    return 0;
}
'''


class ThreadSuspendWaitAdmission(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-suspend-admission-")
        cls.addClassCleanup(cls.tmp.cleanup)
        cls.exe = Path(cls.tmp.name, "admission")
        guest = (REPO / "tests/orbis/images/thread_suspend.c").read_text()
        helpers = guest[guest.index("static void wait_number("):
                        guest.index("static void syscall_wait_tests(")]
        cfile = Path(cls.tmp.name, "admission.c")
        cfile.write_text(WAIT_ADMISSION_SHIM + helpers + WAIT_ADMISSION_CASES)
        subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-std=gnu17",
                        "-Wall", "-Wextra", "-Werror", "-fsanitize=address,undefined",
                        "-I", str(REPO / "kernel/sys"), str(cfile), "-o", cls.exe], check=True)

    def test_ready_before_entry_retries_only_preconditions_and_reports_failures(self):
        cases = [(0, kind) for kind in range(8)]
        cases += [(scenario, 7) for scenario in range(1, 10)]
        cases += [(2, 3), (4, 5)]  # CV lock vs wait; preparatory vs actual nanosleep.
        for scenario, kind in cases:
            with self.subTest(scenario=scenario, kind=kind):
                result = subprocess.run([self.exe, str(scenario), str(kind)],
                                        capture_output=True, text=True, check=True)
                if scenario == 1:
                    self.assertIn("phase=entry suspend rc observed=-22 expected=0", result.stdout)
                elif scenario == 5:
                    self.assertIn("get rc observed=-14 expected=0", result.stdout)
                elif scenario == 6:
                    self.assertIn("stage observed=2 expected=1", result.stdout)
                elif scenario == 7:
                    self.assertIn("precondition resume rc observed=-22 expected=0", result.stdout)
                elif scenario == 8:
                    self.assertIn("entry timeout rax=999", result.stdout)
                else:
                    self.assertIn("context byte offset=295", result.stdout)
                    self.assertIn("phase=held context byte observed=1 expected=0", result.stdout)
                    self.assertIn("phase=duplicate suspend rc observed=0 expected=-22", result.stdout)
                self.assertIn("stage=", result.stdout)
                self.assertIn("result=-999 done=0 errors=0", result.stdout)


if __name__ == "__main__":
    unittest.main()
