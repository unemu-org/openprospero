/* Eight clients/sessions and four dispatchers in two independently exec'd
 * Orbis processes. Own values only: replies must correlate by session/context. */
#include "ipmi_test.h"
#define N 8
#define D 4
#define ENOSPC 28
static const char *name="SceOwnStep8";
static int server_kid,clients[N],sessions[N];
static unsigned contexts[N][2],phase,completed;
static unsigned char stacks[N][32768] __attribute__((aligned(16384)));
static volatile i64 ctids[N],ptids[N];
static void require(int ok)
{ if(!ok){out("FAIL ipmi8 prerequisite\n");sys_exit(90);} }
static int op(unsigned operation,int kid,void *a,u64 n)
{ int r=SENTINEL,e=call(operation,kid,a,n,&r);require(e || !r);return e; }
static unsigned word(const void *p)
{ unsigned n;__builtin_memcpy(&n,p,4);return n; }
static struct sce_ipmi_control receive(unsigned char *data)
{
    struct sce_ipmi_control c={0};struct sce_ipmi_receive a={PTR(data),1024,PTR(&c),0};
    require(!op(0x201,server_kid,&a,32));return c;
}
static unsigned slot(unsigned kid)
{ for(unsigned i=0;i<N;i++)if((unsigned)sessions[i]==kid)return i;sys_exit(91); }
static void finish_thread(unsigned index)
{
    __atomic_fetch_add(&completed,1,__ATOMIC_RELEASE);
    int f;sc6(431,PTR(&ctids[index]),0,0,0,0,0,&f);__builtin_unreachable();
}
static void dispatch(void *arg)
{
    unsigned index=(unsigned)(u64)arg;unsigned char data[1024];
    for(unsigned j=0;j<(phase==2?4U:2U);j++) {
        struct sce_ipmi_control c=receive(data);
        if(phase==0) {
            require(c.kind==1 && c.size==344);unsigned i=word(data+340);require(i<N);
            struct sce_ipmi_session_config cfg={16,0};
            struct sce_ipmi_session a={0xffff100000001000UL+i,PTR(&cfg)};
            require(!call(4,-1,&a,16,&sessions[i]));clients[i]=c.kid;
            /* READ AV onNewClient returns an index, including positive ones. */
            int answer=(int)i;require(!op(0x212,c.kid,&answer,4));
        } else {
            if(phase==1)require(c.kind==0x8041 && word(data+12)==0x810000+slot(c.kid));
            else {
                u64 object;__builtin_memcpy(&object,data,8);
                require(c.kind==0x43 && c.kid==(unsigned)server_kid &&
                    object>=0xffff100000001000UL && object-0xffff100000001000UL<N);
                unsigned i=object-0xffff100000001000UL,k=word(data+8)-0x820000-i*2;
                require(k<2);contexts[i][k]=word(data+12);
            }
        }
    }
    finish_thread(index);
}
static void invoke(void *arg)
{
    unsigned i=(unsigned)(u64)arg,value=0;int method=SENTINEL;
    struct sce_ipmi_buffer b={PTR(&value),4,~0UL};
    struct sce_ipmi_invoke a={0x810000+i,0,1,0,0,PTR(&b),PTR(&method),1,0};
    require(!op(0x320,clients[i],&a,48) && value==i+0x123400 && b.actual==4 && method==-(int)i-1);
    finish_thread(i);
}
static void spawn(unsigned i,void (*entry)(void *))
{
    struct {
        void (*entry)(void *);void *arg,*stack;u64 stack_size;void *tls;u64 tls_size;
        volatile i64 *child_tid,*parent_tid;int flags;void *rtp,*spare[3];
    } a={.entry=entry,.arg=(void *)(u64)i,.stack=stacks[i],.stack_size=sizeof(stacks[i]),
        .child_tid=&ctids[i],.parent_tid=&ptids[i]};
    int f;sc6(455,PTR(&a),sizeof(a),0,0,0,0,&f);require(!f);
}
static void join(unsigned count)
{
    for(unsigned j=0;j<1000 && __atomic_load_n(&completed,__ATOMIC_ACQUIRE)<count;j++)pause_ms(5);
    require(__atomic_load_n(&completed,__ATOMIC_ACQUIRE)==count);
    /* A thread can announce completion just before its final kernel exit. */
    for(unsigned i=0;i<count;i++) {
        for(unsigned j=0;j<1000 && __atomic_load_n(&ctids[i],__ATOMIC_ACQUIRE)!=1;j++)pause_ms(1);
        require(ctids[i]==1);
    }
}
static void dispatch_phase(unsigned n)
{
    phase=n;completed=0;for(unsigned i=0;i<D;i++){ctids[i]=0;spawn(i,dispatch);}join(D);
}
static int server(void)
{
    struct sce_ipmi_server_config cfg={.size=56,.input_size=768,.output_size=768,.flags={0,1,0}};
    struct sce_ipmi_create a={0xffff100000000001UL,PTR(name),PTR(&cfg)};
    require(!call(0,-1,&a,24,&server_kid));out("IPMI8-READY\n");dispatch_phase(0);
    check(1,"ipmi8 eight sessions four dispatchers");dispatch_phase(1);
    for(unsigned n=N;n;n--) {
        unsigned i=n-1,value=i+0x123400;
        struct sce_ipmi_buffer b={PTR(&value),4,4};struct sce_ipmi_reply a={-(int)i-1,1,PTR(&b),1,0};
        require(!op(0x232,sessions[i],&a,24));
    }
    check(1,"ipmi8 reversed sync replies");dispatch_phase(2);
    out("IPMI8-COLLECTED\n");require(input_byte());
    for(unsigned n=N*2;n;n--) {
        unsigned i=(n-1)/2,k=(n-1)%2,value=i*10+k;
        struct sce_ipmi_data b={PTR(&value),4};
        struct sce_ipmi_async_reply a={0x820000+i*2+k,contexts[i][k],-(int)value-1,1,PTR(&b),1,0};
        require(!op(0x242,sessions[i],&a,32));
        int r=SENTINEL,f;
        sc6(622,0x444,server_kid,PTR(&r),PTR(&contexts[i][k]),4,a.method,&f);require(!f && !r);
    }
    for(unsigned i=0;i<N;i++) {
        unsigned value=i+0x555500;u64 tx[3]={0,PTR(&value),4},flags[2]={0,2};
        require(!op(0x254,sessions[i],tx,24) && !op(0x493,sessions[i],flags,16));
    }
    check(1,"ipmi8 reversed async and isolated flags queues");out("IPMI8-REPLIED\n");require(input_byte());
    /* Successful result consumption has returned all async slots. */
    dispatch_phase(2);
    for(unsigned i=0;i<N;i++) {
        for(unsigned k=0;k<2;k++) {
            unsigned value=i*10+k;struct sce_ipmi_data b={PTR(&value),4};
            struct sce_ipmi_async_reply a={0x820000+i*2+k,contexts[i][k],0,1,PTR(&b),1,0};
            require(!op(0x242,sessions[i],&a,32));int r=SENTINEL,f;
            sc6(622,0x444,server_kid,PTR(&r),PTR(&contexts[i][k]),4,a.method,&f);require(!f && !r);
        }
    }
    out("IPMI8-RECOVERED\n");require(input_byte());
    /* Client exit under outstanding completed results. Sessions remain until
     * the server deletes them, which also releases notifications and queues. */
    for(unsigned i=0;i<N;i++)require(!simple(5,sessions[i]));
    require(!simple(1,server_kid));check(1,"ipmi8 teardown under load");return fails;
}
static void submit(unsigned i,unsigned k,int full)
{
    unsigned context=0xdeadbeef;struct sce_ipmi_async a={0x820000+i*2+k,0,1,0,0,0,PTR(&context),1,0};
    int r=SENTINEL,e=call(0x241,clients[i],&a,48,&r);
    require(e==(full?ENOSPC:0) && r==(full?SENTINEL:0));
    if(full)require(context==0xdeadbeef);else {require(context && context!=0xdeadbeef);contexts[i][k]=context;}
}
static int client(void)
{
    struct sce_ipmi_client_config cfg=client_config();cfg.async_count=2;cfg.parameter=1;cfg.queue_size[0]=1024;
    for(unsigned i=0;i<N;i++) {
        struct sce_ipmi_create a={0xffff100000002000UL+i,PTR(name),PTR(&cfg)};
        require(!call(2,-1,&a,24,&clients[i]));unsigned timeout=2000000;int hs=SENTINEL;
        struct sce_ipmi_connect c={PTR(&i),4,PTR(&hs),PTR(&timeout)};
        require(!op(0x400,clients[i],&c,32) && hs==(int)i);
    }
    check(1,"ipmi8 nonnegative handshake results");
    completed=0;for(unsigned i=0;i<N;i++){ctids[i]=0;spawn(i,invoke);}join(N);
    check(1,"ipmi8 sync session isolation");
    for(unsigned i=0;i<N;i++){submit(i,0,0);submit(i,1,0);submit(i,0,1);}
    check(1,"ipmi8 exhaustion preserves outputs");out("IPMI8-WAITING\n");require(input_byte());
    for(unsigned n=N*2;n;n--) {
        unsigned i=(n-1)/2,k=(n-1)%2,value=~0U;int method=SENTINEL;
        struct sce_ipmi_buffer b={PTR(&value),4,~0UL};
        struct sce_ipmi_async_get a={0x820000+i*2+k,contexts[i][k],PTR(&method),1,0,PTR(&b),1,0};
        require(!op(0x243,clients[i],&a,40) && value==i*10+k && b.actual==4 && method==-(int)value-1);
    }
    for(unsigned i=0;i<N;i++) {
        u64 bits=0,flags[4]={0,3,1,PTR(&bits)};
        require(!op(0x491,clients[i],flags,32) && bits==3);
        unsigned value=~0U;u64 actual=~0UL,rx[4]={0,PTR(&value),PTR(&actual),4};
        require(!op(0x252,clients[i],rx,32) && value==i+0x555500 && actual==4);
        submit(i,0,0);submit(i,1,0);submit(i,0,1);
    }
    check(1,"ipmi8 recovery and traffic isolation");out("IPMI8-RESUBMITTED\n");require(input_byte());
    return fails; /* real image exit tests teardown with unconsumed results */
}
int main(u64 *stack)
{ require(stack[0]==2);return is((const char *)stack[2],"server")?server():client(); }
