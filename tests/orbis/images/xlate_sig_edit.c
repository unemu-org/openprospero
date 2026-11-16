/* SPDX-License-Identifier: BSD-2-Clause */
#include "xlate_signal_common.h"
u64 m3_edit_old_rsp,m3_edit_gpr,m3_edit_rsp,m3_edit_flags,m3_edit_fs,m3_edit_gs;
unsigned m3_edit_avx;
unsigned char m3_edit_env[28] __attribute__((aligned(16)));
unsigned char m3_edit_fp[512] __attribute__((aligned(64)));
unsigned char m3_edit_vector[32] __attribute__((aligned(64)));
static unsigned char resume_stack[8192] __attribute__((aligned(64)));
static u64 guest_fs[8] __attribute__((aligned(64))),guest_gs[8] __attribute__((aligned(64)));
static volatile unsigned seen,errors;
u64 m3_edit_saved_fs;
static u64 saved_gs,expected_flags;
extern void m3_edit_probe(void);
extern char m3_edit_fault[],m3_edit_resume[];
extern char m3_edit_restore[],m3_edit_restored[];
static void edit_handler(int sig, void *info, void *context)
{
    struct sce_signal_context *u=context;
    (void)info; seen++;
    if(seen==2) {
        if(sig!=4 || u->rip!=(u64)m3_edit_restore)errors++;
        u->fsbase=m3_edit_saved_fs; u->gsbase=saved_gs; u->flags|=3;
        u->rip=(u64)m3_edit_restored;
        m3_event("edit","state","handler");
        m3_event("edit","state","return417");
        return;
    }
    if(sig!=4 || u->rip!=(u64)m3_edit_fault || u->r12!=0x121212)errors++;
    m3_event("edit","state","handler");
    m3_edit_saved_fs=u->fsbase; saved_gs=u->gsbase;
    u->rip=(u64)m3_edit_resume;
    u->rsp=(u64)(resume_stack+sizeof(resume_stack)-64);
    u->r12=0x9876543210abcdefUL;
    u->rflags=(u->rflags|0x400)^1; /* Legal DF and CF edits. */
    u->fsbase=(u64)guest_fs; u->gsbase=(u64)guest_gs;
    u->flags|=3;
    /* ST0=2.0 in canonical 80-bit extended format; preserve TOP/tags. */
    memset(u->fpstate+32,0,10); u->fpstate[39]=0x80; u->fpstate[41]=0x40;
    for(unsigned i=0;i<16;i++) {
        u->fpstate[0x190+i]=(unsigned char)(0x31+i);
        u->ymm_hi128[0xf0+i]=(unsigned char)(0x71+i);
    }
    if(m3_edit_avx)u->xstate_bv|=7;
    expected_flags=u->rflags;
    m3_event("edit","state","return417");
}
static int run_edit(void)
{
    guest_fs[0]=0x1122334455667788UL; guest_gs[0]=0x8877665544332211UL;
    m3_edit_avx=m3_avx();
    m3_event("edit","features",m3_edit_avx ? "avx" : "sse2");
    struct m3_action a={edit_handler,M3_SIGINFO,{0}};
    m3_require(!m3_install(4,&a,0));
    m3_event("edit","state","begin");
    m3_edit_probe();
    /* Assembly restores FS before the public trampoline needs TLS; the
     * second 417 restores GS and confirms the original FS in the full image. */
    int ok=seen==2 && !errors && m3_edit_gpr==0x9876543210abcdefUL &&
        m3_edit_rsp==(u64)(resume_stack+sizeof(resume_stack)-64) &&
        !((m3_edit_flags^expected_flags)&M3_FLAGS_MASK) &&
        m3_edit_fs==guest_fs[0] && m3_edit_gs==guest_gs[0] &&
        m3_edit_fp[39]==0x80 && m3_edit_fp[40]==0 && m3_edit_fp[41]==0x40;
    for(unsigned i=0;i<16;i++) {
        ok &= m3_edit_fp[0x190+i]==0x31+i;
        if(m3_edit_avx)ok &= m3_edit_vector[16+i]==0x71+i;
    }
    m3_event("edit","state","continuation");
    return m3_result("edit","state",ok);
}
M3_MAIN(run_edit)
