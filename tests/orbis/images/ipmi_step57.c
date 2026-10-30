/* Own-endpoint step-5/7 DESIGN oracle; no new retail ABI measurements.
 * Two independently exec'd images, original descriptor async/flag/get wrappers
 * when public; raw simple/descriptor framing and deferred 444 otherwise. */
#include "ipmi_test.h"
#define EFAULT 14
#define EBADMSG 89
static int public_mode,handle,server_kid,session_kid,client_kid;
static unsigned char client_object[256] __attribute__((aligned(32)));
static unsigned char session_object[256] __attribute__((aligned(32)));
static const char *name="SceOpStep57IPMI";
static int (*invoke)(void *,unsigned,const struct sce_ipmi_data *,unsigned,unsigned *,const void *);
static int (*get)(void *,unsigned,unsigned,int *,struct sce_ipmi_buffer *,unsigned);
static int (*reply)(void *,unsigned,unsigned,int,const struct sce_ipmi_data *,unsigned);
static int (*wait_flag)(void *,unsigned,u64,unsigned,u64 *,unsigned *);
static int (*get_msg)(void *,unsigned,void *,u64 *,u64,unsigned *);
static void require(int ok)
{ if(!ok){out("FAIL ipmi step57 prerequisite\n");sys_exit(90);} }
static void *symbol(const char *s)
{
    void *p=0;int f;sc6(591,handle,PTR(s),PTR(&p),0,0,0,&f);require(!f && p);return p;
}
static void api(void)
{
    int f;sc6(594,PTR("/system/common/lib/libSceIpmi.sprx"),0,PTR(&handle),0,0,0,&f);require(!f);
    void (*ctor)(void *)=symbol("_ZN4IPMI4impl10ClientImplC1Ev");ctor(client_object);
    ctor=symbol("_ZN4IPMI4impl11SessionImplC1Ev");ctor(session_object);
    invoke=symbol("_ZN4IPMI4impl10ClientImpl17invokeAsyncMethodEjPKNS_8DataInfoEjPjPKNS_6Client12EventNotifeeE");
    get=symbol("_ZN4IPMI4impl10ClientImpl12tryGetResultEjjPiPNS_10BufferInfoEj");
    reply=symbol("_ZN4IPMI4impl11SessionImpl27respondToAsyncMethodRequestEjjiPKNS_8DataInfoEj");
    wait_flag=symbol("_ZN4IPMI4impl10ClientImpl13waitEventFlagEjmjPmPj");
    get_msg=symbol("_ZN4IPMI4impl10ClientImpl6getMsgEjPvPmmPj");
}
static int op(unsigned op,int kid,void *a,u64 n)
{ int r=SENTINEL;int e=call(op,kid,a,n,&r);require(e || !r);return e; }
static void transfer(int fd,void *p,u64 n,int write)
{
    unsigned char *b=p;int f;
    while(n){i64 r=sc6(write?4:3,fd,PTR(b),n,0,0,0,&f);require(!f && r>0 && (u64)r<=n);b+=r;n-=r;}
}
static void command(unsigned n)
{ transfer(3,&n,4,1); }
static void done(void)
{ unsigned n=0;transfer(4,&n,4,1); }
static void ready(void)
{ unsigned n=99;transfer(4,&n,4,0);require(!n); }
static struct sce_ipmi_control receive(unsigned char *data)
{
    struct sce_ipmi_control ctl={0};fill(data,0xa5,1024);
    struct sce_ipmi_receive a={PTR(data),1024,PTR(&ctl),0};require(!op(0x201,server_kid,&a,32));return ctl;
}
static void accept(void)
{
    unsigned char data[1024];struct sce_ipmi_control ctl=receive(data);require(ctl.kind==1);
    struct sce_ipmi_session_config cfg={16,0};struct sce_ipmi_session a={PTR(session_object),PTR(&cfg)};
    require(!call(4,-1,&a,16,&session_kid));put32(session_object+8,session_kid);
    int zero=0;require(!op(0x212,ctl.kid,&zero,4));
}
static void connect(void)
{
    int hs=SENTINEL;unsigned timeout=2000000;
    struct sce_ipmi_connect a={0,0,PTR(&hs),PTR(&timeout)};
    require(!op(0x400,client_kid,&a,32) && !hs);
}
static unsigned submit(unsigned method,unsigned mode)
{
    unsigned context=0;unsigned value=method^0x13579bdf;
    struct sce_ipmi_data in={PTR(&value),4};
    if(public_mode)require(mode==1 && !invoke(client_object,method,&in,1,&context,0));
    else {
        struct sce_ipmi_async a={method,(unsigned)-1,0,1,0,PTR(&in),PTR(&context),mode,0};
        require(!op(0x241,client_kid,&a,48));
    }
    require(context>0);return context;
}
static unsigned context[2],method[2]={0x160009,0x150007},mode,ack_kid[2];
static const unsigned response_method[2]={0x16000a,0x150008};
static void response(unsigned k)
{
    unsigned value=(method[k]^0x13579bdf)+17;
    struct sce_ipmi_data in={PTR(&value),4};
    if(public_mode)require(!reply(session_object,response_method[k],context[k],-37,&in,1));
    else {
        struct sce_ipmi_async_reply a={mode?response_method[k]:0,context[k],-37,1,PTR(&in),mode,0};
        require(!op(0x242,session_kid,&a,32));
    }
}
static void ack(unsigned k)
{
    int r=SENTINEL,f;
    i64 e=sc6(622,0x444,ack_kid[k],PTR(&r),PTR(&context[k]),4,method[k],&f);
    require(!f && !e && !r);
}
static void retrieve(unsigned k,int fault)
{
    unsigned value=0;int result=SENTINEL;
    struct sce_ipmi_buffer b={fault?1:PTR(&value),4,0xdeadbeef};
    int e;
    if(public_mode)e=get(client_object,response_method[k],context[k],&result,&b,1);
    else {
        struct sce_ipmi_async_get a={mode?response_method[k]:0,context[k],PTR(&result),1,0,PTR(&b),mode,0};
        e=op(0x243,client_kid,&a,40);
    }
    check(fault ? e!=0 && result==SENTINEL && b.actual==0xdeadbeef :
        !e && result==-37 && value==(method[k]^0x13579bdf)+17 && b.actual==4,
        fault?"ipmi step57 async fault retained":"ipmi step57 async computed result");
}
static int server(const char *scenario)
{
    struct sce_ipmi_server_config cfg={.size=56,.input_size=768,.output_size=768,.flags={0,1,0}};
    unsigned char identity[256];struct sce_ipmi_create a={PTR(identity),PTR(name),PTR(&cfg)};
    require(!call(0,-1,&a,24,&server_kid));out("IPMI-57-READY\n");accept();
    unsigned char data[1024];
    if(!is(scenario,"normal")) {
        struct sce_ipmi_control ctl=receive(data);require(ctl.kind==0x43);
        out("IPMI-57-DELIVERED\n");
        unsigned n;transfer(3,&n,4,0);
        check(simple(5,session_kid)==(is(scenario,"queue-signal")?ENOENT:0),"ipmi step57 peer death reclaimed session");
        check(!simple(1,server_kid),"ipmi step57 destroy server");return fails;
    }
    for(;;) {
        unsigned n;transfer(3,&n,4,0);
        if(n==1) {
            pause_ms(20);u64 a[2]={0,3};require(!op(0x493,session_kid,a,16));done();
        } else if(n==2 || n==6) {
            if(n==2)pause_ms(20);
            const unsigned char payload[]="step57-owned-msg!";
            u64 a[3]={0,PTR(payload),17};require(!op(0x254,session_kid,a,24));done();
        } else if(n==3 || n==7) {
            mode=n==3?1:0;
            for(unsigned k=0;k<2;k++) {
                struct sce_ipmi_control ctl=receive(data);u64 object;unsigned words[5];
                __builtin_memcpy(&object,data,8);__builtin_memcpy(words,data+8,sizeof(words));
                context[k]=words[1];ack_kid[k]=ctl.kid;
                check(ctl.kind==(mode?0x43U:0x53U) && ctl.kid==(unsigned)server_kid && ctl.size==28 &&
                    object==PTR(session_object) && words[0]==method[k] && words[2]==1 && words[3]==4 &&
                    words[4]==(method[k]^0x13579bdf) && data[28]==0xa5,
                    "ipmi step57 async framing");
            }
            response(1);done();
        } else if(n==4) {
            ack(1);ack(0);response(0);done();
        } else if(n==5) {
            for(unsigned k=0;k<128;k++) {
                struct sce_ipmi_control ctl=receive(data);require(ctl.kind==3);
                require(!simple(5,session_kid));
                /* Session deleted while client is still waiting for 222. */
                int zero=0;require(!op(0x222,ctl.kid,&zero,4));
                if(k<127)accept();
            }
            check(1,"ipmi step57 128 delete before reply");break;
        } else return 91;
    }
    check(!simple(1,server_kid),"ipmi step57 destroy server");return fails;
}
static int client(const char *scenario)
{
    struct sce_ipmi_client_config cfg=client_config();cfg.parameter=1;cfg.async_count=2;cfg.queues=2;
    cfg.queue_size[0]=cfg.queue_size[1]=1024;
    struct sce_ipmi_create create={PTR(client_object),PTR(name),PTR(&cfg)};
    require(!call(2,-1,&create,24,&client_kid));put32(client_object+8,client_kid);connect();
    unsigned char data[64];fill(data,0xa5,sizeof(data));u64 actual=0xdeadbeef;
    u64 a[5]={0,PTR(data),PTR(&actual),64,0};
    if(!is(scenario,"normal")) {
        submit(0x160009,1);
        if(is(scenario,"queue-signal"))enable_signal();
        a[0]=1;out("IPMI-57-WAITING\n");
        int result=SENTINEL;
        u64 flag[5]={0,1,0x12,PTR(&actual),0};
        int is_flag=is(scenario,"flag-serverdeath") || is(scenario,"flag-clientdeath");
        int e=is(scenario,"queue-signal")?call_with_signal(0x251,client_kid,a,40,&result):
            op(is_flag?0x490:0x251,client_kid,is_flag?flag:a,40);
        if(is(scenario,"queue-signal")) {
            check(e==EINTR && result==SENTINEL && actual==0xdeadbeef && data[0]==0xa5,
                "ipmi step57 queue signal preserves outputs");
            out("IPMI-57-INTERRUPTED\n");
        } else check(e==ESRCH && (is_flag || actual==0xdeadbeef) && data[0]==0xa5,
            "ipmi step57 queue death wakes");
        check(!simple(3,client_kid),"ipmi step57 destroy client");return fails;
    }
    command(1);u64 bits=0;u64 flag[5]={0,1,0x12,PTR(&bits),0};
    int e=public_mode?wait_flag(client_object,0,1,0x12,&bits,0):op(0x490,client_kid,flag,40);
    check(!e && bits==3,"ipmi step57 mode12 null wait");ready();
    flag[1]=2;flag[2]=2;bits=99;check(op(0x491,client_kid,flag,32)==EBUSY && !bits,"ipmi step57 mode12 clears word");
    /* ShellUI async workers omit the flag-output pointer (READ
     * eboot+58e702/58e82e). Exercise both raw and original-library wrappers. */
    command(1);flag[1]=1;flag[2]=0x11;flag[3]=0;
    e=public_mode?wait_flag(client_object,0,1,0x11,0,0):op(0x490,client_kid,flag,40);
    require(!e);ready();
    unsigned timeout=public_mode?200000:20000;a[4]=PTR(&timeout);
    e=public_mode?get_msg(client_object,0,data,&actual,64,&timeout):op(0x251,client_kid,a,40);
    check(e!=0 && actual==0xdeadbeef && !timeout && data[0]==0xa5,"ipmi step57 queue timeout");
    command(2);timeout=2000000;
    e=public_mode?get_msg(client_object,0,data,&actual,64,&timeout):op(0x251,client_kid,a,40);
    check(!e && actual==17 && equal(data,"step57-owned-msg!",17) && timeout>0 && timeout<2000000,
        "ipmi step57 blocking queue wake");ready();
    command(6);ready();a[3]=16;
    check(op(0x251,client_kid,a,40)==EBADMSG,"ipmi step57 short queue retains head");
    a[3]=64;a[1]=1;check(op(0x251,client_kid,a,40)==EFAULT,"ipmi step57 queue fault retains head");
    a[1]=PTR(data);require(!op(0x251,client_kid,a,40) && actual==17);
    for(unsigned round=0;round<(public_mode?1U:2U);round++) {
        mode=round?0:1;context[0]=submit(method[0],mode);context[1]=submit(method[1],mode);
        require(context[0]!=context[1]);command(mode?3:7);ready();
        retrieve(1,1);retrieve(1,0);command(4);ready();retrieve(0,0);
    }
    command(5);
    for(unsigned k=0;k<128;k++) {
        unsigned timeout=2000000;u64 ptr=PTR(&timeout);
        require(!op(0x310,client_kid,&ptr,8) && !timeout);if(k<127)connect();
    }
    check(1,"ipmi step57 128 disconnects complete");
    check(!simple(3,client_kid),"ipmi step57 destroy client");return fails;
}
static int entry(u64 *stack)
{
    require(stack[0]>=3);public_mode=stack[0]>3;
    if(public_mode)api();
    int r=is((const char *)stack[2],"server")?server((const char *)stack[3]):client((const char *)stack[3]);
    if(public_mode) {
        put32(client_object+8,(unsigned)-1);put32(session_object+8,(unsigned)-1);
        void (*dtor)(void *)=symbol("_ZN4IPMI4impl10ClientImplD1Ev");dtor(client_object);
        dtor=symbol("_ZN4IPMI4impl11SessionImplD1Ev");dtor(session_object);
    }
    return r;
}
#ifdef IPMI_PUBLIC_ENTRY
int main(int argc,char **argv)
{ u64 stack[8]={0};require(argc<7);stack[0]=argc;for(int i=0;i<argc;i++)stack[i+1]=PTR(argv[i]);return entry(stack); }
#else
int main(u64 *stack) { return entry(stack); }
#endif
