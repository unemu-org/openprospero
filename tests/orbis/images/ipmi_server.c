/* Own dispatcher fixture. It interprets only our test methods. */
#include "ipmi_test.h"
/* A server-local callback object distinct from the server/session objects. */
static unsigned callback_count;
static void callback(void) { callback_count++; }
static void (*const handler)(void)=callback;
int main(u64 *stack)
{
    const char *mode=stack[0]>1 ? (const char *)stack[2] : "normal";
    struct sce_ipmi_server_config config={.size=0x38,.input_size=256,.output_size=256,
        .flags={0,1,0},.user_data=0x22554455};
    const u64 object=0xffff100000000001UL,session_object=0xffff100000000003UL;
    struct sce_ipmi_create create={object,PTR("OpStep1IPMI"),PTR(&config)};
    int server=-1,session=-1,r,error,done=0;
    if(step2(mode)) {
        config.handler=PTR(&handler);create.name=PTR("SceOpStep2IPMI");
        if(is(mode,"step2-null")) {
            out("IPMI-PUBLISH-GATED\n");if(!input_byte())return 79;
        }
    }
    /* Measured outer size 23 accepted with a full pointer block underneath. */
    if(call(0,-1,&create,23,&server))return 70;
    if(is(mode,"normal")) {
        /* op 0x10 diagnostic event as SysCore's dispatchers send it (op-mol.10):
         * event id in kid, 64-byte record; malformed size rejected. */
        u64 record[8]={1,2,3,4,5,6,7,8}; int d=SENTINEL,bad=SENTINEL;
        check(call(0x10,0x1f00,record,64,&d)==0 && d==0 &&
            call(0x10,0x1f00,record,24,&bad)==EINVAL && bad==SENTINEL &&
            call(0x10,0x1f01,0,0,&d)==0 && d==0,"ipmi 0x10 diagnostic event");
    }
    if(is(mode,"signal-receive"))enable_signal();
    out("IPMI-READY\n");
    if(step2(mode) && !is(mode,"step2-null")) {
        if(!input_byte())return 79;
    }
    unsigned matrix=0;
    while(!done) {
        unsigned char payload[1024],expected[1024],ctrl[256],expected_ctrl[256];
        fill(payload,0xa5,sizeof(payload)); fill(ctrl,0xa5,sizeof(ctrl));
        fill(expected,0xa5,sizeof(expected)); fill(expected_ctrl,0xa5,sizeof(expected_ctrl));
        struct sce_ipmi_receive a={PTR(payload),sizeof(payload),PTR(ctrl),0};
        error=call(0x201,server,&a,32,&r);
        if(error)return 71;
        struct sce_ipmi_control c; __builtin_memcpy(&c,ctrl,sizeof(c));
        u64 len=0;
        if(c.kind==1) {
            struct sce_ipmi_client_config cc=client_config();
            if(flag_lifecycle(mode))cc.parameter=1;
            fill(expected,0,0x154);
            /* PID is kernel-origin identity, opaque across invocations. */
            __builtin_memcpy(expected,payload,4);
            __builtin_memcpy(expected+8,(char *)&cc+8,0x30);
            if(flag_lifecycle(mode))put32(expected+0x38,1);
            if(step2(mode)){put32(expected+0x38,8);put32(expected+0x3c,1);}
            put32(expected+0x40,1);put64(expected+0x48,64);
            len=0x154;
        } else if(c.kind==0x8041) {
            if(is(mode,"serverdeath") || is(mode,"clientdeath")) {
                out("IPMI-DELIVERED\n");
                if(!input_byte())for(;;)pause_ms(100);
                struct sce_ipmi_reply reply={.mode=1};
                error=call(0x232,session,&reply,24,&r);
                check(error==ENOENT,"ipmi client death rejects delivered reply");
                done=1; continue;
            }
            if(is(mode,"signal-invoke") && matrix==0) {
                out("IPMI-DELIVERED\n");
                if(!input_byte())return 78;
            }
            unsigned count=matrix<5 ? 1 : 2,n=matrix%5,sizes[]={0,1,15,16,17};
            unsigned bytes=sizes[n];
            u64 pos=24;
            put64(expected,session_object); __builtin_memcpy(expected+8,payload+8,4);
            put32(expected+12,matrix==10 ? 0x30013 : 0x22550001);
            put32(expected+16,matrix==10 ? 0 : count);put32(expected+20,matrix==10 ? 1 : count);
            if(matrix==10) {
                put32(expected+24,12);pos=28;len=40;
                fill(expected+pos,0x6d,12); /* Client's submitted status prefill. */
            }
            else {
                for(unsigned i=0;i<count;i++) {
                    put32(expected+pos,bytes);pos+=4;
                    for(unsigned j=0;j<bytes;j++)expected[pos++]=(unsigned char)(j+31*i+n);
                }
                for(unsigned i=0;i<count;i++){put32(expected+pos,bytes);pos+=4;}
                len=pos+count*bytes;
            }
        } else if(c.kind==3 || c.kind==0xa0) {put64(expected,session_object);len=8;}
        else if(c.kind!=0xb0)return 72;
        struct sce_ipmi_control ec={len,c.kind,c.kid,c.kind==0xb0 ? 0 : config.handler};
        __builtin_memcpy(expected_ctrl,&ec,sizeof(ec));
        check(equal(payload,expected,sizeof(payload)) && equal(ctrl,expected_ctrl,sizeof(ctrl)),
            "ipmi 201 record and untouched tails");
        if(step2(mode) && c.kind!=0xb0) {
            /* Match identity before following the server's own object. */
            if(c.object!=PTR(&handler))return 91;
            (*(void (*const *)(void))c.object)();
        }
        if(c.kind==1) {
            if(step2(mode)) {
                check(*(u64 *)(payload+0x148)==0,"ipmi connect session config slot is zero");
                out("IPMI-CONNECT-DELIVERED\n");if(!input_byte())return 79;
            }
            int hs=is(mode,"reject") ? -7 : 0;
            if(!hs) {
                struct sce_ipmi_session_config sc={16,0x22553355};
                struct sce_ipmi_session sa={session_object,PTR(&sc)};
                if(call(4,-1,&sa,16,&session))return 73;
            }
            if(call(0x212,c.kid,&hs,4,&r))return 74;
            if(hs)done=1;
            else check(simple(1,server)==EBUSY,"ipmi live connection keeps server EBUSY");
            if(flag_lifecycle(mode)) {
                u64 tx[3]={0,PTR("queued46"),8};r=SENTINEL;
                check(!call(0x254,session,tx,24,&r) && !r,"ipmi flag lifecycle message queued");
                out("IPMI-FLAG-QUEUED\n");if(!input_byte())return 79;
                if(is(mode,"flag-signal")) {
                    u64 bits[2]={0,8};r=SENTINEL;
                    check(!call(0x493,session,bits,16,&r) && !r,"ipmi flag lifecycle set after signal");
                    if(!input_byte())return 79;
                }
                u64 bits[2]={0,8};r=SENTINEL;
                int e=call(0x493,session,bits,16,&r);
                check(is(mode,"flag-clientdeath")?!e && !r:e==ENOENT && r==SENTINEL,"ipmi exited flag client retains flag set");r=SENTINEL;
                e=call(0x254,session,tx,24,&r);
                check(e==(is(mode,"flag-clientdeath")?EINVAL:ENOENT) && r==SENTINEL,"ipmi exited flag client rejects send");done=1;
            }
        } else if(c.kind==0x8041) {
            unsigned sizes[]={0,1,15,16,17},n=matrix%5,bytes=sizes[n],count=matrix<5 ? 1 : 2;
            unsigned char data[2][17]; struct sce_ipmi_buffer bufs[2];
            for(unsigned i=0;i<count;i++) {
                for(unsigned j=0;j<bytes;j++)data[i][j]=(unsigned char)(0xc0+j+7*i+n);
                bufs[i]=(struct sce_ipmi_buffer){PTR(data[i]),bytes,bytes};
            }
            unsigned char status[12]={0x0e,0x2c,0x00,0x60,0x01,0x25,0x00,0x60,0x05,0,0,0};
            if(matrix==10){count=1;bufs[0]=(struct sce_ipmi_buffer){PTR(status),12,12};}
            struct sce_ipmi_reply reply={.result=matrix==10 ? 0 : 0x2255,.count=count,.buffers=PTR(bufs),.mode=1};
            if(call(0x232,session,&reply,24,&r))return 75;
            matrix++;
        } else if(c.kind==3) {
            int answer=0;if(call(0x222,c.kid,&answer,4,&r))return 76;done=1;
        } else if(c.kind==0xa0) {
            check(simple(1,server)==EBUSY,"ipmi A0 does not complete disconnect");out("IPMI-A0\n");
        }
    }
    /* The harness releases us only after the rejected client removed its
     * connection and exited successfully. Live connections still mean EBUSY. */
    if(is(mode,"reject") && !input_byte())return 79;
    if(step2(mode))check(callback_count==13,"ipmi server-local callbacks connect sync disconnect");
    if(session>=0)check(simple(5,session)==(is(mode,"clientdeath") || is(mode,"flag-clientdeath")?0:ENOENT),"ipmi destroy session");
    /* Persisted wake before 201, then a second receive proves loop continuation. */
    u64 wake[3]={1,0,0}; unsigned char payload[32],control[32];
    fill(payload,0xa5,sizeof(payload));fill(control,0xa5,sizeof(control));
    struct sce_ipmi_receive receive={PTR(payload),sizeof(payload),PTR(control),0};
    if(call(0x202,server,wake,24,&r) || call(0x201,server,&receive,32,&r))return 77;
    struct sce_ipmi_control wc={0,0xb0,0xffffffff,0};
    int ok=equal(control,&wc,24);
    for(unsigned i=0;i<32;i++)ok &= payload[i]==0xa5 && (i<24 || control[i]==0xa5);
    check(ok,"ipmi 202 B0 record stops dispatcher");
    check(!simple(1,server),"ipmi destroy server");
    return fails;
}
