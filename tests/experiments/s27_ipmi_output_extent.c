/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * exp-host budget-us 30000000
 * Own objects only, no fork, single process, one server thread.
 * Supervisor runs retail. No Sony service, device, user record, foreign
 * process, or kernel inspection.
 * Two outputs, capacities 64/4; cases 1-8 vary actual0 with count zero.
 * Cases 1-5: method result 0, actual0 0/16/32/40/64 (retail run 5).
 * Cases 6-8: method result -1/0x80020003/1, actual0 64, actual1 4.
 * Cases 9-10: client out0 bytes 0..31=0x11+j, 32..39=0x3e,
 * 40..63=0xe3; out1=0x5c5c5c5c. Reply from receive payload+52/+116,
 * actual 64/4, result 0: case 9 writes neither output; case 10 writes
 * only out1=0. The 1280-byte server receive buffer starts filled with 0xa5.
 * server_input records seq, control_size and out0_client/out0_fill (64-bit)
 * and out1_client/out1_fill (4-bit) masks: bit j tests payload[52+j] or
 * payload[116+j], respectively, for the client's initial byte or server
 * fill, before any reply write.
 * Client seq records keep changed, marker_same, saved_same and count.
 * Observe whether negative results suppress data or length writeback; the
 * existing method field records the client's result word in every case.
 * A marker at output0+32 models the UI canary INSIDE a real 64-byte allocation.
 * No actual frame/canary is overwritten. Results are observations, not ABI
 * assertions. Bounded receive polling and thread completion checks; host
 * watchdog 30s; finite connect/disconnect. No process signals or timers.
 * Receive fix after retail run 4's fatal opt32=0x02010009, opt64=0x400:
 * READ 11.00 system/common/lib/libSceIpmi.sprx +0x1410..+0x1426 sizes
 * server scratch as max(input,output)+0x100: 1280 for our 1024/1024 config.
 * Allocate AND advertise that envelope, as t2_ipmi_c7.c received() does;
 * t2_ipmi_c7e.expected records successful connect, invoke and disconnect.
 * READ +0x1c6c..+0x1c7a selects dispatch mode 2; +0x1d7c..+0x1de1
 * calls 201 directly with a zero-u32 pointer (no event wait or try op).
 * Mode 1 uses NULL instead. +0x41b0..+0x4240 builds the 32-byte block:
 * data pointer@0, capacity u64@8, control pointer@16, optional pointer@24.
 * Control has size u64@0, kind u32@8, target u32@12, handler pointer@16;
 * our guarded 256-byte control storage covers that 24-byte record.
 * The same 201 loop dispatches connect kind 1 (+0x1e5d), descriptor invoke
 * kind 0x8041 (+0x1e76), and disconnect kind 3 (+0x1ebf). Keep mode 2's
 * bounded EAGAIN/EINTR polling; the rejected 1024-byte envelope was too small.
 * READ layouts: t2-ipmi-plan.md; s27-user4.md. ps4-abi table
 */
#include "ps4abi.h"
typedef ps4abi_u64 Q;
typedef ps4abi_u32 W;
#define G 0x725349504d493034UL
#define COOKIE 0xdeadbadecafebeafUL
#define CASES 10
#define RECEIVE_ATTEMPTS 64
#define RECEIVE_CAPACITY (1024 + 0x100)
#define WAIT_ATTEMPTS 100
#define PAUSE_US 10000
#define LOAD(p) __atomic_load_n(&(p),__ATOMIC_ACQUIRE)
#define STORE(p,v) __atomic_store_n(&(p),(v),__ATOMIC_RELEASE)
struct identity { Q pre[2]; unsigned char data[256]; Q post[2]; };
struct window { Q pre[2]; unsigned char data[64]; Q post[2]; };
struct word { Q pre[2]; int value; W pad; Q post[2]; };
struct buffer { Q data, capacity, actual; };
struct buffers { Q pre[2]; struct buffer b[2]; Q post[2]; };
struct payload { Q pre[2]; unsigned char data[RECEIVE_CAPACITY]; Q post[2]; };
struct received { Q control_size, out0_client, out0_fill; W out1_client, out1_fill, seen; };
struct obs { long rax; int carry, result; };
struct summary { W step, ok, completed, clean; struct obs last, reply[CASES]; W guards[CASES]; struct received input[CASES]; };
struct result { struct obs call; Q actual0, actual1, changed; W count, marker_same, saved_same, guards; };
struct peer { char name[24]; long pid; struct identity server, session, client, handler; };
struct context {
    struct peer peer;
    struct summary summary; /* Server writes; main reads only after done/join. */
    W ready, done, stop;
    int (*pause)(W);
};

static void fill(void *p,unsigned char v,Q n) { unsigned char *b=p;while(n--)*b++=v; }
static void copy(void *p,const void *s,Q n) { unsigned char *b=p;const unsigned char *a=s;while(n--)*b++=*a++; }
static int equal(const void *p,const void *s,Q n) { const unsigned char *a=p,*b=s;while(n--)if(*a++!=*b++)return 0;return 1; }
static Q q(const void *p,unsigned o) { Q v;copy(&v,(const unsigned char *)p+o,8);return v; }
static W w(const void *p,unsigned o) { W v;copy(&v,(const unsigned char *)p+o,4);return v; }
static void putq(void *p,unsigned o,Q v) { copy((unsigned char *)p+o,&v,8); }
static void put32(void *p,unsigned o,W v) { copy((unsigned char *)p+o,&v,4); }
static void guards(Q *pre,Q *post) { pre[0]=pre[1]=post[0]=post[1]=G; }
static int intact(const Q *pre,const Q *post) { return pre[0]==G && pre[1]==G && post[0]==G && post[1]==G; }
static void word_init(struct word *p,int v) { guards(p->pre,p->post);p->value=v;p->pad=0xa5a5a5a5; }
static int word_ok(const struct word *p) { return intact(p->pre,p->post) && p->pad==0xa5a5a5a5; }
static long raw(long nr,long a,long b,long c,long d,long e,long f,int *cf)
{
    register long r10 __asm__("r10")=d;
    register long r8 __asm__("r8")=e;
    register long r9 __asm__("r9")=f;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
        : "+a"(nr),"=qm"(carry),"+r"(r10),"+r"(r8),"+r"(r9)
        : "D"(a),"S"(b),"d"(c) : "rcx","r11","memory","cc");
    *cf=carry!=0;return nr;
}
static struct obs call(W op,int kid,void *args,Q size,Q cookie)
{
    struct word out;word_init(&out,(int)0xa5a5a5a5U);
    struct obs o;o.rax=raw(622,op,kid,(long)&out.value,(long)args,size,cookie,&o.carry);
    o.result=out.value;
    if(!word_ok(&out)) { o.carry=1;o.rax=-1; }
    return o;
}
static int ok(struct obs o) { return !o.carry && o.rax==0 && o.result>=0; }
static unsigned extent(unsigned i) { const unsigned n[CASES]={0,16,32,40,64,64,64,64,64,64};return n[i]; }
static unsigned char initial_byte(unsigned j) { return j<32?(unsigned char)(0x11+j):j<40?0x3e:0xe3; }
static int method_result(unsigned i)
{
    switch(i) {
    case 5:return -1;case 6:return (int)0x80020003U;case 7:return 1;
    default:return 0;
    }
}
static struct obs create(struct peer *p,int server)
{
    unsigned char config[336];fill(config,0,sizeof config);putq(config,0,server?56:336);
    if(server) { putq(config,8,1024);putq(config,16,1024);put32(config,28,1);putq(config,48,(Q)p->handler.data); }
    else { put32(config,8,1);putq(config,16,256);putq(config,24,256); }
    Q a[3]={(Q)(server?p->server.data:p->client.data),(Q)p->name,(Q)config};
    return call(server?0:2,-1,a,24,COOKIE);
}
static int receive(struct context *c,int server,unsigned kind,int target,struct payload *payload,struct received *input)
{
    struct peer *p=&c->peer;
    struct identity ctl;fill(payload,0xa5,sizeof *payload);fill(&ctl,0xa5,sizeof ctl);
    guards(payload->pre,payload->post);guards(ctl.pre,ctl.post);
    struct word poll;struct obs o={0,0,-1};
    /* The existing dispatch-mode-2 shape: optional points at a zero u32.
     * Never enter 201 with NULL (the unbounded blocking form). */
    for(unsigned n=0;n<RECEIVE_ATTEMPTS;n++) {
        if(LOAD(c->stop))return -1;
        word_init(&poll,0);
        Q a[4]={(Q)payload->data,sizeof payload->data,(Q)ctl.data,(Q)&poll.value};
        o=call(0x201,server,a,32,COOKIE);c->summary.last=o;
        if(!word_ok(&poll) || !intact(payload->pre,payload->post) ||
            !intact(ctl.pre,ctl.post))return -1;
        if(ok(o))break;
        if(!o.carry || (o.rax!=35 && o.rax!=4))return -1; /* EAGAIN/EINTR */
        if(n+1<RECEIVE_ATTEMPTS && c->pause(PAUSE_US))return -1;
    }
    if(!ok(o) || !intact(payload->pre,payload->post) || !intact(ctl.pre,ctl.post) ||
        w(ctl.data,8)!=kind || q(ctl.data,16)!=(Q)p->handler.data ||
        (target>=0 && w(ctl.data,12)!=(W)target))return -1;
    if(kind==0x8041 && input) {
        input->control_size=q(ctl.data,0);input->seen=1;
        for(unsigned j=0;j<64;j++) {
            if(payload->data[52+j]==initial_byte(j))input->out0_client|=1UL<<j;
            if(payload->data[52+j]==0xa5)input->out0_fill|=1UL<<j;
        }
        for(unsigned j=0;j<4;j++) {
            if(payload->data[116+j]==0x5c)input->out1_client|=1U<<j;
            if(payload->data[116+j]==0xa5)input->out1_fill|=1U<<j;
        }
    }
    if(kind==1 && (q(ctl.data,0)!=340 || w(payload->data,0)!=(W)p->pid))return -1;
    if(kind==0x8041 && (q(ctl.data,0)!=120 || q(payload->data,0)!=(Q)p->session.data ||
        w(payload->data,8)!=(W)p->pid || w(payload->data,12)!=0x30022 ||
        w(payload->data,16)!=1 || w(payload->data,20)!=2 || w(payload->data,24)!=16 ||
        q(payload->data,28)!=16 || w(payload->data,36)!=4 ||
        w(payload->data,44)!=64 || w(payload->data,48)!=4))return -1;
    if(kind==3 && (q(ctl.data,0)!=8 || q(payload->data,0)!=(Q)p->session.data))return -1;
    return (int)w(ctl.data,12);
}
static void *server_main(void *arg)
{
    struct context *c=arg;struct peer *p=&c->peer;
    struct summary *s=&c->summary;
    struct payload payload;
    int server=-1,session=-1,client=-1,answer=0;
    s->step=1;s->last=create(p,1);server=ok(s->last)?s->last.result:-1;
    STORE(c->ready,server>=0?1:2);
    if(server<0)goto cleanup;
    s->step=2;client=receive(c,server,1,-1,&payload,0);
    if(client<0)goto cleanup;
    Q cfg[2]={16,0},a[2]={(Q)p->session.data,(Q)cfg};
    s->step=3;s->last=call(4,-1,a,16,COOKIE);
    if(!ok(s->last))goto cleanup;
    session=s->last.result;
    s->step=4;s->last=call(0x212,client,&answer,4,COOKIE);
    if(!ok(s->last))goto cleanup;
    for(unsigned i=0;i<CASES;i++) {
        s->step=5;if(receive(c,server,0x8041,session,&payload,i>=8?&s->input[i]:0)<0)goto cleanup;
        struct window source;guards(source.pre,source.post);
        for(unsigned j=0;j<64;j++)source.data[j]=(unsigned char)(0x40+j);
        struct word count;word_init(&count,0);
        struct buffers b;guards(b.pre,b.post);
        b.b[0]=(struct buffer){(Q)source.data,64,extent(i)};
        b.b[1]=(struct buffer){(Q)&count.value,4,4};
        if(i>=8) {
            b.b[0].data=(Q)(payload.data+52);b.b[1].data=(Q)(payload.data+116);
            if(i==9)put32(payload.data,116,0);
        }
        struct { int result;W count;Q buffers;W mode,pad; } reply={method_result(i),2,(Q)b.b,1,0};
        s->step=6;s->reply[i]=s->last=call(0x232,session,&reply,24,COOKIE);
        s->guards[i]=intact(source.pre,source.post) && word_ok(&count) &&
            intact(b.pre,b.post) && b.b[0].data==(i>=8?(Q)(payload.data+52):(Q)source.data) && b.b[0].capacity==64 &&
            b.b[0].actual==extent(i) && b.b[1].data==(i>=8?(Q)(payload.data+116):(Q)&count.value) &&
            b.b[1].capacity==4 && b.b[1].actual==4 && intact(payload.pre,payload.post);
        s->completed=i+1;
        if(!ok(s->reply[i]) || !s->guards[i])goto cleanup;
    }
    s->step=7;if(receive(c,server,3,client,&payload,0)<0)goto cleanup;
    s->step=8;s->last=call(0x222,client,&answer,4,COOKIE);
    if(!ok(s->last))goto cleanup;
    s->step=0;s->ok=1;
cleanup:
    s->clean=1;
    if(session>=0) {
        struct obs o=call(5,session,0,0,COOKIE);
        s->clean=ok(o) || (o.carry && o.rax==2); /* observed ENOENT after 222 allowed */
    }
    if(server>=0)s->clean &= ok(call(1,server,0,0,COOKIE));
    s->clean &= intact(p->server.pre,p->server.post) && intact(p->session.pre,p->session.post) &&
        intact(p->handler.pre,p->handler.post);
    STORE(c->done,1);return 0;
}
static int wait_flag(struct context *c,W *flag)
{
    for(unsigned n=0;n<WAIT_ATTEMPTS;n++) {
        if(LOAD(*flag))return 1;
        if(c->pause(PAUSE_US))break;
    }
    return LOAD(*flag)!=0;
}
static const char *server_step(W step)
{
    switch(step) {
    case 1:return "server_create";case 2:return "receive_connect";
    case 3:return "session_create";case 4:return "connect_reply";
    case 5:return "receive_method";case 6:return "method_reply";
    case 7:return "receive_disconnect";case 8:return "disconnect_reply";
    default:return "complete";
    }
}

void ps4abi_main(void)
{
    int (*version)(void *)=(void *)ps4abi_resolve("sceKernelGetSystemSwVersion");
    int (*thread_create)(void *,const void *,void *(*)(void *),void *,const char *)=
        (void *)ps4abi_resolve("scePthreadCreate");
    int (*thread_join)(Q,void **)=(void *)ps4abi_resolve("scePthreadJoin");
    int (*pause)(W)=(void *)ps4abi_resolve("sceKernelUsleep");
    struct { Q pre[2];unsigned char data[40];Q post[2]; } sw;
    fill(&sw,0,sizeof sw);guards(sw.pre,sw.post);putq(sw.data,0,40);
    if(!version || !thread_create || !thread_join || !pause || version(sw.data) || !intact(sw.pre,sw.post) ||
        (w(sw.data,36)&0xffff0000U)!=0x11000000U) {
        ps4abi_record("s27extent","INCOMPLETE runtime/11.00/thread gate; no objects");return;
    }
    int cf,client=-1,started=0,joined=0;Q thread=0;
    unsigned completed=0;
    struct context context;
    struct context *c=&context;fill(c,0,sizeof *c);c->pause=pause;
    struct peer *p=&c->peer;
    guards(p->server.pre,p->server.post);guards(p->session.pre,p->session.post);
    guards(p->client.pre,p->client.post);guards(p->handler.pre,p->handler.post);
    p->pid=raw(20,0,0,0,0,0,0,&cf);
    if(cf || p->pid<=0) {
        ps4abi_record("s27extent","INCOMPLETE runtime getpid cf %d rax %ld",cf,p->pid);return;
    }
    const char prefix[]="SceOpS27";const char hex[]="0123456789abcdef";
    for(unsigned i=0;i<8;i++)p->name[i]=prefix[i];
    Q nonce=(Q)p^((Q)p->pid<<24);
    for(unsigned i=0;i<12;i++)p->name[8+i]=hex[(nonce>>(44-4*i))&15];
    int rc=thread_create(&thread,0,server_main,c,"S27ExtentServer");
    if(rc) {
        ps4abi_record("s27extent","INCOMPLETE thread_create rc 0x%x",(unsigned)rc);return;
    }
    started=1;
    struct result results[CASES];fill(results,0,sizeof results);
    if(!wait_flag(c,&c->ready)) {
        ps4abi_record("s27extent","INCOMPLETE server_ready attempts %u",WAIT_ATTEMPTS);goto cleanup;
    }
    if(LOAD(c->ready)!=1 || LOAD(c->done))goto cleanup;
    struct obs o=create(p,0);client=ok(o)?o.result:-1;
    if(client<0) {
        ps4abi_record("s27extent","INCOMPLETE client_create cf %d rax %ld result32 0x%x",
            o.carry,o.rax,(unsigned)o.result);goto cleanup;
    }
    struct word handshake,timeout;word_init(&handshake,-1);word_init(&timeout,500000);
    Q conn[4]={0,0,(Q)&handshake.value,(Q)&timeout.value};
    o=call(0x400,client,conn,32,COOKIE);
    if(!ok(o) || handshake.value || !word_ok(&handshake) || !word_ok(&timeout)) {
        ps4abi_record("s27extent","INCOMPLETE connect_0x400 cf %d rax %ld result32 0x%x handshake %d handshake_word_ok %d timeout_word_ok %d",
            o.carry,o.rax,(unsigned)o.result,handshake.value,word_ok(&handshake),word_ok(&timeout));
        goto cleanup;
    }
    for(unsigned i=0;i<CASES;i++) {
        struct window out;guards(out.pre,out.post);fill(out.data,0xa5,64);
        fill(out.data+32,0x3e,8);fill(out.data+40,0xe3,24);
        if(i>=8)for(unsigned j=0;j<64;j++)out.data[j]=initial_byte(j);
        unsigned char before[64];copy(before,out.data,64);
        struct word count,method;word_init(&count,i>=8?0x5c5c5c5c:(int)0xa5a5a5a5U);word_init(&method,(int)0xa5a5a5a5U);
        struct buffers b;guards(b.pre,b.post);
        b.b[0]=(struct buffer){(Q)out.data,64,0x8899aabbccddeeffUL};
        b.b[1]=(struct buffer){(Q)&count.value,4,0xffeeddccbbaa9988UL};
        Q input[2]={16,4},in[2]={(Q)input,16};
        struct { W method,inputs,outputs,pad;Q in,out,result;W mode,pad2; } a={
            0x30022,1,2,0,(Q)in,(Q)b.b,(Q)&method.value,1,0};
        struct result *r=&results[i];r->call=call(0x320,client,&a,48,0x30022);
        r->actual0=b.b[0].actual;r->actual1=b.b[1].actual;r->count=(W)count.value;
        r->marker_same=equal(out.data+32,before+32,8);r->saved_same=equal(out.data+40,before+40,24);
        for(unsigned j=0;j<64;j++)if(out.data[j]!=before[j])r->changed|=1UL<<j;
        r->guards=intact(out.pre,out.post) && word_ok(&method) && word_ok(&count) &&
            intact(b.pre,b.post) && b.b[0].data==(Q)out.data && b.b[0].capacity==64 &&
            b.b[1].data==(Q)&count.value && b.b[1].capacity==4;
        /* Method is an observation too; count zero never implies an extent. */
        ps4abi_record("s27extent","seq %u actual_req %u cf %d errno %ld result32 0x%x method 0x%x actual0 %lu actual1 %lu count %u changed 0x%lx marker_same %u saved_same %u guards %u",
            i+1,extent(i),r->call.carry,r->call.carry?r->call.rax:0,(unsigned)r->call.result,
            (unsigned)method.value,r->actual0,r->actual1,r->count,r->changed,r->marker_same,r->saved_same,r->guards);
        completed=i+1;if(!ok(r->call) || !r->guards)break;
    }
    if(completed==CASES) {
        word_init(&timeout,500000);Q a=(Q)&timeout.value;
        struct obs o=call(0x310,client,&a,8,COOKIE);
        if(!ok(o) || !word_ok(&timeout))
            ps4abi_record("s27extent","INCOMPLETE disconnect_0x310 cf %d rax %ld result32 0x%x timeout_word_ok %d",
                o.carry,o.rax,(unsigned)o.result,word_ok(&timeout));
    }
cleanup:
    if(started) {
        STORE(c->stop,1);
        if(!wait_flag(c,&c->done)) {
            ps4abi_record("s27extent","INCOMPLETE server_thread stuck");
            /* Keep the thread's stack-local context alive for the host's
             * 30s watchdog. Bound the hold even if the watchdog fails. */
            for(unsigned n=0;n<30000000/PAUSE_US && !LOAD(c->done);n++)
                c->pause(PAUSE_US);
            if(!LOAD(c->done))return;
        }
        {
            /* Join only after bounded completion polling observes the final store. */
            rc=thread_join(thread,0);joined=rc==0;
            if(rc)ps4abi_record("s27extent","INCOMPLETE thread_join rc 0x%x",(unsigned)rc);
            if(joined) {
                struct summary *s=&c->summary;
                if(s->step)ps4abi_record("s27extent","INCOMPLETE server %s step %u completed %u cf %d rax %ld result32 0x%x",
                    server_step(s->step),s->step,s->completed,s->last.carry,s->last.rax,(unsigned)s->last.result);
                for(unsigned i=8;i<CASES;i++)if(s->input[i].seen) {
                    struct received *r=&s->input[i];
                    ps4abi_record("s27extent","server_input seq %u control_size %lu out0_client 0x%lx out0_fill 0x%lx out1_client 0x%x out1_fill 0x%x",
                        i+1,r->control_size,r->out0_client,r->out0_fill,r->out1_client,r->out1_fill);
                }
                for(unsigned i=0;i<s->completed && i<CASES;i++)
                    ps4abi_record("s27extent","server seq %u cf %d errno %ld result32 0x%x guards %u",
                        i+1,s->reply[i].carry,s->reply[i].carry?s->reply[i].rax:0,
                        (unsigned)s->reply[i].result,s->guards[i]);
                ps4abi_record("s27extent","final client_records %u server_records %u protocol_ok %u server_clean %u",
                    completed,s->completed,s->ok,s->clean);
            }
        }
    }
    if(client>=0) {
        struct obs o=call(3,client,0,0,COOKIE);
        ps4abi_record("s27extent","client_destroy cf %d errno %ld result32 0x%x",
            o.carry,o.carry?o.rax:0,(unsigned)o.result);
    }
    ps4abi_record("s27extent","cleanup server_done %u joined %u",LOAD(c->done),(unsigned)joined);
}
