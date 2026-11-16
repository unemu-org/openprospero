/* SPDX-License-Identifier: BSD-2-Clause
 * Outer async handler, nested different-number signal, then a genuine page
 * fault in that handler. Each frame owns a different XMM15 and saved mask.
 */
#include "xlate_signal_common.h"
static unsigned char alternate[65536] __attribute__((aligned(64)));
static volatile unsigned depth,seen,errors;
static i64 tid;
static u64 outer_rsp;
static unsigned batch;
static const u64 identity[2]={0x1020304050607080UL,0x8877665544332211UL};
extern void m3_nested_fault(void);
extern char m3_nested_pc[],m3_nested_resume[];
__asm__(".text\n.globl m3_nested_fault\nm3_nested_fault:\n"
    "xor %eax,%eax\n.globl m3_nested_pc\nm3_nested_pc: mov (%rax),%eax\nud2\n"
    ".globl m3_nested_resume\nm3_nested_resume: ret\n");
static void caught(int sig, void *info, void *context)
{
    struct sce_signal_context *u=context;
    unsigned mask[4]={0}; struct m3_stack disabled={0,0,4};
    (void)info;
    if(batch) {
        /* Both events were pending at one unblock AST. Native constructs A
         * then B; B's handler runs first and restores A's entry image. */
        unsigned expected=seen==0 ? (1U<<29)|(1U<<30) : 1U<<29;
        if(sig!=(seen==0 ? 31 : 30) || m3_call(340,1,0,(i64)mask) ||
            mask[0]!=expected || u->sigmask[0]!=(seen==0 ? 1U<<29 : 0))errors++;
        seen++;
        m3_event("nested","same-ast","handler");
        m3_event("nested","same-ast","return417");
        return;
    }
    if((u64)&mask<(u64)alternate || (u64)&mask>=(u64)(alternate+sizeof(alternate)))errors++;
    if(m3_call(340,1,0,(i64)mask) || !(mask[0]&(1U<<29)) || !(mask[0]&(1U<<28)))errors++;
    m3_event("nested","altstack","handler"); seen++;
    if(sig==30 && !depth) {
        depth=1; outer_rsp=(u64)&mask;
        if(u->uc_stack.sp!=(u64)alternate || u->uc_stack.flags)errors++;
        if(m3_call(53,(i64)&disabled,0,0)!=-1)errors++; /* EPERM active. */
        __asm__ volatile("movdqu %0,%%xmm15" : : "m"(identity) : "xmm15");
        if(m3_call(433,tid,31,0))errors++;
        u64 after[2];
        __asm__ volatile("movdqu %%xmm15,%0" : "=m"(after));
        if(!m3_equal(after,identity,sizeof(after)))errors++;
        m3_nested_fault();
        __asm__ volatile("movdqu %%xmm15,%0" : "=m"(after));
        if(!m3_equal(after,identity,sizeof(after)))errors++;
        depth=0;
    } else if((sig==31 || sig==11) && depth==1) {
        if((u64)&mask>=outer_rsp || !(u->sigmask[0]&(1U<<29)) ||
            !(u->sigmask[0]&(1U<<28)) ||
            !m3_equal(u->fpstate+0x190,identity,sizeof(identity)))errors++;
        if(sig==11) {
            if(u->rip!=(u64)m3_nested_pc || u->addr)errors++;
            u->rip=(u64)m3_nested_resume;
        }
        __asm__ volatile("pxor %%xmm15,%%xmm15" ::: "xmm15");
    } else errors++;
    m3_event("nested","altstack","return417");
}
static int run_nested(void)
{
    struct m3_action a={caught,M3_SIGINFO|M3_ONSTACK,{1U<<28,0,0,0}};
    struct m3_stack stack={alternate,sizeof(alternate),0},old;
    unsigned before[4]={0},after[4]={0};
    tid=m3_tid();
    m3_require(!m3_install(30,&a,0) && !m3_install(31,&a,0) && !m3_install(11,&a,0));
    m3_require(m3_call(53,(i64)&stack,(i64)&old,0)==0);
    m3_require(m3_call(340,1,0,(i64)before)==0);
    m3_event("nested","altstack","begin");
    m3_require(m3_call(433,tid,30,0)==0);
    m3_require(m3_call(340,1,0,(i64)after)==0);
    int ok=seen==3 && !errors && !depth && m3_equal(before,after,sizeof(before));
    struct m3_stack disabled={0,0,4};
    ok &= m3_call(53,(i64)&disabled,0,0)==0;
    ok &= m3_call(53,(i64)&old,0,0)==0;
    m3_event("nested","altstack","continuation");
    int fails=m3_result("nested","altstack",ok);
    batch=1; seen=errors=0; a.flags=M3_SIGINFO; a.mask[0]=0;
    m3_require(!m3_install(30,&a,0) && !m3_install(31,&a,0));
    unsigned both[4]={(1U<<29)|(1U<<30),0,0,0},zero[4]={0};
    m3_event("nested","same-ast","begin");
    m3_require(m3_call(340,1,(i64)both,0)==0);
    m3_require(m3_call(433,tid,30,0)==0 && m3_call(433,tid,31,0)==0);
    m3_require(m3_call(340,3,(i64)zero,0)==0);
    m3_event("nested","same-ast","continuation");
    fails+=m3_result("nested","same-ast",seen==2 && !errors);
    return fails;
}
M3_MAIN(run_nested)
