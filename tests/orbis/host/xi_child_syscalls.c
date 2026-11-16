/* SPDX-License-Identifier: BSD-2-Clause
 * Production XI child snapshot/staging/completion adapter. Native usercopy,
 * service notification and syscall bodies are doubles; no native guest TLS.
 */
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <errno.h>
#include <signal.h>
#include <compat/sce/sce_xi.h>
#define SCE_SIGNAL_XI_ADAPTER 1
#include <compat/sce/sce_signal_context.h>
#define PSL_USER 0x202
#define PSL_USERCHANGE 0x254dd5
#define _ucodesel 0x43
#define _udatasel 0x3b
#define _ufssel 0x13
#define _ugssel 0x1b
static const uint32_t cpu_mxcsr_mask __attribute__((unused)) = 0xffbf;
/* MD */
#undef XI_GUEST_LIMIT
#define XI_GUEST_LIMIT(sv) ((void)(sv), 1ULL << 47)
#define SCE_SYSARCH_GET_FSBASE 128
#define SCE_SYSARCH_SET_FSBASE 129
#define EJUSTRETURN (-2)
#undef ERESTART
#define ERESTART (-1)
#define MA_OWNED 1
#define LOG_WARNING 4
#define SYS_mmap 477
#define MAP_FIXED 0x10
#define PAGE_MASK 4095ULL
#define trunc_page(v) ((v) & ~PAGE_MASK)
#define round_page(v) (((v) + PAGE_MASK) & ~PAGE_MASK)
#define TDP2_UEXTERR 1
#define EXTERROR(e, why) (e)
#define log(...) ((void)0)
#define PROC_LOCK(p) do { assert(!(p)->locked); (p)->locked=true; } while(0)
#define PROC_UNLOCK(p) do { assert((p)->locked); (p)->locked=false; } while(0)
#define PROC_LOCKED(p) ((p)->locked)
#define PROC_LOCK_ASSERT(p, mode) assert((p)->locked)
struct sysent { int unused; };
struct syscall_args { unsigned code; struct sysent *callp; uint64_t args[8]; };
struct trapframe { uint64_t tf_rax,tf_rdi,tf_rsi,tf_rdx,tf_r10,tf_r8,tf_r9,tf_x[30]; };
struct proc { bool locked; int p_pid; void *p_sysent; };
struct sce_xi_sigstate { struct xi_registration reg; bool ready; };
struct sce_thread {
 uint64_t xi_ctx; struct xi_ctx xi_entry;
 struct sce_xi_sigstate *xi_signal;
 bool xi_call_active,xi_context_ready;
};
struct thread {
 struct proc *td_proc; struct trapframe *td_frame; struct sce_thread *record;
 struct syscall_args td_sa; uint64_t td_retval[2],native_tls;
 int td_errno,td_pflags2;
};
static int sce_thread_slot;
static struct sysent sysent[700];
static unsigned returns;
static struct sce_thread *osd_thread_get(struct thread *td,int slot) {
 assert(td->td_proc->locked && slot==sce_thread_slot);return td->record;
}
static void sce_thread_context_prepare(struct thread *td) {assert(!td->td_proc->locked);}
static int sce_thread_context_xi_enter_locked(struct thread *td,const struct xi_ctx *c) {
 assert(td->td_proc->locked && c);return 0;
}
static void sce_thread_context_xi_leave_locked(struct thread *td) {assert(td->td_proc->locked);}
static int copyin(const void *s,void *d,size_t n) {memcpy(d,s,n);return 0;}
static int copyout(const void *s,void *d,size_t n) {memcpy(d,s,n);return 0;}
static int suword32(volatile void *d,uint32_t v) {memcpy((void *)d,&v,4);return 0;}
static bool sce_xi_exec_replaced(struct thread *td,int error) {(void)td;(void)error;return false;}
static void sce_xi_exec_failed(struct thread *td,int error) {(void)td;(void)error;}
static void cpu_set_syscall_retval(struct thread *td,int error) {(void)td;assert(!error);}
static void sce_xi_signal_return(struct thread *td) {assert(!td->td_proc->locked);returns++;}
static void sigexit(struct thread *td,int sig) {(void)td;(void)sig;assert(0);}
static int kern_munmap(struct thread *td,uint64_t start,uint64_t len) {
 (void)td;(void)start;(void)len;assert(0);return 0;
}
static void exterr_copyout(struct thread *td) {(void)td;assert(0);}
static int sce_xi_refused(struct thread *td,int error,uint32_t reason) {
 (void)td;(void)reason;assert(0);return error;
}
/* PRODUCTION */
static void call(struct thread *td,struct xi_ctx *ctx,unsigned number,int op,uint64_t *base,int error) {
 /* Runtime publication, already present at CREATE, is the syscall entry.
  * The production fetch hook calls snapshot and enter in this order. */
 ctx->xc_state_kind=XI_STATE_SYSCALL;ctx->xc_ret=0;
 ctx->xc_gpr[0]=number;ctx->xc_gpr[1]=ctx->xc_gpr[10];ctx->xc_gpr[11]=ctx->xc_rflags;
 struct xi_ctx entry;
 assert(!sce_xi_snapshot(td,&entry,XI_STATE_SYSCALL));
 assert(!sce_thread_xi_enter(td,&entry));
 td->td_sa.code=number;
 if(number==165)assert(!sce_xi_sysarch_fsbase(td,op,base));
 td->td_retval[0]=number==20?321:0;td->td_retval[1]=0;
 sce_xi_set_syscall_retval(td,error);
 assert(ctx->xc_ret==XI_RET_CONTEXT && !td->record->xi_call_active);
 assert((ctx->xc_rflags&1)==(error?1:0));
 assert(ctx->xc_gpr[0]==(error?(uint64_t)error:number==20?321:0));
}
int main(void) {
 /* Distinct parent and child registrations, context mailboxes and native TLS. */
 struct proc parent={0},child={0};
 struct xi_ctx pctx={.xc_fsbase=0xa000,.xc_gsbase=0xb000};
 struct sce_xi_sigstate pss={.reg.xr_ctx=(uintptr_t)&pctx,.ready=true},css={0};
 struct sce_thread pr={.xi_ctx=(uintptr_t)&pctx,.xi_signal=&pss},cr={.xi_signal=&css};
 struct trapframe tf={.tf_rax=(uint64_t)XI_TAG_GUEST<<32,.tf_x[8]=(uint64_t)XI_TAG_GUEST<<32};
 struct thread pt={.td_proc=&parent,.record=&pr,.native_tls=0xdead000},
               ct={.td_proc=&child,.record=&cr,.td_frame=&tf,.native_tls=0xbeef000};
 for(unsigned source=0;source<2;source++) {
  uint64_t inherited=source?0x5000:0x4000;
  for(unsigned nonzero_gs=0;nonzero_gs<2;nonzero_gs++) {
   uint64_t gs=nonzero_gs?0x6000:0;
   struct xi_ctx ctx={.xc_size=sizeof(ctx),.xc_flags=XI_CTX_FP,.xc_cs=0x43,.xc_ss=0x3b,
    .xc_rip=0x1000,.xc_rflags=0x202,.xc_fsbase=inherited,.xc_gsbase=gs,.xc_mc_flags=1,
    .xc_state_kind=XI_STATE_ASYNC,.xc_gpr[4]=0x8000};
   cr.xi_ctx=css.reg.xr_ctx=(uintptr_t)&ctx;css.ready=true;
   /* GET in the first call must observe inherited TLS without a SET. */
   uint64_t got=0;
   call(&ct,&ctx,165,128,&got,0);assert(got==inherited);
   call(&ct,&ctx,20,0,NULL,0);
   call(&ct,&ctx,165,128,&got,0);assert(got==inherited);
   call(&ct,&ctx,340,0,NULL,0);
   call(&ct,&ctx,6,0,NULL,EBADF);
   assert(ctx.xc_fsbase==inherited && ctx.xc_gsbase==gs);
   uint64_t bases[]={0x7000,0,inherited};
   for(unsigned i=0;i<3;i++) {
    call(&ct,&ctx,165,129,&bases[i],0);
    call(&ct,&ctx,165,128,&got,0);assert(got==bases[i]);
    call(&ct,&ctx,340,0,NULL,0);
    assert(ctx.xc_fsbase==bases[i] && ctx.xc_gsbase==gs);
    assert(pctx.xc_fsbase==0xa000 && pctx.xc_gsbase==0xb000);
    assert(pt.native_tls==0xdead000 && ct.native_tls==0xbeef000);
   }
  }
 }
 assert(returns==56);
 return 0;
}
