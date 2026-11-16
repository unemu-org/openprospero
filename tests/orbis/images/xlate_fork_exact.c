/* SPDX-License-Identifier: BSD-2-Clause */
#include "xlate_fork_common.h"
u64 ff_gprs[16],ff_probe_sp,ff_probe_flags,ff_fs_after,ff_gs_after;
unsigned ff_use_avx,ff_mxcsr=0x5f80,ff_default_mxcsr=0x1f80;
unsigned short ff_sel_before[6],ff_sel_after[6];
unsigned char ff_env_before[28],ff_env_after[28];
unsigned char ff_fp_before[512] __attribute__((aligned(64)));
unsigned char ff_fp_after[512] __attribute__((aligned(64)));
unsigned char ff_vectors[512] __attribute__((aligned(64)));
unsigned char ff_vectors_after[512] __attribute__((aligned(64)));
static u64 fs_word=0x1122334455667788UL,gs_word=0x8877665544332211UL,saved_gs;
static unsigned base_phase;
static volatile unsigned bases_seen;
extern i64 ff_probe(void);
extern char ff_probe_after[];

/* Defined FXSAVE fields only. Latent pointers/selectors use FNSTENV below;
 * reserved bytes and MXCSR_MASK are not architectural continuation state. */
int ff_fp_equal(const unsigned char *a,const unsigned char *b)
{
    if(!ff_equal(a,b,5) || !ff_equal(a+24,b+24,4))return 0;
    for(unsigned i=0;i<8;i++)if(!ff_equal(a+32+16*i,b+32+16*i,10))return 0;
    return ff_equal(a+160,b+160,256);
}
int ff_registers(i64 pid)
{
    return pid>=0 && ff_gprs[0]==(u64)pid && ff_gprs[1]==(u64)ff_probe_after &&
        ff_gprs[2]==(pid ? 0UL : 1UL) && ff_gprs[3]==0x102 &&
        ff_gprs[4]==ff_probe_sp && ff_gprs[5]==ff_probe_sp &&
        ff_gprs[6]==0x105 && ff_gprs[7]==0x106 && ff_gprs[8]==0x108 &&
        ff_gprs[9]==0x109 && ff_gprs[10]==(u64)ff_probe_after && ff_gprs[11]==0xed7 &&
        ff_gprs[12]==0x112 && ff_gprs[13]==0x113 && ff_gprs[14]==0x114 && ff_gprs[15]==0x115 &&
        (ff_probe_flags&0xcd5)==0xcd4 && (ff_probe_flags&0x202)==0x202 &&
        ff_equal(ff_sel_before,ff_sel_after,sizeof ff_sel_before);
}
static void bases(int sig,void *info,void *context)
{
    (void)info; struct sce_signal_context *u=context; ff_require(sig==30);
    if(!base_phase) { saved_gs=u->gsbase; u->gsbase=(u64)&gs_word; }
    else u->gsbase=saved_gs;
    u->flags|=3;
    bases_seen++;
}
static int run(int argc,char **argv)
{
    int native=argc==2 && ff_selected(argv[1],"native");
    ff_require(argc==1 || native);
    ff_use_avx=ff_avx();
    ff_event("features",ff_use_avx ? "avx" : "sse2");
    for(unsigned i=0;i<sizeof ff_vectors;i++)ff_vectors[i]=(unsigned char)(i*29+7);
    u64 oldfs=0,newfs=(u64)&fs_word;
    struct ff_action a={bases,0x40,{0}};
    ff_require(!ff_call(416,30,(i64)&a,0) && !ff_call(433,ff_tid(),30,0));
    /* Do not let a blocked setup signal masquerade as reconstruction damage
     * at the later GS load. The signal itself must have initialized the base. */
    if(bases_seen!=1) { ff_event("exact-gs-handler","fail"); sys_exit(1); }
    ff_require(!ff_call(165,128,(i64)&oldfs,0) && !ff_call(165,129,(i64)&newfs,0));
    i64 parent=ff_call(20,0,0,0);
    ff_event("exact","begin");
    i64 pid=ff_probe();
    int ok=ff_registers(pid) && ff_fp_equal(ff_fp_before,ff_fp_after) &&
        ff_fs_after==fs_word && ff_gs_after==gs_word;
    if(ff_use_avx)ok &= ff_equal(ff_vectors,ff_vectors_after,sizeof ff_vectors);
    int latent=ff_equal(ff_env_before,ff_env_after,sizeof ff_env_before);
    /* Native AMD context switches may discard ES-clear pointers. Record that
     * calibration separately; translated restoration must retain every byte. */
    ff_event("exact",latent ? "latent-retained" : "latent-lost");
    if(!native)ok &= latent;
    ff_require(!ff_call(165,129,(i64)&oldfs,0));
    base_phase=1; ff_require(!ff_call(433,ff_tid(),30,0));
    if(pid==0) {
        ok &= ff_call(20,0,0,0)!=parent && ff_call(39,0,0,0)==parent;
        /* Mutate inherited guest TLS/FP independently before ordinary exit. */
        fs_word=0; gs_word=0; ff_mxcsr=0x1f80;
        __asm__ volatile("ldmxcsr %0" : : "m"(ff_mxcsr));
        ff_event("exact","child-continuation"); sys_exit(ok ? 23 : 81);
    }
    ok &= pid>0 && ff_wait(pid,23<<8) && fs_word==0x1122334455667788UL &&
        gs_word==0x8877665544332211UL && ff_nochild();
    ff_event("exact","parent-continuation"); return ff_result("exact",ok);
}
FF_MAIN(run)
