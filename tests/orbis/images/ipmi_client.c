/* Own Orbis client, launched independently from ipmi_server by run.py. */
#include "ipmi_test.h"
/* Retail S22: tests/experiments/s22_ipmi{,_err_size}.app.expected.
 * These clients need no server or connection; KIDs remain opaque. */
static void s22_client_facts(void)
{
    for(unsigned size=24;size>=23;size--) {
        struct sce_ipmi_client_config cfg=client_config();
        u64 object=0;
        struct sce_ipmi_create create={PTR(&object),PTR("OpS22Echo"),PTR(&cfg)};
        int kid=SENTINEL,f;
        i64 rc=sc6(622,2,-1,PTR(&kid),PTR(&create),size,COOKIE,&f);
        check(!f && rc==0 && kid>=0 && kid!=SENTINEL,
            size==24 ? "ipmi S22 create size 24" : "ipmi S22 create size 23");
        if(f || rc || kid<0 || kid==SENTINEL)return;
        if(size==24) {
            u64 value=~0UL,dest=PTR(&value);
            int result=SENTINEL;
            rc=sc6(622,0x467,kid,PTR(&result),PTR(&dest),8,COOKIE,&f);
            check(!f && rc==0 && result==0 && value==0x22552255,
                "ipmi S22 raw getter userData");
        }
        int result=SENTINEL;
        rc=sc6(622,3,kid,PTR(&result),0,0,COOKIE,&f);
        check(!f && rc==0 && result==0,
            size==24 ? "ipmi S22 destroy size 24 client" : "ipmi S22 destroy size 23 client");
        if(f || rc || result)return;
    }
}
static unsigned char destroy_stack[32768] __attribute__((aligned(16384)));
static volatile i64 destroy_ctid,destroy_ptid;
static unsigned destroy_done;
static void pending_destroy(void *arg)
{
    int r=SENTINEL,f;
    if(!input_byte())sys_exit(92);
    int error=call(3,(int)(u64)arg,0,0,&r);
    check(error==EBUSY && r==-1,"ipmi pending discovery destroy EBUSY without cancellation");
    out("IPMI-DESTROY-CHECKED\n");
    __atomic_store_n(&destroy_done,1,__ATOMIC_RELEASE);
    sc6(431,0,0,0,0,0,0,&f);
    __builtin_unreachable();
}
int main(u64 *stack)
{
    const char *mode=stack[0]>1 ? (const char *)stack[2] : "normal";
    int kid,r,hs=SENTINEL,error;
    uint32_t timeout=2000000;
    struct sce_ipmi_connect connect={0,0,PTR(&hs),PTR(&timeout)};
    if(is(mode,"normal")) {
        s22_client_facts();
        if(fails)return fails;
    }
    if(is(mode,"signal-connect")) {
        enable_signal(); kid=make_client("OpMissingIPMI");
        connect.timeout=0; out("IPMI-WAITING\n");
        error=call(0x400,kid,&connect,32,&r);
        check(error==EINTR,"ipmi connect interrupted"); return fails;
    }
    if(flag_lifecycle(mode)) {
        struct sce_ipmi_client_config cfg=client_config();cfg.parameter=1;
        struct sce_ipmi_create create={0xffff100000000002UL,PTR("OpStep1IPMI"),PTR(&cfg)};
        kid=-1;if(call(2,-1,&create,24,&kid))return 80;
    } else kid=step2(mode) ? make_step2_client() : make_client("OpStep1IPMI");
    if(kid<0)return 80;
    if(step2(mode)) {
        timeout=is(mode,"step2-finite") ? 2000000 : 0;
        if(is(mode,"step2-null")) {
            connect.timeout=0;
            struct {
                void (*entry)(void *);void *arg,*stack;u64 stack_size;void *tls;u64 tls_size;
                volatile i64 *child_tid,*parent_tid;int flags;void *rtp,*spare[3];
            } param={.entry=pending_destroy,.arg=(void *)(u64)kid,
                .stack=destroy_stack,.stack_size=sizeof(destroy_stack),
                .child_tid=&destroy_ctid,.parent_tid=&destroy_ptid};
            int f;sc6(455,PTR(&param),sizeof(param),0,0,0,0,&f);
            if(f)return 93;
        }
        out("IPMI-CONNECTING\n");
    }
    error=call(0x400,kid,&connect,32,&r);
    if(step2(mode))out("IPMI-CONNECT-RETURNED\n");
    if(is(mode,"step2-null")) {
        for(unsigned i=0;i<100 && !__atomic_load_n(&destroy_done,__ATOMIC_ACQUIRE);i++)pause_ms(10);
        if(!__atomic_load_n(&destroy_done,__ATOMIC_ACQUIRE))return 94;
    }
    check(!error && !r && hs==(is(mode,"reject") ? -7 : 0),"ipmi handshake has separate result");
    if(error || fails)return 81;
    if(is(mode,"reject")) {
        r=SENTINEL;error=call(3,kid,0,0,&r);
        check(!error && !r,"ipmi rejected client destroyed");
        return fails;
    }
    if(flag_lifecycle(mode)) {
        struct { u64 pre,bits,post; } b={0x11223344,~0UL,0x55667788};
        struct { unsigned pre,value,post; } t={0x11223344,5000000,0x55667788};
        struct { int pre,value,post; } result={0x11223344,SENTINEL,0x55667788};
        u64 a[5]={0,8,0x21,PTR(&b.bits),PTR(&t.value)};
        if(is(mode,"flag-signal"))enable_signal();
        out("IPMI-FLAG-WAITING\n");
        error=is(mode,"flag-signal") ? call_with_signal(0x490,kid,a,40,&result.value) :
            call(0x490,kid,a,40,&result.value);
        check(error==(is(mode,"flag-signal")?EINTR:ESRCH) && b.bits==0 &&
            b.pre==0x11223344 && b.post==0x55667788 && t.pre==0x11223344 &&
            t.post==0x55667788 && t.value>0 && t.value<5000000 &&
            result.pre==0x11223344 && result.post==0x55667788 && result.value==SENTINEL,
            "ipmi flag wait interrupted preserves canaries");
        if(is(mode,"flag-signal")) {
            out("IPMI-FLAG-INTERRUPTED\n");t.value=2000000;
            error=call(0x490,kid,a,40,&r);
            check(!error && !r && b.bits==8,"ipmi flag usable after signal");
        }
        unsigned char data[16];fill(data,0xa5,sizeof(data));u64 actual=~0UL;
        u64 rx[4]={0,PTR(data),PTR(&actual),sizeof(data)};r=SENTINEL;
        error=call(0x252,kid,rx,32,&r);
        int ok=is(mode,"flag-signal") ? !error && !r && actual==8 &&
            equal(data,"queued46",8) : error==57 && r==SENTINEL && actual==~0UL;
        for(unsigned i=is(mode,"flag-signal")?8:0;i<sizeof(data);i++)ok &= data[i]==0xa5;
        check(ok,"ipmi queued message after signal or peer exit");
        check(!simple(3,kid),"ipmi flag lifecycle destroy client");return fails;
    }
    if(is(mode,"signal-invoke")) enable_signal();
    unsigned sizes[5]={0,1,15,16,17};
    for(unsigned count=1;count<=2;count++) for(unsigned n=0;n<5;n++) {
        unsigned len=sizes[n];
        unsigned char in[2][49],outbuf[2][49];
        struct sce_ipmi_data data[2]; struct sce_ipmi_buffer bufs[2];
        int method=SENTINEL;
        fill(in,0x5a,sizeof(in)); fill(outbuf,0xa5,sizeof(outbuf));
        for(unsigned i=0;i<2;i++) {
            for(unsigned j=0;j<len;j++)in[i][16+j]=(unsigned char)(j+31*i+n);
            data[i]=(struct sce_ipmi_data){PTR(in[i]+16),len};
            bufs[i]=(struct sce_ipmi_buffer){PTR(outbuf[i]+16),len,~0UL};
        }
        struct sce_ipmi_invoke a={.method=0x22550001,.inputs=count,.outputs=count,
            .in=PTR(data),.out=PTR(bufs),.result=PTR(&method),.mode=1};
        if(!is(mode,"normal") && !is(mode,"terminate") && !is(mode,"signal-invoke") && !step2(mode)) {
            out("IPMI-WAITING\n"); error=call(0x320,kid,&a,48,&r);
            check(is(mode,"serverdeath") && error==ESRCH && method==SENTINEL,
                "ipmi server death wakes sync client");
            return fails;
        }
        if(is(mode,"signal-invoke") && count==1 && n==0) {
            error=invoke_with_signal(kid,&a,&r);
            check(error==EINTR && method==SENTINEL,"ipmi delivered invoke interrupted");
            out("IPMI-INTERRUPTED\n");
            /* Same logical call; server must see exactly one delivery. */
            error=call(0x320,kid,&a,48,&r);
            check(!error && method==0x2255,"ipmi interrupted invoke retry consumes reply");
        } else error=call(0x320,kid,&a,48,&r);
        int ok=!error && !r && method==0x2255;
        for(unsigned i=0;i<count;i++) {
            ok &= bufs[i].actual==len && bufs[i].capacity==len && bufs[i].data==PTR(outbuf[i]+16);
            for(unsigned j=0;j<49;j++)
                ok &= outbuf[i][j]==(j>=16 && j<16+len ? (unsigned char)(0xc0+j-16+7*i+n) : 0xa5);
        }
        check(ok,"ipmi two-process sync");
        if(is(mode,"signal-invoke") && count==1 && n==1)
            check(ok,"ipmi session usable after signal");
    }
    /* Same 0x30013 shape as measured, supplied by our server fixture. */
    unsigned char status[12]; fill(status,0x6d,sizeof(status)); int method=SENTINEL;
    struct sce_ipmi_buffer buf={PTR(status),12,~0UL};
    struct sce_ipmi_invoke status_call={.method=0x30013,.outputs=1,.out=PTR(&buf),.result=PTR(&method),.mode=1};
    error=call(0x320,kid,&status_call,48,&r);
    unsigned char expected[12]={0x0e,0x2c,0x00,0x60,0x01,0x25,0x00,0x60,0x05,0,0,0};
    check(!error && !r && !method && buf.actual==12 && equal(status,expected,12),"ipmi 0x30013 opaque 12-byte response");
    if(is(mode,"terminate")) {
        check(!simple(0x520,kid),"ipmi terminateConnection");
        /* Server acknowledges receipt through stdin synchronization in run.py. */
        out("IPMI-TERMINATED\n"); if(!input_byte())return 87;
    }
    timeout=1000000; u64 disc=PTR(&timeout);
    error=call(0x310,kid,&disc,8,&r);
    check(!error && !r && timeout==0,"ipmi disconnect 310/222");
    check(!simple(3,kid),"ipmi destroy client");
    r=SENTINEL; u64 dest=0,ptr=PTR(&dest);
    error=call(0x467,kid,&ptr,8,&r);
    check(error==ENOENT && r==SENTINEL,"ipmi stale KID returns ENOENT");
    kid=make_client("OpMissingIPMI"); hs=SENTINEL; timeout=10000;
    connect.timeout=PTR(&timeout);
    error=call(0x400,kid,&connect,32,&r);
    check(error==EAGAIN && r==-1 && hs==SENTINEL && timeout==0,"ipmi missing name timeout EAGAIN");
    simple(3,kid);
    if(step2(mode)) {
        kid=make_client("SceOpStep2Absent");hs=SENTINEL;timeout=0;
        connect.timeout=PTR(&timeout);r=SENTINEL;
        error=call(0x400,kid,&connect,32,&r);
        check(error==ESRCH && r==-1 && hs==SENTINEL && timeout==0,
            "ipmi zero discovery ESRCH and result channels");
        check(!simple(3,kid),"ipmi failed discovery releases client busy state");
    }
    return fails;
}
