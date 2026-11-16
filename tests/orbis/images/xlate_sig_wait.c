/* SPDX-License-Identifier: BSD-2-Clause
 * A pipe keeps the read blocked until after its handler was observed.
 * Delay is only scheduling assistance: the handler checks the exact syscall
 * image and fails if the signal did not interrupt the intended read.
 */
#include "xlate_signal_common.h"
static int pipefd[2];
static volatile unsigned ready,handled,errors;
static unsigned mode;
static i64 target;
static const char *cell;
static u64 expected_buffer;
u64 m3_wait_result,m3_wait_flags;
extern void m3_wait_read(int, char *);
extern char m3_wait_syscall[],m3_wait_after[];
__asm__(
".text\n.globl m3_wait_read\nm3_wait_read:\n"
"mov $3,%eax\nmov $1,%edx\nclc\n"
".globl m3_wait_syscall\nm3_wait_syscall: syscall\n"
".globl m3_wait_after\nm3_wait_after:\n"
"mov %rax,m3_wait_result(%rip)\npushfq\npopq m3_wait_flags(%rip)\nret\n");
static void caught(int sig, void *info, void *context)
{
    struct sce_signal_context *u=context;
    if(sig!=30 || !info || u->rdi!=(u64)pipefd[0] || u->rsi!=expected_buffer || u->rdx!=1)errors++;
    if(!mode) {
        if(u->rip!=(u64)m3_wait_after || u->rax!=4 || !(u->rflags&1))errors++;
    } else {
        if(u->rip!=(u64)m3_wait_syscall || u->rax!=3)errors++;
        if(mode==2) { u->rip=(u64)m3_wait_after; u->rax=0x71; u->rflags&=~1UL; }
    }
    m3_event("wait",cell,"handler");
    m3_event("wait",cell,"return417"); m3_store(&handled,1);
}
static void sender(void *unused)
{
    (void)unused; m3_require(m3_wait(&ready,1));
    for(unsigned j=0;j<20;j++)m3_tick();
    m3_require(m3_call(433,target,30,0)==0);
    m3_require(m3_wait(&handled,1));
    const char byte='G';
    m3_require(m3_call(4,pipefd[1],(i64)&byte,1)==1);
    m3_thread_exit();
}
static int make_pipe(void)
{
    i64 a=42,b; unsigned char f;
    __asm__ volatile("syscall\nsetc %2" : "+a"(a),"=d"(b),"=r"(f)
        : : "rcx","r11","r8","r9","r10","memory","cc");
    pipefd[0]=(int)a; pipefd[1]=(int)b; return !f;
}
static int run_wait(void)
{
    const char *names[]={"eintr","restart","restart-edit"}; int fails=0;
    target=m3_tid();
    for(mode=0;mode<3;mode++) {
        cell=names[mode]; ready=handled=errors=0;
        struct m3_action a={caught,M3_SIGINFO|(mode ? M3_RESTART : 0),{0}};
        m3_require(!m3_install(30,&a,0) && make_pipe());
        m3_event("wait",cell,"begin"); m3_require(m3_spawn(sender));
        char byte=0; expected_buffer=(u64)&byte;
        m3_store(&ready,1); m3_wait_read(pipefd[0],&byte); m3_join();
        int ok=!errors && handled==1;
        if(mode==1)ok &= m3_wait_result==1 && !(m3_wait_flags&1) && byte=='G';
        else {
            ok &= !mode ? m3_wait_result==4 && (m3_wait_flags&1) :
                m3_wait_result==0x71 && !(m3_wait_flags&1);
            ok &= byte==0 && m3_call(3,pipefd[0],(i64)&byte,1)==1 && byte=='G';
        }
        m3_require(m3_call(6,pipefd[0],0,0)==0 && m3_call(6,pipefd[1],0,0)==0);
        m3_event("wait",cell,"continuation"); fails+=m3_result("wait",cell,ok);
    }
    return fails;
}
M3_MAIN(run_wait)
