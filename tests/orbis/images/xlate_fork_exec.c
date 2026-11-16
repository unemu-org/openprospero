/* SPDX-License-Identifier: BSD-2-Clause
 * Every Sony destination below needs an explicit E/H selection. A helper's
 * stdout identifies fixture entry; only the observer proves translated entry.
 */
#include "xlate_fork_common.h"
#ifdef FF_EXEC_HELPER
static int run(int argc,char **argv)
{
    (void)argv; ff_require(argc==1);
    ff_event(FF_EXEC_HELPER,"entry"); return 23;
}
#else
static int destination(const char *cell,const char *path)
{
    ff_event(cell,"begin");
    i64 pid=ff_fork();
    if(!pid) {
        char *args[]={(char *)path,0},*env[]={0};
        ff_call(59,(i64)path,(i64)args,(i64)env); sys_exit(91);
    }
    return ff_result(cell,pid>0 && ff_wait(pid,23<<8) && ff_nochild());
}
static int failure(const char *cell,const char *path,int expected,int badargs)
{
    ff_event(cell,"begin");
    volatile u64 *memory=ff_map(0); memory[0]=0x11223344;
    char *args[]={(char *)path,0},*env[]={0};
    i64 tid=ff_tid(),pid=ff_call(20,0,0,0);
    i64 r=ff_call(59,(i64)path,badargs ? 1 : (i64)args,(i64)env);
    int ok=r==-expected && memory[0]==0x11223344 && ff_tid()==tid && ff_call(20,0,0,0)==pid;
    memory[0]++; ok &= memory[0]==0x11223345 && !ff_call(73,(i64)memory,FF_PAGE,0);
    ff_event(cell,"old-continuation"); return ff_result(cell,ok);
}
static void renewed(void *arg) { ff_store(arg,1); }
static int repetition(void)
{
    ff_event("repeat","begin"); int ok=1;
    for(unsigned i=0;i<FF_REPEAT;i++) {
        i64 pid=ff_fork();
        if(!pid) {
            volatile u64 done=0; void *p=ff_map(0);
            int good=ff_spawn(0,renewed,(void *)&done) && ff_await(&done,1);
            if(good)ff_join(0);
            good &= !ff_call(73,(i64)p,FF_PAGE,0);
            sys_exit(good ? 23 : 92);
        }
        ok &= pid>0 && ff_wait(pid,23<<8);
        volatile u64 done=0;
        ff_require(ff_spawn(0,renewed,(void *)&done) && ff_await(&done,1)); ff_join(0);
        /* A returning failure must leave the reconstructed parent usable. */
        char *args[]={"absent",0},*env[]={0};
        ok &= ff_call(59,(i64)"/root/orbis/m3t3-absent",(i64)args,(i64)env)==-2 && ff_nochild();
    }
    return ff_result("repeat",ok);
}
static int child_failure(void)
{
    /* R/H must arm the real CHILD_REBUILD injection in this leg. An ordinary
     * child reaches exit93 and fails; the fixture cannot forge exit70 proof. */
    ff_event("child-rebuild-failure","begin");
    struct ff_action dfl={0}; ff_require(!ff_call(416,20,(i64)&dfl,0));
    i64 pid=ff_fork(); if(!pid)sys_exit(93);
    return ff_result("child-rebuild-failure",pid>0 && ff_wait(pid,70<<8) && ff_nochild());
}
static int killed(void)
{
    ff_event("signal-death","begin");
    i64 pid=ff_fork();
    if(!pid) { ff_call(433,ff_tid(),9,0); sys_exit(94); }
    return ff_result("signal-death",pid>0 && ff_wait(pid,9) && ff_nochild());
}
static int postcommit(void)
{
    /* E/H configure an actual translator load/map failure after replacement.
     * A missing translator is the separate precommit test, never this cell. */
    /* The native H driver changes the translator vnode only while this
     * root is stopped. PREATTACHED guarantees no startup stop can alias it. */
    ff_require(!ff_call(433,ff_tid(),17,0));
    ff_event("exec-postcommit","begin");
    i64 pid=ff_fork();
    if(!pid) {
        char *args[]={"/root/orbis/xlate_fork_translated",0},*env[]={0};
        ff_call(59,(i64)args[0],(i64)args,(i64)env); sys_exit(97);
    }
    /* Native SIGABRT may set the core bit. Do not mask other status bits. */
    int status=-1,ok=0;
    for(unsigned i=0;pid>0 && i<5000;i++) {
        i64 r=ff_call(7,pid,(i64)&status,1);
        if(r==pid) { ok=status==6 || status==(6|128); break; }
        if(r<0 && r!=-4)break;
        ff_tick();
    }
    return ff_result("exec-postcommit",ok && ff_nochild());
}
static int run(int argc,char **argv)
{
    if(argc==2 && ff_selected(argv[1],"child-rebuild-failure"))return child_failure();
    if(argc==2 && ff_selected(argv[1],"postcommit"))return postcommit();
    if(argc==2 && ff_selected(argv[1],"unselected"))
        return failure("exec-unselected","/root/orbis/xlate_fork_unselected",8,0);
    if(argc==2 && ff_selected(argv[1],"missing-translator")) {
        ff_require(!ff_call(433,ff_tid(),17,0));
        return failure("exec-missing-translator","/root/orbis/xlate_fork_translated",8,0);
    }
    ff_require(argc==1);
    int fails=0;
    fails+=failure("exec-enoent","/root/orbis/m3t3-absent",2,0);
    fails+=failure("exec-efault","/root/orbis/xlate_fork_translated",14,1);
    fails+=failure("exec-enoexec","/root/orbis/xlate_fork_invalid",8,0);
    fails+=destination("exec-native","/root/orbis/xlate_fork_native");
    fails+=destination("exec-translated","/root/orbis/xlate_fork_translated");
    fails+=destination("exec-oracle","/root/orbis/xlate_fork_oracle");
    fails+=killed(); fails+=repetition(); return fails;
}
#endif
FF_MAIN(run)
