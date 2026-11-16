/* SPDX-License-Identifier: BSD-2-Clause
 * True access faults, including a >4GiB instruction fetch. All 16 GPRs,
 * defined flags, all XMM/YMM registers, x87 and the red zone are initialized.
 * Tier identity/compiled helper and Rust Drop witnesses are supplied by R/H;
 * the guest never asserts that warming alone proves region execution.
 */
#include "xlate_signal_common.h"
u64 m3_expected[16], m3_after[16], m3_flags_input=0xed7, m3_flags_after;
u64 m3_handler_flags;
void *m3_entry;
unsigned m3_has_avx;
unsigned char m3_exact_env[28] __attribute__((aligned(16)));
unsigned char m3_fp_expected[512] __attribute__((aligned(64)));
unsigned char m3_fp_after[512] __attribute__((aligned(64)));
unsigned char m3_handler_fp[512] __attribute__((aligned(64)));
unsigned char m3_handler_vectors[512] __attribute__((aligned(64)));
unsigned char m3_vectors[512] __attribute__((aligned(64)));
unsigned char m3_vectors_after[512] __attribute__((aligned(64)));
extern void m3_probe(void), m3_handler_entry(int, void *, void *), m3_skip(void);
#define CODE(n) extern const unsigned char m3_##n##_code[],m3_##n##_end[]
CODE(load); CODE(store); CODE(rmw); CODE(vector); CODE(x87); CODE(split); CODE(rep);
CODE(deadload); CODE(deadrmw);
extern const unsigned char m3_deadload_fault[],m3_deadrmw_fault[];
static const char *cell;
static volatile unsigned seen, errors;
static unsigned mode;
static unsigned char *memory, *destination;
static u64 fault_pc, fault_addr, fsbase, gsbase;
static u64 fault_flags;
static unsigned char original[32];

static int fp_same(const unsigned char *a, const unsigned char *b)
{
    /* Architectural control/status/tag, FOP/FIP/FDP, ST slots, MXCSR and
     * XMMs. Compare metadata within this execution too: a faulting x87
     * access must leave the pre-access pointers unchanged. */
    if(!m3_equal(a,b,5) || !m3_equal(a+24,b+24,4) ||
        ((*(const unsigned short *)(a+6)^*(const unsigned short *)(b+6))&0x7ff) ||
        !m3_equal(a+8,b+8,16) ||
        !m3_equal(a+160,b+160,256))return 0;
    unsigned top=(*(const unsigned short *)(a+2)>>11)&7;
    for(unsigned i=0;i<8;i++)if(a[4]&(1U<<((top+i)&7)))
        if(!m3_equal(a+32+i*16,b+32+i*16,10))return 0;
    return 1; /* Empty ST payloads and the six padding bytes are undefined. */
}
static void context_gprs(const struct sce_signal_context *u, u64 *r)
{
    const u64 g[]={u->rax,u->rcx,u->rdx,u->rbx,u->rsp,u->rbp,u->rsi,u->rdi,
        u->r8,u->r9,u->r10,u->r11,u->r12,u->r13,u->r14,u->r15};
    memcpy(r,g,sizeof(g));
}
static void exact_check(int ok, const char *reason)
{
    if(!ok) { errors++; m3_diagnostic("exact",cell,reason); }
}
void m3_exact_handler(int sig, void *info, void *context)
{
    struct sce_signal_context *u=context;
    u64 regs[16], expected[16];
    seen++;
    context_gprs(u,regs); memcpy(expected,m3_expected,sizeof(expected));
    if(mode==6) { expected[1]=16; expected[6]+=16; expected[7]+=16; }
    if(mode>=9)expected[0]=0x80000000UL;
    exact_check((sig==11 || sig==10) && info && *(int *)info==sig,"signal-info");
    exact_check(u->rip==fault_pc,"fault-rip");
    exact_check(u->addr==fault_addr,"fault-address");
    exact_check(m3_equal(regs,expected,sizeof(regs)),"saved-gprs");
    exact_check(!((u->rflags^fault_flags)&M3_FLAGS_MASK),"saved-flags");
    exact_check(u->fsbase==fsbase && u->gsbase==gsbase,"saved-bases");
    exact_check(fp_same(u->fpstate,m3_fp_expected),"saved-fp");
    /* The shim captured entry flags/FP before any flag writer or C code.
     * FreeBSD amd64 handler entry clears DF and resets x87 status/TOP/tags.
     * FXSAVE's abridged tag word is zero when all eight slots are empty. */
    if((m3_handler_flags&0x400) ||
        *(unsigned short *)m3_handler_fp!=0x37f ||
        *(unsigned short *)(m3_handler_fp+2)!=0 || m3_handler_fp[4]!=0 ||
        *(unsigned *)(m3_handler_fp+24)!=0x9fc0) {
        errors++; m3_diagnostic("exact",cell,"handler-entry-control");
    }
#ifndef IPMI_PUBLIC_ENTRY
    /* Raw 416 enters this shim directly. Public sigaction first enters its
     * userspace dispatcher: the SysV ABI permits it to clobber all vector
     * registers before calling us. Saved and restored vectors are checked
     * exactly in BOTH variants; zero live vectors are a raw-entry contract. */
    for(unsigned i=160;i<416;i++)if(m3_handler_fp[i]) { errors++; m3_diagnostic("exact",cell,"handler-entry-xmm"); break; }
    if(m3_has_avx)for(unsigned i=0;i<sizeof(m3_handler_vectors);i++)
        if(m3_handler_vectors[i]) { errors++; m3_diagnostic("exact",cell,"handler-entry-ymm"); break; }
#endif
    if(m3_has_avx)for(unsigned i=0;i<16;i++)
        exact_check(m3_equal(u->ymm_hi128+i*16,m3_vectors+i*32+16,16),"saved-ymm");
    for(i64 off=-128;off<0;off+=8)
        exact_check(*(u64 *)(u->rsp+off)==0x77335511,"red-zone");
    if(mode==5)exact_check(m3_equal(memory+M3_PAGE-4,original,4),"split-progress");
    if(mode==6)exact_check(m3_equal(destination,original,16) &&
        m3_equal(destination+16,original+16,16),"rep-progress");
    m3_event("exact",cell,"handler");
    if(mode==7) { /* Retry the same instruction after fixing its mapping. */
        exact_check(!m3_call(74,(i64)(memory+M3_PAGE),M3_PAGE,3),"retry-mapping");
    } else {
        u->rip=(u64)m3_skip;
    }
    m3_event("exact",cell,"return417");
}

static int run_exact(void)
{
    struct m3_action a={m3_handler_entry,M3_SIGINFO,{0}};
    m3_require(!m3_install(11,&a,0) && !m3_install(10,&a,0));
    m3_require(m3_call(165,128,(i64)&fsbase,0)==0);
    gsbase=0; /* Native Orbis entry GS base, also checked in every frame. */
    m3_has_avx=m3_avx();
    m3_event("exact","features",m3_has_avx ? "avx" : "sse2");
    memory=m3_map(0x120000000UL,2*M3_PAGE,3);
    destination=m3_map(0x130000000UL,M3_PAGE,3);
    unsigned char *code=m3_map(0x140000000UL,2*M3_PAGE,3);
    for(unsigned i=0;i<sizeof(m3_vectors);i++)m3_vectors[i]=(unsigned char)(i*7+i/32+1);
    const unsigned char *starts[]={m3_load_code,m3_store_code,m3_rmw_code,
        m3_vector_code,m3_x87_code,m3_split_code,m3_rep_code,m3_load_code,0,
        m3_deadload_code,m3_deadrmw_code};
    const unsigned char *ends[]={m3_load_end,m3_store_end,m3_rmw_end,
        m3_vector_end,m3_x87_end,m3_split_end,m3_rep_end,m3_load_end,0,
        m3_deadload_end,m3_deadrmw_end};
    const char *names[]={"load","store","rmw","vector","x87-helper",
        "split-store","rep-progress","retry","fetch-straddle","deadflags-load","deadflags-rmw"};
    int fails=0;
    for(mode=0;mode<11;mode++) {
        cell=names[mode]; seen=errors=0;
        m3_event("exact",cell,"begin");
        m3_require(m3_call(74,(i64)code,2*M3_PAGE,3)==0);
        m3_require(m3_call(74,(i64)(memory+M3_PAGE),M3_PAGE,3)==0);
        memset(memory,0x5a,2*M3_PAGE); memset(destination,0xa5,32);
        if(mode==8) {
            /* Own MOV encoding crosses the page: 48 | 8b 06 c3. */
            code[M3_PAGE-1]=0x48; code[M3_PAGE]=0x8b;
            code[M3_PAGE+1]=0x06; code[M3_PAGE+2]=0xc3;
            m3_entry=code+M3_PAGE-1;
        } else {
            memcpy(code,starts[mode],(u64)ends[mode]-(u64)starts[mode]); m3_entry=code;
        }
        m3_require(m3_call(74,(i64)code,2*M3_PAGE,5)==0);
        for(unsigned i=0;i<16;i++)m3_expected[i]=0x110101UL+i*0x10101UL;
        m3_expected[6]=(u64)(memory+M3_PAGE);
        m3_expected[7]=(u64)destination;
        if(mode==5)m3_expected[6]-=4;
        if(mode==6) { m3_expected[6]-=16; m3_expected[1]=32; }
        if(mode==8)m3_expected[6]=(u64)memory;
        m3_flags_input=mode==6 ? 0xad7 : 0xed7; /* REP walks forward. */
        fault_flags=mode>=9 ? 0xc94 : m3_flags_input;
        /* Warm the tested high-address unit before revoking access. H must
         * still require actual tier/execution and exact access-site proof. */
        m3_probe();
        memset(memory,0x5a,2*M3_PAGE); memset(destination,0xa5,32);
        memcpy(original,memory+M3_PAGE-16,16);
        memset(original+16,0xa5,16);
        fault_pc=(u64)m3_entry;
        if(mode==9)fault_pc+=(u64)m3_deadload_fault-(u64)m3_deadload_code;
        if(mode==10)fault_pc+=(u64)m3_deadrmw_fault-(u64)m3_deadrmw_code;
        fault_addr=mode==8 ? (u64)(code+M3_PAGE) : (u64)(memory+M3_PAGE);
        if(mode==8)m3_require(m3_call(74,(i64)(code+M3_PAGE),M3_PAGE,0)==0);
        else m3_require(m3_call(74,(i64)(memory+M3_PAGE),M3_PAGE,0)==0);
        m3_probe();
        if(mode==6) { m3_expected[1]=16; m3_expected[6]+=16; m3_expected[7]+=16; }
        if(mode==7)m3_expected[0]=0x5a5a5a5a5a5a5a5aUL;
        if(mode>=9)m3_expected[0]=0x80000000UL;
        int ok=seen==1 && !errors && m3_equal(m3_after,m3_expected,sizeof(m3_after)) &&
            !((m3_flags_after^fault_flags)&M3_FLAGS_MASK) &&
            fp_same(m3_fp_after,m3_fp_expected);
        if(m3_has_avx)ok &= m3_equal(m3_vectors,m3_vectors_after,sizeof(m3_vectors));
        if(!ok && !errors)m3_diagnostic("exact",cell,"continuation-state");
        m3_event("exact",cell,"continuation");
        fails+=m3_result("exact",cell,ok);
    }
    return fails;
}
M3_MAIN(run_exact)
