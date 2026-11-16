/* SPDX-License-Identifier: BSD-2-Clause
 * Targeted guest signals from an owned thread during a syscall-free chain.
 * R/H separately forces compilation-critical-section deferral and tier proof.
 */
#include "xlate_signal_common.h"
volatile unsigned m3_async_seen,m3_async_progress,m3_async_stop;
static volatile unsigned ready,errors;
static i64 target;
extern void m3_async_spin(void);
extern char m3_spin_a[],m3_spin_b[],m3_spin_c[],m3_spin_d[],m3_spin_e[],m3_spin_f[];
__asm__(
".text\n.globl m3_async_spin\nm3_async_spin:\n"
"push %r12\npush %r13\nmov $0x121212,%r12d\nmov $0x131313,%r13d\n"
"pushq $0x246\npopfq\n"
".globl m3_spin_a\nm3_spin_a: mov m3_async_seen(%rip),%eax\n"
".globl m3_spin_b\nm3_spin_b: mov %eax,m3_async_progress(%rip)\n"
".globl m3_spin_c\nm3_spin_c: cmpl $0,m3_async_stop(%rip)\n"
".globl m3_spin_d\nm3_spin_d: je m3_spin_e\n"
"jmp 1f\n"
".globl m3_spin_e\nm3_spin_e: jmp m3_spin_f\n"
".globl m3_spin_f\nm3_spin_f: jmp m3_spin_a\n"
"1: pop %r13\npop %r12\nret\n");
static void caught(int sig, void *info, void *context)
{
    struct sce_signal_context *u=context;
    const u64 pcs[]={(u64)m3_spin_a,(u64)m3_spin_b,(u64)m3_spin_c,
        (u64)m3_spin_d,(u64)m3_spin_e,(u64)m3_spin_f};
    int boundary=0;
    for(unsigned i=0;i<6;i++)boundary|=u->rip==pcs[i];
    if(sig!=30 || !info || !boundary || u->r12!=0x121212 || u->r13!=0x131313 ||
        (u->rflags&M3_FLAGS_MASK)!=0x44)errors++;
    m3_event("async","spin","handler");
    m3_event("async","spin","return417");
    unsigned n=m3_load(&m3_async_seen)+1;
    if(n==3)m3_store(&m3_async_stop,1);
    m3_store(&m3_async_seen,n);
}
static void sender(void *unused)
{
    (void)unused;
    m3_require(m3_wait(&ready,1));
    for(unsigned i=0;i<3;i++) {
        m3_require(m3_wait(&m3_async_progress,i));
        m3_require(m3_call(433,target,30,0)==0);
        m3_require(m3_wait(&m3_async_seen,i+1));
    }
    m3_thread_exit();
}
static int run_async(void)
{
    struct m3_action a={caught,M3_SIGINFO,{0}};
    m3_require(!m3_install(30,&a,0)); target=m3_tid();
    m3_async_progress=~0U; /* First progress=0 proves entry into the chain. */
    m3_event("async","spin","begin");
    m3_require(m3_spawn(sender)); m3_store(&ready,1);
    m3_async_spin(); m3_join();
    m3_event("async","spin","continuation");
    return m3_result("async","spin",m3_load(&m3_async_seen)==3 && !errors);
}
M3_MAIN(run_async)
