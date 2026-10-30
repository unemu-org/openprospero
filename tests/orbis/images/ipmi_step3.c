/* Own two-process transport oracle. No service reply is supplied by the kernel.
 * public: original 11.00 overloads AND dispatcher, resolved by export name.
 * raw: same transactions with checked 622 records, runnable without firmware.
 * Userspace READ references and the unmeasured policies: t2-ipmi-step3.md.
 */
#include "ipmi_test.h"
#define EFAULT 14
#define EMSGSIZE 40
static int public_mode, server_kid, session_kid=-1;
static int library_handle;
static unsigned deliveries;
static unsigned char server_memory[256] __attribute__((aligned(32)));
static unsigned char session_memory[256] __attribute__((aligned(32)));
static void *server_object, *session_object;
static int (*reply_simple)(void *,int,const void *,u64);
static int (*reply_desc)(void *,int,const struct sce_ipmi_buffer *,unsigned);
static int (*create_session)(void *,void **,void *,void *);
static int (*shutdown_dispatcher)(void *);
static unsigned char answer[64];
static void note(const char *what,u64 value)
{
    char hex[17];
    for(unsigned i=0;i<16;i++)hex[i]="0123456789abcdef"[(value>>(60-4*i))&15];
    hex[16]=0;out("# ipmi ");out(what);out(" 0x");out(hex);out("\n");
}

static void *symbol(int handle,const char *name)
{
    void *p=0;int f;
    sc6(591,handle,PTR(name),PTR(&p),0,0,0,&f);
    if(f || !p){out("FAIL ipmi public export unavailable\n");sys_exit(95);}
    return p;
}
#include "ipmi_step46_boundary.h"
/* The callback computes an independent answer from the delivered bytes.
 * 0x30013 has the Lnc shape (empty input, 12-byte output), with our own answer.
 * No Sony response fixture is used in this test. */
static u64 compute(unsigned method,const unsigned char *in,u64 n,u64 capacity)
{
    if(method==0x30013) {
        check(n==0 && capacity==12,"ipmi step3 own status shape");
        put32(answer,deliveries);put32(answer+4,deliveries*7);put32(answer+8,0x13579bdf);
        return 12;
    }
    for(u64 i=0;i<n;i++)answer[i]=in[i]^0x5a;
    return capacity ? n : 0;
}
static int respond(void *session,unsigned method,const void *in,u64 n,u64 capacity,int mode)
{
    if(deliveries==0)
        step46_boundary(public_mode ? *(int *)((unsigned char *)session+8) : session_kid,
            session,library_handle,1);
    deliveries++;
    u64 length=compute(method,in,n,capacity);
    int result=method==0x30013 ? 0 : -37;
    struct sce_ipmi_buffer b={PTR(answer),sizeof(answer),length};
    int r=SENTINEL;
    if(public_mode) {
        if(method==0x100) {
            b.actual=capacity+1;
            int e=mode ? reply_desc(session,result,&b,1) : reply_simple(session,result,answer,b.actual);
            check(e!=0,"ipmi step3 excess response retained");
            b.actual=length;b.data=1;
            e=mode ? reply_desc(session,result,&b,1) : reply_simple(session,result,(void *)1,length);
            check(e!=0,"ipmi step3 faulting reply retained");b.data=PTR(answer);
        }
        return mode ? reply_desc(session,result,&b,1) : reply_simple(session,result,answer,length);
    }
    /* A fault or excess response must leave this delivered request replyable. */
    struct sce_ipmi_reply a={result,1,PTR(&b),(unsigned)mode,0};
    if(method==0x100) {
        b.actual=capacity+1;
        check(call(0x232,session_kid,&a,sizeof(a),&r)==EMSGSIZE && r==SENTINEL,
            "ipmi step3 excess response retained");
        b.actual=length;b.data=1;
        check(call(0x232,session_kid,&a,sizeof(a),&r)==EFAULT,
            "ipmi step3 faulting reply retained");
        b.data=PTR(answer);
    }
    return call(0x232,session_kid,&a,sizeof(a),&r);
}
/* Itanium C++ EventHandler ABI; slots come from the 11.00 userspace
 * dispatcher (+0x24b7/+0x2789/+0x2f33), never a retail kernel. */
static void descriptor(void *self,void *session,unsigned method,
    const struct sce_ipmi_data *in,unsigned count,struct sce_ipmi_buffer *outbuf,unsigned outputs)
{
    (void)self;
    check(count==1 && outputs==1,"ipmi step3 descriptor callback");
    check(!respond(session,method,(void *)in[0].data,in[0].size,outbuf[0].capacity,1),
        "ipmi step3 server reply");
}
static void simple_callback(void *self,void *session,unsigned method,void *in,u64 n,
    u64 memory_size,void *output,u64 capacity)
{
    (void)self;(void)memory_size;(void)output;
    check(!respond(session,method,in,n,capacity,0),"ipmi step3 server reply");
}
static int connected_callback(void *self,void *server,void *config,void *data,u64 size)
{
    (void)self;(void)data;
    check(size==0,"ipmi step3 empty handshake");
    return create_session(server,&session_object,config,session_memory);
}
static void disconnected_callback(void *self,void *session)
{
    (void)self;
    check(session==session_object,"ipmi step3 session identity");
    check(!shutdown_dispatcher(server_object),"ipmi step3 dispatcher shutdown");
}
static void unused_callback(void) { out("FAIL ipmi unexpected callback\n");sys_exit(96); }
static void (*const callbacks[])(void)={unused_callback,unused_callback,
    (void (*)(void))descriptor,unused_callback,(void (*)(void))connected_callback,
    (void (*)(void))disconnected_callback,unused_callback,(void (*)(void))simple_callback,
    unused_callback};
static const void *handler=callbacks;

static int server(int handle)
{
    library_handle=handle;
    if(public_mode) {
        unsigned char config[64]={0},scratch[1024];
        void (*config_ctor)(void *)=symbol(handle,"_ZN4IPMI6Server6ConfigC1Ev");
        int (*create)(void **,const void *,void *,void *)=
            symbol(handle,"_ZN4IPMI6Server6createEPPS0_PKNS0_6ConfigEPvS6_");
        int (*dispatch)(void *,void *,u64)=symbol(handle,"_ZN4IPMI4impl10ServerImpl13runDispatcherEPvm");
        create_session=symbol(handle,"_ZN4IPMI4impl10ServerImpl13createSessionEPPNS_7SessionEPvS5_");
        shutdown_dispatcher=symbol(handle,"_ZN4IPMI4impl10ServerImpl18shutdownDispatcherEv");
        config_ctor(config);out("# ipmi public config constructed\n");
        put64(config,256);put64(config+8,256);put64(config+16,PTR(&handler));
        config[24]=1;
        const char *name="SceOpStep3IPMI";__builtin_memcpy(config+25,name,slen(name)+1);
        int error=create(&server_object,config,0,server_memory);
        if(error){note("public create",(unsigned)error);return 81;}
        out("IPMI-READY\n");
        check(!dispatch(server_object,scratch,sizeof(scratch)),"ipmi step3 original dispatcher");
        check(simple(5,*(int *)(session_memory+8))==ENOENT,"ipmi step3 destroy session");
        *(int *)(session_memory+8)=-1;
        int (*destroy)(void *)=symbol(handle,"_ZN4IPMI4impl10ServerImpl7destroyEv");
        check(!destroy(server_object),"ipmi step3 destroy server");
    } else {
        struct sce_ipmi_server_config cfg={.size=0x38,.input_size=256,.output_size=256,
            .flags={0,1,0},.handler=PTR(&handler)};
        struct sce_ipmi_create a={PTR(server_memory),PTR("SceOpStep3IPMI"),PTR(&cfg)};
        if(call(0,-1,&a,sizeof(a),&server_kid))return 82;
        out("IPMI-READY\n");
        for(;;) {
            unsigned char data[1024],control[256];int r;
            fill(data,0xa5,sizeof(data));fill(control,0xa5,sizeof(control));
            struct sce_ipmi_receive rx={PTR(data),sizeof(data),PTR(control),0};
            if(call(0x201,server_kid,&rx,sizeof(rx),&r))return 83;
            struct sce_ipmi_control c;__builtin_memcpy(&c,control,sizeof(c));
            check(c.object==PTR(&handler),"ipmi step3 owner callback");
            if(c.kind==1) {
                struct sce_ipmi_session_config sc={16,0};
                struct sce_ipmi_session sa={PTR(session_memory),PTR(&sc)};
                if(call(4,-1,&sa,sizeof(sa),&session_kid))return 84;
                int zero=0;if(call(0x212,c.kid,&zero,4,&r))return 85;
            } else if(c.kind==0x8041 || c.kind==0x8051) {
                uint32_t words[5];__builtin_memcpy(words,data+8,sizeof(words));
                unsigned method=words[1],n=words[4];
                if(words[2]!=1 || words[3]!=1 || n>17)return 86;
                uint32_t capacity;__builtin_memcpy(&capacity,data+28+n,4);
                unsigned char expected[1024];fill(expected,0xa5,sizeof(expected));
                put64(expected,PTR(session_memory));__builtin_memcpy(expected+8,data+8,4);
                put32(expected+12,method);put32(expected+16,1);put32(expected+20,1);put32(expected+24,n);
                for(unsigned i=0;i<n;i++)expected[28+i]=(unsigned char)i;
                if(method==0 && n==4)put32(expected+28,11);
                put32(expected+28+n,capacity);
                /* MEASURED tests/experiments/s27_ipmi_output_extent.expected,
                 * seq 9/10: client output prefill follows the packed message.
                 * The read-only page holds zero; after the retained reply is
                 * consumed, the next method 7 call submits its 0x5a output. */
                if(method==0x30013)fill(expected+32+n,0x6d,capacity);
                if(method==0x100)fill(expected+32+n,0,capacity);
                if(method==7 && n==1 && capacity==1)fill(expected+32+n,0x5a,capacity);
                check(c.kid==(unsigned)session_kid && c.size==32+n+capacity &&
                    equal(data,expected,sizeof(data)),"ipmi step3 raw packing and tails");
                if(respond(session_memory,method,data+28,n,capacity,c.kind==0x8041))return 87;
            } else if(c.kind==3) {
                int zero=0;check(!call(0x222,c.kid,&zero,4,&r),"ipmi step3 disconnect reply");break;
            } else return 88;
        }
        check(simple(5,session_kid)==ENOENT,"ipmi step3 destroy session");
        check(!simple(1,server_kid),"ipmi step3 destroy server");
    }
    /* 23 earlier calls + two faulting deliveries + two post-retry calls.
     * Consuming each retained reply must not deliver another request. */
    check(deliveries==27,"ipmi step3 exactly once callbacks");
    return fails;
}

static int client(int handle)
{
    unsigned char object[256]={0};int r,kid;
    int (*invoke_simple)(void *,unsigned,const void *,u64,int *,void *,u64 *,u64)=0;
    int (*invoke_desc)(void *,unsigned,const struct sce_ipmi_data *,unsigned,int *,struct sce_ipmi_buffer *,unsigned)=0;
    if(public_mode) {
        void (*ctor)(void *)=symbol(handle,"_ZN4IPMI4impl10ClientImplC1Ev");ctor(object);
        invoke_simple=symbol(handle,"_ZN4IPMI4impl10ClientImpl16invokeSyncMethodEjPKvmPiPvPmm");
        invoke_desc=symbol(handle,"_ZN4IPMI4impl10ClientImpl16invokeSyncMethodEjPKNS_8DataInfoEjPiPNS_10BufferInfoEj");
    }
    struct sce_ipmi_client_config cfg=client_config();
    struct sce_ipmi_create create={PTR(object),PTR("SceOpStep3IPMI"),PTR(&cfg)};
    if(call(2,-1,&create,sizeof(create),&kid))return 89;
    put32(object+8,kid);
    int hs=SENTINEL;uint32_t timeout=2000000;
    struct sce_ipmi_connect conn={0,0,PTR(&hs),PTR(&timeout)};
    if(call(0x400,kid,&conn,sizeof(conn),&r) || hs)return 90;
    step46_boundary(kid,object,handle,0);
    unsigned sizes[]={0,1,15,16,17};
    for(unsigned n=0;n<5;n++)for(unsigned output=0;output<2;output++)for(unsigned mode=0;mode<2;mode++) {
        unsigned char in[17],outbuf[49];u64 actual=~0UL,capacity=output ? 23 : 0;
        int method=SENTINEL,error;
        for(unsigned i=0;i<17;i++)in[i]=(unsigned char)i;
        fill(outbuf,0xa5,sizeof(outbuf));
        struct sce_ipmi_data input={PTR(in),sizes[n]};
        struct sce_ipmi_buffer b={PTR(outbuf+16),capacity,~0UL};
        if(public_mode) {
            error=mode ? invoke_desc(object,7,&input,1,&method,&b,1) :
                invoke_simple(object,7,in,sizes[n],&method,outbuf+16,&actual,capacity);
            if(mode)actual=b.actual;
        } else {
            struct sce_ipmi_invoke a={.method=7,.inputs=1,.outputs=1,.in=PTR(&input),
                .out=PTR(&b),.result=PTR(&method),.mode=mode};
            error=call(0x320,kid,&a,sizeof(a),&r);actual=b.actual;
        }
        int ok=!error && method==-37 && actual==(output ? sizes[n] : 0);
        for(unsigned i=0;i<49;i++)ok &= outbuf[i]==(i>=16 && i<16+actual ? (unsigned char)((i-16)^0x5a) : 0xa5);
        check(ok,"ipmi step3 mixed mode matrix");
    }
    /* The observed r41 input/output shape; this server supplies its own result. */
    {
        uint32_t service=11;int method=SENTINEL,error;u64 actual=~0UL;
        struct sce_ipmi_data d={PTR(&service),4};struct sce_ipmi_buffer b={0,0,~0UL};
        struct sce_ipmi_invoke a={.method=0,.inputs=1,.outputs=1,.in=PTR(&d),.out=PTR(&b),.result=PTR(&method)};
        error=public_mode ? invoke_simple(object,0,&service,4,&method,0,&actual,0) : call(0x320,kid,&a,sizeof(a),&r);
        if(!public_mode)actual=b.actual;
        check(!error && method==-37 && actual==0,"ipmi step3 r41 shape gets own reply");
    }
    /* Own Lnc-shaped callback computes its result from its delivery count. */
    for(unsigned mode=0;mode<2;mode++) {
        unsigned char status[12];fill(status,0x6d,sizeof(status));
        int method=SENTINEL,error;u64 actual=~0UL;
        struct sce_ipmi_data in={0,0};struct sce_ipmi_buffer b={PTR(status),12,~0UL};
        if(public_mode) {
            error=mode ? invoke_desc(object,0x30013,&in,1,&method,&b,1) :
                invoke_simple(object,0x30013,0,0,&method,status,&actual,12);
            if(mode)actual=b.actual;
        } else {
            struct sce_ipmi_invoke a={.method=0x30013,.inputs=1,.outputs=1,.in=PTR(&in),.out=PTR(&b),.result=PTR(&method),.mode=mode};
            error=call(0x320,kid,&a,sizeof(a),&r);actual=b.actual;
        }
        unsigned char expected[12];put32(expected,22+mode);put32(expected+4,(22+mode)*7);put32(expected+8,0x13579bdf);
        check(!error && !method && actual==12 && equal(status,expected,12),"ipmi step3 own computed status");
    }
    /* Submit reads the output prefill; only final reply copyout must fault. */
    int f;
    i64 readonly=sc6(NR_MMAP,0,0x4000,PROT_READ|PROT_WRITE,MAP_PRIVATE|MAP_ANON,-1,0,&f);
    check(!f,"ipmi step3 output page maps writable");
    if(f)return fails;
    *(unsigned char *)readonly=0;
    sc6(NR_MPROTECT,readonly,0x4000,PROT_READ,0,0,0,&f);
    check(!f,"ipmi step3 output page becomes read-only");
    if(f)return fails;
    for(unsigned mode=0;mode<2;mode++) {
        unsigned char in[1]={0},output[2]={0xa5,0xa5};int method=SENTINEL;
        struct sce_ipmi_data d={PTR(in),1};struct sce_ipmi_buffer b={readonly,1,~0UL};
        struct sce_ipmi_invoke a={.method=0x100,.inputs=1,.outputs=1,.in=PTR(&d),.out=PTR(&b),.result=PTR(&method),.mode=mode};
        u64 actual=~0UL;
        int error=public_mode ? (mode ? invoke_desc(object,0x100,&d,1,&method,&b,1) :
            invoke_simple(object,0x100,in,1,&method,(void *)readonly,&actual,1)) : call(0x320,kid,&a,sizeof(a),&r);
        check((public_mode ? error!=0 : error==EFAULT) && method==SENTINEL,
            "ipmi step3 client EFAULT retains result");
        b.data=PTR(output);
        error=public_mode ? (mode ? invoke_desc(object,0x100,&d,1,&method,&b,1) :
            invoke_simple(object,0x100,in,1,&method,output,&actual,1)) : call(0x320,kid,&a,sizeof(a),&r);
        if(!public_mode || mode)actual=b.actual;
        check(!error && method==-37 && actual==1 && output[0]==0x5a && output[1]==0xa5,
            "ipmi step3 retry consumes retained result");
        a.method=7;
        error=public_mode ? (mode ? invoke_desc(object,7,&d,1,&method,&b,1) :
            invoke_simple(object,7,in,1,&method,output,&actual,1)) : call(0x320,kid,&a,sizeof(a),&r);
        check(!error,"ipmi step3 session usable after fault");
    }
    sc6(NR_MUNMAP,readonly,0x4000,0,0,0,0,&f);
    check(!f,"ipmi step3 output page unmapped");
    timeout=1000000;u64 disc=PTR(&timeout);
    check(!call(0x310,kid,&disc,8,&r),"ipmi step3 disconnect");
    check(!simple(3,kid),"ipmi step3 destroy client");put32(object+8,-1);
    return fails;
}
static int step3_main(u64 *stack)
{
#ifdef IPMI_PUBLIC_ENTRY
    /* A dynamic Sony executable enters through libkernel, which initializes
     * its pthread/TLS runtime before our CRT. Keep one real runtime import. */
    extern int getpid(void);
    if(getpid()<=0)return 94;
#endif
    if(stack[0]<2)return 91;
    public_mode=stack[0]>2 && is((const char *)stack[3],"public");
    int handle=-1;
    if(public_mode) {
        out("# ipmi public loading\n");
        int f;i64 error=sc6(594,PTR("/system/common/lib/libSceIpmi.sprx"),0,PTR(&handle),0,0,0,&f);
        if(f){note("load errno",error);return 92;}
        out("# ipmi public loaded\n");
        reply_simple=symbol(handle,"_ZN4IPMI4impl11SessionImpl26respondToSyncMethodRequestEiPKvm");
        reply_desc=symbol(handle,"_ZN4IPMI4impl11SessionImpl26respondToSyncMethodRequestEiPKNS_10BufferInfoEj");
    }
    int rc=is((const char *)stack[2],"server") ? server(handle) : client(handle);
    if(public_mode){int f;sc6(595,handle,0,0,0,0,0,&f);if(f)rc=93;}
    return rc;
}
#ifdef IPMI_PUBLIC_ENTRY
int main(int argc,char **argv)
{
    u64 stack[4]={(u64)argc,0,0,0};
    for(int i=0;i<argc && i<3;i++)stack[i+1]=PTR(argv[i]);
    return step3_main(stack);
}
#else
int main(u64 *stack) { return step3_main(stack); }
#endif
