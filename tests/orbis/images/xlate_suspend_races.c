/* SPDX-License-Identifier: BSD-2-Clause
 * Native outer-driver rendezvous. FDs are inherited private pipes, never
 * stdout; identities are fresh owned threads, not hardcoded TIDs/addresses.
 * The driver must bind commands to actual kernel admission/token evidence.
 */
#include "xlate_suspend_common.h"
static volatile u64 heartbeat,stop,owner_entered,owner_returned;
static volatile u64 wait_mode,completions,target_error;
static int pipefd[2];
/* thr_new needs only ABI stack alignment. Page alignment opens a hole before
 * BSS that the SDK converter omits when computing the public image's LOAD. */
static unsigned char owner_stack[65536] __attribute__((aligned(16)));
static volatile i64 owner_tid,owner_done,owner_rc;
static char read_byte;
extern void sf_race_read(int,void *);
__asm__(
".text\n.globl sf_race_read\n.type sf_race_read,@function\nsf_race_read:\n"
"mov $3,%eax\nmov $1,%edx\nsyscall\n"
".globl sf_race_read_after\nsf_race_read_after:\n"
"jc 1f\ncmp $1,%rax\nje 2f\n1: movq $1,target_error(%rip)\n2: ret\n");
static void target(void *unused)
{
    (void)unused;
    unsigned mask[4]={~0U,~0U,~0U,~0U};
    sf_require(!sf_call(340,3,(i64)mask,0));
    while(!sf_load(&stop)) {
        u64 mode=__atomic_exchange_n(&wait_mode,0,__ATOMIC_ACQ_REL);
        if(mode==1) {
            sf_race_read(pipefd[0],&read_byte);
            if(read_byte!='G')sf_store(&target_error,1);
            __atomic_fetch_add(&completions,1,__ATOMIC_RELEASE);
        }
        __atomic_fetch_add(&heartbeat,1,__ATOMIC_RELEASE);
    }
}
static void owner(void *unused)
{
    (void)unused; sf_store(&owner_entered,1);
    owner_rc=sf_suspend(); sf_store(&owner_returned,1);
    sf_call(431,(i64)&owner_done,0,0); sys_exit(1);
}
static i64 decimal(const char *s)
{
    i64 n=0; if(!*s)return -1;
    while(*s) { if(*s<'0' || *s>'9' || n>214748364)return -1; n=n*10+*s++-'0'; }
    return n<=2147483647 ? n : -1;
}
static int word(const char *a,const char *b)
{ return slen(a)==slen(b) && sf_equal(a,b,slen(a)); }
static int make_pipe(void)
{
    i64 a=42,b; unsigned char f;
    __asm__ volatile("syscall\nsetc %2" : "+a"(a),"=d"(b),"=r"(f)
        : : "rcx","r11","r8","r9","r10","memory","cc");
    pipefd[0]=a; pipefd[1]=b; return !f;
}
static int run_races(int argc,char **argv)
{
    if(argc!=4 || !(word(argv[1],"victim") || word(argv[1],"internal-target")))
        return sf_result("setup",0);
    i64 commands=decimal(argv[2]),identities=decimal(argv[3]);
    sf_require(commands>=3 && identities>=3 && commands!=identities);
    if(word(argv[1],"internal-target")) {
        i64 self=sf_tid(),id=0; struct sce_thread_context c;
        sf_event("internal-target","begin");
        sf_require(sf_call(4,identities,(i64)&self,sizeof self)==sizeof self);
        sf_require(sf_call(3,commands,(i64)&id,sizeof id)==sizeof id);
        sf_require(id>0);
        int ok=1;
        for(int n=632;n<=634;n++)ok &= sf_call(n,id,(i64)&c,0)==-3;
        return sf_result("internal-target",ok);
    }
    sf_event("lifecycle-driver","begin");
    sf_require(make_pipe() && sf_spawn(target));
    i64 ids[2]={sf_tid(),sf_target_tid};
    sf_require(sf_call(4,identities,(i64)ids,sizeof ids)==sizeof ids);
    for(unsigned count=0;count<4096;count++) {
        char command=0;
        sf_require(sf_call(3,commands,(i64)&command,1)==1);
        i64 response=0;
        if(command=='S')response=sf_suspend();
        else if(command=='R')response=sf_resume();
        else if(command=='B')sf_store(&wait_mode,1);
        else if(command=='C') {
            const char go='G'; response=sf_call(4,pipefd[1],(i64)&go,1)==1 ? 0 : -999;
        }
        else if(command=='N')response=(i64)sf_load(&completions);
        else if(command=='G') {
            struct sce_thread_context a,b;
            response=sf_get(&a);
            if(!response) {
                u64 before=sf_load(&heartbeat); sf_tick();
                if(sf_get(&b) || !sf_equal(&a,&b,sizeof a) ||
                    sf_load(&heartbeat)!=before)response=-999;
            }
        } else if(command=='O') {
            sf_require(!owner_tid);
            struct sf_thread p={.entry=owner,.stack=owner_stack,.stack_size=sizeof owner_stack,
                .ctid=&owner_tid,.ptid=&owner_tid};
            response=sf_call(455,(i64)&p,sizeof p,0);
            if(!response)sf_require(sf_await(&owner_entered,1));
            /* This is only a thread identity, NOT proof that632 is admitted. */
            if(!response)response=owner_tid;
        } else if(command=='J') {
            sf_require(sf_await(&owner_returned,1));
            for(unsigned i=0;i<3000 && sf_call(433,owner_tid,0,0)!=-3;i++)sf_tick();
            sf_require(sf_call(433,owner_tid,0,0)==-3);
            response=owner_rc;
            owner_tid=owner_done=owner_entered=owner_returned=0;
        } else if(command=='X')sys_exit(0);
        else if(command=='T') {
            sf_require(!owner_tid);
            sf_store(&stop,1); sf_join();
            sf_event("lifecycle-driver","continuation");
            return sf_result("lifecycle-driver",!sf_load(&target_error));
        } else sf_require(0);
        /* One response per command. A nonzero response stays a real result;
         * the external scenario must assert its specified errno. */
        sf_require(sf_call(4,identities,(i64)&response,sizeof response)==sizeof response);
    }
    return sf_result("lifecycle-driver",0);
}
SF_MAIN(run_races)
