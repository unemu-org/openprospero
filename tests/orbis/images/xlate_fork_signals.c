/* SPDX-License-Identifier: BSD-2-Clause
 * Active guest frames survive copying independently of pending admissions.
 * A returning child handler must execute the ordinary guest417 trampoline.
 */
#include "xlate_fork_common.h"
static unsigned char alternate[65536] __attribute__((aligned(16)));
static volatile u64 seen,errors;
static i64 handler_pid=-1,origin_pid;
static unsigned handler_mode,depth;
static unsigned blocked[4]={1U<<29,0,0,0},zero[4];
static void setup_step(const char *name,int ok)
{
    if(!ok) { ff_event(name,"fail"); sys_exit(1); }
}
static int mask_is(unsigned first)
{
    unsigned got[4]={0};
    return !ff_call(340,1,0,(i64)got) && got[0]==first && !got[1] && !got[2] && !got[3];
}
static int pending_is(unsigned first)
{
    unsigned got[4]={0};
    i64 rc=ff_call(343,(i64)got,0,0);
    if(rc)ff_event("pending-query-error","fail");
    else if(got[0]!=first)ff_event((got[0]&(1U<<29)) ? "pending-query-extra" : "pending-query-absent","fail");
    else if(got[1] || got[2] || got[3])ff_event("pending-query-upper","fail");
    return !rc && got[0]==first && !got[1] && !got[2] && !got[3];
}
static void caught(int sig,void *info,void *context)
{
    (void)info; (void)context; __atomic_fetch_add(&seen,1,__ATOMIC_RELAXED);
    if(sig!=30)errors++;
    if(handler_mode==1) {
        unsigned local=0; struct ff_stack ss={0};
        if((u64)&local<(u64)alternate || (u64)&local>=(u64)(alternate+sizeof alternate) ||
            !mask_is(1U<<29) || ff_call(53,0,(i64)&ss,0) || ss.sp!=alternate ||
            ss.size!=sizeof alternate || !(ss.flags&1))errors++;
        handler_pid=ff_fork();
        /* These checks happen inside both copied active frames. */
        if(handler_pid<0 || !mask_is(1U<<29) || ff_call(53,0,(i64)&ss,0) ||
            ss.sp!=alternate || !(ss.flags&1))errors++;
        ff_event("handler-fork","return417");
    } else if(handler_mode==2) {
        if(!mask_is(0))errors++;
        if(!depth) { depth=1; if(ff_call(433,ff_tid(),30,0))errors++; depth=0; }
    }
}
static int pending(void)
{
    ff_event("pending-mask","begin"); seen=errors=0;
    struct ff_action a={caught,0x40,{0}},old={0};
    setup_step("pending-install",!ff_call(416,30,(i64)&a,0));
    setup_step("pending-block",!ff_call(340,1,(i64)blocked,0));
    setup_step("pending-mask-check",mask_is(1U<<29));
    setup_step("pending-send",!ff_call(433,ff_tid(),30,0));
    setup_step("pending-query",pending_is(1U<<29));
    i64 pid=ff_fork();
    if(!pid) {
        int ok=mask_is(1U<<29) && pending_is(0) && !seen &&
            !ff_call(416,30,0,(i64)&old) && old.handler==caught;
        struct ff_action ignored={(void *)1,0,{0}};
        ok &= !ff_call(416,30,(i64)&ignored,0) && !ff_call(340,3,(i64)zero,0) &&
            !ff_call(433,ff_tid(),30,0) && !seen && pending_is(0);
        sys_exit(ok ? 23 : 88);
    }
    int ok=pid>0 && ff_wait(pid,23<<8) && mask_is(1U<<29) && pending_is(1U<<29) && !seen;
    ok &= !ff_call(416,30,0,(i64)&old) && old.handler==caught;
    ok &= !ff_call(340,3,(i64)zero,0) && seen==1 && !errors && pending_is(0);
    return ff_result("pending-mask",ok);
}
static int handler(void)
{
    ff_event("handler-fork","begin"); seen=errors=0; handler_mode=1;
    struct ff_stack ss={alternate,sizeof alternate,0},after={0};
    struct ff_action a={caught,0x41,{0}};
    ff_require(!ff_call(53,(i64)&ss,0,0) && !ff_call(416,30,(i64)&a,0));
    origin_pid=ff_call(20,0,0,0);
    ff_require(!ff_call(433,ff_tid(),30,0));
    int ok=seen==1 && !errors && mask_is(0) && !ff_call(53,0,(i64)&after,0) &&
        after.sp==alternate && after.size==sizeof alternate && !after.flags;
    if(ff_call(20,0,0,0)!=origin_pid) {
        ok &= handler_pid==0 && ff_call(39,0,0,0)==origin_pid;
        ff_event("handler-fork","child-continuation"); sys_exit(ok ? 23 : 89);
    }
    ok &= handler_pid>0 && ff_wait(handler_pid,23<<8);
    ss.sp=0; ss.size=0; ss.flags=4;
    ok &= !ff_call(53,(i64)&ss,0,0);
    handler_mode=0; return ff_result("handler-fork",ok);
}
static int flags(void)
{
    ff_event("action-flags","begin"); seen=errors=0; handler_mode=2;
    struct ff_action a={caught,0x50,{0}},old={0}; /* SIGINFO|NODEFER */
    ff_require(!ff_call(416,30,(i64)&a,0));
    i64 pid=ff_fork();
    if(!pid) {
        int ok=!ff_call(433,ff_tid(),30,0) && seen==2 && !errors && mask_is(0);
        a.flags=0x44; /* SIGINFO|RESETHAND: caught once, then DFL */
        handler_mode=0; seen=0;
        ok &= !ff_call(416,30,(i64)&a,0) && !ff_call(433,ff_tid(),30,0) && seen==1 &&
            !ff_call(416,30,0,(i64)&old) && old.handler==0;
        sys_exit(ok ? 23 : 90);
    }
    int ok=pid>0 && ff_wait(pid,23<<8) && !seen && !ff_call(416,30,0,(i64)&old) &&
        old.handler==caught && (old.flags&0x10);
    handler_mode=0; return ff_result("action-flags",ok);
}
static int no_zombie(int ignore)
{
    const char *cell=ignore ? "sigchld-ignore" : "sigchld-nocldwait";
    ff_event(cell,"begin");
    struct ff_action a={ignore ? (void *)1 : 0,ignore ? 0 : 0x20,{0}};
    ff_require(!ff_call(416,20,(i64)&a,0));
    i64 pid=ff_fork(); if(!pid)sys_exit(23);
    int ok=pid>0,saw=0,status=-1;
    for(unsigned i=0;i<3000;i++) {
        i64 r=ff_call(7,pid,(i64)&status,1);
        if(r==-10) { saw=1; break; }
        if(r!=0) { ok=0; break; } /* A zombie/status is a semantic failure. */
        ff_tick();
    }
    a.handler=0; a.flags=0; ff_require(!ff_call(416,20,(i64)&a,0));
    return ff_result(cell,ok && saw && ff_nochild());
}
static int run(int argc,char **argv)
{
    (void)argv; ff_require(argc==1);
    struct ff_action dfl={0}; ff_require(!ff_call(416,20,(i64)&dfl,0));
    int fails=pending(); fails+=handler(); fails+=flags();
    fails+=no_zombie(1); return fails+no_zombie(0);
}
FF_MAIN(run)
