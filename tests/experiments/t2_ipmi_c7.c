/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * exp-host budget-us 120000000
 * Owner-approved own-endpoint category, 2026-10-22. Supervisor runs retail.
 * C7 only: no service, device, metadata getter, exec, or console access.
 * Fresh fork BEFORE creating any IPMI object or starting our threads. Each
 * process uses only KIDs it creates, plus reply targets from its own 201.
 * Fork children use raw syscalls, nonblocking pipes and raw exit exclusively.
 * No writable globals, foreign KIDs, payload bytes, addresses, names or tokens
 * in records. Creates report a classification instead of their dynamic KID.
 * Config/layout provenance: t2-ipmi-plan.md sections 5/6/9, step46 and step57.
 * All errors are observations, not expected fixtures. In particular async is
 * READ-only ABI evidence; a refused submit makes that case INCOMPLETE.
 * Entry + delay is NOT proof of kernel enqueue/wait. Only a successful 201
 * with a validated kind/identity proves delivery. Never retry an invoke.
 *
 * Untimed 201/320 have a per-pair 8s no-I/O watchdog. Child ITIMER_REAL is 7s;
 * finite transport waits are 800ms, pipe packets 2s, timed joins 1s. Watchdog
 * kills only our unreaped child, then exits our process, without logging.
 * Fatal/partial captures do not establish cleanup or ABI results. The older
 * GoldHEN raw-exit SIGSYS limitation also applies to this probe's fallback.
 * Recorded retail evidence is in t2_ipmi_c7.expected; build/host models are
 * not retail lifecycle evidence. Select an inclusive case range at compile
 * time; t2_ipmi_c7b.c selects the cases not reached in the first capture;
 * t2_ipmi_c7c.c repeats cases 15-17 with corrected sync-method validation.
 * t2_ipmi_c7d/e.c isolate cases 16/17 after C7c's parent raw-exit SIGSYS.
 * Busy parent cleanup asks the child to exit, reaps it and retries destroy;
 * retained objects stop the matrix with cleanup 0, not parent raw exit.
 * ps4-abi table
 */
#include "ps4abi.h"

#ifndef T2_IPMI_C7_FIRST_CASE
#define T2_IPMI_C7_FIRST_CASE 1
#endif
#ifndef T2_IPMI_C7_LAST_CASE
#define T2_IPMI_C7_LAST_CASE 17
#endif
_Static_assert(T2_IPMI_C7_FIRST_CASE >= 1 &&
    T2_IPMI_C7_FIRST_CASE <= T2_IPMI_C7_LAST_CASE &&
    T2_IPMI_C7_LAST_CASE <= 17,"C7 case range");

typedef ps4abi_u64 Q;
typedef ps4abi_u32 W;
#define CANARY 0x724349504d493037UL
#define SENT 0xa5a5a5a5U
#define QSENT 0xa5a5a5a5a5a5a5a5UL
#define COOKIE 0xdeadbadecafebeafUL
#define METHOD 0x701U
#define BUDGET 800000U
#define LOAD(x) __atomic_load_n(&(x),__ATOMIC_ACQUIRE)
#define STORE(x,v) __atomic_store_n(&(x),(v),__ATOMIC_RELEASE)
struct word { W pre; int value; W post; };
struct quad { Q pre, value, post; };
struct bytes { Q pre; unsigned char data[1280]; Q post; };
struct identity { Q pre; unsigned char data[256]; Q post; };
struct interval { long sec, nsec; };
struct action { Q handler; int flags; W mask[4], pad; };
struct pollfd9 { int fd; short events, revents; };
struct buffer { Q data, capacity, actual; };
struct invoke_args { W method, inputs, outputs, pad; Q in, out, result; W mode, pad2; };
struct async_args { W method, index; Q bits; W inputs, pad; Q in, context; W mode, pad2; };
struct get_args { W method, context; Q result; W count, pad; Q buffers; W mode, pad2; };
struct async_reply { W method, context; int result; W count; Q data; W mode, pad; };
struct observation {
    long rax;
    Q us, timeout, actual;
    int cf, result, method;
    W op, label, guards, changed, context_changed, bits_class;
    W kind, size, identity_match;
};
enum { CREATE, CONNECT, RECEIVE, ACCEPT, SYNC, SUBMIT, GET, QUEUE, FLAG,
    REPLY, ACK, DISCONNECT, DREPLY, WAKE, DESTROY, SET, SEND };
enum { M_OBS=1, M_READY, M_ENTER, M_DONE, M_RECEIVED, M_FINISHED };
enum { C_RECEIVE=1, C_REPLY, C_DRAIN, C_RUN, C_GET, C_FINISH, C_EXIT };
enum { S_CONNECT, S_QUEUED, S_DELIVERED, S_ASYNC_QUEUED, S_ASYNC,
    S_QUEUE_WAIT, S_FLAG_WAIT, S_EINTR, S_DISCONNECT, S_RESTART };
struct packet { W type, code; int peer; W pad; struct observation o; };
struct outputs {
    struct word result, method, timeout, context;
    struct quad actual, bits;
    struct { Q pre; struct buffer b; Q post; } descriptor;
    struct bytes data;
};
struct runtime {
    int (*create)(void **,const void *,void *(*)(void *),void *,const char *);
    int (*join)(void *,void **,const struct interval *);
    int (*wall)(int,struct interval *);
    int (*signal_action)(int,const struct action *,struct action *);
    int (*thread_signal)(void *,int);
    int (*signal_mask)(int,const W *,W *);
};
struct context {
    struct runtime rt;
    W id, scenario, child_server, child_side, stop_watch, bad;
    Q deadline;
    long child;
    int reaped, in, out, server, client, session, reply_target, peer_client, expected_status;
    W connected, kind, context, context_valid, received_method;
    W cleanup_errors, cleanup_failed;
    struct identity server_obj, client_obj, session_obj, handler;
    struct bytes receive, control;
    char name[24];
};
struct task {
    struct context *c;
    W op, entered, done;
    struct outputs out;
    struct observation observed;
};
_Static_assert(sizeof(struct action)==32 && sizeof(struct pollfd9)==8,"Orbis signal/poll ABI");
_Static_assert(sizeof(struct invoke_args)==48 && sizeof(struct async_args)==48 &&
    sizeof(struct get_args)==40 && sizeof(struct async_reply)==32,"READ IPMI blocks");
_Static_assert(sizeof(struct packet)<=512,"bounded PIPE_BUF packet");

#ifndef T2_IPMI_C7_TEST
static long raw6(long nr,long a,long b,long c,long d,long e,long f,int *cf)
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
static long raw_pipe(int fd[2],int *cf)
{
    long nr=42,second=0;unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
        : "+a"(nr),"=qm"(carry),"+d"(second)
        : : "rcx","r11","r8","r9","r10","memory","cc");
    *cf=carry!=0;
    if(!*cf) { fd[0]=(int)nr;fd[1]=(int)second; }
    return *cf?nr:0;
}
#endif
static void fill(void *p,unsigned char value,Q size)
{ unsigned char *b=p;while(size--)*b++=value; }
static void copy(void *d,const void *s,Q size)
{ volatile unsigned char *a=d;const volatile unsigned char *b=s;while(size--)*a++=*b++; }
static int equal(const void *a,const void *b,Q size)
{ const volatile unsigned char *x=a,*y=b;while(size--)if(*x++!=*y++)return 0;return 1; }
static W word_at(const void *p,unsigned off)
{ W v;copy(&v,(const unsigned char *)p+off,4);return v; }
static Q quad_at(const void *p,unsigned off)
{ Q v;copy(&v,(const unsigned char *)p+off,8);return v; }
static void putw(void *p,unsigned off,W v) { copy((unsigned char *)p+off,&v,4); }
static void putq(void *p,unsigned off,Q v) { copy((unsigned char *)p+off,&v,8); }
static struct word wi(int v) { struct word w={0x12345678,v,0x87654321};return w; }
static int wok(const struct word *w) { return w->pre==0x12345678 && w->post==0x87654321; }
static void bytes_init(struct bytes *b) { b->pre=b->post=CANARY;fill(b->data,0xa5,sizeof b->data); }
static int bytes_ok(const struct bytes *b,unsigned capacity)
{
    if(b->pre!=CANARY || b->post!=CANARY)return 0;
    for(unsigned i=capacity;i<sizeof b->data;i++)if(b->data[i]!=0xa5)return 0;
    return 1;
}
static void identity_init(struct identity *i)
{ i->pre=i->post=CANARY;fill(i->data,0,sizeof i->data); }
static int identity_ok(const struct identity *i) { return i->pre==CANARY && i->post==CANARY; }
static Q now(void)
{
    struct { Q pre;struct interval t;Q post; } g={CANARY,{0,0},CANARY};int cf;
    long rc=raw6(232,4,(long)&g.t,0,0,0,0,&cf);
    if(cf || rc || g.pre!=CANARY || g.post!=CANARY || g.t.sec<0 ||
        g.t.sec>0x7fffffffffffffffL/1000000-120 || g.t.nsec<0 || g.t.nsec>=1000000000)return 0;
    return (Q)g.t.sec*1000000+(Q)g.t.nsec/1000;
}
static void pause_us(unsigned us)
{ struct interval t={us/1000000,(us%1000000)*1000};int cf;(void)raw6(240,(long)&t,0,0,0,0,0,&cf); }
static void process_exit(int code) __attribute__((noreturn));
static void process_exit(int code)
{ int cf;(void)raw6(1,code,0,0,0,0,0,&cf);__builtin_trap(); }
static void fatal(struct context *c) __attribute__((noreturn));
static void fatal(struct context *c)
{
    if(!c->child_side && c->child>0 && !LOAD(c->reaped)) {
        int cf;(void)raw6(37,c->child,9,0,0,0,0,&cf);
    }
    process_exit(1);
}
static void *watchdog(void *p)
{
    struct context *c=p;
    for(unsigned n=0;n<9000 && !LOAD(c->stop_watch);n++) {
        Q t=now();if(!t || t>=c->deadline)fatal(c);pause_us(1000);
    }
    if(!LOAD(c->stop_watch))fatal(c);
    return 0;
}
static int packet_io(struct context *c,struct packet *p,int writing)
{
    int fd=writing?c->out:c->in;unsigned offset=0;Q t=now();
    if(fd<0 || !t)return 0;
    Q until=t+2000000;if(until>c->deadline)until=c->deadline;
    for(unsigned n=0;n<256 && offset<sizeof *p;n++) {
        t=now();if(!t || t>=until)return 0;
        struct pollfd9 poll={fd,writing?4:1,0};int cf;
        long rc=raw6(209,(long)&poll,1,20,0,0,0,&cf);
        if(cf) { if(rc==4)continue;return 0; }
        if(!rc)continue;
        if(!(poll.revents&(writing?4:1)))return 0;
        rc=raw6(writing?4:3,fd,(long)((char *)p+offset),sizeof *p-offset,0,0,0,&cf);
        if(cf) { if(rc==4 || rc==35)continue;return 0; }
        if(rc<=0 || (Q)rc>sizeof *p-offset)return 0;
        offset+=(unsigned)rc;
    }
    return offset==sizeof *p;
}
static int send_packet(struct context *c,W type,W code)
{
    struct packet p;fill(&p,0,sizeof p);p.type=type;p.code=code;
    p.peer=c->client; /* Private ownership handshake, never printed. */
    return packet_io(c,&p,1);
}
static const char *label(W n)
{
    switch(n) {
    case CREATE:return "create";case CONNECT:return "connect";case RECEIVE:return "receive";
    case ACCEPT:return "accept";case SYNC:return "sync";case SUBMIT:return "async-submit";
    case GET:return "async-get";case QUEUE:return "queue-wait";case FLAG:return "flag-wait";
    case REPLY:return "reply";case ACK:return "async-ack";case DISCONNECT:return "disconnect";
    case DREPLY:return "disconnect-reply";case WAKE:return "wake";case DESTROY:return "destroy";
    case SET:return "flag-set";case SEND:return "queue-send";default:return "unknown";
    }
}
static void print_observation(struct context *c,const struct observation *o,unsigned child)
{
    if(o->label==CREATE) {
        ps4abi_record("ipmic7","case %u child %u call create op %x rax %ld carry %d errno %ld created %d guards %u us %lu",
            c->id,child,o->op,o->rax,o->cf,o->cf?o->rax:0,!o->cf && !o->rax && o->result>=0,o->guards,o->us);
    } else {
        ps4abi_record("ipmic7","case %u child %u call %s op %x rax %ld carry %d errno %ld result32 %x guards %u us %lu",
            c->id,child,label(o->label),o->op,o->rax,o->cf,o->cf?o->rax:0,(unsigned)o->result,o->guards,o->us);
        if(o->label==CONNECT || o->label==SYNC || o->label==SUBMIT || o->label==GET ||
            o->label==QUEUE || o->label==FLAG || o->label==DISCONNECT)
            ps4abi_record("ipmic7","case %u child %u writeback %s method %x timeout_before %u timeout_after %lu actual %lx data_changed %u context_changed %u bits_class %u",
                c->id,child,label(o->label),(unsigned)o->method,BUDGET,o->timeout,o->actual,o->changed,o->context_changed,o->bits_class);
        if(o->label==RECEIVE)
            ps4abi_record("ipmic7","case %u child %u record kind %x size %u identity_match %u",c->id,child,o->kind,o->size,o->identity_match);
    }
}
static void emit(struct context *c,struct observation o)
{
    if(c->child_side) {
        struct packet p;fill(&p,0,sizeof p);p.type=M_OBS;p.o=o;
        if(!packet_io(c,&p,1))fatal(c);
    } else print_observation(c,&o,0);
    if(!o.guards)fatal(c);
}
static int expect(struct context *c,W type)
{
    for(unsigned n=0;n<32;n++) {
        struct packet p;if(!packet_io(c,&p,0))return 0;
        if(p.type==M_OBS) {
            print_observation(c,&p.o,1);if(!p.o.guards)fatal(c);
            if(!c->child_server && p.o.label==CREATE && p.o.op==2 &&
                !p.o.cf && !p.o.rax && p.o.result>=0)c->peer_client=p.o.result;
            continue;
        }
        if(p.type!=type)return 0;
        if(type==M_RECEIVED) { c->kind=p.code;return p.code!=0; }
        return p.code==0;
    }
    return 0;
}
static int child_returned(struct context *c)
{
    struct pollfd9 p={c->in,1,0};int cf;
    long rc=raw6(209,(long)&p,1,0,0,0,0,&cf);
    if(cf || rc<0)fatal(c);
    if(!rc)return 0;
    if(!(p.revents&1)) { c->bad=1;return 1; }
    /* A returning child sends OBS then DONE. Preserve a fast rejection rather
     * than silently discarding it when we subsequently terminate that child. */
    if(!expect(c,M_DONE))c->bad=1;
    return 1;
}
static struct observation call(struct context *c,W tag,W op,int kid,void *args,Q size,Q cookie,struct word *result)
{
    struct observation o;fill(&o,0,sizeof o);o.op=op;o.label=tag;
    *result=wi((int)SENT);Q begin=now();if(!begin)fatal(c);
    o.rax=raw6(622,op,kid,(long)&result->value,(long)args,size,cookie,&o.cf);
    Q end=now();if(!end || end<begin)fatal(c);
    o.us=end-begin;o.result=result->value;o.guards=wok(result);
    o.guards &= identity_ok(&c->server_obj) && identity_ok(&c->client_obj) &&
        identity_ok(&c->session_obj) && identity_ok(&c->handler);
    return o;
}
static int success(struct observation o) { return !o.cf && !o.rax && o.result>=0 && o.guards; }
static struct observation simple(struct context *c,W tag,W op,int kid,void *args,Q size)
{ struct word result;struct observation o=call(c,tag,op,kid,args,size,COOKIE,&result);emit(c,o);return o; }
static int publish(struct context *c)
{
    Q cfg[7]={56,1024,1024,1UL<<32,0,0,(Q)c->handler.data};
    Q a[3]={(Q)c->server_obj.data,(Q)c->name,(Q)cfg};
    struct observation o=simple(c,CREATE,0,-1,a,24);
    if(!success(o))return 0;c->server=o.result;return 1;
}
static int make_client(struct context *c)
{
    unsigned char cfg[336];fill(cfg,0,sizeof cfg);
    putq(cfg,0,336);putw(cfg,8,1);putq(cfg,16,256);putq(cfg,24,256);
    putw(cfg,32,2);putq(cfg,40,256);putq(cfg,48,256);
    putw(cfg,56,1);putq(cfg,64,16384);putw(cfg,320,7);
    Q a[3]={(Q)c->client_obj.data,(Q)c->name,(Q)cfg};
    struct observation o=simple(c,CREATE,2,-1,a,24);
    if(!success(o))return 0;c->client=o.result;return 1;
}
static void outputs_init(struct outputs *o)
{
    fill(o,0xa5,sizeof *o);
    o->result=wi((int)SENT);o->method=wi((int)SENT);o->context=wi((int)SENT);o->timeout=wi(BUDGET);
    o->actual.pre=o->actual.post=o->bits.pre=o->bits.post=CANARY;
    o->actual.value=o->bits.value=QSENT;
    o->descriptor.pre=o->descriptor.post=CANARY;
    o->descriptor.b=(struct buffer){(Q)o->data.data,16,QSENT};bytes_init(&o->data);
}
static int outputs_ok(const struct outputs *o)
{
    return wok(&o->result) && wok(&o->method) && wok(&o->context) && wok(&o->timeout) &&
        o->actual.pre==CANARY && o->actual.post==CANARY && o->bits.pre==CANARY && o->bits.post==CANARY &&
        o->descriptor.pre==CANARY && o->descriptor.post==CANARY && bytes_ok(&o->data,16);
}
static void *operation(void *p)
{
    struct task *t=p;struct context *c=t->c;struct outputs *o=&t->out;
    Q a[5]={0};unsigned size=0,tag=0;
    struct invoke_args sync={METHOD,0,1,0,0,(Q)&o->descriptor.b,(Q)&o->method.value,1,0};
    struct async_args async={METHOD,0xffffffffU,0,0,0,0,(Q)&o->context.value,1,0};
    struct get_args get={METHOD,c->context,(Q)&o->method.value,1,0,(Q)&o->descriptor.b,1,0};
    void *args=a;
    switch(t->op) {
    case 0x400:tag=CONNECT;a[2]=(Q)&o->method.value;a[3]=(Q)&o->timeout.value;size=32;break;
    case 0x320:tag=SYNC;args=&sync;size=48;break;
    case 0x241:tag=SUBMIT;args=&async;size=48;break;
    case 0x243:tag=GET;args=&get;size=40;break;
    case 0x251:tag=QUEUE;a[1]=(Q)o->data.data;a[2]=(Q)&o->actual.value;a[3]=16;a[4]=(Q)&o->timeout.value;size=40;break;
    case 0x490:tag=FLAG;a[1]=1;a[2]=0x21;a[3]=(Q)&o->bits.value;a[4]=(Q)&o->timeout.value;size=40;break;
    case 0x310:tag=DISCONNECT;a[0]=(Q)&o->timeout.value;size=8;break;
    default:fatal(c);
    }
    STORE(t->entered,1);
    if(c->child_side && !send_packet(c,M_ENTER,0))fatal(c);
    struct observation observed=call(c,tag,t->op,c->client,args,size,COOKIE,&o->result);
    observed.method=o->method.value;observed.timeout=(W)o->timeout.value;
    observed.actual=(t->op==0x320 || t->op==0x243)?o->descriptor.b.actual:o->actual.value;
    observed.context_changed=(W)o->context.value!=SENT;
    observed.bits_class=o->bits.value==QSENT?0:o->bits.value==0?1:o->bits.value==1?2:3;
    for(unsigned i=0;i<16;i++)if(o->data.data[i]!=0xa5)observed.changed=1;
    observed.guards &= outputs_ok(o);t->observed=observed;
    if(t->op==0x241 && success(observed) && (W)o->context.value!=SENT) {
        c->context=(W)o->context.value;c->context_valid=1;
    }
    if(t->op==0x400 && success(observed) && !o->method.value)c->connected=1;
    emit(c,observed);STORE(t->done,1);
    if(c->child_side && !send_packet(c,M_DONE,
        (t->op==0x241 || t->op==0x400) && !success(observed)))fatal(c);
    return 0;
}
static void task_init(struct task *t,struct context *c,W op)
{ fill(t,0,sizeof *t);t->c=c;t->op=op;outputs_init(&t->out); }
static void *start(struct context *c,void *(*fn)(void *),void *arg)
{
    struct { Q pre;void *handle;Q post; } h={CANARY,0,CANARY};
    int rc=c->rt.create(&h.handle,0,fn,arg,"OpC7Worker");
    if(h.pre!=CANARY || h.post!=CANARY || (rc && h.handle))fatal(c);
    if(rc || !h.handle) { c->bad=1;return 0; }return h.handle;
}
static int wait_value(struct context *c,W *value,unsigned us)
{
    Q begin=now(),until=begin+us;if(!begin)fatal(c);
    for(unsigned n=0;n<us/1000+1;n++) {
        if(LOAD(*value))return 1;Q t=now();if(!t || t>=until)break;pause_us(1000);
    }
    return LOAD(*value)!=0;
}
static void join(struct context *c,void *thread)
{
    if(!thread)return;
    struct { Q pre;struct interval t;Q post; } g={CANARY,{0,0},CANARY};
    if(c->rt.wall(0,&g.t))fatal(c);g.t.sec++;
    if(c->rt.join(thread,0,&g.t) || g.pre!=CANARY || g.post!=CANARY)fatal(c);
}
static int received(struct context *c)
{
    bytes_init(&c->receive);bytes_init(&c->control);
    Q a[4]={(Q)c->receive.data,1280,(Q)c->control.data,0};struct word result;
    struct observation o=call(c,RECEIVE,0x201,c->server,a,32,COOKIE,&result);
    o.guards &= bytes_ok(&c->receive,1280) && bytes_ok(&c->control,256);
    if(success(o)) {
        Q size=quad_at(c->control.data,0);o.kind=word_at(c->control.data,8);
        c->kind=o.kind;o.size=size<=1280?(W)size:0xffffffffU;
        int target=(int)word_at(c->control.data,12);
        if(o.kind==1 || o.kind==3) {
            o.identity_match=c->peer_client>=0 && target==c->peer_client &&
                quad_at(c->control.data,16)==(Q)c->handler.data;
            if(o.identity_match)c->reply_target=target;
        } else if(o.kind==0x8041) {
            /* Descriptor sync: PID at +8, method at +12 (step3 framing).
             * Our fixture has no inputs and one 16-byte output descriptor. */
            o.identity_match=target==c->session && size==44 &&
                quad_at(c->receive.data,0)==(Q)c->session_obj.data &&
                quad_at(c->control.data,16)==(Q)c->handler.data &&
                word_at(c->receive.data,12)==METHOD &&
                word_at(c->receive.data,16)==0 && word_at(c->receive.data,20)==1 &&
                word_at(c->receive.data,24)==16;
        } else if(o.kind==0x41 || o.kind==0x43) {
            o.identity_match=target==c->session && size>=16 && size<=1280 &&
                quad_at(c->receive.data,0)==(Q)c->session_obj.data &&
                quad_at(c->control.data,16)==(Q)c->handler.data && word_at(c->receive.data,8)==METHOD;
            if(o.identity_match && o.kind==0x43 && size>=20) {
                c->received_method=word_at(c->receive.data,8);c->context=word_at(c->receive.data,12);
            }
        } else if(o.kind==0xb0)o.identity_match=1;
        if(!o.identity_match)c->bad=1;
    } else c->kind=0;
    emit(c,o);return success(o) && o.identity_match;
}
static int accept_connection(struct context *c)
{
    if(!received(c) || c->kind!=1)return 0;
    Q cfg[2]={16,0},a[2]={(Q)c->session_obj.data,(Q)cfg};
    struct observation o=simple(c,CREATE,4,-1,a,16);
    if(!success(o))return 0;c->session=o.result;
    int answer=0;o=simple(c,ACCEPT,0x212,c->reply_target,&answer,4);return success(o);
}
static void reply(struct context *c)
{
    if(c->kind==0x41 || c->kind==0x8041) {
        struct { int result;W count;Q buffers;W mode,pad; } a={-37,1,0,1,0};
        unsigned char data[16];fill(data,0x37,sizeof data);
        struct buffer b={(Q)data,16,16};a.buffers=(Q)&b;
        (void)simple(c,REPLY,0x232,c->session,&a,24);
    } else if(c->kind==0x43) {
        struct async_reply a={c->received_method,c->context,-37,0,0,1,0};
        (void)simple(c,REPLY,0x242,c->session,&a,32);
        struct word result;struct observation o=call(c,ACK,0x444,c->server,&c->context,4,c->received_method,&result);emit(c,o);
    } else if(c->kind==1 || c->kind==3) {
        int answer=0;(void)simple(c,c->kind==1?ACCEPT:DREPLY,c->kind==1?0x212:0x222,c->reply_target,&answer,4);
    }
}
static void drain_once(struct context *c)
{
    Q a[3]={1,0,0};struct observation o=simple(c,WAKE,0x202,c->server,a,24);
    if(!success(o)) { c->bad=1;return; }
    if(received(c) && c->kind!=0xb0)reply(c);
}
static int destroy(struct context *c,W op,int *kid)
{
    if(*kid<0)return 1;
    struct observation o=simple(c,DESTROY,op,*kid,0,0);
    /* The kernel may already remove our session/client on peer exit. Preserve
     * that ENOENT observation; no other error is relabelled as cleanup. */
    if(success(o) || (o.cf && o.rax==2)) { *kid=-1;return 1; }
    c->cleanup_errors |= o.cf && o.rax==16?1U:2U; /* busy / other failure */
    return 0;
}
static int cleanup_objects(struct context *c)
{
    c->cleanup_errors=0;
    int clean=destroy(c,5,&c->session);
    clean &= destroy(c,3,&c->client);clean &= destroy(c,1,&c->server);return clean;
}
static void child_main(struct context *c)
{
    c->child_side=1;c->child=0;c->rt=(struct runtime){0};
    /* Raw-only child: block inherited asynchronous handlers, retain default
     * synchronous faults and a default, unblocked seven-second SIGALRM. */
    W mask[4]={~0U,~0U,~0U,~0U};mask[0]&=~((1U<<3)|(1U<<9)|(1U<<10)|(1U<<13));
    struct action def={0};int cf;
    long rc=raw6(340,3,(long)mask,0,0,0,0,&cf);
    if(cf || rc)process_exit(2);
    for(unsigned i=0;i<4;i++) {
        rc=raw6(416,i==0?4:i==1?10:i==2?11:14,(long)&def,0,0,0,0,&cf);
        if(cf || rc)process_exit(2);
    }
    struct { long interval_sec,interval_us,value_sec,value_us; } timer={0,0,7,0};
    rc=raw6(83,0,(long)&timer,0,0,0,0,&cf);if(cf || rc)process_exit(2);
    if(c->child_server && !publish(c)) {
        (void)send_packet(c,M_READY,1);process_exit(2);
    }
    if(!send_packet(c,M_READY,0))process_exit(2);
    if(!c->child_server) {
        /* Parent sends this only after its own server publication succeeded. */
        struct packet p;if(!packet_io(c,&p,0) || p.type!=C_RUN || !make_client(c))process_exit(2);
        struct task t;task_init(&t,c,0x400);operation(&t);
        if(!success(t.observed) || !c->connected)goto finish;
    }
    for(unsigned n=0;n<32;n++) {
        struct packet p;if(!packet_io(c,&p,0))break;
        if(p.type==C_EXIT)process_exit(0); /* Deliberate death, OS owns teardown. */
        if(p.type==C_FINISH)goto finish;
        if(c->child_server) {
            int ok=1;
            if(p.type==C_RECEIVE) {
                if(c->peer_client<0 && p.peer>=0)c->peer_client=p.peer;
                if(p.code==1)ok=accept_connection(c);else ok=received(c);
                if(!send_packet(c,M_RECEIVED,ok?c->kind:0))break;
            } else if(p.type==C_REPLY) { reply(c);if(!send_packet(c,M_DONE,0))break; }
            else if(p.type==C_DRAIN) { drain_once(c);if(!send_packet(c,M_DONE,c->bad))break; }
            else break;
        } else if(p.type==C_RUN || p.type==C_GET) {
            struct task t;task_init(&t,c,p.type==C_GET?0x243:p.code);operation(&t);
        } else break;
    }
finish:
    {
        int clean=cleanup_objects(c);
        (void)send_packet(c,M_FINISHED,!clean);process_exit(clean?0:2);
    }
}
static int nonblock(int fd)
{
    int cf;long flags=raw6(92,fd,3,0,0,0,0,&cf);if(cf)return 0;
    return raw6(92,fd,4,flags|4,0,0,0,&cf)==0 && !cf;
}
static int close_fd(int *fd)
{
    if(*fd<0)return 1;int cf;long rc=raw6(6,*fd,0,0,0,0,0,&cf);*fd=-1;return !cf && !rc;
}
static int reap(struct context *c)
{
    if(c->child<=0 || c->reaped)return 1;
    struct word status=wi(0);int killed=0;
    for(unsigned n=0;n<150;n++) {
        int cf;long rc=raw6(7,c->child,(long)&status.value,1,0,0,0,&cf);
        if(!wok(&status))fatal(c);
        if(!cf && rc==c->child) {
            STORE(c->reaped,1);
            if(status.value!=c->expected_status || killed)c->bad=1;
            ps4abi_record("ipmic7","case %u child.reaped 1 status %x cleanup_kill %d",c->id,(unsigned)status.value,killed);return 1;
        }
        if(cf && rc!=4)break;
        if(n==30) { (void)raw6(37,c->child,9,0,0,0,0,&cf);killed=1; }
        pause_us(10000);
    }
    return 0;
}
static int pair_start(struct context *c,void **watch)
{
    int to[2]={-1,-1},from[2]={-1,-1},cf;*watch=0;
    Q t=now();if(!t)return 0;c->deadline=t+8000000;c->stop_watch=0;c->reaped=0;
    long rc=raw_pipe(to,&cf);if(cf || rc)goto fail;
    rc=raw_pipe(from,&cf);if(cf || rc)goto fail;
    for(unsigned i=0;i<2;i++)if(!nonblock(to[i]) || !nonblock(from[i]))goto fail;
    long child=raw6(2,0,0,0,0,0,0,&cf);
    if(!cf && child==0) {
        if(!close_fd(&to[1]) || !close_fd(&from[0]))process_exit(2);
        c->in=to[0];c->out=from[1];
        /* In a restart fork an existing parent client is inherited as bytes,
         * never as usable ownership. Forget all parent IPMI identities. */
        c->server=c->client=c->session=c->reply_target=c->peer_client=-1;
        c->connected=0;c->context=0;c->context_valid=0;
        child_main(c);process_exit(2);
    }
    if(cf || child<=0)goto fail;
    c->child=child;c->in=from[0];c->out=to[1];from[0]=to[1]=-1;
    if(!close_fd(&to[0]) || !close_fd(&from[1]))fatal(c);
    *watch=start(c,watchdog,c);if(!*watch) { if(!reap(c))fatal(c);return 0; }
    return expect(c,M_READY);
fail:
    (void)close_fd(&to[0]);(void)close_fd(&to[1]);(void)close_fd(&from[0]);(void)close_fd(&from[1]);return 0;
}
static void pair_stop(struct context *c,void *watch,int orderly)
{
    int clean=1;
    if(orderly && c->child>0 && !c->reaped) {
        clean=send_packet(c,C_FINISH,0) && expect(c,M_FINISHED);
    }
    if(!reap(c))fatal(c);
    clean &= close_fd(&c->in);clean &= close_fd(&c->out);
    STORE(c->stop_watch,1);join(c,watch);c->child=0;
    if(!clean)c->bad=1;
}
static W operation_for(W scenario)
{
    if(scenario==S_CONNECT)return 0x400;
    if(scenario==S_ASYNC || scenario==S_ASYNC_QUEUED || scenario==S_RESTART)return 0x241;
    if(scenario==S_QUEUE_WAIT)return 0x251;
    if(scenario==S_FLAG_WAIT)return 0x490;
    return 0x320;
}
static const char *scenario_name(W scenario)
{
    switch(scenario) {
    case S_CONNECT:return "connect-held-before-accept";
    case S_QUEUED:return "sync-receive-gated";
    case S_DELIVERED:return "sync-delivered";
    case S_ASYNC_QUEUED:return "async-receive-gated";
    case S_ASYNC:return "async-delivered";
    case S_QUEUE_WAIT:return "queue-wait";
    case S_FLAG_WAIT:return "flag-wait";
    default:return "special";
    }
}
static int delivered_scenario(W scenario)
{ return scenario==S_DELIVERED || scenario==S_ASYNC || scenario>=S_EINTR; }
static void pending_record(struct context *c,W done)
{
    ps4abi_record("ipmic7","case %u entry_observed 1 returned_before_action %u delivery_gate %s kernel_wait_order unproven",
        c->id,done,c->scenario==S_CONNECT || delivered_scenario(c->scenario)?"201":"closed");
}
static void kill_child(struct context *c)
{
    int cf;if(c->child<=0 || c->reaped)fatal(c);
    c->expected_status=9;
    long rc=raw6(37,c->child,9,0,0,0,0,&cf);
    ps4abi_record("ipmic7","case %u child.kill rax %ld carry %d",c->id,rc,cf);
    if(cf || rc)c->bad=1;
    if(!reap(c))fatal(c);
}
static void cleanup_parent(struct context *c,int *alive)
{
    int clean=cleanup_objects(c);
    if(!clean && c->cleanup_errors==1 && *alive && c->child>0 && !c->reaped) {
        /* Keep raw exit in our fork child, as in the death cases. The
         * GoldHEN payload host thread cannot safely call process_exit(). */
        ps4abi_record("ipmic7","case %u cleanup busy child_exit_then_retry 1",c->id);
        if(!send_packet(c,C_EXIT,0))kill_child(c);
        else if(!reap(c))fatal(c);
        *alive=0;
        clean=cleanup_objects(c);
    }
    if(!clean) {
        c->bad=1;c->cleanup_failed=1;
        ps4abi_record("ipmic7","case %u cleanup retained_objects 1 matrix_stop 1",c->id);
    }
}
static void noop_signal(int sig) { (void)sig; }
static int connect_parent(struct context *c)
{
    struct task t;task_init(&t,c,0x400);void *worker=start(c,operation,&t);if(!worker)return 0;
    if(!wait_value(c,&t.entered,200000))fatal(c);
    pause_us(20000);
    if(LOAD(t.done)) { join(c,worker);return 0; }
    int ok=send_packet(c,C_RECEIVE,1) && expect(c,M_RECEIVED) && c->kind==1;
    join(c,worker);return ok && c->connected && success(t.observed);
}
static void disconnect_parent(struct context *c)
{
    struct task t;task_init(&t,c,0x310);void *worker=start(c,operation,&t);if(!worker)return;
    if(!wait_value(c,&t.entered,200000))fatal(c);
    /* Wake supplies a bounded 201 even if disconnect returned immediately. */
    for(unsigned n=0;n<3 && !LOAD(t.done);n++) {
        if(!send_packet(c,C_DRAIN,0) || !expect(c,M_DONE)) { c->bad=1;break; }
    }
    join(c,worker);
}
static int server_child_case(struct context *c)
{
    void *watch=0,*worker=0;struct task t;int complete=0,alive=1;
    if(!pair_start(c,&watch))goto finish;
    /* M_READY proves that this invocation's child actually published. */
    if(!make_client(c))goto finish;
    if(c->scenario!=S_CONNECT && !connect_parent(c))goto finish;
    task_init(&t,c,operation_for(c->scenario));worker=start(c,operation,&t);if(!worker)goto finish;
    if(!wait_value(c,&t.entered,200000))fatal(c);
    if(t.op==0x241) {
        join(c,worker);worker=0;
        if(!success(t.observed) || !c->context_valid)goto finish;
    }
    if(t.op==0x320 || t.op==0x400) {
        pause_us(20000);
        if(LOAD(t.done)) { pending_record(c,1);goto unblock; }
    }
    if(c->scenario==S_CONNECT || delivered_scenario(c->scenario)) {
        if(!send_packet(c,C_RECEIVE,0) || !expect(c,M_RECEIVED))goto unblock;
        W expected=c->scenario==S_CONNECT?1:t.op==0x241?0x43:0x41;
        if(c->kind!=expected && !(expected==0x41 && c->kind==0x8041))goto unblock;
    }
    pause_us(20000);pending_record(c,LOAD(t.done));
    if(c->scenario==S_EINTR) {
        if(LOAD(t.done))goto unblock;
        int rc=c->rt.thread_signal(worker,30);
        ps4abi_record("ipmic7","case %u signal.after_delivery rc %x",c->id,(unsigned)rc);
        int returned=wait_value(c,&t.done,300000);
        ps4abi_record("ipmic7","case %u signal.returned_before_late_reply %d",c->id,returned);
        struct outputs snapshot;if(returned)copy(&snapshot,&t.out,sizeof snapshot);
        if(!send_packet(c,C_REPLY,0) || !expect(c,M_DONE))goto unblock;
        join(c,worker);worker=0;pause_us(20000);
        ps4abi_record("ipmic7","case %u late_reply old_outputs_unchanged %d returned_early %d eintr %d guards %d no_invoke_replay 1",
            c->id,returned?equal(&snapshot,&t.out,sizeof snapshot):-1,returned,
            returned && t.observed.cf && t.observed.rax==4,outputs_ok(&t.out));
        if(!outputs_ok(&t.out))fatal(c);
        complete=rc==0 && returned && t.observed.cf && t.observed.rax==4;
    } else if(c->scenario==S_DISCONNECT) {
        disconnect_parent(c);
        if(!send_packet(c,C_REPLY,0) || !expect(c,M_DONE))goto unblock;
        join(c,worker);worker=0;complete=1;
    } else {
        if(t.op==0x241) {
            struct task get;task_init(&get,c,0x243);operation(&get);
        }
        /* Take the overlap snapshot before exit can wake the blocking call. */
        complete=t.op==0x241 || !LOAD(t.done);
        if(!send_packet(c,C_EXIT,0))goto unblock;
        if(!reap(c))fatal(c);alive=0;
        join(c,worker);worker=0;
        if(t.op==0x241) { struct task get;task_init(&get,c,0x243);operation(&get); }
    }
unblock:
    if(worker) {
        /* Do not destroy an object or reuse output storage under a live call. */
        if(alive) { kill_child(c);alive=0; }join(c,worker);worker=0;
    }
finish:
    if(alive && c->client>=0 && c->connected && watch)disconnect_parent(c);
    cleanup_parent(c,&alive);
    pair_stop(c,watch,alive);return complete;
}
static int client_child_case(struct context *c)
{
    void *watch=0;int complete=0,alive=1,returned=0;
    if(!pair_start(c,&watch) || !publish(c))goto finish;
    if(!send_packet(c,C_RUN,0) || !expect(c,M_ENTER))goto finish;
    pause_us(20000);
    if(child_returned(c)) { pending_record(c,1);goto finish; }
    if(c->scenario==S_CONNECT) {
        if(!received(c) || c->kind!=1)goto finish;
        pending_record(c,0);kill_child(c);alive=0;reply(c);complete=1;goto finish;
    }
    if(!accept_connection(c) || !expect(c,M_DONE))goto finish;
    W op=operation_for(c->scenario);
    if(!send_packet(c,C_RUN,op) || !expect(c,M_ENTER))goto finish;
    if(op==0x241 && !expect(c,M_DONE))goto finish;
    if(op!=0x241) {
        pause_us(20000);returned=child_returned(c);
        if(returned) { pending_record(c,1);goto finish; }
    }
    if(delivered_scenario(c->scenario)) {
        if(!received(c))goto finish;
        if(c->kind!=(op==0x241?0x43U:0x41U) && !(op==0x320 && c->kind==0x8041))goto finish;
    }
    if(op==0x241) {
        if(!send_packet(c,C_GET,0) || !expect(c,M_ENTER) || !expect(c,M_DONE))goto finish;
        returned=1;
    } else {
        pause_us(20000);returned=child_returned(c);
    }
    pending_record(c,returned);
    /* A killed syscall has no return channels or observable child writeback.
     * The preceding ENTER is preserved; survivor operations are separate. */
    kill_child(c);alive=0;
    ps4abi_record("ipmic7","case %u dying_call_return %s dying_writeback %s",c->id,
        returned?"already-recorded":"unobservable",returned?"already-recorded":"unobservable");
    if(delivered_scenario(c->scenario))reply(c);
    else if(op==0x490) { Q a[2]={0,1};(void)simple(c,SET,0x493,c->session,a,16); }
    else if(op==0x251) { unsigned char data[8]={0};Q a[3]={0,(Q)data,8};(void)simple(c,SEND,0x254,c->session,a,24); }
    /* Wake before every receive: cancelled queued calls may vanish or remain.
     * Four snapshots are a censored sweep, never a claim that a queue is empty. */
    for(unsigned n=0;n<4;n++)drain_once(c);
    complete=op==0x241 || !returned;
finish:
    if(alive && c->child>0 && !c->reaped)kill_child(c);
    if(!cleanup_objects(c))fatal(c);
    pair_stop(c,watch,0);return complete;
}
static int restart_case(struct context *c)
{
    void *watch=0;int complete=0,alive=1;W old_context=0;
    if(!pair_start(c,&watch) || !make_client(c) || !connect_parent(c))goto finish;
    struct task a;task_init(&a,c,0x241);operation(&a);
    if(!success(a.observed) || !c->context_valid || !send_packet(c,C_RECEIVE,0) ||
        !expect(c,M_RECEIVED) || c->kind!=0x43)goto finish;
    old_context=c->context;
    if(!send_packet(c,C_EXIT,0) || !reap(c))fatal(c);alive=0;
    struct task get;task_init(&get,c,0x243);operation(&get);
    pair_stop(c,watch,0);watch=0;
    /* Same nonce/name retained. No new client connect until a new READY
     * proves a successful publication by our new child generation. */
    c->connected=0;
    if(!pair_start(c,&watch))goto finish;alive=1;
    int reconnected=connect_parent(c);
    ps4abi_record("ipmic7","case %u same_name new_publication 1 old_client_reconnected %d",c->id,reconnected);
    c->context=old_context;task_init(&get,c,0x243);operation(&get);
    if(!reconnected)goto finish;
    struct task sync;task_init(&sync,c,0x320);void *worker=start(c,operation,&sync);if(!worker)goto finish;
    int ok=send_packet(c,C_RECEIVE,0) && expect(c,M_RECEIVED) &&
        (c->kind==0x41 || c->kind==0x8041) && send_packet(c,C_REPLY,0) && expect(c,M_DONE);
    if(!ok) { kill_child(c);alive=0; }
    join(c,worker);
    ps4abi_record("ipmic7","case %u new_generation real_reply %d no_old_method_replay 1",c->id,
        ok && success(sync.observed) && sync.observed.method==-37 && sync.observed.actual==16);
    complete=ok;
finish:
    if(alive && c->client>=0 && c->connected && watch)disconnect_parent(c);
    cleanup_parent(c,&alive);
    pair_stop(c,watch,alive);return complete;
}
static void context_init(struct context *c,const struct runtime *rt,W id,W scenario,W server_child,Q nonce)
{
    fill(c,0,sizeof *c);c->rt=*rt;c->id=id;c->scenario=scenario;c->child_server=server_child;
    c->in=c->out=c->server=c->client=c->session=c->reply_target=c->peer_client=-1;
    identity_init(&c->server_obj);identity_init(&c->client_obj);identity_init(&c->session_obj);identity_init(&c->handler);
    const char prefix[]="SceOpC7";const char hex[]="0123456789abcdef";
    for(unsigned i=0;i<7;i++)c->name[i]=prefix[i];
    for(unsigned i=0;i<12;i++)c->name[7+i]=hex[(nonce>>(44-4*i))&15];
    c->name[19]=hex[(id>>4)&15];c->name[20]=hex[id&15];c->name[21]=0;
}
void ps4abi_main(void)
{
    struct runtime rt;fill(&rt,0,sizeof rt);
    rt.create=(void *)ps4abi_resolve("scePthreadCreate");
    rt.join=(void *)ps4abi_resolve("pthread_timedjoin_np");rt.wall=(void *)ps4abi_resolve("clock_gettime");
    rt.signal_action=(void *)ps4abi_resolve("sigaction");rt.thread_signal=(void *)ps4abi_resolve("pthread_kill");
    rt.signal_mask=(void *)ps4abi_resolve("sigprocmask");
    if(!rt.create || !rt.join || !rt.wall || !rt.signal_action || !rt.thread_signal || !rt.signal_mask) {
        ps4abi_record("ipmic7","INCOMPLETE bounded runtime unavailable; no fork or objects");return;
    }
    int (*version)(void *)=(void *)ps4abi_resolve("sceKernelGetSystemSwVersion");
    struct { Q pre;unsigned char data[40];Q post; } sw={CANARY,{0},CANARY};putq(sw.data,0,40);
    int rc=version?version(sw.data):-1;
    ps4abi_record("ipmic7","firmware rc %x version %x",(unsigned)rc,word_at(sw.data,36));
    if(rc || sw.pre!=CANARY || sw.post!=CANARY || (word_at(sw.data,36)&0xffff0000U)!=0x11000000U)return;
    Q nonce=now();if(!nonce)return;
    int cf;long own=raw6(20,0,0,0,0,0,0,&cf);if(cf || own<=0)return;nonce^=(Q)own<<20;
    struct { Q pre;struct action a;Q post; } old[3];
    struct { Q pre;W mask[4];Q post; } old_mask={CANARY,{0},CANARY};
    unsigned saved=0,mask_saved=0,completed=0,attempted=0;int clean=1;
    const unsigned planned=T2_IPMI_C7_LAST_CASE-T2_IPMI_C7_FIRST_CASE+1;
    for(unsigned i=0;i<3;i++) {
        old[i].pre=old[i].post=CANARY;fill(&old[i].a,0,sizeof old[i].a);
        struct action action={0};
        if(i==1)action.handler=1; /* SIGPIPE ignore, only our pipes are written. */
        if(i==2)action.handler=(Q)noop_signal; /* no SA_RESTART */
        if(rt.signal_action(i==0?20:i==1?13:30,&action,&old[i].a))goto restore;
        saved++;if(old[i].pre!=CANARY || old[i].post!=CANARY)goto restore;
    }
    W unblock[4]={1U<<29,0,0,0}; /* SIGUSR1 must be unblocked in our worker. */
    if(rt.signal_mask(2,unblock,old_mask.mask))goto restore;
    mask_saved=1;if(old_mask.pre!=CANARY || old_mask.post!=CANARY)goto restore;
    ps4abi_record("ipmic7","matrix.begin raw-only fresh own peers; result/method/context sentinel a5a5a5a5 actual/bits sentinel a5a5a5a5a5a5a5a5; outputs 16; timeouts 800000 us; cases %u-%u",
        T2_IPMI_C7_FIRST_CASE,T2_IPMI_C7_LAST_CASE);
    ps4abi_record("ipmic7","scope C7; no exec or C8/original-service acceptance; results are observations; bits_class 0 unchanged 1 zero 2 requested-bit 3 other");
    for(unsigned direction=0;direction<2;direction++)for(unsigned scenario=0;scenario<7;scenario++) {
        unsigned id=direction*7+scenario+1;
        if(id<T2_IPMI_C7_FIRST_CASE || id>T2_IPMI_C7_LAST_CASE)continue;
        struct context c;attempted++;
        context_init(&c,&rt,id,scenario,!direction,nonce);
        ps4abi_record("ipmic7","case.begin %u death %s scenario %s op %x",id,direction?"client-child":"server-child",scenario_name(scenario),operation_for(scenario));
        int done=direction?client_child_case(&c):server_child_case(&c);
        completed+=done && !c.bad;
        ps4abi_record("ipmic7","case.end %u observed %d anomalies %u cleanup %u",id,done,c.bad,!c.cleanup_failed);
        if(c.cleanup_failed)goto restore;
    }
    for(unsigned scenario=S_EINTR;scenario<=S_RESTART;scenario++) {
        unsigned id=15+scenario-S_EINTR;
        if(id<T2_IPMI_C7_FIRST_CASE || id>T2_IPMI_C7_LAST_CASE)continue;
        struct context c;attempted++;context_init(&c,&rt,id,scenario,1,nonce);
        ps4abi_record("ipmic7","case.begin %u special %s",id,scenario==S_EINTR?"delivered-EINTR-late-reply":scenario==S_DISCONNECT?"pending-disconnect":"same-name-restart");
        int done=scenario==S_RESTART?restart_case(&c):server_child_case(&c);
        completed+=done && !c.bad;
        ps4abi_record("ipmic7","case.end %u observed %d anomalies %u cleanup %u",id,done,c.bad,!c.cleanup_failed);
        if(c.cleanup_failed)goto restore;
    }
restore:
    if(mask_saved)clean &= rt.signal_mask(3,old_mask.mask,0)==0;
    while(saved) { unsigned i=--saved;clean &= rt.signal_action(i==0?20:i==1?13:30,&old[i].a,0)==0; }
    ps4abi_record("ipmic7","matrix.end attempted %u observed %u planned %u signal_restore %d complete %d; killed calls have no fabricated return/writeback",
        attempted,completed,planned,clean,attempted==planned && completed==planned && clean);
}
