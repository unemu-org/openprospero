/* Own Orbis signal oracle: raw 416 and, with staged firmware, real libkernel
 * sigaction. No signal producers are enabled by this test (self uses 433).
 * See docs/research/s28-signal-frame.md for the measured frame layout. */
#include "sce_test.h"
#include <compat/sce/sce_signal_context.h>

struct action { void (*handler)(int, void *, void *); int flags; unsigned mask[4]; };
struct altstack { void *sp; u64 size; int flags; };
static int fails;
/* External names are used by our own assembly below, in both link modes. */
u64 signal_expected_rsp, signal_observed[4];
static u64 expected_fsbase;
unsigned signal_avx;
static volatile unsigned seen, handler_errors, on_alt;
static unsigned char alternate[32768] __attribute__((aligned(64)));
static const u64 pattern[4] __attribute__((used)) = {0x13579bdf2468ace0UL, 0x0123456789abcdefUL,
                               0xfedcba9876543210UL, 0x55aa33cc77ee11ddUL};
extern void signal_fault(void);
extern char signal_fault_pc[], signal_recovery_pc[];
void *memcpy(void *to, const void *from, u64 n)
{
    unsigned char *d=to;const unsigned char *s=from;
    while(n--)*d++=*s++;
    return to;
}
static void check(int ok, const char *name)
{
    out(ok ? "ok   " : "FAIL ");out(name);out("\n");if(!ok)fails++;
}
static unsigned avx_available(void)
{
    unsigned a=1,b,c,d;
    __asm__ volatile("cpuid" : "+a"(a),"=b"(b),"=c"(c),"=d"(d));
    if((c & 0x1c000000U)!=0x1c000000U)return 0;
    __asm__ volatile("xgetbv" : "=a"(a),"=d"(d) : "c"(0));
    return (a&6)==6;
}
static void reject(struct sce_signal_context *uc, int expected)
{
    int f;i64 r=sc6(417,(i64)uc,0,0,0,0,0,&f);
    if(!f || r!=expected)handler_errors++;
}
static void handler(int sig, void *info, void *context)
{
    struct sce_signal_context *uc=context, bad;
    unsigned mask[4]={0};int f;
    seen++;
    if(sig==11) {
        if(uc->rip!=(u64)signal_fault_pc || uc->rsp!=signal_expected_rsp ||
            uc->len!=0x480 || uc->flags!=1 || ((u64)uc&63)!=0x10 ||
            (char *)info!=(char *)uc+0x500 || !info || *(int *)info!=11 ||
            *(int *)((char *)info+8)!=1 ||
            *(u64 *)((char *)info+0x18)!=0)handler_errors++;
        if(uc->fsbase!=expected_fsbase || uc->uc_stack.flags!=4 ||
            uc->uc_stack.sp || uc->uc_stack.size || uc->uc_link ||
            uc->fpformat!=0x10002 ||
            (uc->ownedfp!=0x20001 && uc->ownedfp!=0x20002))handler_errors++;
        const u64 *xmm15=(const u64 *)(uc->fpstate+0x190);
        const u64 *ymm15=(const u64 *)(uc->ymm_hi128+0xf0);
        if(xmm15[0]!=pattern[0] || xmm15[1]!=pattern[1] ||
            (signal_avx && (ymm15[0]!=pattern[2] || ymm15[1]!=pattern[3] ||
            (uc->xstate_bv&7)!=7)))handler_errors++;
        for(unsigned i=0;i<sizeof(uc->unknown);i++)if(uc->unknown[i])handler_errors++;
        uc->rip=(u64)signal_recovery_pc;
    } else if(sig!=30)handler_errors++;
    if(on_alt && (uc->uc_stack.sp!=(u64)alternate ||
        uc->uc_stack.size!=sizeof(alternate) || uc->uc_stack.flags!=0))handler_errors++;
    if(on_alt && ((u64)&mask<(u64)alternate ||
        (u64)&mask>=(u64)alternate+sizeof(alternate)))handler_errors++;
    sc6(340,1,0,(i64)mask,0,0,0,&f);
    if(f || !(mask[0]&(1U<<30)) || !(mask[0]&(1U<<(sig-1))))handler_errors++;
    /* Prove sigreturn restores the saved mask even if the handler unmasks. */
    unsigned zero[4]={0};
    sc6(340,3,(i64)zero,0,0,0,0,&f);if(f)handler_errors++;
    reject(0,14);
    bad=*uc;bad.len=0;reject(&bad,22);
    bad=*uc;bad.flags=0x80000000U;reject(&bad,22);
    bad=*uc;bad.cs=0x10003;reject(&bad,22);
    bad=*uc;bad.ss=0x10003;reject(&bad,22);
    bad=*uc;bad.cs=0xffffffffffff0003UL;reject(&bad,22);
    bad=*uc;bad.ss=0xffffffffffff0003UL;reject(&bad,22);
    bad=*uc;bad.rflags^=0x3000;reject(&bad,22); /* IOPL */
    bad=*uc;bad.fpformat=0xdead;reject(&bad,22);
    bad=*uc;bad.ownedfp=0xdead;reject(&bad,22);
    /* Only x87/SSE/AVX fit the measured inline image. */
    if(uc->xstate_bv) { /* Legacy-only hosts ignore the extension. */
        bad=*uc;bad.xstate_bv|=1UL<<9;reject(&bad,22);
    }
    if(signal_avx)__asm__ volatile("vpxor %%ymm15,%%ymm15,%%ymm15" ::: "ymm15");
    else __asm__ volatile("pxor %%xmm15,%%xmm15" ::: "xmm15");
}
static int install(int sig, struct action *a, struct action *old)
{
#ifdef IPMI_PUBLIC_ENTRY
    extern int sigaction(int, const struct action *, struct action *);
    return sigaction(sig,a,old);
#else
    int f;i64 r=sc6(416,sig,(i64)a,(i64)old,0,0,0,&f);return f ? -1 : (int)r;
#endif
}
static int run_signal_frame(void)
{
    struct action a={handler,0x40,{0}}, oldsegv,oldusr;
    unsigned before[4]={1U<<30,0,0,0}, oldmask[4], after[4];
    struct altstack stk={alternate,sizeof(alternate),0}, oldstk;
    int f;i64 tid=0;
    signal_avx=avx_available();
    check(!install(11,&a,&oldsegv) && !install(30,&a,&oldusr),
          "Sony signal handlers installed");
    if(fails)return fails;
    sc6(340,3,(i64)before,(i64)oldmask,0,0,0,&f);
    check(!f,"Sony signal mask setup");
    if(fails)return fails;
    sc6(165,128,(i64)&expected_fsbase,0,0,0,0,&f);
    check(!f,"Sony signal saved FS base setup");
    signal_fault();
    sc6(340,1,0,(i64)after,0,0,0,&f);
    unsigned vectors=signal_observed[0]==pattern[0] && signal_observed[1]==pattern[1];
    if(signal_avx)vectors &= signal_observed[2]==pattern[2] && signal_observed[3]==pattern[3];
    else out("# AVX unavailable: checked XMM15, YMM upper half skipped\n");
    check(!f && seen==1 && !handler_errors && vectors &&
          after[0]==before[0] && !after[1] && !after[2] && !after[3],
          "417 Sony signal context returns to edited RIP with preserved state");
    sc6(53,(i64)&stk,(i64)&oldstk,0,0,0,0,&f);
    check(!f,"Sony alternate stack setup");
    a.flags|=1; /* SA_ONSTACK */
    on_alt=1;
    check(!install(30,&a,0),"Sony self signal uses alternate stack");
    sc6(432,(i64)&tid,0,0,0,0,0,&f);
    if(f || tid<=0)return 1;
    /* CPUID leaves a CPU-specific APIC byte in RBX. A partial SETC in
     * inlined sc6 need not clear its high bits. Author the saved image. */
    extern i64 signal_self(i64);
    i64 r=signal_self(tid); f=r!=0;
    check(!f && r==0 && seen==2 && !handler_errors,
          "433 self signal handler returns normally through 417");
    sc6(340,1,0,(i64)after,0,0,0,&f);
    check(!f && after[0]==before[0] && !after[1] && !after[2] && !after[3],
          "Sony self signal restores original mask");
    on_alt=0;
    sc6(53,(i64)&oldstk,0,0,0,0,0,&f);if(f)fails++;
    sc6(340,3,(i64)oldmask,0,0,0,0,&f);if(f)fails++;
    if(install(11,&oldsegv,0) || install(30,&oldusr,0))fails++;
    check(!fails,"Sony signal frame complete");
    return fails;
}
#ifdef IPMI_PUBLIC_ENTRY
int main(int argc,char **argv)
{
    (void)argc;(void)argv;
    return run_signal_frame();
}
#else
int main(long *ap) { (void)ap;return run_signal_frame(); }
#endif

/* Use assembly for a defined faulting instruction, exact saved RSP, all
 * callee-saved GPRs (including RBP), and vectors live across the exception.
 * C can freely use those registers outside this boundary. */
__asm__(
".text\n"
".globl signal_fault\n"
".type signal_fault,@function\n"
"signal_fault:\n"
"push %rbp\n push %rbx\n push %r12\n push %r13\n push %r14\n push %r15\n"
"mov $0x61,%ebp\n mov $0x62,%ebx\n mov $0x63,%r12d\n"
"mov $0x64,%r13d\n mov $0x65,%r14d\n mov $0x66,%r15d\n"
"mov %rsp,signal_expected_rsp(%rip)\n"
"mov $-128,%rdx\n"
"4: movq $0x77335511,(%rsp,%rdx)\n add $8,%rdx\n jne 4b\n"
"movdqu pattern(%rip),%xmm15\n"
"cmpl $0,signal_avx(%rip)\n je 1f\n vmovdqu pattern(%rip),%ymm15\n"
"1: xor %eax,%eax\n"
".globl signal_fault_pc\nsignal_fault_pc: mov (%rax),%eax\n"
/* Falling through the fault is a failure: handler must select this label. */
"ud2\n"
".globl signal_recovery_pc\nsignal_recovery_pc:\n"
"cmp $0x61,%rbp\n jne 3f\n cmp $0x62,%rbx\n jne 3f\n"
"cmp $0x63,%r12\n jne 3f\n cmp $0x64,%r13\n jne 3f\n"
"cmp $0x65,%r14\n jne 3f\n cmp $0x66,%r15\n jne 3f\n"
"mov $-128,%rdx\n"
"5: cmpq $0x77335511,(%rsp,%rdx)\n jne 3f\n add $8,%rdx\n jne 5b\n"
"movdqu %xmm15,signal_observed(%rip)\n"
"cmpl $0,signal_avx(%rip)\n je 2f\n"
"vmovdqu %ymm15,signal_observed(%rip)\n vzeroupper\n jmp 2f\n"
"3: movl $1,handler_errors(%rip)\n"
"2: pop %r15\n pop %r14\n pop %r13\n pop %r12\n pop %rbx\n pop %rbp\n ret\n"
".size signal_fault,.-signal_fault\n");

__asm__(
".text\n.globl signal_self\n.type signal_self,@function\n"
"signal_self:\npush %rbx\nmov $0x6262,%ebx\nmov $433,%eax\n"
"mov $30,%esi\nxor %edx,%edx\nxor %r10d,%r10d\n"
"xor %r8d,%r8d\nxor %r9d,%r9d\nsyscall\npop %rbx\nret\n"
".size signal_self,.-signal_self\n");
