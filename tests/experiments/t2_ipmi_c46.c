/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * exp-host budget-us 60000000
 * Owner-approved ACTIVE C4/C6, 2026-10-24. PS4 11.00 only. NEVER auto-send.
 * All endpoints, flags, messages and KIDs belong to this invocation.
 * Normal LoadStartModule/Dlsym, no hooks, identity changes or Sony endpoints.
 * Original ClientImpl/SessionImpl constructors + public methods; raw lifecycle
 * supplies exact configs/KIDs without invoking public factory error paths.
 * READ provenance and result decision table: docs/research/t2-ipmi-step46.md.
 * No expected fixture: BUILD verified; retail semantics remain unmeasured.
 *
 * ps4-abi table
 */
#include "dynlib_common.h"

typedef ps4abi_u64 Q;
typedef ps4abi_u32 W;
#define GUARD 0x725149504d493436UL
#define SENT 0xa5a5a5a5U
#define QSENT 0xa5a5a5a5a5a5a5a5UL
#define COOKIE 0xdeadbadecafebeafUL
#define LIMIT 2048U
#define LOAD(p) __atomic_load_n(&(p), __ATOMIC_ACQUIRE)
#define STORE(p,v) __atomic_store_n(&(p), (v), __ATOMIC_RELEASE)
struct word { W pre; int value; W post; };
struct quad { Q pre, value, post; };
struct window { Q pre[2]; unsigned char data[1280]; Q post[2]; };
struct identity { Q pre; unsigned char data[256]; Q post; };
struct clocktime { long sec, nsec; };
struct result { long rax; int cf, result, pub, err; Q us,start;unsigned seq; };
struct api {
    void (*client_ctor)(void *), (*session_ctor)(void *);
    void (*client_dtor)(void *), (*session_dtor)(void *);
    int (*poll)(void *,unsigned,Q,unsigned,Q *);
    int (*wait)(void *,unsigned,Q,unsigned,Q *,unsigned *);
    int (*set)(void *,unsigned,Q);
    int (*get)(void *,unsigned,void *,Q *,Q,unsigned *);
    int (*try_get)(void *,unsigned,void *,Q *,Q);
    int (*send)(void *,unsigned,const void *,Q,unsigned *);
    int (*try_send)(void *,unsigned,const void *,Q);
};
struct context {
    struct api api;
    Q (*clock)(void);
    int (*pause)(unsigned), (*wall)(int,struct clocktime *);
    int (*thread_create)(void **,const void *,void *(*)(void *),void *,const char *);
    int (*join)(void *,void **,const struct clocktime *);
    void (*exit_process)(int);
    int *(*error)(void);
    Q deadline, active[4];
    unsigned stop_watch, stop_server, server_done, ready, bad, seq;
    unsigned connected[2], disconnected[2], constructed[2], session_constructed[2];
    int server, clients[2], sessions[2];
    struct identity server_obj, client_obj[2], session_obj[2];
    struct window receive, control;
    char name[24];
};
/* Per-invocation mutable data stays on the stack, including all function
 * pointers. No writable globals, pointer tables, relocations or Sony bytes. */
static void fill(void *p,unsigned char v,Q n)
{ unsigned char *b=p; while(n--)*b++=v; }
static void copy(void *d,const void *s,Q n)
{ unsigned char *a=d; const unsigned char *b=s; while(n--)*a++=*b++; }
static W word_at(const void *p,unsigned off)
{ W v;copy(&v,(const unsigned char *)p+off,4);return v; }
static Q quad_at(const void *p,unsigned off)
{ Q v;copy(&v,(const unsigned char *)p+off,8);return v; }
static void putw(void *p,unsigned off,W v) { copy((unsigned char *)p+off,&v,4); }
static void putq(void *p,unsigned off,Q v) { copy((unsigned char *)p+off,&v,8); }
static struct word winit(int value)
{ struct word w={0x12345678,value,0x87654321};return w; }
static int wok(const struct word *w) { return w->pre==0x12345678 && w->post==0x87654321; }
static int qok(const struct quad *q) { return q->pre==GUARD && q->post==GUARD; }
static void init_window(struct window *w)
{ fill(w->data,0xa5,sizeof w->data);w->pre[0]=w->pre[1]=w->post[0]=w->post[1]=GUARD; }
static int window_ok(const struct window *w,unsigned cap)
{
    if(w->pre[0]!=GUARD || w->pre[1]!=GUARD || w->post[0]!=GUARD || w->post[1]!=GUARD)return 0;
    for(unsigned i=cap;i<sizeof w->data;i++)if(w->data[i]!=0xa5)return 0;
    return 1;
}
static void fatal(struct context *c)
{ STORE(c->bad,1);c->exit_process(1);__builtin_trap(); }
static void guards(struct context *c,int ok)
{
    if(!ok) {
        STORE(c->bad,1);
        ps4abi_record("ipmic46","FATAL canary or ownership failure; no matrix.end; process teardown fallback");
        fatal(c);
    }
}
static void *watchdog(void *p)
{
    struct context *c=p;
    while(!LOAD(c->stop_watch)) {
        Q now=c->clock();
        if(now>=c->deadline)fatal(c);
        for(unsigned i=0;i<4;i++) { Q d=LOAD(c->active[i]);if(d && now>=d)fatal(c); }
        c->pause(1000);
    }
    return 0;
}
static void arm(struct context *c,unsigned role) { STORE(c->active[role],c->clock()+2000000); }
static long raw(unsigned op,int kid,int *result,void *args,Q n,int *cf)
{
    long nr=622;
    register long r10 __asm__("r10")=(long)args;
    register Q r8 __asm__("r8")=n;
    register Q r9 __asm__("r9")=COOKIE;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
        : "+a"(nr),"=r"(carry),"+r"(r10),"+r"(r8),"+r"(r9)
        : "D"((Q)op),"S"((long)kid),"d"(result) : "rcx","r11","memory","cc");
    *cf=carry!=0;return nr;
}
static int success(struct result s) { return s.pub ? s.result==0 : !s.cf && s.rax==0 && s.result>=0; }
static unsigned report(struct context *c,const char *test,unsigned role,unsigned op,struct result s)
{
    unsigned seq=__atomic_add_fetch(&c->seq,1,__ATOMIC_RELAXED);
    Q relative=s.start-(c->deadline-50000000);
    if(s.pub)ps4abi_record("ipmic46","seq %u test %s role %u op %x public rc %x errno_snapshot %d raw_channels unobservable start_us %lu us %lu",
        seq,test,role,op,(unsigned)s.result,s.err,relative,s.us);
    else ps4abi_record("ipmic46","seq %u test %s role %u op %x raw rax %ld carry %d errno %ld result32 %x start_us %lu us %lu",
        seq,test,role,op,s.rax,s.cf,s.cf?s.rax:0,(unsigned)s.result,relative,s.us);
    return seq;
}
static struct result invoke(struct context *c,unsigned role,const char *test,unsigned op,int kid,void *args,Q size,int log)
{
    struct word out=winit((int)SENT);
    struct result s={0};
    /* 201 is the sole untimed transport primitive; keep its dispatcher alive
     * through the finite matrix, then 202 + timed join enforce shutdown. */
    if(role==1 && op==0x201)STORE(c->active[role],c->deadline);
    else arm(c,role);
    Q start=c->clock();s.start=start;
    s.rax=raw(op,kid,&out.value,args,size,&s.cf);s.result=out.value;s.us=c->clock()-start;
    guards(c,wok(&out));
    if(log)s.seq=report(c,test,role,op,s);
    STORE(c->active[role],0);return s;
}
static void *start(struct context *c,void *(*fn)(void *),void *arg,const char *name)
{
    struct quad handle={GUARD,0,GUARD};arm(c,0);
    int rc=c->thread_create((void **)&handle.value,0,fn,arg,name);
    guards(c,qok(&handle));
    ps4abi_record("ipmic46","thread.start rc %x present %d",(unsigned)rc,handle.value!=0);
    STORE(c->active[0],0);
    if(rc || !handle.value) { if(handle.value)fatal(c);return 0; }
    return (void *)handle.value;
}
static void join(struct context *c,void *thread)
{
    if(!thread)return;
    struct { Q pre;struct clocktime time;Q post; } t={GUARD,{0,0},GUARD};
    arm(c,0);if(c->wall(0,&t.time))fatal(c);t.time.sec++;
    int rc=c->join(thread,0,&t.time);
    guards(c,t.pre==GUARD && t.post==GUARD);
    ps4abi_record("ipmic46","thread.join rc %x",(unsigned)rc);
    if(rc)fatal(c);STORE(c->active[0],0);
}
static void *resolve(int handle,int (*sym)(int,const char *,void **),const char *name)
{
    void *p=0;char nid[12];ps4abi_nid(name,nid);
    int rc=sym(handle,nid,&p);
    if(rc || !p) { p=0;rc=sym(handle,name,&p); }
    ps4abi_record("ipmic46","export %s rc %x present %d",name,(unsigned)rc,p!=0);
    return rc?0:p;
}
static int named(const char *a,const char *b,unsigned cap)
{ for(unsigned i=0;i<cap;i++) { if(a[i]!=b[i])return 0;if(!a[i])return 1; }return 0; }
static int find_module(void)
{
    int ids[128],cf;Q n=0;
    long rc=s04_sys4(592,(long)ids,128,(long)&n,0,&cf);
    if(cf || rc || n>128)return -1;
    for(Q i=0;i<n;i++) {
        struct s04_info_ex info;s04_zero(&info,sizeof info);info.size=sizeof info;
        rc=s04_sys4(608,ids[i],1,(long)&info,0,&cf);
        if(!cf && !rc && named(info.name,"libSceIpmi.sprx",sizeof info.name))return ids[i];
    }
    return -1;
}
static int load_api(struct context *c,int *owned)
{
    int (*load)(const char *,ps4abi_size,const void *,unsigned,const void *,int *)=
        (void *)ps4abi_resolve("sceKernelLoadStartModule");
    int (*sym)(int,const char *,void **)=(void *)ps4abi_resolve("sceKernelDlsym");
    if(!load || !sym)return 0;
    struct word result=winit((int)SENT);arm(c,0);
    int loaded=load("/system/common/lib/libSceIpmi.sprx",0,0,0,0,&result.value);
    guards(c,wok(&result));
    ps4abi_record("ipmic46","LoadStartModule rc %x start_result %x",(unsigned)loaded,(unsigned)result.value);
    *owned=loaded>=0?loaded:-1;
    int handle=find_module();
    if(handle<0) { STORE(c->active[0],0);return 0; }
#define RES(field,name) c->api.field=(void *)resolve(handle,sym,name)
    RES(client_ctor,"_ZN4IPMI4impl10ClientImplC1Ev");
    RES(client_dtor,"_ZN4IPMI4impl10ClientImplD1Ev");
    RES(session_ctor,"_ZN4IPMI4impl11SessionImplC1Ev");
    RES(session_dtor,"_ZN4IPMI4impl11SessionImplD1Ev");
    RES(poll,"_ZN4IPMI4impl10ClientImpl13pollEventFlagEjmjPm");
    RES(wait,"_ZN4IPMI4impl10ClientImpl13waitEventFlagEjmjPmPj");
    RES(set,"_ZN4IPMI4impl11SessionImpl12setEventFlagEjm");
    RES(get,"_ZN4IPMI4impl10ClientImpl6getMsgEjPvPmmPj");
    RES(try_get,"_ZN4IPMI4impl10ClientImpl9tryGetMsgEjPvPmm");
    RES(send,"_ZN4IPMI4impl11SessionImpl7sendMsgEjPKvmPj");
    RES(try_send,"_ZN4IPMI4impl11SessionImpl10trySendMsgEjPKvm");
#undef RES
    STORE(c->active[0],0);
    return c->api.client_ctor && c->api.client_dtor && c->api.session_ctor && c->api.session_dtor &&
        c->api.poll && c->api.wait && c->api.set && c->api.get && c->api.try_get && c->api.send && c->api.try_send;
}
static void init_identity(struct identity *p)
{ p->pre=p->post=GUARD;fill(p->data,0,sizeof p->data); }
/* Exactly one fresh name. Clients are created only AFTER our server create
 * succeeded, including after collisions: no fallback connects to any name. */
static int publish(struct context *c)
{
    const char prefix[]="SceOpC46";const char hex[]="0123456789abcdef";
    Q nonce=c->clock() ^ (Q)c;int cf;
    nonce^=(Q)s04_sys4(20,0,0,0,0,&cf)<<20;
    for(unsigned i=0;i<8;i++)c->name[i]=prefix[i];
    for(unsigned i=0;i<12;i++)c->name[8+i]=hex[(nonce>>(44-4*i))&15];
    c->name[20]=0;
    Q config[7]={56,1024,1024,1UL<<32,0,0,0};
    Q args[3]={(Q)c->server_obj.data,(Q)c->name,(Q)config};
    struct result s=invoke(c,0,"create.owned-server",0,-1,args,sizeof args,1);
    if(!success(s))return 0;
    c->server=s.result;
    ps4abi_record("ipmic46","owned-name %s input 1024 output 1024 scratch 1280",c->name);
    return 1;
}
static void *dispatcher(void *arg)
{
    struct context *c=arg;STORE(c->ready,1);
    /* 201 has no timeout. Only this own dispatcher issues it; owned 202 wakes
     * it at cleanup. A per-call watchdog and timed join cover a failed wake.
     * C1/C2's fatal 1024 envelope is corrected to 1024 + 0x100 here. */
    for(unsigned n=0;n<12 && !LOAD(c->stop_server);n++) {
        init_window(&c->receive);init_window(&c->control);
        Q a[4]={(Q)c->receive.data,1280,(Q)c->control.data,0};
        struct result s=invoke(c,1,"dispatcher.receive",0x201,c->server,a,32,1);
        guards(c,window_ok(&c->receive,1280) && window_ok(&c->control,256));
        if(!success(s)) { STORE(c->bad,1);break; }
        unsigned kind=word_at(c->control.data,8);int peer=(int)word_at(c->control.data,12);
        ps4abi_record("ipmic46","dispatcher kind %x bytes %lu",kind,quad_at(c->control.data,0));
        if(kind==0xb0)continue;
        int k=peer==LOAD(c->clients[0])?0:peer==LOAD(c->clients[1])?1:-1;
        if(k<0 || (kind!=1 && kind!=3)) { STORE(c->bad,1);break; }
        if(kind==1) {
            if(LOAD(c->sessions[k])>=0) { STORE(c->bad,1);break; }
            c->api.session_ctor(c->session_obj[k].data);c->session_constructed[k]=1;
            Q cfg[2]={16,0};Q create[2]={(Q)c->session_obj[k].data,(Q)cfg};
            s=invoke(c,1,"session.create",4,-1,create,16,1);
            int answer=success(s)?0:-7;
            if(!answer) { putw(c->session_obj[k].data,8,(W)s.result);STORE(c->sessions[k],s.result); }
            s=invoke(c,1,"connect.reply",0x212,peer,&answer,4,1);
            if(!success(s) || answer) { STORE(c->bad,1);break; }
        } else {
            int answer=0;s=invoke(c,1,"disconnect.reply",0x222,peer,&answer,4,1);
            if(!success(s)) { STORE(c->bad,1);break; }
            STORE(c->disconnected[k],1);
        }
    }
    STORE(c->server_done,1);return 0;
}
static int connect_client(struct context *c,unsigned k)
{
    unsigned char cfg[336];fill(cfg,0,sizeof cfg);
    putq(cfg,0,336);putw(cfg,8,1);putq(cfg,16,256);putq(cfg,24,256);
    putw(cfg,56,2);putq(cfg,64,16384);putq(cfg,72,16384);putw(cfg,320,7);
    c->api.client_ctor(c->client_obj[k].data);c->constructed[k]=1;
    Q create[3]={(Q)c->client_obj[k].data,(Q)c->name,(Q)cfg};
    struct result s=invoke(c,0,"client.create",2,-1,create,24,1);
    if(!success(s))return 0;
    putw(c->client_obj[k].data,8,(W)s.result);STORE(c->clients[k],s.result);
    struct word hs=winit((int)SENT),timeout=winit(500000);
    Q args[4]={0,0,(Q)&hs.value,(Q)&timeout.value};
    s=invoke(c,0,"client.connect-finite",0x400,c->clients[k],args,32,1);
    guards(c,wok(&hs) && wok(&timeout));
    ps4abi_record("ipmic46","connect client %u handshake %x timeout_before 500000 timeout_after %u",k,(unsigned)hs.value,(unsigned)timeout.value);
    if(success(s) && hs.value==0 && LOAD(c->sessions[k])>=0) { c->connected[k]=1;return 1; }
    return 0;
}
static struct result flags(struct context *c,unsigned role,const char *test,unsigned k,unsigned index,
    Q mask,unsigned mode,unsigned op,int pub,unsigned budget,int log)
{
    struct quad bits={GUARD,QSENT,GUARD};struct word timeout=winit((int)budget);
    Q args[5]={index,mask,mode,(Q)&bits.value,(Q)&timeout.value};struct result s={0};
    if(op==0x493)args[2]=0;
    if(!pub)s=invoke(c,role,test,op,op==0x493?c->sessions[k]:c->clients[k],args,
        op==0x493?16:op==0x490?40:32,log);
    else {
        arm(c,role);Q begin=c->clock();s.start=begin;s.pub=1;*c->error()=0x5a5a;
        if(op==0x493)s.result=c->api.set(c->session_obj[k].data,index,mask);
        else if(op==0x491)s.result=c->api.poll(c->client_obj[k].data,index,mask,mode,&bits.value);
        else s.result=c->api.wait(c->client_obj[k].data,index,mask,mode,&bits.value,(unsigned *)&timeout.value);
        s.err=*c->error();s.us=c->clock()-begin;if(log)s.seq=report(c,test,role,op,s);
        STORE(c->active[role],0);
    }
    guards(c,qok(&bits) && wok(&timeout));
    if(log)ps4abi_record("ipmic46","seq %u test %s role %u client %u index %u mask %lx mode %x output_bits_before %lx output_bits_after %lx timeout_before %u timeout_after %u",
        s.seq,test,role,k,index,mask,mode,QSENT,bits.value,budget,(unsigned)timeout.value);
    return s;
}
static void payload(unsigned char *p,unsigned size,unsigned sequence)
{
    for(unsigned i=0;i<size;i++)
        p[i]=(unsigned char)(size>=4 && i<4 ? sequence>>(8*i) : sequence+17*i);
}
static void private_bytes(const char *test,unsigned seq,unsigned role,const unsigned char *p,unsigned size)
{
    const char digits[]="0123456789abcdef";char hex[65];
    for(unsigned off=0;off<size;off+=32) {
        unsigned n=size-off<32?size-off:32;
        for(unsigned j=0;j<n;j++) { hex[2*j]=digits[p[off+j]>>4];hex[2*j+1]=digits[p[off+j]&15]; }
        hex[2*n]=0;ps4abi_record("ipmic46_private","seq %u test %s role %u offset %u owned_hex %s",seq,test,role,off,hex);
    }
}
/* fault 1: inaccessible receive data; fault 2: inaccessible actual-size output.
 * Both are explicit owner-approved failed-copy probes, only our own queue.
 * No retry assumes that an error retained or consumed the head. */
static struct result message(struct context *c,unsigned role,const char *test,unsigned k,unsigned index,
    unsigned op,int pub,unsigned size,unsigned sequence,unsigned fault,unsigned budget,int log,int *match)
{
    struct window data;init_window(&data);int send=op==0x253 || op==0x254;
    if(send)payload(data.data,size,sequence);
    struct quad actual={GUARD,QSENT,GUARD};struct word timeout=winit((int)budget);
    Q args[5]={index,fault==1?1:(Q)data.data,fault==2?1:(Q)&actual.value,size,(Q)&timeout.value};
    if(send) { args[2]=size;args[3]=(Q)&timeout.value; }
    struct result s={0};
    if(!pub)s=invoke(c,role,test,op,send?c->sessions[k]:c->clients[k],args,
        op==0x251?40:op==0x254?24:32,log);
    else {
        arm(c,role);Q begin=c->clock();s.start=begin;s.pub=1;*c->error()=0x5a5a;
        if(op==0x253)s.result=c->api.send(c->session_obj[k].data,index,data.data,size,(unsigned *)&timeout.value);
        else if(op==0x254)s.result=c->api.try_send(c->session_obj[k].data,index,data.data,size);
        else if(op==0x251)s.result=c->api.get(c->client_obj[k].data,index,data.data,&actual.value,size,(unsigned *)&timeout.value);
        else s.result=c->api.try_get(c->client_obj[k].data,index,data.data,&actual.value,size);
        s.err=*c->error();s.us=c->clock()-begin;if(log)s.seq=report(c,test,role,op,s);
        STORE(c->active[role],0);
    }
    guards(c,qok(&actual) && wok(&timeout) && window_ok(&data,size));
    *match=-1;
    if(!send && success(s) && !fault && actual.value<=size) {
        *match=actual.value==size;
        for(unsigned i=0;i<actual.value;i++) {
            unsigned char want=(unsigned char)(size>=4 && i<4 ? sequence>>(8*i) : sequence+17*i);
            if(data.data[i]!=want)*match=0;
        }
    }
    if(log) {
        ps4abi_record("ipmic46","seq %u test %s role %u client %u queue %u size %u fault %u actual_before %lx actual_after %lx timeout_before %u timeout_after %u match %d",
            s.seq,test,role,k,index,size,fault,QSENT,actual.value,budget,(unsigned)timeout.value,*match);
        if(!send && (success(s) || fault==2))private_bytes(test,s.seq,role,data.data,size<48?size:48);
    }
    return s;
}
struct task { struct context *c;const char *test;unsigned role,op,k,index,mode,delay,size,sequence,budget;Q mask;int is_flag;struct result result;int match;unsigned entered; };
static void *task_main(void *p)
{
    struct task *t=p;STORE(t->entered,1);
    if(t->delay)t->c->pause(t->delay);
    if(t->is_flag)t->result=flags(t->c,t->role,t->test?t->test:"worker.flag",t->k,t->index,t->mask,t->mode,t->op,0,t->budget,1);
    else t->result=message(t->c,t->role,t->test?t->test:"worker.queue",t->k,t->index,t->op,0,t->size,t->sequence,0,t->budget,1,&t->match);
    return 0;
}
static void wait_entry(struct context *c,struct task *t)
{
    Q until=c->clock()+200000;
    while(!LOAD(t->entered) && c->clock()<until)c->pause(1000);
    if(!LOAD(t->entered))fatal(c);
}
static void flag_matrix(struct context *c)
{
    static const unsigned modes[]={1,2,0x21,0x22};
    ps4abi_record("ipmic46","flags.begin modes 1 2 21 22; no assumed predicate/consume");
    for(unsigned i=0;i<4;i++) {
        flags(c,0,"flag.initial",0,i,3,modes[i],0x491,i&1,0,1);
        flags(c,0,"flag.set3",0,i,3,0,0x493,i&1,0,1);
        flags(c,0,"flag.first-bit1",0,i,1,modes[i],0x491,i&1,0,1);
        flags(c,0,"flag.repeat-bit1",0,i,1,modes[i],0x491,i&1,0,1);
        flags(c,0,"flag.remaining-bit2",0,i,2,1,0x491,0,0,1);
        flags(c,0,"flag.other-client",1,i,3,2,0x491,0,0,1);
    }
    /* Separate fresh words distinguish partial-match predicates. */
    for(unsigned i=0;i<4;i++) {
        unsigned k=i==1?1:0,index=i<2?4:i+3;
        flags(c,0,"flag.partial-set1",k,index,1,0,0x493,0,0,1);
        flags(c,0,"flag.partial-request3",k,index,3,modes[i],0x491,i&1,0,1);
        flags(c,0,"flag.partial-repeat",k,index,3,modes[i],0x491,i&1,0,1);
    }
    flags(c,0,"flag.other-index",1,5,8,2,0x491,0,0,1);
    flags(c,0,"flag.raw-timeout",1,5,0x100,0x21,0x490,0,100000,1);
    flags(c,0,"flag.public-timeout",1,6,0x100,0x22,0x490,1,100000,1);
    flags(c,0,"flag.before-wait-set",1,1,0x200,0,0x493,1,0,1);
    flags(c,0,"flag.set-before-wait",1,1,0x200,0x21,0x490,0,200000,1);
    flags(c,0,"flag.set-before-wait-after",1,1,0x200,1,0x491,0,0,1);
    for(unsigned n=0;n<2;n++) {
        struct task t={.c=c,.role=2,.op=0x493,.k=1,.index=5+n,.mask=0x100,.delay=20000,.is_flag=1};
        void *thread=start(c,task_main,&t,"OpC46Set");if(!thread) { STORE(c->bad,1);break; }
        flags(c,0,"flag.delayed-wait",1,5+n,0x100,n?0x22:0x21,0x490,!n,200000,1);
        join(c,thread);
        flags(c,0,"flag.after-wait",1,5+n,0x100,1,0x491,0,0,1);
    }
    struct task a={.c=c,.role=2,.op=0x490,.k=1,.index=0,.mask=8,.mode=0x21,.budget=200000,.is_flag=1};
    struct task b=a;b.role=3;
    void *ta=start(c,task_main,&a,"OpC46WaitA"),*tb=start(c,task_main,&b,"OpC46WaitB");
    if(ta)wait_entry(c,&a);if(tb)wait_entry(c,&b);
    c->pause(20000);flags(c,0,"flag.two-waiters-set",1,0,8,0,0x493,0,0,1);
    join(c,ta);join(c,tb);
    if(!ta || !tb)STORE(c->bad,1);
    ps4abi_record("ipmic46","flags.end; worker entry/sleep is NOT proof of kernel wait ordering");
}
static unsigned drain(struct context *c,unsigned index,unsigned size,unsigned first,unsigned expected,const char *test)
{
    unsigned n=0,bad=0;int match;struct result s={0};
    for(;n<LIMIT;n++) {
        s=message(c,0,test,0,index,0x252,0,size,first+n,0,0,n<2,&match);
        if(!success(s))break;
        if(match!=1)bad++;
    }
    report(c,test,0,0x252,s);
    ps4abi_record("ipmic46","test %s drained %u expected %u order_or_size_mismatches %u cap_hit %d",test,n,expected,bad,n==LIMIT);
    if(n==LIMIT)STORE(c->bad,1);
    return n;
}
static void queue_matrix(struct context *c)
{
    int match;
    ps4abi_record("ipmic46","queues.begin count 2 raw_bytes_each 16384 cap %u; public r49 estimates round to this size",LIMIT);
    message(c,0,"queue.initial8",0,0,0x252,0,8,0,0,0,1,&match);
    static const unsigned sizes[]={8,20,32,48,1,15,16,17};
    for(unsigned n=0;n<8;n++)message(c,0,"queue.fifo-send",0,0,n>=6?0x253:0x254,n&1,sizes[n],n+1,0,n>=6?100000:0,1,&match);
    message(c,0,"queue.other-index",0,1,0x252,0,48,0,0,0,1,&match);
    message(c,0,"queue.other-client",1,0,0x252,0,48,0,0,0,1,&match);
    for(unsigned n=0;n<8;n++)message(c,0,"queue.fifo-receive",0,0,0x252,!(n&1),sizes[n],n+1,0,0,1,&match);
    for(unsigned fault=0;fault<3;fault++) {
        message(c,0,"queue.retention-send17",0,0,0x254,0,17,0x60+fault,0,0,1,&match);
        message(c,0,fault?"queue.fault-receive":"queue.short-receive",0,0,0x252,0,
            fault?17:16,0x60+fault,fault,0,1,&match);
        message(c,0,"queue.retention-retry17",0,0,0x252,0,17,0x60+fault,0,0,1,&match);
        drain(c,0,128,0,0,"queue.retention-residual");
    }
    message(c,0,"queue.public-short-send",0,0,0x254,1,17,0x65,0,0,1,&match);
    message(c,0,"queue.public-short-get",0,0,0x252,1,16,0x65,0,0,1,&match);
    message(c,0,"queue.public-short-retry",0,0,0x252,1,17,0x65,0,0,1,&match);
    drain(c,0,128,0,0,"queue.public-short-residual");
    message(c,0,"queue.zero-cap-send17",0,0,0x254,0,17,0x66,0,0,1,&match);
    message(c,0,"queue.zero-cap-get",0,0,0x252,0,0,0x66,0,0,1,&match);
    message(c,0,"queue.zero-cap-retry17",0,0,0x252,0,17,0x66,0,0,1,&match);
    drain(c,0,128,0,0,"queue.zero-cap-residual");
    for(unsigned pub=0;pub<2;pub++) {
        message(c,0,"queue.zero-send",0,0,0x254,pub,0,0,0,0,1,&match);
        message(c,0,"queue.zero-receive",0,0,0x252,pub,0,0,0,0,1,&match);
        drain(c,0,128,0,0,"queue.zero-residual");
    }
    message(c,0,"queue.raw-empty-timeout",0,1,0x251,0,32,0,0,100000,1,&match);
    message(c,0,"queue.public-empty-timeout",0,1,0x251,1,32,0,0,100000,1,&match);
    for(unsigned pub=0;pub<2;pub++) {
        struct task t={.c=c,.role=2,.op=0x254,.index=1,.size=32,.sequence=0x71+pub,.delay=20000};
        void *thread=start(c,task_main,&t,"OpC46Send");if(!thread) { STORE(c->bad,1);break; }
        message(c,0,"queue.delayed-get",0,1,0x251,pub,32,0x71+pub,0,200000,1,&match);
        join(c,thread);
        drain(c,1,128,0,0,"queue.delayed-residual");
    }
    /* Full admission is measured separately for 1/15/16/17-byte records.
     * Batch success counts avoid serial logging changing these observations.
     * First failing call is retained verbatim, with no assumed full errno. */
    static const unsigned lengths[]={1,15,16,17};
    for(unsigned sample=0;sample<4;sample++) {
        unsigned size=lengths[sample],n=0;struct result last={0};
        int min_result=0x7fffffff,max_result=-1;
        ps4abi_record("ipmic46","admission.begin size %u queue 0 bytes 16384 cap %u",size,LIMIT);
        for(;n<LIMIT;n++) {
            last=message(c,0,"admission.send",0,0,0x254,0,size,n,0,0,n<2,&match);
            if(!success(last))break;
            if(last.result<min_result)min_result=last.result;
            if(last.result>max_result)max_result=last.result;
        }
        report(c,"admission.first-nonsuccess-or-cap",0,0x254,last);
        ps4abi_record("ipmic46","admission size %u accepted %u cap_hit %d; cap_hit is NOT fullness",size,n,n==LIMIT);
        if(n)ps4abi_record("ipmic46","admission success_batch raw_rax 0 carry 0 result32_min %x result32_max %x",(unsigned)min_result,(unsigned)max_result);
        if(n && n<LIMIT) {
            struct result raw_full=message(c,0,"full.raw-send-timeout",0,0,0x253,0,size,n,0,100000,1,&match);
            struct result pub_full=message(c,0,"full.public-send-timeout",0,0,0x253,1,size,n+success(raw_full),0,100000,1,&match);
            unsigned admitted=n+success(raw_full)+success(pub_full);
            if(sample==3) {
                struct task t={.c=c,.role=2,.op=0x252,.size=size,.delay=20000};
                void *thread=start(c,task_main,&t,"OpC46Drain");
                if(thread) {
                    struct result resumed=message(c,0,"full.public-send-after-drain",0,0,0x253,1,size,admitted,0,200000,1,&match);
                    join(c,thread);
                    drain(c,0,size,success(t.result)?1:0,admitted+success(resumed)-success(t.result),"admission.fifo-after-wake");
                } else { STORE(c->bad,1);drain(c,0,size,0,admitted,"admission.fifo"); }
            } else drain(c,0,size,0,admitted,"admission.fifo");
        } else {
            if(n==LIMIT)STORE(c->bad,1);
            drain(c,0,size,0,n,"admission.capped-or-empty");
        }
    }
    ps4abi_record("ipmic46","queues.end; public internal raw channels unobserved; no synthetic messages");
}
static int destroy(struct context *c,unsigned op,int *kid)
{
    if(*kid<0)return 1;
    struct result s=invoke(c,0,"cleanup.destroy",op,*kid,0,0,1);
    if(success(s)) { *kid=-1;return 1; }return 0;
}
static int cleanup(struct context *c,void *server_thread)
{
    int clean=1;
    /* Observe own-peer disconnect with two finite calls outstanding, without
     * killing a process, assuming cancellation, or destroying a live waiter. */
    struct task f={.c=c,.test="cleanup.flag-wait",.role=2,.op=0x490,.k=1,.index=2,
        .mask=0x400,.mode=0x21,.budget=200000,.is_flag=1};
    struct task q={.c=c,.test="cleanup.queue-wait",.role=3,.op=0x251,.k=1,.index=1,
        .size=8,.budget=200000};
    void *ft=0,*qt=0;
    if(c->connected[1] && server_thread && !LOAD(c->server_done)) {
        ft=start(c,task_main,&f,"OpC46CloseFlag");qt=start(c,task_main,&q,"OpC46CloseQueue");
        if(ft)wait_entry(c,&f);if(qt)wait_entry(c,&q);c->pause(20000);
        if(!ft || !qt)clean=0;
    }
    /* Client 1 first: it owns the two waiters above. */
    for(unsigned i=0;i<2;i++) {
        unsigned k=1-i;
        if(c->clients[k]<0 || !server_thread || LOAD(c->server_done))continue;
        struct word timeout=winit(500000);Q arg=(Q)&timeout.value;
        struct result s=invoke(c,0,"cleanup.disconnect",0x310,c->clients[k],&arg,8,1);
        guards(c,wok(&timeout));
        ps4abi_record("ipmic46","cleanup client %u disconnect_timeout_before 500000 after %u",k,(unsigned)timeout.value);
        if(c->connected[k] && !success(s))clean=0;
    }
    join(c,ft);join(c,qt);
    STORE(c->stop_server,1);
    if(server_thread && !LOAD(c->server_done)) {
        Q wake[3]={1,0,0};struct result s=invoke(c,0,"cleanup.wake-owned-server",0x202,c->server,wake,24,1);
        if(!success(s))clean=0;
    }
    join(c,server_thread);
    for(unsigned k=0;k<2;k++) {
        clean&=destroy(c,5,&c->sessions[k]);clean&=destroy(c,3,&c->clients[k]);
        if(c->connected[k] && !LOAD(c->disconnected[k]))clean=0;
        if(c->constructed[k] && c->clients[k]<0) { putw(c->client_obj[k].data,8,0xffffffffU);c->api.client_dtor(c->client_obj[k].data); }
        if(c->session_constructed[k] && c->sessions[k]<0) { putw(c->session_obj[k].data,8,0xffffffffU);c->api.session_dtor(c->session_obj[k].data); }
        guards(c,c->client_obj[k].pre==GUARD && c->client_obj[k].post==GUARD && c->session_obj[k].pre==GUARD && c->session_obj[k].post==GUARD);
    }
    clean&=destroy(c,1,&c->server);
    guards(c,c->server_obj.pre==GUARD && c->server_obj.post==GUARD);
    ps4abi_record("ipmic46","cleanup.end clean %d",clean);
    return clean;
}
void ps4abi_main(void)
{
    struct context c;fill(&c,0,sizeof c);c.server=-1;
    for(unsigned k=0;k<2;k++) { c.clients[k]=c.sessions[k]=-1;init_identity(&c.client_obj[k]);init_identity(&c.session_obj[k]); }
    init_identity(&c.server_obj);
    c.clock=(void *)ps4abi_resolve("sceKernelGetProcessTime");c.pause=(void *)ps4abi_resolve("sceKernelUsleep");
    c.thread_create=(void *)ps4abi_resolve("scePthreadCreate");c.join=(void *)ps4abi_resolve("pthread_timedjoin_np");
    c.wall=(void *)ps4abi_resolve("clock_gettime");c.exit_process=(void *)ps4abi_resolve("_exit");c.error=(void *)ps4abi_resolve("__error");
    if(!c.clock || !c.pause || !c.thread_create || !c.join || !c.wall || !c.exit_process || !c.error) {
        ps4abi_record("ipmic46","INCOMPLETE bounded runtime unavailable; no objects created");return;
    }
    int (*version)(void *)=(void *)ps4abi_resolve("sceKernelGetSystemSwVersion");
    struct { Q pre;unsigned char data[40];Q post; } sw={GUARD,{0},GUARD};putq(sw.data,0,40);
    int rc=version?version(sw.data):-1;
    ps4abi_record("ipmic46","firmware rc %x version %x",(unsigned)rc,word_at(sw.data,36));
    if(rc || sw.pre!=GUARD || sw.post!=GUARD || (word_at(sw.data,36)&0xffff0000U)!=0x11000000U)return;
    c.deadline=c.clock()+50000000;
    void *watch=start(&c,watchdog,&c,"OpC46Watch");if(!watch)return;
    int owned=-1,complete=0,api_ok=load_api(&c,&owned);void *server_thread=0;
    ps4abi_record("ipmic46","matrix.begin own objects only; raw config event_count 7 queues 2 bytes_each 16384; no service values or pointers logged");
    if(api_ok && publish(&c)) {
        server_thread=start(&c,dispatcher,&c,"OpC46Dispatch");
        if(server_thread) {
            Q until=c.clock()+200000;while(!LOAD(c.ready) && c.clock()<until)c.pause(1000);
            if(LOAD(c.ready) && connect_client(&c,0) && connect_client(&c,1)) {
                flag_matrix(&c);queue_matrix(&c);
                /* One-past bounds last: a fatal manager rejection must not
                 * erase the valid-index matrix. Never scan arbitrary KIDs. */
                flags(&c,0,"flag.one-past-index",1,7,1,1,0x491,0,0,1);
                int match;message(&c,0,"queue.one-past-index",1,2,0x252,0,8,0,0,0,1,&match);
                complete=1;
            }
        }
    }
    if(!cleanup(&c,server_thread))fatal(&c);
    if(owned>=0) {
        int (*unload)(int,ps4abi_size,const void *,unsigned,const void *,int *)=(void *)ps4abi_resolve("sceKernelStopUnloadModule");
        struct word out=winit((int)SENT);arm(&c,0);
        int urc=unload?unload(owned,0,0,0,0,&out.value):-1;
        guards(&c,wok(&out));ps4abi_record("ipmic46","StopUnloadModule rc %x stop_result %x",(unsigned)urc,(unsigned)out.value);
        if(urc) { STORE(c.bad,1);complete=0; }STORE(c.active[0],0);
    }
    STORE(c.stop_watch,1);join(&c,watch);
    ps4abi_record("ipmic46","matrix.end complete %d anomalies %u cleanup 1; inspect each result, no inferred success",complete && !LOAD(c.bad),LOAD(c.bad));
}
