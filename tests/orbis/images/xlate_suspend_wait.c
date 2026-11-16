/* SPDX-License-Identifier: BSD-2-Clause
 * stage is an announcement only. Admission requires a labeled actual634
 * entry image; packet H must independently bind it to active GUEST entry.
 */
#include "xlate_suspend_common.h"
static int pipefd[2];
static char byte;
static unsigned mask_all[4]={~0U,~0U,~0U,~0U},mask_none[4];
static unsigned kind;
static volatile u64 stage,handlers,handler_gate,returned,errors,heartbeat;
/* sigaltstack needs no page alignment. Keep the ordinary BSS alignment: the
 * SDK converter accounts for NOBITS sizes, not a hole before aligned BSS. */
static unsigned char altstack[65536] __attribute__((aligned(16)));
u64 sf_wait_result,sf_wait_flags;
extern void sf_wait_call(i64,i64,i64,i64);
extern char sf_wait_after[],sf_handler_loop[],sf_handler_cmp[],sf_handler_branch[];
__asm__(
".text\n.globl sf_wait_call\n.type sf_wait_call,@function\nsf_wait_call:\n"
"mov %rdi,%rax\nmov %rsi,%rdi\nmov %rdx,%rsi\nmov %rcx,%rdx\nsyscall\n"
".globl sf_wait_after\nsf_wait_after:\n"
"mov %rax,sf_wait_result(%rip)\npushfq\npopq sf_wait_flags(%rip)\nret\n"
".globl sf_handler_spin\n.type sf_handler_spin,@function\nsf_handler_spin:\n"
".globl sf_handler_loop\nsf_handler_loop: incq heartbeat(%rip)\n"
".globl sf_handler_cmp\nsf_handler_cmp: cmpq $0,handler_gate(%rip)\n"
".globl sf_handler_branch\nsf_handler_branch: je sf_handler_loop\nret\n");
extern void sf_handler_spin(void);
static void caught(int sig,void *info,void *context)
{
    (void)info;
    if(sig!=30)__atomic_fetch_add(&errors,1,__ATOMIC_RELAXED);
    __atomic_fetch_add(&handlers,1,__ATOMIC_RELEASE);
    if(kind==2) {
        struct sce_signal_context bad=*(struct sce_signal_context *)context;
        bad.len=0;
        if(sf_call(417,0,0,0)!=-14 || sf_call(417,(i64)&bad,0,0)!=-22)
            __atomic_fetch_add(&errors,1,__ATOMIC_RELAXED);
        sf_handler_spin();
    }
    sf_event(kind==1 ? "sigsuspend-mask" : kind==2 ? "active-handler" : "masked-read","return417");
}
static void target(void *unused)
{
    (void)unused;
    struct sf_altstack ss={altstack,sizeof altstack,0};
    sf_require(!sf_call(53,(i64)&ss,0,0));
    sf_require(!sf_call(340,3,(i64)mask_all,0));
    sf_store(&stage,1);
    if(kind==1)sf_wait_call(341,(i64)mask_none,0,0);
    else if(kind==2) {
        sf_require(!sf_call(340,3,(i64)mask_none,0));
        sf_require(!sf_call(433,sf_tid(),30,0));
    } else sf_wait_call(3,pipefd[0],(i64)&byte,1);
    sf_store(&returned,1);
    unsigned after[4]={0};
    sf_require(!sf_call(340,3,0,(i64)after));
    if(kind==1) {
        /* Native unmaskable policy: KILL9 and STOP17 never appear blocked. */
        unsigned expected[4]={~((1U<<8)|(1U<<16)),~0U,~0U,~0U};
        if(!sf_equal(after,expected,sizeof after))sf_store(&errors,1);
    }
    sf_require(!sf_call(340,3,(i64)mask_none,0));
}
int sf_wait_entry(const struct sce_thread_context *c)
{
    return c->rip==(u64)sf_wait_after &&
        (kind==1 ? c->rax==341 && c->rdi==(u64)mask_none :
         c->rax==3 && c->rdi==(u64)pipefd[0] && c->rsi==(u64)&byte && c->rdx==1);
}
static int capture(struct sce_thread_context *c)
{
    for(unsigned i=0;i<3000;i++) {
        if(sf_suspend())return 0;
        int got=!sf_get(c);
        /* Even a precondition retry is an accepted stop. Check its frozen
         * image twice before deciding whether it is the desired boundary. */
        struct sce_thread_context again;
        if(got && (sf_get(&again) || !sf_equal(c,&again,sizeof again))) {
            (void)sf_resume();
            return 0;
        }
        if(got && (kind==2 ? (c->rip==(u64)sf_handler_loop ||
            c->rip==(u64)sf_handler_cmp || c->rip==(u64)sf_handler_branch) : sf_wait_entry(c)))return 1;
        int released=!sf_resume();
        if(!got || !released || sf_load(&returned))return 0;
        sf_tick();
    }
    return 0;
}
static int make_pipe(void)
{
    i64 a=42,b; unsigned char f;
    __asm__ volatile("syscall\nsetc %2" : "+a"(a),"=d"(b),"=r"(f)
        : : "rcx","r11","r8","r9","r10","memory","cc");
    pipefd[0]=a; pipefd[1]=b; return !f;
}
static int run_wait(int argc,char **argv)
{
    (void)argc; (void)argv; int fails=0;
    struct sf_action a={caught,0x41,{0}};
    sf_require(!sf_call(416,30,(i64)&a,0));
    for(kind=0;kind<3;kind++) {
        const char *cell=kind==1 ? "sigsuspend-mask" : kind==2 ? "active-handler" : "masked-read";
        stage=handlers=handler_gate=returned=errors=heartbeat=0; byte=0;
        sf_event(cell,"begin"); sf_require(make_pipe() && sf_spawn(target) && sf_await(&stage,1));
        struct sce_thread_context c,again;
        sf_require(capture(&c)); int ok=1;
        if(kind==2) {
            unsigned expected[4]={1U<<29,0,0,0};
            ok &= c.onstack==1 && c.rsp>=(u64)altstack && c.rsp<(u64)(altstack+sizeof altstack);
            ok &= sf_equal(c.sigmask,expected,sizeof expected);
            ok &= sf_load(&handlers)==1;
        }
        else {
            unsigned expected[4]={~((1U<<8)|(1U<<16)),~0U,~0U,~0U};
            ok &= !c.onstack && sf_equal(c.sigmask,expected,sizeof expected);
        }
        u64 h=sf_load(&heartbeat),seen=sf_load(&handlers);
        ok &= !sf_get(&again) && sf_equal(&c,&again,sizeof c);
        /* Completion and a pending signal must not execute a handler or
         * target user store before633, even when host completion imports. */
        if(kind==0) { const char go='G'; ok &= sf_call(4,pipefd[1],(i64)&go,1)==1; }
        if(kind<2)ok &= !sf_call(433,sf_target_tid,30,0);
        else {
            ok &= !sf_call(433,sf_target_tid,30,0);
            sf_store(&handler_gate,1);
        }
        for(unsigned j=0;j<20;j++)sf_tick();
        ok &= !sf_load(&returned) && sf_load(&handlers)==seen && sf_load(&heartbeat)==h;
        ok &= !sf_get(&again) && sf_equal(&c,&again,sizeof c);
        ok &= !sf_resume(); sf_require(sf_await(&returned,1)); sf_join();
        ok &= sf_load(&handlers)==(kind==2 ? 2UL : 1UL) && !sf_load(&errors);
        if(kind==0)ok &= sf_wait_result==1 && !(sf_wait_flags&1) && byte=='G';
        if(kind==1)ok &= sf_wait_result==4 && (sf_wait_flags&1);
        ok &= !sf_call(6,pipefd[0],0,0) && !sf_call(6,pipefd[1],0,0);
        sf_event(cell,"continuation"); fails+=sf_result(cell,ok);
    }
    return fails;
}
SF_MAIN(run_wait)
