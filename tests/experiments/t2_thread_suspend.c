/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * exp-host budget-us 60000000
 * Supervisor-only retail PS4 11.00 experiment; no console connection here.
 * Only freshly created threads, private mappings and new attr-1 EVF/sema KIDs.
 * No services, devices, other processes, inherited objects or kernel images.
 *
 * READ provenance (module-relative VAs, local 11.00 user libraries):
 * libkernel_sys.sprx +f740/+f7f0/+f880 implement pthread suspend/resume/get.
 * They validate a pthread handle,
 * sign-extend its first int (TID), call +2c20/+2c40/+2c60 (632/633/634),
 * and convert -1/errno to a positive pthread error. Arguments: (pthread),
 * (pthread), (pthread, ucontext*); raw: (tid), (tid), (tid, ucontext*).
 * orbdata measured/ps4/libkernel/{core,kernel}.json identifies NIDs
 * cfjAjVTFG6A / QRdE7dBfNks / YkGOXpJEtO8 (ordinary-library offsets differ).
 * libmonosgen-2.0.sprx +262e70 allocates a 0x500-byte context at rbp-0x520,
 * calls suspend +262e98, get +262ecc, resumes at +262f9a. Its conversion
 * +2564c0 reads RIP at +e0 and RSP at +f8 (to Mono +80/+20 respectively).
 * No FreeBSD mcontext cast: the Orbis context has a different prefix.
 * Raw EVF/sema arguments follow the repository's s22 and own-object probes;
 * 454 WAIT_UINT_PRIVATE(15)/WAKE_PRIVATE(16), r9=-1: t2-umtx.md READ census.
 *
 * Two fresh trials per case: wrapper baseline (resume before signal), raw
 * nested/signal-before-resume. Both attempt suspend twice and resume twice.
 * Raw results are separate real invocations, never inferred from wrapper rc.
 * Entry + 20ms is only a scheduling opportunity, NOT proof of kernel enqueue.
 * A helper issues lifecycle calls; if 632 is pending after 100ms the controller
 * releases the wait (sleep expires naturally). That rescue contaminates the
 * unsignalled comparison and is explicitly recorded. No automatic 632 retry.
 * Self-suspend uses a fresh helper, never the controller; rescue is raw 633.
 * Every target remains in an own user loop until cleanup, pinning its TID.
 * A no-I/O watchdog ends this process after 5s per trial (including joins and
 * logging); a fatal run has no cleanup/completion claim. All normal joins are
 * timed. Hard cap 148 experiment records; no addresses or register dumps.
 * Reaching the record cap aborts without a completion/cleanup claim.
 * IPMI receive is skipped: C7's ownership/config/teardown protocol is not a
 * simple receive-only fixture and would obscure this thread-only experiment.
 * ps4-abi table
 */
#include "ps4abi.h"

typedef ps4abi_u64 Q;
typedef ps4abi_u32 W;
#define LOAD(x) __atomic_load_n(&(x),__ATOMIC_ACQUIRE)
#define STORE(x,v) __atomic_store_n(&(x),(v),__ATOMIC_RELEASE)
#define GUARD 0x7243545853555350UL
#define STACK_SIZE 0x20000UL
#ifndef T2_THREAD_SUSPEND_TEST
#define SPIN_HINT() __asm__ volatile("pause" ::: "memory")
#else
#define SPIN_HINT() __asm__ volatile("" ::: "memory")
#endif
/* The shared counter is controller-owned stack storage, never a global. */
#define RECORD(t,...) do { if(*(t)->records>=144)fatal(); \
    ++*(t)->records;ps4abi_record("thsusp",__VA_ARGS__); } while(0)
enum { SPIN, SEMA, EVF, UMTX, SLEEP, SELF };
struct interval { long sec, nsec; };
struct result { long value; int cf, error; Q us; };
struct user_context {
    Q pre[2];
    unsigned char data[0x500];
    Q post[2];
} __attribute__((aligned(64)));
_Static_assert(__builtin_offsetof(struct user_context,data)==16,"context guards");
struct runtime {
    int (*create)(void **,const void *,void *(*)(void *),void *,const char *);
    int (*join)(void *,void **,const struct interval *);
    int (*wall)(int,struct interval *);
    int (*attr_init)(void **);
    int (*attr_stack)(void **,void *,Q);
    int (*attr_destroy)(void **);
    int (*suspend)(void *);
    int (*resume)(void *);
    int (*get)(void *,void *);
    int *(*error)(void);
};
struct trial {
    struct runtime *rt;
    unsigned *records;
    unsigned kind, raw, number, command, ack, started, stop_helper, stop_watch;
    unsigned ready, go, entered, returned, stop_target, heartbeat, signalled;
    unsigned rescue, self_call;
    long tid, helper_tid, object;
    void *target, *helper, *watch, *stack;
    Q deadline, wait_us;
    W word;
    struct { Q pre, bits, post; } event;
    struct interval remaining;
    struct result call, wait;
    struct user_context context;
};

#ifndef T2_THREAD_SUSPEND_TEST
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
#endif
static void fill(void *p,unsigned char b,Q size)
{ unsigned char *s=p;while(size--)*s++=b; }
static Q quad(const unsigned char *p)
{ Q v=0;for(unsigned i=0;i<8;i++)v|=(Q)p[i]<<(i*8);return v; }
static Q now(void)
{
    struct { Q pre;struct interval t;Q post; } g={GUARD,{0,0},GUARD};int cf;
    long r=raw6(232,4,(long)&g.t,0,0,0,0,&cf);
    if(cf || r || g.pre!=GUARD || g.post!=GUARD || g.t.sec<0 ||
        g.t.sec>0x7fffffffffffffffL/1000000-60 || g.t.nsec<0 || g.t.nsec>=1000000000)return 0;
    return (Q)g.t.sec*1000000+(Q)g.t.nsec/1000;
}
static void pause_us(unsigned us)
{ struct interval t={us/1000000,(us%1000000)*1000};int cf;(void)raw6(240,(long)&t,0,0,0,0,0,&cf); }
static void fatal(void) __attribute__((noreturn));
static void fatal(void)
{ int cf;(void)raw6(1,1,0,0,0,0,0,&cf);__builtin_trap(); }
static void *watchdog(void *p)
{
    struct trial *t=p;
    for(unsigned n=0;n<6000 && !LOAD(t->stop_watch);n++) {
        Q stamp=now();if(!stamp || stamp>=t->deadline)fatal();pause_us(1000);
    }
    if(!LOAD(t->stop_watch))fatal();return 0;
}
static int await(struct trial *t,unsigned *word,unsigned wanted,unsigned us)
{
    Q start=now();if(!start)fatal();Q end=start+us;
    for(unsigned n=0;n<us/1000+2;n++) {
        if(LOAD(*word)==wanted)return 1;
        Q stamp=now();if(!stamp || stamp>=t->deadline)fatal();
        if(stamp>=end)return 0;pause_us(1000);
    }
    return LOAD(*word)==wanted;
}
static int join(struct trial *t,void *thread)
{
    struct interval until={0,0};
    if(t->rt->wall(0,&until) || until.nsec<0 || until.nsec>=1000000000)return 0;
    until.sec++;return t->rt->join(thread,0,&until)==0;
}
static struct result syscall_result(long nr,long a,long b,long c,long d,long e,long f)
{
    struct result r={0,0,0,0};Q start=now();if(!start)fatal();
    r.value=raw6(nr,a,b,c,d,e,f,&r.cf);Q end=now();if(!end || end<start)fatal();
    r.us=end-start;r.error=r.cf?(int)r.value:0;return r;
}

/* Explicit assembler labels bound the only raw syscall stub used by target
 * waits. They classify both the syscall instruction and its return PC.
 * No runtime scanning, symbol sizes, address output or guessed function span.
 */
#ifndef T2_THREAD_SUSPEND_TEST
static long target_syscall(long nr,long a,long b,long c,long d,long e,long f,int *cf)
    __attribute__((noinline));
static long target_syscall(long nr,long a,long b,long c,long d,long e,long f,int *cf)
{
    register long r10 __asm__("r10")=d;
    register long r8 __asm__("r8")=e;
    register long r9 __asm__("r9")=f;
    unsigned char carry;
    __asm__ volatile(".local susp_wait_begin,susp_wait_end\n"
        "susp_wait_begin:\n\tsyscall\n\tsetc %1\n\tsusp_wait_end:"
        : "+a"(nr),"=qm"(carry),"+r"(r10),"+r"(r8),"+r"(r9)
        : "D"(a),"S"(b),"d"(c) : "rcx","r11","memory","cc");
    *cf=carry!=0;return nr;
}
#else
static long target_syscall(long nr,long a,long b,long c,long d,long e,long f,int *cf)
{ return raw6(nr,a,b,c,d,e,f,cf); }
#endif
static void user_spin(struct trial *t) __attribute__((noinline));
static void user_spin(struct trial *t)
{
#ifndef T2_THREAD_SUSPEND_TEST
    __asm__ volatile(".local susp_spin_begin,susp_spin_end\nsusp_spin_begin:" ::: "memory");
#endif
    while(!LOAD(t->stop_target)) {
        __atomic_fetch_add(&t->heartbeat,1,__ATOMIC_RELAXED);
        SPIN_HINT();
    }
#ifndef T2_THREAD_SUSPEND_TEST
    __asm__ volatile("susp_spin_end:" ::: "memory");
#endif
}
static void *target(void *p)
{
    struct trial *t=p;int cf;
    long r=raw6(432,(long)&t->tid,0,0,0,0,0,&cf);
    if(cf || r || t->tid<=0) { STORE(t->ready,2);return 0; }
    STORE(t->ready,1);
    while(!LOAD(t->go) && !LOAD(t->stop_target))SPIN_HINT();
    if(LOAD(t->stop_target))return 0;
    Q start=now();if(!start)fatal();STORE(t->entered,1);
    if(t->kind==SPIN)user_spin(t);
    else if(t->kind==SEMA)t->wait.value=target_syscall(553,t->object,1,0,0,0,0,&t->wait.cf);
    else if(t->kind==EVF)t->wait.value=target_syscall(542,t->object,1,2,(long)&t->event.bits,0,0,&t->wait.cf);
    else if(t->kind==UMTX)t->wait.value=target_syscall(454,(long)&t->word,15,0,0,0,-1,&t->wait.cf);
    else {
        struct interval sleep={0,400000000};
        t->wait.value=target_syscall(240,(long)&sleep,(long)&t->remaining,0,0,0,0,&t->wait.cf);
    }
    t->wait.error=t->wait.cf?(int)t->wait.value:0;
    Q end=now();if(!end || end<start)fatal();t->wait_us=end-start;
    STORE(t->returned,1);
    /* Remain live even after EINTR/spurious success, until all lifecycle calls
     * finish. The controller must never name a potentially recycled TID. */
    if(t->kind!=SPIN)user_spin(t);
    return 0;
}
static void *caller(void *p)
{
    struct trial *t=p;int cf;
    long r=raw6(432,(long)&t->helper_tid,0,0,0,0,0,&cf);
    if(cf || r || t->helper_tid<=0)fatal();
    for(unsigned n=0;n<10000 && !LOAD(t->stop_helper);n++) {
        unsigned cmd=LOAD(t->command);
        if(cmd && cmd!=LOAD(t->ack)) {
            unsigned nr=cmd&1023;long tid=t->self_call?t->helper_tid:t->tid;
            void *handle=t->self_call?t->helper:t->target;
            STORE(t->started,cmd);
            struct result o={0,-1,0,0};Q start=now();if(!start)fatal();
            if(t->raw)o=syscall_result(nr,tid,nr==634?(long)t->context.data:0,0,0,0,0);
            else {
                int *ep=t->rt->error();if(!ep)fatal();*ep=0;
                o.value=nr==632?t->rt->suspend(handle):nr==633?t->rt->resume(handle):t->rt->get(handle,t->context.data);
                o.error=*ep;Q end=now();if(!end || end<start)fatal();o.us=end-start;
            }
            t->call=o;STORE(t->ack,cmd);
        }
        pause_us(1000);
    }
    if(!LOAD(t->stop_helper))fatal();return 0;
}
static struct result signal_object(struct trial *t)
{
    STORE(t->signalled,1);
    if(t->kind==SEMA)return syscall_result(555,t->object,1,0,0,0,0);
    if(t->kind==EVF)return syscall_result(544,t->object,1,0,0,0,0);
    if(t->kind==UMTX) {
        STORE(t->word,1);return syscall_result(454,(long)&t->word,16,1,0,0,-1);
    }
    /* A sleeping thread has no signalable object. Observe natural expiry;
     * spin is controlled by stop_target only, after all lifecycle operations. */
    struct result r={0,-1,0,0};return r;
}
static void show(struct trial *t,const char *stage,unsigned nr,struct result r,unsigned pending)
{
    RECORD(t,"case %u stage %s nr %u raw %u value %ld carry %d errno %d us %lu pending100ms %u rescue %u returned %u heartbeat %u",
        t->number,stage,nr,t->raw,r.value,r.cf,r.error,r.us,pending,t->rescue,LOAD(t->returned),LOAD(t->heartbeat));
}
static struct result lifecycle(struct trial *t,const char *stage,unsigned nr)
{
    unsigned cmd=(LOAD(t->command)+1024)&~1023U;cmd|=nr;
    STORE(t->command,cmd);
    if(!await(t,&t->started,cmd,100000))fatal();
    unsigned pending=!await(t,&t->ack,cmd,100000);
    if(pending) {
        /* Log before rescue: an outstanding call has NO fabricated result. */
        RECORD(t,"case %u stage %s pending 1 no_return 1 release_for_progress 1",t->number,stage);
        t->rescue++;
        struct result release=t->self_call?syscall_result(633,t->helper_tid,0,0,0,0,0):signal_object(t);
        RECORD(t,"case %u rescue nr %u value %ld carry %d errno %d sleep_natural_expiry %u",
            t->number,t->self_call?633:t->kind==SEMA?555:t->kind==EVF?544:t->kind==UMTX?454:0,
            release.value,release.cf,release.error,t->kind==SLEEP);
        if(!await(t,&t->ack,cmd,1000000))fatal();
    }
    struct result o=t->call;
    if(nr==633)pause_us(60000);
    show(t,stage,nr,o,pending);return o;
}
static int success(struct trial *t,struct result o)
{ return o.value==0 && (t->raw?!o.cf:1); }
static void get_context(struct trial *t)
{
    struct user_context *u=&t->context;
    u->pre[0]=u->pre[1]=u->post[0]=u->post[1]=GUARD;fill(u->data,0xa5,sizeof u->data);
    struct result o=lifecycle(t,"get",634);
    int guards=u->pre[0]==GUARD && u->pre[1]==GUARD && u->post[0]==GUARD && u->post[1]==GUARD;
    const char *pc="unavailable",*sp="unavailable";unsigned changed=0;
    for(unsigned i=0;i<sizeof u->data;i++)changed+=u->data[i]!=0xa5;
    if(guards && success(t,o)) {
        Q rip=quad(u->data+0xe0),rsp=quad(u->data+0xf8);
        (void)rip; /* The host model does not have the x86 assembler labels. */
        pc="unclassified";
#ifndef T2_THREAD_SUSPEND_TEST
        extern const unsigned char susp_wait_begin[],susp_wait_end[],susp_spin_begin[],susp_spin_end[];
        if(rip>=(Q)susp_wait_begin && rip<(Q)susp_wait_end)pc="own-wait-syscall-stub";
        if(rip>=(Q)susp_spin_begin && rip<(Q)susp_spin_end)pc="own-user-spin";
#endif
        sp=rsp>=(Q)t->stack && rsp<(Q)t->stack+STACK_SIZE?"own-target-stack":"outside-own-target-stack";
    }
    RECORD(t,"case %u context guards %d changed_bytes %u rip %s rsp %s",t->number,guards,changed,pc,sp);
    if(!guards)fatal();
}
static const char *kind_name(unsigned kind)
{
    switch(kind) {
    case SPIN:return "user-spin";case SEMA:return "sema-no-timeout";case EVF:return "event-flag-no-timeout";
    case UMTX:return "umtx-private-no-timeout";case SLEEP:return "nanosleep-400ms";default:return "self";
    }
}
static void object_name(char name[32],unsigned number)
{
    int cf;long pid=raw6(20,0,0,0,0,0,0,&cf);Q nonce=now();if(cf || pid<=0 || !nonce)fatal();
    nonce^=(Q)pid<<32;
    const char hex[]="0123456789abcdef";const char prefix[]="OpThSusp";
    for(unsigned i=0;i<8;i++)name[i]=prefix[i];
    for(unsigned i=0;i<16;i++)name[8+i]=hex[(nonce>>(i*4))&15];
    name[24]=hex[number&15];name[25]=0;
}
static int setup(struct trial *t)
{
    int cf;void *attr=0;char name[32];int rc;
    t->object=-1;t->event.pre=t->event.post=GUARD;
    if(t->kind==SEMA || t->kind==EVF) {
        object_name(name,t->number);
        long obj=raw6(t->kind==SEMA?549:538,(long)name,1,0,t->kind==SEMA?1:0,0,0,&cf);
        if(cf || obj<=0 || obj>0x7fffffffL) {
            RECORD(t,"case %u setup object_failed carry %d errno %ld",t->number,cf,cf?obj:0);return 0;
        }
        t->object=obj;
    }
    if(t->kind!=SELF) {
        t->stack=(void *)raw6(477,0,STACK_SIZE,3,0x1002,-1,0,&cf);
        if(cf) {
            RECORD(t,"case %u setup stack_failed errno %ld",t->number,(long)t->stack);
            t->stack=0;return 0;
        }
        rc=t->rt->attr_init(&attr);
        if(!rc)rc=t->rt->attr_stack(&attr,t->stack,STACK_SIZE);
        if(!rc)rc=t->rt->create(&t->target,&attr,target,t,"OpSuspTarget");
        int destroyed=attr?t->rt->attr_destroy(&attr):0;
        if(destroyed)fatal();
        if(rc || !t->target) {
            RECORD(t,"case %u setup target_create rc %d present %u",t->number,rc,t->target!=0);
            if(t->target)fatal();return 0;
        }
        if(!await(t,&t->ready,1,200000)) {
            RECORD(t,"case %u setup target_not_ready state %u",t->number,LOAD(t->ready));return 0;
        }
    }
    rc=t->rt->create(&t->helper,0,caller,t,"OpSuspCaller");
    if(rc || !t->helper) {
        RECORD(t,"case %u setup helper_create rc %d present %u",t->number,rc,t->helper!=0);
        if(t->helper)fatal();return 0;
    }
    return 1;
}
static int cleanup(struct trial *t)
{
    /* These threads stay pinned until this point. Unsuccessful resumption is
     * handled by the watchdog, never by returning with stack-backed state live. */
    if(t->target) {
        STORE(t->stop_target,1);STORE(t->go,1);
        if(t->kind!=SPIN && t->kind!=SELF && !LOAD(t->returned)) {
            if(!LOAD(t->signalled)) { struct result r=signal_object(t);if(r.cf==1)return 0; }
        }
        if(!join(t,t->target))return 0;t->target=0;
    }
    if(t->helper) {
        STORE(t->stop_helper,1);if(!join(t,t->helper))return 0;t->helper=0;
    }
    int cf;long r;
    if(t->object>0) {
        r=raw6(t->kind==SEMA?550:539,t->object,0,0,0,0,0,&cf);
        if(cf || r)return 0;t->object=-1;
    }
    if(t->stack) {
        r=raw6(73,(long)t->stack,STACK_SIZE,0,0,0,0,&cf);
        if(cf || r)return 0;t->stack=0;
    }
    return t->event.pre==GUARD && t->event.post==GUARD;
}
static int run_trial(struct runtime *rt,unsigned kind,unsigned raw,unsigned number,unsigned *records)
{
    struct trial t;fill(&t,0,sizeof t);t.rt=rt;t.records=records;t.kind=kind;t.raw=raw;t.number=number;t.object=-1;
    t.self_call=kind==SELF;Q start=now();if(!start)fatal();t.deadline=start+5000000;
    int rc=rt->create(&t.watch,0,watchdog,&t,"OpSuspWatch");
    if(rc || !t.watch)fatal();
    RECORD(&t,"case.begin %u kind %s backend %s signal_before_resume %u",number,kind_name(kind),raw?"raw":"wrapper",raw);
    int complete=setup(&t);
    if(!complete)goto out;
    if(kind==SELF) {
        (void)lifecycle(&t,"suspend-self-expected-error",632);
        goto out;
    }
    (void)lifecycle(&t,"resume-running",633);
    STORE(t.go,1);
    if(!await(&t,&t.entered,1,200000)) { complete=0;goto out; }
    pause_us(20000);
    unsigned early=LOAD(t.returned);
    if(early) {
        RECORD(&t,"case %u wait_returned_before_suspend value %ld carry %d errno %d incomplete 1",number,t.wait.value,t.wait.cf,t.wait.error);
        complete=0;goto out;
    }
    struct result a=lifecycle(&t,"suspend-first",632);
    if(!success(&t,a)) { get_context(&t);complete=0;goto out; }
    struct result b=lifecycle(&t,"suspend-nested",632);
    get_context(&t);
    unsigned before=LOAD(t.heartbeat);pause_us(40000);
    RECORD(&t,"case %u hold-unsignalled returned %u heartbeat_delta %u entry_only 1 rescue %u",
        number,LOAD(t.returned),LOAD(t.heartbeat)-before,t.rescue);
    if(raw) {
        struct result s=signal_object(&t);before=LOAD(t.heartbeat);
        pause_us(kind==SLEEP?450000:60000);
        RECORD(&t,"case %u signal-while-suspended applicable %u value %ld carry %d errno %d returned_before_633 %u heartbeat_delta %u natural_sleep_expiry %u",
            number,kind==SEMA || kind==EVF || kind==UMTX,s.value,s.cf,s.error,LOAD(t.returned),LOAD(t.heartbeat)-before,kind==SLEEP);
    }
    (void)lifecycle(&t,"resume-first",633);
    (void)lifecycle(&t,"resume-second",633);
    /* Successful first suspend does not imply the nested one succeeded.
     * Always observe two resumes, even when nesting returns an error. */
    (void)b;
    if(!raw) {
        unsigned was_returned=LOAD(t.returned);struct result s=signal_object(&t);
        RECORD(&t,"case %u signal-after-resume applicable %u value %ld carry %d errno %d returned_before_signal %u",
            number,kind==SEMA || kind==EVF || kind==UMTX,s.value,s.cf,s.error,was_returned);
    }
    if(kind!=SPIN && !await(&t,&t.returned,1,700000))complete=0;
    if(kind!=SPIN && LOAD(t.returned))
        RECORD(&t,"case %u wait-result raw_value %ld carry %d errno %d us %lu EINTR %u success %u event_guards %u",
            number,t.wait.value,t.wait.cf,t.wait.error,t.wait_us,t.wait.cf && t.wait.value==4,!t.wait.cf && !t.wait.value,t.event.pre==GUARD && t.event.post==GUARD);
out:
    if(!cleanup(&t))fatal();
    RECORD(&t,"case.end %u sequence_complete %d rescue %u cleanup 1",number,complete,t.rescue);
    STORE(t.stop_watch,1);if(!join(&t,t.watch))fatal();return complete;
}
void ps4abi_main(void)
{
    struct runtime rt;fill(&rt,0,sizeof rt);
    rt.create=(void *)ps4abi_resolve("scePthreadCreate");
    rt.join=(void *)ps4abi_resolve("pthread_timedjoin_np");rt.wall=(void *)ps4abi_resolve("clock_gettime");
    rt.attr_init=(void *)ps4abi_resolve("pthread_attr_init");rt.attr_stack=(void *)ps4abi_resolve("pthread_attr_setstack");
    rt.attr_destroy=(void *)ps4abi_resolve("pthread_attr_destroy");
    rt.suspend=(void *)ps4abi_resolve("pthread_suspend_user_context_np");
    rt.resume=(void *)ps4abi_resolve("pthread_resume_user_context_np");
    rt.get=(void *)ps4abi_resolve("pthread_get_user_context_np");rt.error=(void *)ps4abi_resolve("__error");
    if(!rt.create || !rt.join || !rt.wall || !rt.attr_init || !rt.attr_stack || !rt.attr_destroy ||
        !rt.suspend || !rt.resume || !rt.get || !rt.error) {
        ps4abi_record("thsusp","INCOMPLETE runtime unavailable no threads or objects created");return;
    }
    int (*version)(void *)=(void *)ps4abi_resolve("sceKernelGetSystemSwVersion");
    struct { Q pre;W data[10];Q post; } sw={GUARD,{40,0},GUARD};
    int rc=version?version(sw.data):-1;
    ps4abi_record("thsusp","firmware rc %d version %x",rc,sw.data[9]);
    if(rc || sw.pre!=GUARD || sw.post!=GUARD || (sw.data[9]&0xffff0000U)!=0x11000000U)return;
    ps4abi_record("thsusp","begin own threads only; wrapper value is pthread rc errno snapshot; carry -1 unavailable; raw is a separate fresh trial; no enqueue proof; RIP outside labels unclassified");
    unsigned completed=0,number=0,records=2;
    for(unsigned kind=SPIN;kind<=SLEEP;kind++)for(unsigned raw=0;raw<2;raw++)
        completed+=run_trial(&rt,kind,raw,++number,&records);
    for(unsigned raw=0;raw<2;raw++)completed+=run_trial(&rt,SELF,raw,++number,&records);
    ps4abi_record("thsusp","case ipmi-receive SKIP own endpoint lifecycle requires C7 protocol fixture");
    ps4abi_record("thsusp","end trials %u sequences_completed %u planned 12; retail errors are observations",number,completed);
}
