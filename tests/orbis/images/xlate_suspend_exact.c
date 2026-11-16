/* SPDX-License-Identifier: BSD-2-Clause */
#include "xlate_suspend_common.h"
volatile u64 sf_exact_heartbeat,sf_exact_stop;
u64 sf_exact_sp,sf_fs_after,sf_gs_after;
u64 sf_gprs_after[16],sf_flags_after;
unsigned sf_exact_avx,sf_exact_es;
unsigned char sf_calibration_failed;
unsigned sf_calibration_retained;
unsigned sf_mxcsr=0x5f80,sf_default_mxcsr=0x1f80;
unsigned short sf_selectors[6];
unsigned char sf_env_before[28],sf_env_after[28];
unsigned char sf_fp_before[512] __attribute__((aligned(64)));
unsigned char sf_fp_after[512] __attribute__((aligned(64)));
unsigned char sf_vectors[512] __attribute__((aligned(64)));
unsigned char sf_vectors_after[512] __attribute__((aligned(64)));
static u64 fs_word=0x11223344,gs_word=0x55667788,saved_gs;
static volatile u64 setup,finished;
static unsigned base_phase;
static unsigned all_mask[4]={~0U,~0U,~0U,~0U},no_mask[4];
extern void sf_exact_spin(void);
extern char sf_exact_inc[],sf_exact_cmp[],sf_exact_branch[];

/* Only defined payload is compared across native/XI FP encodings. Same-request
 * 634 below still compares every byte, including all padding and opaque tail. */
int sf_fp_equal(const unsigned char *a,const unsigned char *b)
{
    if(!sf_equal(a,b,5) || !sf_equal(a+6,b+6,22))return 0;
    for(unsigned i=0;i<8;i++)if(!sf_equal(a+32+16*i,b+32+16*i,10))return 0;
    return sf_equal(a+160,b+160,256);
}
int sf_exact_environment(int native_calibration)
{
    return !sf_calibration_failed && (native_calibration || sf_calibration_retained) &&
        (sf_env_before[0]&1)==!sf_exact_es &&
        (sf_env_before[4]&0x81)==(sf_exact_es ? 0x81 : 0) &&
        sf_equal(sf_env_before,sf_env_after,sizeof sf_env_before);
}
static u64 inc_flags(u64 value)
{
    unsigned low=(unsigned char)value,parity=0;
    for(unsigned i=0;i<8;i++)parity^=(low>>i)&1;
    return ((!parity)*4UL) | ((value&15)==0 ? 16UL : 0) |
        (!value ? 64UL : 0) | ((value>>63)*128UL) |
        (value==0x8000000000000000UL ? 0x800UL : 0);
}
int sf_exact_context(const struct sce_thread_context *c,u64 heartbeat)
{
    unsigned expected_mask[4]={~((1U<<8)|(1U<<16)),~0U,~0U,~0U};
    u64 f;
    if(c->rip==(u64)sf_exact_cmp)f=inc_flags(heartbeat);
    else if(c->rip==(u64)sf_exact_inc || c->rip==(u64)sf_exact_branch)f=0x44;
    else return 0;
    return c->rax==0x101 && c->rbx==0x102 && c->rcx==0x103 && c->rdx==0x104 &&
        c->rsi==0x105 && c->rdi==0x106 && c->r8==0x108 && c->r9==0x109 &&
        c->r10==0x110 && c->r11==0x111 && c->r12==0x112 && c->r13==0x113 &&
        c->r14==0x114 && c->r15==0x115 && c->rsp==sf_exact_sp && c->rbp==sf_exact_sp &&
        (c->rflags&0xcd5)==f && (c->rflags&0x202)==0x202 &&
        c->cs==sf_selectors[0] && c->ss==sf_selectors[1] &&
        c->ds==sf_selectors[2] && c->es==sf_selectors[3] &&
        c->fs==sf_selectors[4] && c->gs==sf_selectors[5] &&
        sf_equal(c->sigmask,expected_mask,sizeof expected_mask) &&
        !c->onstack && c->len==0x480 && c->fpformat==0x10002 &&
        (c->ownedfp==0x20001 || c->ownedfp==0x20002) &&
        !c->trapno && !c->addr && !c->flags && !c->err &&
        sf_fp_equal(c->fpstate,sf_fp_before);
}
static void bases(int sig,void *info,void *context)
{
    (void)info; struct sce_signal_context *u=context;
    sf_require(sig==30);
    if(!base_phase) { saved_gs=u->gsbase; u->gsbase=(u64)&gs_word; }
    else u->gsbase=saved_gs;
    u->flags|=3;
}
static void target(void *unused)
{
    (void)unused; u64 saved_fs=0,own_fs=(u64)&fs_word;
    sf_require(!sf_call(433,sf_tid(),30,0));
    sf_require(!sf_call(165,128,(i64)&saved_fs,0));
    sf_require(!sf_call(165,129,(i64)&own_fs,0));
    sf_require(!sf_call(340,3,(i64)all_mask,0));
    sf_store(&setup,1); sf_exact_spin();
    sf_require(!sf_call(165,129,(i64)&saved_fs,0));
    sf_require(!sf_call(340,3,(i64)no_mask,0));
    base_phase=1; sf_require(!sf_call(433,sf_tid(),30,0));
    sf_store(&finished,1);
}
static int run_exact(int argc,char **argv)
{
    int fails=0;
    const char mode[]="native-calibration";
    int native_calibration=argc==2 && slen(argv[1])==sizeof mode-1 &&
        sf_equal(argv[1],mode,sizeof mode-1);
    sf_require(argc==1 || native_calibration);
    sf_event("features",native_calibration ? "native-calibration" : "latent-required");
    struct sf_action a={bases,0x40,{0}};
    sf_require(!sf_call(416,30,(i64)&a,0));
    sf_exact_avx=sf_avx(); sf_event("features",sf_exact_avx ? "avx" : "sse2");
    for(unsigned i=0;i<sizeof sf_vectors;i++)sf_vectors[i]=(unsigned char)(i*13+i/32+1);
    for(sf_exact_es=0;sf_exact_es<2;sf_exact_es++) {
        const char *cell=sf_exact_es ? "exact-es-set" : "exact-es-clear";
        sf_event(cell,"begin");
        setup=finished=sf_exact_stop=sf_exact_heartbeat=base_phase=0;
        sf_require(sf_spawn(target) && sf_await(&setup,1));
        for(unsigned j=0;j<3000 && sf_load(&sf_exact_heartbeat)<100;j++)sf_tick();
        sf_require(sf_load(&sf_exact_heartbeat)>=100);
        int ok=1;
        for(unsigned i=0;i<1000 && ok;i++) {
            struct { u64 before; struct sce_thread_context c; u64 after; } g;
            struct sce_thread_context again;
            g.before=g.after=0x7733aa55;
            if(sf_suspend()) { ok=0; break; }
            u64 h=sf_load(&sf_exact_heartbeat);
            ok &= !sf_get(&g.c) && sf_exact_context(&g.c,h);
            ok &= g.before==0x7733aa55 && g.after==0x7733aa55;
            sf_tick(); ok &= sf_load(&sf_exact_heartbeat)==h;
            ok &= !sf_get(&again) && sf_equal(&g.c,&again,sizeof again);
            ok &= sf_suspend()==-22;
            ok &= sf_get((void *)1)==-14 && !sf_get(&again) && sf_equal(&g.c,&again,sizeof again);
            /* Release even on a failed assertion; never retry it as admission. */
            ok &= !sf_resume();
            for(unsigned j=0;j<3000 && sf_load(&sf_exact_heartbeat)==h;j++)sf_tick();
            ok &= sf_load(&sf_exact_heartbeat)!=h;
        }
        sf_store(&sf_exact_stop,1); sf_require(sf_await(&finished,1)); sf_join();
        u64 expected[16]={0x101,0x103,0x104,0x102,sf_exact_sp,sf_exact_sp,0x105,0x106,
            0x108,0x109,0x110,0x111,0x112,0x113,0x114,0x115};
        sf_event(cell,sf_calibration_retained ? "latent-retained" : "latent-calibrated");
        /* Separate named failures make a native continuation disagreement
         * diagnosable without exporting addresses or FP bytes. */
        if(!sf_equal(sf_gprs_after,expected,sizeof expected) || (sf_flags_after&0xcd5)) {
            sf_event(cell,"gpr-fail"); ok=0;
        }
        if(!sf_fp_equal(sf_fp_before,sf_fp_after)) { sf_event(cell,"fp-fail"); ok=0; }
        if(!sf_exact_environment(native_calibration)) { sf_event(cell,"env-fail"); ok=0; }
        if(sf_fs_after!=fs_word || sf_gs_after!=gs_word) { sf_event(cell,"bases-fail"); ok=0; }
        if(sf_exact_avx && !sf_equal(sf_vectors,sf_vectors_after,sizeof sf_vectors)) {
            sf_event(cell,"ymm-fail"); ok=0;
        }
        sf_event(cell,"continuation"); fails+=sf_result(cell,ok);
    }
    return fails;
}
SF_MAIN(run_exact)
