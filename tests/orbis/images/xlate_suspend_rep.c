/* SPDX-License-Identifier: BSD-2-Clause */
#include "xlate_suspend_common.h"
#define COPY_SIZE (8UL*1024*1024)
static unsigned char source[COPY_SIZE],destination[COPY_SIZE];
static volatile u64 copies,stop,ready;
extern char sf_rep_copy[];
extern void sf_copy(void *,const void *,u64);
static void target(void *unused)
{
    (void)unused; sf_store(&ready,1);
    while(!sf_load(&stop)) {
        sf_copy(destination,source,COPY_SIZE);
        __atomic_fetch_add(&copies,1,__ATOMIC_RELEASE);
    }
}
int sf_rep_context(const struct sce_thread_context *c)
{
    if(c->rip!=(u64)sf_rep_copy || !c->rcx || c->rcx>=COPY_SIZE)return 0;
    u64 n=COPY_SIZE-c->rcx;
    return c->rsi==(u64)source+n && c->rdi==(u64)destination+n &&
        c->rdx==COPY_SIZE && !(c->rflags&0x400) && sf_equal(source,destination,n);
}
static int run_rep(int argc,char **argv)
{
    (void)argc; (void)argv;
    for(u64 i=0;i<COPY_SIZE;i++)source[i]=(unsigned char)(i*13+i/1024+1);
    sf_event("rep-progress","begin"); sf_require(sf_spawn(target) && sf_await(&ready,1));
    int ok=1; unsigned accepted=0;
    for(unsigned attempt=0;attempt<3000 && accepted<30 && ok;attempt++) {
        struct sce_thread_context c,again;
        if(sf_suspend()) { ok=0; break; }
        int got=!sf_get(&c);
        /* Every successful freeze, including a non-REP precondition miss,
         * must demonstrate a stable repeated 634 before 633 releases it.
         * Otherwise a scheduling-dependent miss fails the independent H
         * protocol even when all thirty partial REP samples are correct. */
        if(got) ok &= !sf_get(&again) && sf_equal(&c,&again,sizeof c);
        /* A completed/non-REP boundary is only a precondition miss. Once
         * RIP identifies partial REP, every register/memory failure is final. */
        int partial=got && c.rip==(u64)sf_rep_copy && c.rcx>0 && c.rcx<COPY_SIZE;
        /* RCX above the authored count is impossible at the REP boundary:
         * a corrupt 634 snapshot fails here instead of being retried. */
        if(got && c.rip==(u64)sf_rep_copy && c.rcx>COPY_SIZE) { ok=0; break; }
        if(partial) {
            u64 before=sf_load(&copies);
            ok &= sf_rep_context(&c);
            sf_tick(); ok &= sf_load(&copies)==before;
            ok &= !sf_get(&again) && sf_equal(&c,&again,sizeof c);
            accepted++;
        }
        ok &= got && !sf_resume();
        sf_tick();
    }
    sf_store(&stop,1); sf_join();
    ok &= accepted==30 && sf_load(&copies)>0 && sf_equal(source,destination,COPY_SIZE);
    sf_event("rep-progress","continuation"); return sf_result("rep-progress",ok);
}
SF_MAIN(run_rep)
