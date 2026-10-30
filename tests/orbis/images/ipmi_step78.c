/* C7 lifecycle replay. Native supervisor independently execs both Orbis peers;
 * FIFO gates establish delivery/death/signal order without Orbis fork. */
#include "ipmi_test.h"
#define METHOD 0x71234567U
#define LIMIT 8
static const char *name="SceOwnStep78";
static int server_kid,client_kid,session_kid;
static unsigned context;
static void require(int ok)
{ if(!ok){out("FAIL ipmi78 prerequisite\n");sys_exit(90);} }
static int op(unsigned operation,int kid,void *a,u64 n)
{ int r=SENTINEL,e=call(operation,kid,a,n,&r);require(e || !r);return e; }
static void gate(void) { require(input_byte()); }
static unsigned get32(const void *p)
{ unsigned v;__builtin_memcpy(&v,p,4);return v; }
static struct sce_ipmi_control receive(unsigned char *data)
{
    unsigned char control[64];fill(control,0xa5,sizeof(control));fill(data,0xa5,1024);
    struct sce_ipmi_receive a={PTR(data),1024,PTR(control),0};
    require(!op(0x201,server_kid,&a,32));
    for(unsigned i=24;i<sizeof(control);i++)require(control[i]==0xa5);
    struct sce_ipmi_control c;__builtin_memcpy(&c,control,24);return c;
}
static void connect_client(void)
{
    int result=SENTINEL,hs=SENTINEL;unsigned timeout=800000;
    struct sce_ipmi_connect a={0,0,PTR(&hs),PTR(&timeout)};
    require(!call(0x400,client_kid,&a,32,&result) && !result && !hs && timeout<=800000);
}
static void accept_client(struct sce_ipmi_control c)
{
    struct sce_ipmi_session_config cfg={16,0};
    struct sce_ipmi_session a={0xffff100000000003UL,PTR(&cfg)};
    require(c.kind==1 && !call(4,-1,&a,16,&session_kid));
    int answer=0;require(!op(0x212,c.kid,&answer,4));
}
static void submit(void)
{
    struct sce_ipmi_async a={METHOD,(unsigned)-1,0,0,0,0,PTR(&context),1,0};
    require(!op(0x241,client_kid,&a,48) && context);
}
static void retrieve(int expected)
{
    unsigned char data[48];fill(data,0xa5,sizeof(data));
    int result=SENTINEL,method=SENTINEL;
    struct sce_ipmi_buffer b={PTR(data+16),16,~0UL};
    struct sce_ipmi_async_get a={METHOD,context,PTR(&method),1,0,PTR(&b),1,0};
    int e=call(0x243,client_kid,&a,40,&result);
    require(e==expected && result==SENTINEL && method==SENTINEL && b.actual==~0UL);
    for(unsigned i=0;i<sizeof(data);i++)require(data[i]==0xa5);
    check(1,"ipmi78 async error preserves outputs");
}
static void reply_sync(int expected)
{
    unsigned char data[16];fill(data,0x3c,16);
    struct sce_ipmi_buffer b={PTR(data),16,16};
    struct sce_ipmi_reply a={-37,1,PTR(&b),1,0};
    int result=SENTINEL,e=call(0x232,session_kid,&a,24,&result);
    require(e==expected && result==(expected?SENTINEL:0));
}
static void disconnect_client(int expected)
{
    unsigned timeout=800000;u64 ptr=PTR(&timeout);int result=SENTINEL;
    int e=call(0x310,client_kid,&ptr,8,&result);
    require(e==expected && result==(expected?SENTINEL:0) && timeout==(expected?800000U:0));
    check(1,expected?"ipmi78 disconnect EBUSY unchanged":"ipmi78 clean disconnect");
}
static void drain(void)
{
    unsigned char data[1024];u64 wake[3]={1,0,0};
    for(unsigned i=0;i<4;i++) {
        require(!op(0x202,server_kid,wake,24));
        struct sce_ipmi_control c=receive(data);
        require(c.kind==(i?0xb0U:0xa0U) && c.size==(i?0U:8U));
        if(!i){u64 object;__builtin_memcpy(&object,data,8);require(object==0xffff100000000003UL);}
    }
    check(1,"ipmi78 A0 and B0 drain");
}
static unsigned char worker_stack[32768] __attribute__((aligned(16384)));
static volatile i64 worker_ctid,worker_ptid;
static unsigned worker_done;
static void busy_disconnect(void *unused)
{
    (void)unused;gate();disconnect_client(EBUSY);out("IPMI78-BUSY\n");
    __atomic_store_n(&worker_done,1,__ATOMIC_RELEASE);
    int f;sc6(431,0,0,0,0,0,0,&f);__builtin_unreachable();
}
static void start_worker(void (*entry)(void *),void *arg)
{
    struct {
        void (*entry)(void *);void *arg,*stack;u64 stack_size;void *tls;u64 tls_size;
        volatile i64 *child_tid,*parent_tid;int flags;void *rtp,*spare[3];
    } param={.entry=entry,.arg=arg,.stack=worker_stack,.stack_size=sizeof(worker_stack),
        .child_tid=&worker_ctid,.parent_tid=&worker_ptid};
    int f;sc6(455,PTR(&param),sizeof(param),0,0,0,0,&f);require(!f);
}
static void invoke_sync(unsigned scenario,int success)
{
    unsigned char data[48];fill(data,0xa5,sizeof(data));int method=SENTINEL,result=SENTINEL;
    struct sce_ipmi_buffer b={PTR(data+16),16,~0UL};
    struct sce_ipmi_invoke a={METHOD,0,1,0,0,PTR(&b),PTR(&method),1,0};
    if(scenario==15)enable_signal();
    if(scenario==16)start_worker(busy_disconnect,0);
    out("IPMI78-WAITING\n");
    int e=scenario==15?invoke_with_signal(client_kid,&a,&result):call(0x320,client_kid,&a,48,&result);
    require(e==(success?0:scenario==15?EINTR:ESRCH));
    require(result==(success?0:SENTINEL) && method==(success?-37:SENTINEL) && b.actual==(success?16:~0UL));
    for(unsigned i=0;i<sizeof(data);i++)require(data[i]==(success && i>=16 && i<32?0x3c:0xa5));
    check(1,success?"ipmi78 real new generation reply":"ipmi78 sync error preserves outputs");
    if(scenario==15) {
        out("IPMI78-INTERRUPTED\n");gate();
        for(unsigned i=0;i<sizeof(data);i++)require(data[i]==0xa5);
        require(method==SENTINEL && b.actual==~0UL && result==SENTINEL);
        disconnect_client(EBUSY);result=SENTINEL;
        require(call(3,client_kid,0,0,&result)==EBUSY && result==SENTINEL);
        check(1,"ipmi78 late reply never writes old outputs");
    }
    if(scenario==16)require(__atomic_load_n(&worker_done,__ATOMIC_ACQUIRE));
}
static int server(unsigned scenario,int restarted)
{
    unsigned char data[1024];
    struct sce_ipmi_server_config cfg={.size=56,.input_size=768,.output_size=768,.flags={0,1,0}};
    struct sce_ipmi_create a={0xffff100000000001UL,PTR(name),PTR(&cfg)};
    require(!call(0,-1,&a,24,&server_kid));out("IPMI78-READY\n");
    struct sce_ipmi_control c=receive(data);require(c.kind==1 && c.size==340);
    out("IPMI78-CONNECT\n");
    if(scenario==1){gate();return fails;}
    if(scenario==8){gate();int zero=0;require(op(0x212,c.kid,&zero,4)==ENOENT);goto destroy;}
    accept_client(c);out("IPMI78-ACCEPTED\n");
    if(scenario==2 || scenario==4 || scenario==6 || scenario==7) {
        out("IPMI78-GATED\n");gate();return fails;
    }
    if(scenario==9 || scenario==11 || scenario==13 || scenario==14) {
        out("IPMI78-GATED\n");gate();
        if(scenario==13){u64 tx[3]={0,PTR("12345678"),8};int r=SENTINEL;
            require(call(0x254,session_kid,tx,24,&r)==EINVAL && r==SENTINEL);}
        if(scenario==14){u64 bits[2]={0,1};require(!op(0x493,session_kid,bits,16));}
        drain();goto session;
    }
    c=receive(data);
    require(c.kid==(unsigned)(c.kind==0x43?server_kid:session_kid));
    if(c.kind==0x43) {
        require(c.size==20 && get32(data+8)==METHOD);context=get32(data+12);
    } else require(c.kind==0x8041 && c.size==44 && get32(data+12)==METHOD &&
        get32(data+16)==0 && get32(data+20)==1 && get32(data+24)==16);
    check(1,"ipmi78 validated delivery");out("IPMI78-DELIVERED\n");gate();
    if(scenario==3 || scenario==5 || (scenario==17 && !restarted))return fails;
    if(scenario==10){reply_sync(ENOENT);drain();goto session;}
    if(scenario==12) {
        struct sce_ipmi_data b={PTR("12345678"),8};
        struct sce_ipmi_async_reply reply={METHOD,context,-37,1,PTR(&b),1,0};
        require(!op(0x242,session_kid,&reply,32));out("IPMI78-REPLIED\n");
        int r=SENTINEL,f;
        sc6(622,0x444,server_kid,PTR(&r),PTR(&context),4,METHOD,&f);
        out("FAIL ipmi78 fatal ack returned\n");return 92;
    }
    if(scenario==16) {
        u64 wake[3]={1,0,0};require(!op(0x202,server_kid,wake,24));
        out("IPMI78-WOKE\n");receive(data);out("FAIL ipmi78 fatal receive returned\n");return 93;
    }
    reply_sync(0);out("IPMI78-REPLIED\n");
    if(scenario==15){gate();goto session;}
    c=receive(data);require(c.kind==3 && c.size==8);int zero=0;
    require(!op(0x222,c.kid,&zero,4));
    check(1,"ipmi78 real disconnect reply");
    /* 222 reclaims the ordinary disconnected session. */
    require(simple(5,session_kid)==ENOENT);goto destroy;
session:
    require(!simple(5,session_kid));
destroy:
    require(!simple(1,server_kid));check(1,"ipmi78 server cleanup");return fails;
}
static int client(unsigned scenario)
{
    struct sce_ipmi_client_config cfg=client_config();cfg.parameter=1;cfg.queue_size[0]=1024;
    struct sce_ipmi_create a={0xffff100000000002UL,PTR(name),PTR(&cfg)};
    require(!call(2,-1,&a,24,&client_kid));
    if(scenario==1) {
        unsigned timeout=800000;int hs=SENTINEL,r=SENTINEL;
        struct sce_ipmi_connect c={0,0,PTR(&hs),PTR(&timeout)};
        out("IPMI78-WAITING\n");
        require(call(0x400,client_kid,&c,32,&r)==37 && r==SENTINEL && hs==SENTINEL && timeout<800000);
        check(1,"ipmi78 connect death writeback");goto destroy;
    }
    connect_client();
    if(scenario==4 || scenario==5 || scenario==11 || scenario==12 || scenario==17) {
        submit();retrieve(EAGAIN);out("IPMI78-WAITING\n");gate();
        if(scenario==17) {
            retrieve(ESRCH);out("IPMI78-OLD-DEAD\n");gate();connect_client();retrieve(EINVAL);
            invoke_sync(17,1);disconnect_client(0);
        } else retrieve(ESRCH);
    } else if(scenario==6 || scenario==7 || scenario==13 || scenario==14) {
        unsigned timeout=800000;u64 actual=~0UL;unsigned char data[48];fill(data,0xa5,48);
        u64 queue[5]={0,PTR(data+16),PTR(&actual),16,PTR(&timeout)};
        u64 flags[5]={0,1,0x21,PTR(&actual),PTR(&timeout)};int r=SENTINEL;
        out("IPMI78-WAITING\n");
        require(call(scenario==7 || scenario==14?0x490:0x251,client_kid,
            scenario==7 || scenario==14?flags:queue,40,&r)==ESRCH);
        require(r==SENTINEL && timeout<800000 && actual==(scenario==7?0:~0UL));
        for(unsigned i=0;i<48;i++)require(data[i]==0xa5);
        check(1,"ipmi78 wait death writeback");
    } else invoke_sync(scenario,0);
    if(scenario==15)return fails; /* process exit releases the measured busy request */
destroy:
    require(!simple(3,client_kid));check(1,"ipmi78 client cleanup");return fails;
}
int main(u64 *stack)
{
    require(stack[0]>=3);const char *s=(const char *)stack[3];unsigned n=0;
    while(*s>='0' && *s<='9')n=n*10+(*s++-'0');require(!*s && n>=1 && n<=17);
    return is((const char *)stack[2],"server")?server(n,stack[0]>3):client(n);
}
