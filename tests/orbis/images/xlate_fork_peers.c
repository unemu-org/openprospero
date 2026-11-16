/* SPDX-License-Identifier: BSD-2-Clause
 * A stage store announces intent; actual634 establishes blocked read entry.
 */
#include "xlate_fork_common.h"
static volatile u64 ready,stop,heartbeat,completed,errors,secondary_done;
static int pipefd[2];
static i64 initial_tid;
extern void ff_peer_read(i64,void *);
extern char ff_peer_after[];
i64 ff_peer_return;
u64 ff_peer_flags;
__asm__(".text\n.globl ff_peer_read\n.type ff_peer_read,@function\nff_peer_read:\n"
    "mov %rsi,%r8\nmov %r8,%rsi\nmov $1,%edx\nmov $3,%eax\nsyscall\n"
    ".globl ff_peer_after\nff_peer_after:\nmov %rax,ff_peer_return(%rip)\n"
    "pushfq\npopq ff_peer_flags(%rip)\nret\n");
static char byte;
static void reader(void *arg)
{ (void)arg; ff_store(&ready,1); ff_peer_read(pipefd[0],&byte); ff_store(&completed,1); }
static void runner(void *arg)
{
    (void)arg;
    while(!ff_load(&stop))__atomic_fetch_add(&heartbeat,1,__ATOMIC_RELAXED);
}
static int capture(struct sce_thread_context *c)
{
    for(unsigned i=0;i<3000;i++) {
        if(ff_call(632,ff_slots[0].tid,0,0))return 0;
        struct sce_thread_context again;
        int ok=!ff_call(634,ff_slots[0].tid,(i64)c,0) &&
            !ff_call(634,ff_slots[0].tid,(i64)&again,0) && ff_equal(c,&again,sizeof *c);
        if(ok && c->rax==3 && c->rip==(u64)ff_peer_after &&
            c->rdi==(u64)pipefd[0] && c->rsi==(u64)&byte && c->rdx==1)return 1;
        if(ff_call(633,ff_slots[0].tid,0,0) || !ok || ff_load(&completed))return 0;
        ff_tick();
    }
    return 0;
}
static int peers(int held)
{
    const char *cell=held ? "held632" : "blocked-read";
    ready=completed=heartbeat=stop=0; byte=0;
    ff_event(cell,"begin");
    ff_require(ff_pipe(pipefd) && ff_spawn(0,reader,0) && ff_await(&ready,1));
    ff_require(ff_spawn(1,runner,0));
    struct sce_thread_context before,after;
    ff_require(capture(&before));
    if(!held)ff_require(!ff_call(633,ff_slots[0].tid,0,0));
    u64 h=ff_load(&heartbeat);
    i64 pid=ff_fork();
    if(!pid) {
        int ok=ff_tid()>0 && ff_call(433,ff_slots[0].tid,0,0)==-3 &&
            ff_call(433,ff_slots[1].tid,0,0)==-3 && !ff_load(&completed);
        ff_event(cell,"child-continuation"); sys_exit(ok ? 23 : 86);
    }
    int ok=pid>0 && ff_wait(pid,23<<8) && !ff_load(&completed);
    if(held)ok &= !ff_call(634,ff_slots[0].tid,(i64)&after,0) && ff_equal(&before,&after,sizeof before);
    const char go='G'; ok &= ff_call(4,pipefd[1],(i64)&go,1)==1;
    if(held) {
        for(unsigned j=0;j<20;j++)ff_tick();
        ok &= !ff_load(&completed) && !ff_call(634,ff_slots[0].tid,(i64)&after,0) &&
            ff_equal(&before,&after,sizeof before);
        ok &= !ff_call(633,ff_slots[0].tid,0,0);
    }
    ff_require(ff_await(&completed,1)); ff_join(0);
    for(unsigned j=0;j<3000 && ff_load(&heartbeat)==h;j++)ff_tick();
    ok &= ff_load(&heartbeat)>h && ff_peer_return==1 && !(ff_peer_flags&1) && byte=='G';
    ff_store(&stop,1); ff_join(1);
    ok &= !ff_call(6,pipefd[0],0,0) && !ff_call(6,pipefd[1],0,0) && ff_nochild();
    ff_event(cell,"parent-continuation"); return ff_result(cell,ok);
}
static void secondary(void *arg)
{
    (void)arg; i64 caller=ff_tid(),parent=ff_call(20,0,0,0);
    u64 oldfs=0,word=0x574f524b4552UL,base=(u64)&word;
    ff_require(!ff_call(165,128,(i64)&oldfs,0) && !ff_call(165,129,(i64)&base,0));
    i64 pid=ff_fork();
    u64 inherited=0; __asm__ volatile("mov %%fs:0,%0" : "=r"(inherited));
    int tls_ok=inherited==word;
    ff_require(!ff_call(165,129,(i64)&oldfs,0));
    if(!pid) {
        int ok=tls_ok && ff_tid()!=caller && ff_call(39,0,0,0)==parent &&
            ff_call(433,initial_tid,0,0)==-3;
        ff_event("secondary","child-continuation"); sys_exit(ok ? 23 : 87);
    }
    if(!tls_ok || pid<=0 || !ff_wait(pid,23<<8) || ff_tid()!=caller)ff_store(&errors,1);
    ff_store(&secondary_done,1);
}
static int run(int argc,char **argv)
{
    (void)argv; ff_require(argc==1); int fails=peers(0)+peers(1);
    initial_tid=ff_tid(); ff_event("secondary","begin");
    ff_require(ff_spawn(2,secondary,0));
    /* The nested ff_wait allows 5000 one-ms ticks. Reserve another 25000
     * ticks for fork/rebuild and cold units under the 100-ms compile hold.
     * The outer observer watchdog still bounds the whole leg independently. */
    if(!ff_await_ticks(&secondary_done,1,30000)) {
        out("M3T3-SETUP secondary await failed\n"); sys_exit(95);
    }
    ff_join(2);
    return fails+ff_result("secondary",!ff_load(&errors) && ff_nochild());
}
FF_MAIN(run)
