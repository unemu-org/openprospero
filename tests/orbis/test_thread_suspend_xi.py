"""Production K ownership/entry/checkpoint with deterministic lock/sleep doubles.

These force both sides of admission races, not FreeBSD scheduling or engine
execution. No authored register values are measurements of retail software.
"""
from pathlib import Path
import os
import re
import shutil
import subprocess
import tempfile
import unittest

from test_thread_suspend import REPO, SHIM
from test_xi_skeleton import amd64_md


OWNER = r'''
#include <signal.h>
#define MAXCOMLEN 19
static uint64_t lifecycle_request;
uint64_t sce_xi_signal_lifecycle_service_locked(struct thread *td) {
 (void)td;assert(locked);return lifecycle_request;
}
struct rtprio {unsigned short type,prio;};
struct sce_xi_sigstate {
 struct thread *owner;
 struct xi_registration reg;
 uint64_t generation,token;
 bool ready,dispatcher;
};
'''

CHECKS = r'''
static struct sce_thread records[3];
static struct sce_xi_sigstate signals[3];
static struct sce_thread_context frozen;
static int mode, checkpoint_result, checkpoint_waits;
static uint64_t first_generation;
enum { RELEASE, CAUGHT, RESTARTED, OWNER_EXIT, TARGET_EXIT, NATIVE_STOP,
       REPLACE_STOP, ENTRY_RACE, LEAVE_RACE, REVOKE, OSD_REUSE, EPOCH_REUSE,
       TIMEOUT, LIFECYCLE };
static void change_epoch(void) {locked=1;signals[1].generation++;locked=0;}
static int suspend(long tid) {
 struct orbis_thr_suspend_ucontext_args a={tid};return sys_orbis_thr_suspend_ucontext(&caller,&a);
}
static int resume(long tid) {
 struct orbis_thr_resume_ucontext_args a={tid};return sys_orbis_thr_resume_ucontext(&caller,&a);
}
static int get(long tid,void *p) {
 struct orbis_thr_get_ucontext_args a={tid,p};return sys_orbis_thr_get_ucontext(&caller,&a);
}
static void enter(void) {assert(!sce_thread_xi_enter(&target,&publication));}
static void leave(void) {
 struct xi_ctx result;bool complete;
 assert(sce_thread_xi_leave(&target,&result,&complete));
}
static void init(void) {
 translated=true;
 struct thread *all[]={&caller,&target,&other};
 for(unsigned i=0;i<3;i++) {
  all[i]->record=&records[i]; records[i].xi_ctx=(uintptr_t)&publication;
  records[i].xi_signal=&signals[i]; signals[i].reg.xr_ctx=(uintptr_t)&publication;
  signals[i].owner=all[i];signals[i].ready=signals[i].dispatcher=true;
  signals[i].generation=100+i;
 }
 publication=(struct xi_ctx){.xc_size=sizeof publication,.xc_flags=XI_CTX_FP,
  .xc_state_kind=XI_STATE_ASYNC,.xc_xstate_bv=7,.xc_rip=0x1234,.xc_rflags=0x246,
  .xc_cs=0x43,.xc_ss=0x3b,.xc_ds=0x3b,.xc_es=0x3b,.xc_fs=0x13,.xc_gs=0x1b};
 for(unsigned i=0;i<16;i++)publication.xc_gpr[i]=0x100+i;
 for(unsigned i=0;i<512;i++)publication.xc_fx[i]=(unsigned char)(i*3+1);
 publication.xc_gpr[4]=0x4008;
 target.td_sigmask[0]=0x1234;
 records[1].xi_altstack=(stack_t){.ss_sp=(void *)0x4000,.ss_size=0x100};
 records[1].xi_altstack_set=true;
}
static int capture(void) {
 int error=get(2,&output);frozen=output;return error;
}
static void check_frozen(void) {
 assert(!get(2,&output));assert(!memcmp(&frozen,&output,sizeof output));
 assert(get(2,(void *)1)==EFAULT);
 assert(!get(2,&output));assert(!memcmp(&frozen,&output,sizeof output));
}
static int msleep(void *p,int *m,int flags,const char *name,int ticks) {
 struct sce_suspend *st=p;
 assert(locked && m==&process.p_mtx && flags==PCATCH && ticks>0);
 waits++;locked=0;
 if(!strcmp(name,"scesusp")) {
  first_generation=LIST_FIRST(&st->incoming)->generation;
  if(mode==ENTRY_RACE) {
   assert(!st->ready && !st->in_syscall);
   enter();assert(st->ready && st->source==SCE_SUSPEND_ENTRY);
  } else if(mode==LEAVE_RACE) {
   /* Admission is already installed when final leave takes PROC. */
   enter();leave();assert(st->ready && !st->in_syscall);
  } else if(mode==OSD_REUSE) {
   locked=1;sce_thread_context_exit(&target);osd_thread_del(&target,1);locked=0;
   sce_thread_context_prepare(&target);
  } else if(mode==EPOCH_REUSE) {
   signals[1].generation++;
  } else {
   assert(!st->ready);checkpoint_result=sce_thread_context_checkpoint(&target,NULL);
  }
 } else {
  assert(!strcmp(name,"scexickp"));checkpoint_waits++;
  assert(st->ready && st->parked && !st->in_ast);
  if(checkpoint_waits==1)assert(!capture());else check_frozen();
  if(mode==CAUGHT || mode==RESTARTED) {
   target.td_sigmask[0]++;locked=1;return mode==CAUGHT?EINTR:ERESTART;
  }
  if(mode==LIFECYCLE) {
   locked=1;lifecycle_request=77;
   sce_thread_context_lifecycle_kick_locked(&target);
   return 0;
  }
  if(mode==TIMEOUT && checkpoint_waits==1) {locked=1;return EWOULDBLOCK;}
  if(mode==NATIVE_STOP) {process.p_flag=P_ASYNC_EXIT;locked=1;return EINTR;}
  if(mode==OWNER_EXIT) {locked=1;sce_thread_context_exit(&caller);locked=0;}
  else if(mode==TARGET_EXIT) {locked=1;sce_thread_context_exit(&target);locked=0;}
  else if(mode==REVOKE) {
   locked=1;assert(!sce_thread_xi_signal_set_locked(&target,NULL));locked=0;
  } else if(mode==REPLACE_STOP && checkpoint_waits==1) {
   assert(!resume(2));
   /* New admission owns an independently captured entry. Delayed old
    * checkpoint wake/cancel must neither release nor overwrite it. */
   publication.xc_rip++;enter();assert(!suspend(2));leave();
   assert(LIST_FIRST(&st->incoming)->generation>first_generation);
   assert(st->context.rip==publication.xc_rip);
   frozen=st->context;
  } else {check_frozen();assert(!resume(2));}
 }
 locked=1;return 0;
}
int main(int argc,char **argv) {
 assert(argc==2);int which=atoi(argv[1]);sce_suspend_init(NULL);init();
 if(which==0) {
  /* Adopted target predicate applies to all APIs and precedes self errors. */
  signals[1].ready=false;
  assert(suspend(2)==ESRCH && resume(2)==ESRCH && get(2,&output)==ESRCH);
  signals[1].ready=true;signals[1].generation=0;
  assert(suspend(2)==ESRCH && resume(2)==ESRCH && get(2,&output)==ESRCH);
  signals[0].ready=false;assert(suspend(1)==ESRCH);
  assert(sce_thread_context_checkpoint(&caller,NULL)==EPROTO);
  signals[0].ready=true;assert(suspend(1)==EDEADLK);
  signals[1].generation=101;records[1].xi_ctx=1;
  assert(suspend(2)==ESRCH && resume(2)==ESRCH && get(2,&output)==ESRCH);
  records[1].xi_ctx=(uintptr_t)&publication;signals[1].owner=&other;
  assert(suspend(2)==ESRCH && resume(2)==ESRCH && get(2,&output)==ESRCH);
 } else if(which==1) {
  /* Active entry needs no target wake, scheduler test, abort or polling. */
  enter();struct sce_suspend *st=target.osd;
  assert(!suspend(2) && !waits && !scheduled && !kicks && !aborted);
  assert(!capture());
#define CHECK_GPR(n,i) assert(frozen.n==publication.xc_gpr[i])
  CHECK_GPR(rax,0);CHECK_GPR(rcx,1);CHECK_GPR(rdx,2);CHECK_GPR(rbx,3);
  CHECK_GPR(rsp,4);CHECK_GPR(rbp,5);CHECK_GPR(rsi,6);CHECK_GPR(rdi,7);
  CHECK_GPR(r8,8);CHECK_GPR(r9,9);CHECK_GPR(r10,10);CHECK_GPR(r11,11);
  CHECK_GPR(r12,12);CHECK_GPR(r13,13);CHECK_GPR(r14,14);CHECK_GPR(r15,15);
#undef CHECK_GPR
  assert(frozen.rip==publication.xc_rip && frozen.onstack==1);
  assert(frozen.rflags==publication.xc_rflags && frozen.cs==publication.xc_cs);
  assert(frozen.ss==publication.xc_ss && frozen.ds==publication.xc_ds);
  assert(frozen.es==publication.xc_es && frozen.fs==publication.xc_fs && frozen.gs==publication.xc_gs);
  assert(frozen.sigmask[0]==0x1234 && frozen.len==0x480);
  assert(frozen.fpformat==0x10002 && frozen.ownedfp==0x20002);
  assert(!memcmp(frozen.fpstate,publication.xc_fx,512));
  assert(!frozen.trapno && !frozen.err && !frozen.addr && !frozen.flags);
  for(unsigned i=0;i<sizeof frozen.tail;i++)assert(!frozen.tail[i]);
  for(unsigned i=0;i<sizeof frozen.prefix;i++)assert(!frozen.prefix[i]);
  assert(suspend(2)==EINVAL);publication.xc_gpr[0]=999;publication.xc_rip++;
  /* Complete417/sigsuspend-like staging must never overwrite original entry. */
  assert(!sce_thread_xi_stage(&target,&publication,true));
  target.td_sigmask[0]=999;records[1].xi_altstack.ss_flags=SS_DISABLE;
  check_frozen();leave();check_frozen();
  assert(!st->in_syscall && !sce_thread_context_checkpoint(&target,NULL));
  assert(!st->suspended && checkpoint_waits==1);
 } else if(which>=2 && which<=3) {
  mode=which==2?ENTRY_RACE:LEAVE_RACE;assert(!suspend(2));
  assert(waits==1 && ((struct sce_suspend *)target.osd)->ready);
 } else if(which>=4 && which<=6) {
  mode=which==4?RELEASE:which==5?CAUGHT:RESTARTED;
  assert(suspend(2)==(which==4?ECANCELED:0));
  assert(checkpoint_result==(which==4?0:EINTR));
  struct sce_suspend *st=target.osd;
  assert(st->source==SCE_SUSPEND_CHECKPOINT || which==4);
  if(which!=4) {
   assert(st->suspended && st->ready && !st->parked);check_frozen();
   mode=RELEASE;publication.xc_rip++;assert(!sce_thread_context_checkpoint(&target,NULL));
  }
 } else if(which==7) {
  /* No request cannot stash readiness, and neither copy nor envelope errors
   * can acknowledge an unready generation. Fault PCs remain observable. */
  target.td_retval[0]=123;target.td_retval[1]=456;
  assert(!sce_thread_context_checkpoint(&target,NULL) && !target.osd);
  assert(!target.td_retval[0] && !target.td_retval[1]);
  sce_thread_context_prepare(&target);
  enter();assert(!suspend(2));leave();struct sce_suspend *st=target.osd;
  st->ready=false;st->source=SCE_SUSPEND_NONE;
  for(unsigned i=0;i<10;i++) {
   struct xi_ctx good=publication;
   switch(i) {
   case 0:publication.xc_size--;break;case 1:publication.xc_flags=0;break;
   case 2:publication.xc_ret=1;break;case 3:publication.xc_pad0=1;break;
   case 4:publication.xc_aux[0]=1;break;case 5:publication.xc_aux[1]=1;break;
   case 6:publication.xc_reserved=1;break;case 7:publication.xc_mc_flags=4;break;
   case 8:publication.xc_xstate_bv=8;break;case 9:publication.xc_state_kind=XI_STATE_TRAP;
   }
   assert(sce_thread_context_checkpoint(&target,NULL)==EINVAL && !st->ready);
   publication=good;
  }
  copy_fault=1;assert(sce_thread_context_checkpoint(&target,NULL)==EFAULT && !st->ready);copy_fault=0;
  signals[1].token=1;assert(sce_thread_context_checkpoint(&target,NULL)==EPROTO && !st->ready);
  signals[1].token=0;signals[1].dispatcher=false;
  assert(sce_thread_context_checkpoint(&target,NULL)==EPROTO && !st->ready);
  signals[1].dispatcher=true;
  publication.xc_rip=UINT64_MAX;publication.xc_gpr[4]=XI_AMD64_BAND_LO;
  assert(!sce_thread_context_checkpoint(&target,NULL));
  assert(frozen.rip==UINT64_MAX && frozen.rsp==XI_AMD64_BAND_LO && !frozen.onstack);
 } else if(which>=8 && which<=10) {
  mode=which==8?OWNER_EXIT:which==9?TARGET_EXIT:REVOKE;
  int result=suspend(2);assert(result==(which==8?ECANCELED:ESRCH));
  assert(!((struct sce_suspend *)target.osd)->suspended);
 } else if(which==11) {
  mode=REPLACE_STOP;assert(suspend(2)==ECANCELED);assert(checkpoint_waits==2);
 } else if(which==12 || which==13) {
  mode=which==12?OSD_REUSE:EPOCH_REUSE;assert(suspend(2)==ESRCH);
  assert(!((struct sce_suspend *)target.osd)->suspended);
 } else if(which==14) {
  enter();assert(!suspend(2));leave();
  /* MOD3 is nonparking with or without an already built host token. */
  for(unsigned token=0;token<2;token++) {
   signals[1].token=token;sce_suspend_ast(&target,0);
  }
  assert(notifications==2 && !waits && !native_captures);
  assert(((struct sce_suspend *)target.osd)->ready);
 } else if(which==15) {
  mode=NATIVE_STOP;assert(suspend(2)==EINTR && checkpoint_result==EINTR);
  mode=RELEASE;
  assert(sce_thread_context_checkpoint(&target,NULL)==EINTR);
  assert(((struct sce_suspend *)target.osd)->dead && last_ast==TDA_ASYNC_EXIT);
 } else if(which==16) {
  enter();leave();sce_suspend_generation=UINT64_MAX;
  assert(suspend(2)==EOVERFLOW && !((struct sce_suspend *)target.osd)->suspended);
 } else if(which==17) {
  /* Mask/onstack endpoints; no XSAVE component means canonical initial FP.
   * Normalizing the copied image must leave the runtime publication alone. */
  publication.xc_xstate_bv=0;publication.xc_gpr[4]=0x4100;
  struct xi_ctx original=publication;assert(suspend(2)==ECANCELED);
  assert(!frozen.onstack && frozen.fpstate[0]==0x7f && frozen.fpstate[1]==3);
  for(unsigned i=32;i<416;i++)assert(!frozen.fpstate[i]);
  assert(!memcmp(&original,&publication,sizeof original));
 } else if(which==18) {
  mode=TIMEOUT;assert(suspend(2)==ECANCELED && checkpoint_waits==2);
 } else if(which==19) {
  enter();assert(!suspend(2));leave();signals[0].generation++;
  assert(get(2,&output)==ECANCELED && !((struct sce_suspend *)target.osd)->suspended);
 } else if(which==20) {
  enter();assert(!suspend(2));leave();signals[1].generation++;
  assert(resume(2)==ESRCH && !((struct sce_suspend *)target.osd)->suspended);
 } else if(which==21) {
  /* Leave wins admission: use a fresh checkpoint, never the completed entry. */
  enter();leave();publication.xc_rip++;mode=CAUGHT;assert(!suspend(2));
  assert(frozen.rip==publication.xc_rip);
  assert(((struct sce_suspend *)target.osd)->source==SCE_SUSPEND_CHECKPOINT);
 } else if(which==22) {
  /* Resume cannot complete a real wait or clear its independent entry marker. */
  enter();assert(!suspend(2));assert(!resume(2));
  assert(((struct sce_suspend *)target.osd)->in_syscall && records[1].xi_call_active);
  leave();assert(!sce_thread_context_checkpoint(&target,NULL) && !waits);
 } else if(which==23) {
  enter();assert(!suspend(2));leave();
  locked=1;assert(!sce_thread_xi_signal_set_locked(&caller,NULL));locked=0;
  assert(!((struct sce_suspend *)target.osd)->suspended);
 } else if(which==24) {
  enter();assert(!suspend(2));assert(!capture());
  assert(sce_thread_context_checkpoint(&target,NULL)==EPROTO);
  check_frozen();assert(((struct sce_suspend *)target.osd)->ready);leave();
 } else if(which==25) {
  /* Copyin drops PROC; an epoch change in that window cannot acknowledge. */
  copy_hook=change_epoch;
  assert(sce_thread_context_checkpoint(&target,NULL)==EPROTO && !target.osd);
 } else if(which==26) {
  enter();assert(!suspend(2));leave();struct sce_suspend *st=target.osd;
  locked=1;assert(!sce_thread_context_pending_locked(&target));locked=0;
  assert(st->suspended && st->ready);
  signals[1].generation++;
  locked=1;assert(!sce_thread_context_pending_locked(&target));locked=0;
  assert(!st->suspended && !st->ready);
 } else if(which==27) {
  /* Entry lifetime outlasts a request: resume-before-completion followed
   * by a successor request must capture the same original active wait. */
  enter();assert(!suspend(2));assert(!capture());
  struct sce_suspend *st=target.osd;
  uint64_t old=LIST_FIRST(&st->incoming)->generation;
  assert(!resume(2) && st->in_syscall && records[1].xi_call_active);
  publication.xc_rip++;publication.xc_gpr[0]++;
  assert(!sce_thread_xi_stage(&target,&publication,true));
  assert(!suspend(2));assert(LIST_FIRST(&st->incoming)->generation>old);
  assert(st->source==SCE_SUSPEND_ENTRY);check_frozen();
  leave();assert(!st->in_syscall);check_frozen();
  assert(!sce_thread_context_checkpoint(&target,NULL));
  assert(!st->suspended && checkpoint_waits==1);
 } else if(which==28) {
  /* A completed entry cannot seed the next call's request. Re-entry
   * publishes fresh bytes; staging and completion keep that snapshot fixed. */
  enter();assert(!suspend(2));assert(!capture());
  struct sce_thread_context previous=frozen;
  struct sce_suspend *st=target.osd;
  uint64_t old=LIST_FIRST(&st->incoming)->generation;
  assert(!resume(2));leave();
  publication.xc_rip++;publication.xc_gpr[0]=240;target.td_sigmask[0]++;
  enter();assert(!suspend(2));assert(!capture());
  assert(LIST_FIRST(&st->incoming)->generation>old && st->source==SCE_SUSPEND_ENTRY);
  assert(frozen.rip==publication.xc_rip && frozen.rax==240);
  assert(memcmp(&previous,&frozen,sizeof frozen));
  publication.xc_rip++;publication.xc_gpr[0]=0;
  assert(!sce_thread_xi_stage(&target,&publication,true));leave();check_frozen();
  assert(!sce_thread_context_checkpoint(&target,NULL));
 } else if(which==29) {
  mode=LIFECYCLE;assert(!suspend(2) && checkpoint_result==EINTR);
  struct sce_suspend *st=target.osd;
  assert(st->suspended && st->ready && !st->parked);check_frozen();
  uint64_t request=LIST_FIRST(&st->incoming)->generation;
  publication.xc_rip++;assert(sce_thread_context_checkpoint(&target,NULL)==EINTR);
  assert(LIST_FIRST(&st->incoming)->generation==request);check_frozen();
  lifecycle_request=0;mode=RELEASE;
  assert(!sce_thread_context_checkpoint(&target,NULL) && !st->suspended);
 } else if(which==30) {
  /* The real read has returned but R has not imported it. CTL8 must retain
   * both the original634 and K's complete mailbox through lifecycle service. */
  enter();assert(!suspend(2));assert(!capture());leave();
  struct sce_suspend *st=target.osd;
  publication.xc_state_kind=XI_STATE_SYSCALL;
  publication.xc_ret=XI_RET_CONTEXT;publication.xc_gpr[0]=1;
  struct xi_ctx completion=publication;
  lifecycle_request=77;
  assert(sce_thread_context_checkpoint(&target,NULL)==EINTR);
  assert(st->suspended && st->ready);check_frozen();
  assert(!memcmp(&completion,&publication,sizeof completion));
  lifecycle_request=0;mode=RELEASE;
  assert(!sce_thread_context_checkpoint(&target,NULL));
  assert(!st->suspended && checkpoint_waits==1);
  assert(!memcmp(&completion,&publication,sizeof completion));
  /* Completion/restart and committed signal images are observations too. */
  publication.xc_ret=XI_RET_CONTEXT|XI_RET_RESTART;
  assert(!sce_thread_context_checkpoint(&target,NULL));
  publication.xc_state_kind=XI_STATE_ASYNC;
  publication.xc_ret=XI_RET_CONTEXT;publication.xc_aux[1]=1;
  assert(!sce_thread_context_checkpoint(&target,NULL));
  publication.xc_ret=XI_RET_RESTART;
  assert(sce_thread_context_checkpoint(&target,NULL)==EINVAL);
 } else if(which==31) {
  /* Ready active-entry holds are invisible to notification pending, but
   * MUST be included in the return-published service word. */
  enter();assert(!suspend(2));assert(!capture());leave();
  locked=1;
  assert(!sce_thread_context_pending_locked(&target));
  assert(sce_thread_context_service_locked(&target));
  locked=0;check_frozen();assert(!resume(2));
  locked=1;assert(!sce_thread_context_service_locked(&target));locked=0;
 } else if(which==32) {
  /* A request racing a zero return snapshot cannot reuse a departed entry.
   * The next real GUEST entry forces readiness, then completion forces service. */
  enter();leave();
  locked=1;assert(!sce_thread_context_service_locked(&target));locked=0;
  mode=ENTRY_RACE;assert(!suspend(2));
  struct sce_suspend *st=target.osd;
  assert(st->ready && st->source==SCE_SUSPEND_ENTRY);leave();
  locked=1;assert(sce_thread_context_service_locked(&target));locked=0;
  assert(!resume(2));
 } else assert(0);
 assert(!native_captures && !aborted && !wait_mode && stop_checks>=0);
 locked=1;sce_thread_context_exit(&caller);sce_thread_context_exit(&target);locked=0;
 sce_suspend_fini(NULL);assert(!allocations && !locked);
 puts("xi suspend ownership PASS");return 0;
}
'''


class ThreadSuspendXi(unittest.TestCase):
    def test_kernel_headers(self):
        from test_metadbg import KERNEL_WARNINGS
        from xi_kernel_headers import prepare_headers
        freebsd = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        with tempfile.TemporaryDirectory(prefix='xi-suspend-headers-') as tmp:
            includes = prepare_headers(tmp, freebsd)
            for name, sdt in (('sce_thread.c', []), ('sce_thread_suspend.c', []),
                              ('sce_thread_suspend.c', ['-DKDTRACE_HOOKS'])):
                with self.subTest(source=name, sdt=sdt):
                    result = subprocess.run([
                        shutil.which('clang'), '-target', 'x86_64-unknown-freebsd15',
                        '-ffreestanding', '-fsyntax-only', '-std=gnu17', '-nostdinc',
                        *KERNEL_WARNINGS, *includes, '-I', str(freebsd / 'sys'),
                        '-I', str(freebsd / 'include'), '-I', str(REPO / 'kernel/sys'),
                        '-D_KERNEL', '-DKLD_MODULE', '-DWITNESS', '-DINVARIANTS', *sdt,
                        '-D__printf__=__freebsd_kprintf__',
                        str(REPO / 'kernel/sys/compat/sce' / name)],
                        capture_output=True, text=True)
                    self.assertEqual(result.returncode, 0, result.stderr)

    def test_production_translated_entry_checkpoint_and_lifetimes(self):
        thread = (REPO / 'kernel/sys/compat/sce/sce_thread.c').read_text()
        owner = thread[thread.index('struct sce_thread {'):thread.index('bool\nsce_thread_xi_tlsbase(')]
        owner = owner.replace('static u_int sce_thread_slot;', 'static u_int sce_thread_slot=2;')
        shim = re.sub(r'/\* XI OWNER DOUBLES \*/.*?/\* XI OWNER END \*/',
                      lambda _: OWNER + owner, SHIM, flags=re.S)
        shim = shim.replace('uint64_t sce_xi_signal_lifecycle_service_locked(struct thread *td) {\n (void)td;return 0;\n}', '')
        source = (REPO / 'kernel/sys/compat/sce/sce_thread_suspend.c').read_text()
        source = re.sub(r'^#include[^\n]*\n', '', source, flags=re.M)
        # Host service doubles replace includes, not production transitions.
        with tempfile.TemporaryDirectory(prefix='xi-suspend-') as tmp:
            src, exe = Path(tmp, 'adapter.c'), Path(tmp, 'adapter')
            src.write_text(shim + amd64_md() + source + CHECKS)
            subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-std=gnu17',
                            '-Wall', '-Wextra', '-Werror', '-Wno-unused-function',
                            '-fsanitize=address,undefined', '-fno-sanitize-recover=undefined',
                            '-I', str(REPO / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
            for case in range(33):
                with self.subTest(case=case):
                    result = subprocess.run([str(exe), str(case)], capture_output=True,
                                            text=True, timeout=10)
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertIn('xi suspend ownership PASS', result.stdout)


if __name__ == '__main__':
    unittest.main()
