/* op-mol.81: owned Sony threads; no Sony binary or kernel-image input.
 * Retail oracle: tests/experiments/t2_thread_suspend.{c,expected}, 12 trials. */
#include "sce_test.h"
#include <compat/sce/sce_thread_context.h>
typedef unsigned int uint32_t;
typedef int int32_t;
typedef unsigned long uint64_t;
#define __offsetof __builtin_offsetof
#include <compat/sce/sce_ipmi.h>

/* Clang can lower aggregate zero initialization to memset even freestanding. */
void *memset(void *dst, int value, u64 size)
{
    unsigned char *p=dst;
    while (size--) *p++=(unsigned char)value;
    return dst;
}

#define ESRCH 3
#define EFAULT 14
#define EDEADLK 11 /* MEASURED retail cases 11/12. */
struct thr_param {
    void (*entry)(void *); void *arg, *stack; u64 stack_size;
    void *tls; u64 tls_size; volatile i64 *ctid, *ptid;
    int flags; void *rtp, *spare[3];
};
struct action { void (*handler)(int); int flags; unsigned mask[4]; };
static unsigned char stack[65536] __attribute__((aligned(16384)));
static volatile i64 tid, done, heartbeat, mode, stage, visible_error, handled;
static int pipefd[2], fails;
static u64 xmm_after[2];
static const u64 xmm_value[2] __attribute__((used)) = {
    0x1122334455667788UL, 0x8877665544332211UL
};
extern void suspend_spin(volatile i64 *, volatile i64 *, u64 *);
extern char suspend_spin_begin[], suspend_spin_end[];
__asm__(
    ".text\n.globl suspend_spin\nsuspend_spin:\n"
    "push %rbp\npush %rbx\npush %r12\npush %r13\npush %r14\npush %r15\n"
    "mov %rsp,%rbp\npush %rdx\nmovdqu xmm_value(%rip),%xmm15\n"
    "mov $0x101,%eax\nmov $0x102,%ebx\nmov $0x103,%ecx\nmov $0x104,%edx\n"
    "mov $0x108,%r8d\nmov $0x109,%r9d\nmov $0x110,%r10d\nmov $0x111,%r11d\n"
    "mov $0x112,%r12d\nmov $0x113,%r13d\nmov $0x114,%r14d\nmov $0x115,%r15d\n"
    ".globl suspend_spin_begin\nsuspend_spin_begin:\n"
    "incq (%rdi)\ncmpq $0,(%rsi)\nje suspend_spin_begin\n"
    ".globl suspend_spin_end\nsuspend_spin_end:\n"
    "pop %rdx\nmovdqu %xmm15,(%rdx)\n"
    "pop %r15\npop %r14\npop %r13\npop %r12\npop %rbx\npop %rbp\nret\n"
);

/* Detailed observation is limited to this separate authored companion pass.
 * The subsequent core pass retains every original loop and assertion. */
#define ORIGINAL_SAMPLE_N 4
static int original_sample;
static int original_limit(int full) { return original_sample ? ORIGINAL_SAMPLE_N : full; }
static void original_case(const char *name);
static void original_count(const char *name,int completed);

static i64 call(i64 nr, i64 a, i64 b, i64 c)
{
    int f; i64 r = sc6(nr,a,b,c,0,0,0,&f); return f ? -r : r;
}
static int make_pipe(void)
{
    i64 a=42,b; unsigned char failed;
    __asm__ volatile("syscall\n\tsetc %2" : "+a"(a),"=d"(b),"=r"(failed)
        : : "rcx","r11","r8","r9","r10","memory","cc");
    if (failed) return 0;
    pipefd[0]=(int)a; pipefd[1]=(int)b; return 1;
}
static void tick(void)
{
    const i64 ts[2] = {0,1000000}; call(240,(i64)ts,0,0);
}
static i64 load(volatile i64 *p) { return __atomic_load_n(p,__ATOMIC_ACQUIRE); }
static void store(volatile i64 *p,i64 v) { __atomic_store_n(p,v,__ATOMIC_RELEASE); }
static int wait_for(volatile i64 *p,i64 value)
{
    for (int i=0;i<3000;i++) { if (load(p)==value) return 1; tick(); } return 0;
}
static void check(int ok,const char *name)
{
    out(ok ? "ok   " : "FAIL "); out(name); out("\n"); if (!ok) fails++;
}
static int same(const void *a,const void *b,u64 n)
{
    const unsigned char *x=a,*y=b;
    for (u64 i=0;i<n;i++) if (x[i]!=y[i]) return 0; return 1;
}
static void signal_handler(int sig)
{
    store(&handled,sig); call(431,(i64)&done,0,0); for (;;) tick();
}
static void worker(void *unused)
{
    (void)unused;
    suspend_spin(&heartbeat,&mode,xmm_after);
    if (load(&mode)==1) {
        char ch=0;
        store(&stage,1);
        i64 n=call(3,pipefd[0],(i64)&ch,1);
        if (n!=1 || ch!='G') store(&visible_error,n ? n : -999);
        store(&stage,2);
        while (load(&mode)==1) {
            const i64 ts[2]={0,10000000};
            i64 rc=call(240,(i64)ts,0,0);
            if (rc) store(&visible_error,rc);
            __atomic_fetch_add(&heartbeat,1,__ATOMIC_RELAXED);
        }
    }
    call(431,(i64)&done,0,0); for (;;) tick();
}
static int spawn(void)
{
    tid=done=heartbeat=mode=stage=visible_error=handled=0;
    struct thr_param p={.entry=worker,.stack=stack,.stack_size=sizeof(stack),
        .ctid=&tid,.ptid=&tid};
    if (call(455,(i64)&p,sizeof(p),0)) return 0;
    for (int i=0;i<3000;i++) { if (load(&heartbeat)>100) return 1; tick(); }
    return 0;
}
static int gone(i64 id)
{
    for (int i=0;i<3000;i++) { if (call(433,id,0,0)==-ESRCH) return 1; tick(); }
    return 0;
}
static int stopped(void)
{
    i64 h=load(&heartbeat); for (int i=0;i<5;i++) tick(); return h==load(&heartbeat);
}
static int progresses(void)
{
    i64 h=load(&heartbeat);
    for (int i=0;i<3000;i++) { if (load(&heartbeat)!=h) return 1; tick(); } return 0;
}
static int get(struct sce_thread_context *ctx) { return call(634,tid,(i64)ctx,0)==0; }
static int registers(struct sce_thread_context *c)
{
    u64 x[2];
    for (unsigned i=0;i<sizeof x;i++) ((unsigned char *)x)[i]=c->fpstate[400+i];
    return c->rip>=(u64)suspend_spin_begin && c->rip<=(u64)suspend_spin_end &&
        c->rsp>=(u64)stack && c->rsp<(u64)(stack+sizeof stack) &&
        c->rbp==c->rsp+8 && c->rdi==(u64)&heartbeat && c->rsi==(u64)&mode &&
        c->rax==0x101 && c->rbx==0x102 && c->rcx==0x103 && c->rdx==0x104 &&
        c->r8==0x108 && c->r9==0x109 && c->r10==0x110 && c->r11==0x111 &&
        c->r12==0x112 && c->r13==0x113 && c->r14==0x114 && c->r15==0x115 &&
        c->len==0x480 && same(x,xmm_value,sizeof x);
}
static int wait_child(i64 pid,int expected)
{
    int status=-1; return call(7,pid,(i64)&status,0)==pid && status==expected;
}
static char **envp;

struct gc_mutex { unsigned owner, flags, ceilings[2], spare[4]; };
struct gc_cond { unsigned waiters, flags, clock, spare; };
static struct gc_mutex gc_mutex;
static struct gc_cond gc_cond;
static volatile i64 gc_cycles, gc_errors, gc_stop, gc_gate, gc_racing;
static unsigned char owner_stack[65536] __attribute__((aligned(16384)));
static volatile i64 owner_tid, owner_done, owner_ready, owner_existing;

static i64 um(void *obj,int op,void *other)
{
    int f; i64 r=sc6(454,(i64)obj,op,0,(i64)other,0,0,&f); return f ? -r : r;
}
static int start_worker(void (*fn)(void *))
{
    tid=done=0;
    struct thr_param p={.entry=fn,.stack=stack,.stack_size=sizeof stack,.ctid=&tid,.ptid=&tid};
    return call(455,(i64)&p,sizeof p,0)==0;
}
static void gc_worker(void *unused)
{
    (void)unused;
    if (um(&gc_mutex,5,0)) store(&gc_errors,1);
    while (!load(&gc_stop)) {
        if (um(&gc_cond,8,&gc_mutex)) store(&gc_errors,2);
        /* Model libkernel's thread-list lock held across 632/634/633.
         * The target must acknowledge before needing that userspace lock. */
        while (load(&gc_gate)) __asm__ volatile("pause");
        if (um(&gc_mutex,5,0)) store(&gc_errors,3);
        __atomic_fetch_add(&gc_cycles,1,__ATOMIC_RELEASE);
        if (load(&gc_racing)) {
            if (um(&gc_mutex,6,0)) store(&gc_errors,4);
            i64 ts[2];
            if (call(232,4,(i64)ts,0)) store(&gc_errors,5);
            tick();
            if (um(&gc_mutex,5,0)) store(&gc_errors,6);
        }
    }
    if (um(&gc_mutex,6,0)) store(&gc_errors,7);
    call(431,(i64)&done,0,0); for (;;) tick();
}
static int cv_waiting(void)
{
    for (int i=0;i<3000;i++) {
        if (__atomic_load_n(&gc_cond.waiters,__ATOMIC_ACQUIRE)) return 1;
        tick();
    }
    return 0;
}
static void init_gc(void)
{
    gc_mutex=(struct gc_mutex){0}; gc_cond=(struct gc_cond){0};
    gc_cycles=gc_errors=gc_stop=gc_gate=gc_racing=0;
}
static void gc_sequence_tests(void)
{
    init_gc();
    int ok=start_worker(gc_worker);
    struct sce_thread_context c,again;
    original_case("cv-gc");
    int cv_completed=0;
    for (int i=0;i<original_limit(300) && ok;i++) {
        ok=cv_waiting(); store(&gc_gate,1);
        i64 before=load(&gc_cycles);
        ok &= call(632,tid,0,0)==0 && get(&c) && get(&again) && same(&c,&again,sizeof c);
        ok &= c.rax==454 && c.rsi==8 && c.rsp>=(u64)stack && c.rsp<(u64)(stack+sizeof stack);
        ok &= (__atomic_load_n(&gc_mutex.owner,__ATOMIC_ACQUIRE)&0x7fffffffU)==0;
        ok &= um(&gc_cond,9,0)==0;
        ok &= call(633,tid,0,0)==0; store(&gc_gate,0);
        for (int j=0;j<3000 && load(&gc_cycles)==before;j++) tick();
        ok &= load(&gc_cycles)>before && !load(&gc_errors);
        if (ok) cv_completed++;
    }
    original_count("cv-gc",cv_completed);
    check(ok,"Mono 632 634 633 sequence suspends an indefinite CV waiter for 300 GC cycles");
    original_case("racing-gc");
    store(&gc_racing,1);
    int racing_completed=0;
    for (int i=0;i<original_limit(500) && ok;i++) {
        ok=call(632,tid,0,0)==0 && get(&c) && get(&again) && same(&c,&again,sizeof c);
        ok &= c.rsp>=(u64)stack && c.rsp<(u64)(stack+sizeof stack);
        ok &= call(633,tid,0,0)==0 && !load(&gc_errors);
        um(&gc_cond,9,0);
        if (i%7==0) tick();
        if (ok) racing_completed++;
    }
    original_count("racing-gc",racing_completed);
    check(ok,"500 GC cycles race target CV wait clock and sleep syscalls without EINTR or double unlock");
    store(&gc_stop,1); store(&gc_gate,0); um(&gc_cond,9,0);
    for (int i=0;i<3000 && !load(&done);i++) { um(&gc_cond,9,0); tick(); }
    check(load(&done)==1 && gone(tid) && !load(&gc_errors),"GC target resumes reacquires its mutex and exits normally");
}
static void owner_worker(void *unused)
{
    (void)unused;
    struct sce_thread_context c;
    int ok=call(632,tid,0,0)==(load(&owner_existing) ? -EINVAL : 0) &&
        call(632,tid,0,0)==-EINVAL && get(&c);
    store(&owner_ready,ok ? 1 : -1);
    call(431,(i64)&owner_done,0,0); for (;;) tick();
}
static void owner_exit_tests(int with_fork)
{
    int ok=spawn(); owner_existing=0;
    owner_tid=owner_done=owner_ready=0;
    struct thr_param p={.entry=owner_worker,.stack=owner_stack,.stack_size=sizeof owner_stack,
        .ctid=&owner_tid,.ptid=&owner_tid};
    ok &= call(455,(i64)&p,sizeof p,0)==0 && wait_for(&owner_ready,1) && gone(owner_tid);
    ok &= progresses() && call(633,tid,0,0)==-EINVAL;
    check(ok,"exiting suspender releases its single request after duplicate rejection");
    owner_tid=owner_done=owner_ready=0; owner_existing=1;
    ok=call(632,tid,0,0)==0;
    ok &= call(455,(i64)&p,sizeof p,0)==0 && wait_for(&owner_ready,1) && gone(owner_tid);
    struct sce_thread_context c;
    ok &= stopped() && get(&c) && call(633,tid,0,0)==0 && progresses();
    check(ok,"duplicate suspend from another caller cannot steal the existing stop on exit");
    if (with_fork) {
        ok=call(632,tid,0,0)==0;
        static struct sce_thread_context before; /* zeroed BSS: an auto {0} needs memset, which this freestanding image lacks */
        ok &= get(&before);
        i64 pid=call(2,0,0,0);
        if (pid==0) sys_exit(0);
        ok &= pid>0 && wait_child(pid,0) && get(&c) && stopped() && same(&before,&c,sizeof c);
        ok &= call(633,tid,0,0)==0 && progresses();
        check(ok,"native fork single threading proceeds while a target is parked");
    }
    store(&mode,2);
    check(wait_for(&done,1) && gone(tid),"owner exit fixture reaps the target");
}

/* A single generic entry/AST rule must cover every wait family used by
 * ShellUI, including native usem and waits that cannot be replayed. Each
 * cycle completes the real wait while held: user stores must remain gated,
 * the snapshot must not change, and the syscall must complete exactly once. */
static int wait_kind;
static i64 wait_id, wait_result;
static volatile i64 wait_stage, wait_entry_delay, wait_exit_gate;
static const i64 wait_timeout[2]={0,400000000};
static u64 wait_bits;
static unsigned wait_word;
static struct { unsigned waiters,count,flags; } wait_sem;
struct event { u64 ident; short filter; unsigned short flags; unsigned fflags; i64 data; u64 udata; };
static struct sce_ipmi_control wait_control;
static i64 ipmi(unsigned op,void *args,u64 size,int *result)
{
    int f; i64 r=sc6(622,op,wait_id,(i64)result,(i64)args,size,0xdeadbadecafebeafUL,&f);
    return f ? -r : 0;
}
static int wait_setup(int kind)
{
    wait_kind=kind; wait_stage=wait_exit_gate=0; wait_result=-999; wait_bits=0;
    wait_sem=(__typeof__(wait_sem)){0}; wait_word=0; init_gc();
    if (kind==0) {
        struct sce_ipmi_server_config cfg={.size=0x38,.input_size=256,.output_size=256,.flags={0,1,0}};
        struct sce_ipmi_create a={0xfeed0001,(u64)"OpSuspendIPMI",(u64)&cfg};
        int id=-1; wait_id=-1;
        if (ipmi(0,&a,sizeof a,&id)) return 0;
        wait_id=id;
    } else if (kind==1) wait_id=call(538,(i64)"OpSuspendEvf",0x21,0);
    else if (kind==2) {
        int f; wait_id=sc6(549,(i64)"OpSuspendSema",1,0,1,0,0,&f);
        if (f) return 0;
    } else if (kind==4) {
        wait_id=call(362,0,0,0); int f;
        struct event e={.ident=7,.filter=-11,.flags=1};
        if (wait_id<0 || sc6(363,wait_id,(i64)&e,1,0,0,0,&f) || f) return 0;
    }
    return kind==3 || kind>=5 || wait_id>=0;
}
static void wait_worker(void *unused)
{
    (void)unused;
    if (wait_kind==3 && um(&gc_mutex,5,0)) store(&gc_errors,1);
    store(&wait_stage,1);
    /* Deterministically exercise ready-before-entry in wait-entry-race mode. */
    if (load(&wait_entry_delay)) for (int i=0;i<20;i++) tick();
    if (wait_kind==0) {
        unsigned char payload[256]; int result=-1;
        struct sce_ipmi_receive a={(u64)payload,sizeof payload,(u64)&wait_control,0};
        wait_result=ipmi(0x201,&a,sizeof a,&result);
        if (result || wait_control.kind!=0xb0) store(&gc_errors,2);
    } else if (wait_kind==1) {
        int f; i64 r=sc6(542,wait_id,8,2,(i64)&wait_bits,0,0,&f);
        wait_result=f ? -r : r;
        if (wait_bits!=8) store(&gc_errors,3);
    } else if (wait_kind==2) wait_result=call(553,wait_id,1,0);
    else if (wait_kind==3) {
        wait_result=um(&gc_cond,8,&gc_mutex);
        if (um(&gc_mutex,5,0) || um(&gc_mutex,6,0)) store(&gc_errors,4);
    } else if (wait_kind==4) {
        struct event e; int f;
        i64 r=sc6(363,wait_id,0,0,(i64)&e,1,0,&f);
        wait_result=f ? -r : r;
        if (r!=1 || e.ident!=7) store(&gc_errors,5);
    } else if (wait_kind==5) {
        wait_result=call(240,(i64)wait_timeout,0,0);
    } else if (wait_kind==6) wait_result=um(&wait_sem,19,0);
    else {
        int f; i64 r=sc6(454,(i64)&wait_word,15,0,0,0,-1,&f);
        wait_result=f ? -r : r;
    }
    store(&wait_stage,2);
    /* The second-resume EINVAL assertion requires a live target. */
    while (load(&wait_exit_gate)) tick();
    call(431,(i64)&done,0,0); for (;;) tick();
}
static int wait_complete(void)
{
    if (wait_kind==0) { u64 wake[3]={1,0,0}; int r; return ipmi(0x202,wake,sizeof wake,&r)==0 && r==0; }
    if (wait_kind==1) return call(544,wait_id,8,0)==0;
    if (wait_kind==2) return call(555,wait_id,1,0)==0;
    /* CV signals have no stored token. Entry acknowledgement allows the
     * kernel continuation to run, but does not prove queue enrollment. */
    if (wait_kind==3) return cv_waiting() && um(&gc_cond,9,0)==0;
    if (wait_kind==4) {
        struct event e={.ident=7,.filter=-11,.fflags=0x01000000}; int f;
        i64 r=sc6(363,wait_id,(i64)&e,1,0,0,0,&f); return !f && r==0;
    }
    if (wait_kind==6) { __atomic_store_n(&wait_sem.count,1,__ATOMIC_RELEASE); return um(&wait_sem,20,0)==0; }
    if (wait_kind==7) {
        __atomic_store_n(&wait_word,1,__ATOMIC_RELEASE);
        int f; i64 r=sc6(454,(i64)&wait_word,16,1,0,0,-1,&f); return !f && r==0;
    }
    for (int i=0;i<410;i++) tick(); return 1;
}
static void wait_cleanup(void)
{
    if (wait_kind==0) { int r; ipmi(1,0,0,&r); }
    if (wait_kind==1) call(539,wait_id,0,0);
    if (wait_kind==2) call(550,wait_id,0,0);
    if (wait_kind==4) call(6,wait_id,0,0);
}
/* Keep each observation: compound boolean checks used to hide both the
 * failing assertion and the values needed to distinguish admission races. */
static void wait_number(i64 n)
{
    char b[24]; unsigned at=sizeof b; u64 v=n<0 ? -(u64)n : (u64)n;
    b[--at]=0;
    do { b[--at]='0'+v%10; v/=10; } while (v);
    if (n<0) b[--at]='-';
    out(b+at);
}
static int wait_eq(int kind,int cycle,const char *phase,const char *expr,i64 got,i64 expected)
{
    if (got==expected) return 1;
    out("wait assertion kind="); wait_number(kind); out(" cycle="); wait_number(cycle);
    out(" phase="); out(phase); out(" "); out(expr); out(" observed="); wait_number(got);
    out(" expected="); wait_number(expected);
    out(" stage="); wait_number(load(&wait_stage));
    out(" result="); wait_number(wait_result); out(" done="); wait_number(load(&done));
    out(" errors="); wait_number(load(&gc_errors)); out("\n");
    return 0;
}
static int wait_same(int kind,int cycle,const char *phase,const struct sce_thread_context *a,
    const struct sce_thread_context *b)
{
    const unsigned char *x=(const unsigned char *)a,*y=(const unsigned char *)b;
    for (u64 n=0;n<sizeof(*a);n++) if (x[n]!=y[n]) {
        out("context byte offset="); wait_number(n); out("\n");
        return wait_eq(kind,cycle,phase,"context byte",y[n],x[n]);
    }
    return 1;
}
/* stage=1 is a userspace announcement, not proof of syscall entry. 632
 * may legitimately stop that user code or an earlier syscall. Resume only
 * those precondition misses; never retry any assertion of the held wait. */
static int wait_entry_context(int kind,const struct sce_thread_context *c)
{
    static const int nr[]={622,542,553,454,363,240,454,454};
    if (c->rax!=(u64)nr[kind]) return 0;
    const unsigned char *ip=(const unsigned char *)c->rip;
    if (ip[-2]!=0x0f || ip[-1]!=0x05) return 0;
    switch (kind) {
    case 0: return c->rdi==0x201 && c->rsi==(u64)wait_id;
    case 1: return c->rdi==(u64)wait_id && c->rsi==8;
    case 2: return c->rdi==(u64)wait_id && c->rsi==1;
    case 3: return c->rdi==(u64)&gc_cond && c->rsi==8;
    case 4: return c->rdi==(u64)wait_id && c->rsi==0;
    case 5: return c->rdi==(u64)wait_timeout;
    case 6: return c->rdi==(u64)&wait_sem && c->rsi==19;
    default: return c->rdi==(u64)&wait_word && c->rsi==15;
    }
}
static int wait_suspend_entry(int kind,int cycle,struct sce_thread_context *c)
{
    for (int attempt=0;attempt<3000;attempt++) {
        i64 rc=call(632,tid,0,0);
        if (!wait_eq(kind,cycle,"entry","suspend rc",rc,0)) return 0;
        rc=call(634,tid,(i64)c,0);
        int captured=wait_eq(kind,cycle,"entry","get rc",rc,0);
        if (captured && wait_entry_context(kind,c)) return 1;
        rc=call(633,tid,0,0);
        if (!wait_eq(kind,cycle,"entry","precondition resume rc",rc,0) ||
            !captured || !wait_eq(kind,cycle,"entry","stage",load(&wait_stage),1)) return 0;
        tick();
    }
    out("entry timeout rax="); wait_number(c->rax); out(" rdi="); wait_number(c->rdi);
    out(" rsi="); wait_number(c->rsi); out(" rip="); wait_number(c->rip); out("\n");
    return wait_eq(kind,cycle,"entry","expected syscall context",0,1);
}
static void syscall_wait_tests(void)
{
    static const char *names[]={
        "IPMI receive: 30 exclusive GC cycles keep syscall entry context and deliver once",
        "evf wait: 30 exclusive GC cycles keep syscall entry context and consume bits once",
        "sema wait: 30 exclusive GC cycles keep syscall entry context and consume one token",
        "umtx cond wait: 30 exclusive GC cycles preserve mutex release and reacquisition",
        "kevent: 30 exclusive GC cycles keep syscall entry context and deliver one event",
        "nanosleep: 30 exclusive GC cycles allow timeout in kernel without EINTR or replay",
        "native usem: 30 exclusive GC cycles preserve an indefinite native semaphore wait",
        "retail private umtx: 30 GC cycles reject duplicate suspend without interrupting the wait"};
    struct sce_thread_context c,again;
    static const char *cells[]={"wait0","wait1","wait2","wait3","wait4","wait5","wait6","wait7"};
    for (int kind=0;kind<8;kind++) {
        original_case(cells[kind]);
        int ok=1,completed=0;
        for (int i=0;i<original_limit(30) && ok;i++) {
            const char *phase="setup";
#define WAIT_EQ(expr, expected) (ok &= wait_eq(kind,i,phase,#expr,(i64)(expr),(i64)(expected)))
            if (!WAIT_EQ(wait_setup(kind),1)) break;
            store(&wait_exit_gate,1);
            if (!WAIT_EQ(start_worker(wait_worker),1) || !WAIT_EQ(wait_for(&wait_stage,1),1)) break;
            for (int j=0;j<5;j++) tick();
            phase="entry";
            if (!WAIT_EQ(wait_suspend_entry(kind,i,&c),1)) break;
            WAIT_EQ(wait_entry_context(kind,&c),1);
            const unsigned char *ip=(const unsigned char *)c.rip;
            WAIT_EQ(ip[-2],0x0f); WAIT_EQ(ip[-1],0x05); WAIT_EQ(load(&wait_stage),1);
            phase="duplicate";
            WAIT_EQ(call(632,tid,0,0),-EINVAL);
            if (WAIT_EQ(call(634,tid,(i64)&again,0),0)) WAIT_EQ(wait_same(kind,i,phase,&c,&again),1);
            phase="held";
            if (!(i%2)) WAIT_EQ(wait_complete(),1);
            for (int j=0;j<5;j++) tick();
            WAIT_EQ(load(&wait_stage),1);
            if (WAIT_EQ(call(634,tid,(i64)&again,0),0)) WAIT_EQ(wait_same(kind,i,phase,&c,&again),1);
            phase="resume";
            WAIT_EQ(call(633,tid,0,0),0);
            if (load(&wait_entry_delay)) for (int j=0;j<5;j++) tick();
            WAIT_EQ(call(633,tid,0,0),-EINVAL);
            if (i%2) {
                /* Resume before kernel completion must not finish
                 * or restart an indefinite wait, nor shorten its timeout. */
                phase="unsignalled";
                for (int j=0;j<5;j++) tick();
                WAIT_EQ(load(&wait_stage),1); WAIT_EQ(call(634,tid,(i64)&again,0),-EINVAL);
                WAIT_EQ(wait_complete(),1);
            }
            phase="complete";
            WAIT_EQ(wait_for(&wait_stage,2),1);
            store(&wait_exit_gate,0);
            WAIT_EQ(wait_for(&done,1),1);
            WAIT_EQ(gone(tid),1);
            WAIT_EQ(wait_result,kind==4 ? 1 : 0); WAIT_EQ(load(&gc_errors),0);
            wait_cleanup();
            if (ok) completed++;
#undef WAIT_EQ
        }
        original_count(cells[kind],completed);
        check(ok,names[kind]);
        /* Do not reuse the worker stack after an admission/reap failure. */
        if (!ok) sys_exit(fails);
    }
}

static void sleeping_owner_exit_tests(void)
{
    int ok=1; owner_existing=0;
    for (int kind=0;kind<8 && ok;kind++) {
        ok=wait_setup(kind) && start_worker(wait_worker) && wait_for(&wait_stage,1);
        for (int i=0;i<5;i++) tick();
        owner_tid=owner_done=owner_ready=0;
        struct thr_param p={.entry=owner_worker,.stack=owner_stack,.stack_size=sizeof owner_stack,
            .ctid=&owner_tid,.ptid=&owner_tid};
        ok &= call(455,(i64)&p,sizeof p,0)==0 && wait_for(&owner_ready,1) && gone(owner_tid);
        struct sce_thread_context c;
        ok &= call(633,tid,0,0)==-EINVAL && !get(&c) && load(&wait_stage)==1;
        ok &= wait_complete() && wait_for(&wait_stage,2) && wait_for(&done,1) && gone(tid);
        ok &= wait_result==(kind==4 ? 1 : 0) && !load(&gc_errors);
        wait_cleanup();
    }
    check(ok,"suspender exit releases the single stop for every syscall wait without waking or replaying it");
}

/* r97's target was an evf waiter. Unlike the settled wait matrix above,
 * race admission/timeout, event completion and immediate re-entry on a
 * second CPU, including running kernel continuations and user boundaries. */
static volatile i64 race_stop, race_cycles, race_errors;
static void evf_race_worker(void *unused)
{
    (void)unused;
    while (!load(&race_stop)) {
        unsigned us=1000; u64 bits=0; int f;
        i64 r=sc6(542,wait_id,8,0x12,(i64)&bits,(i64)&us,0,&f);
        if ((f && r!=60) || (!f && (r || bits!=8))) store(&race_errors,1);
        __atomic_fetch_add(&race_cycles,1,__ATOMIC_RELEASE);
    }
    call(431,(i64)&done,0,0); for (;;) tick();
}
static void evf_race_tests(void)
{
    race_stop=race_cycles=race_errors=0;
    int ok=wait_setup(1) && start_worker(evf_race_worker);
    /* Repeated immediate re-suspension need not give the target a user
     * timeslice. Establish actual wait coverage before the race loop. */
    for (int j=0;j<3000 && !load(&race_cycles) && ok;j++) tick();
    ok &= wait_eq(8,0,"evf-start","race cycles > 0",load(&race_cycles)>0,1);
    struct sce_thread_context c,again;
    int i=0;
    int completed=0;
    for (;i<original_limit(1000) && ok;i++) {
#define RACE_EQ(expr, expected) (ok &= wait_eq(8,i,"evf-race",#expr,(i64)(expr),(i64)(expected)))
        if (!RACE_EQ(call(632,tid,0,0),0) || !RACE_EQ(get(&c),1)) break;
        if (RACE_EQ(get(&again),1)) RACE_EQ(wait_same(8,i,"evf-race",&c,&again),1);
        RACE_EQ(c.rsp>=(u64)stack && c.rsp<(u64)(stack+sizeof stack),1);
        RACE_EQ(call(632,tid,0,0),-EINVAL);
        i64 before=load(&race_cycles);
        RACE_EQ(call(544,wait_id,8,0),0);
        for (int j=0;j<2;j++) tick();
        RACE_EQ(load(&race_cycles),before);
        if (RACE_EQ(get(&again),1)) RACE_EQ(wait_same(8,i,"evf-race",&c,&again),1);
        RACE_EQ(call(633,tid,0,0),0); RACE_EQ(call(633,tid,0,0),-EINVAL);
        RACE_EQ(load(&race_errors),0);
        if (ok) completed++;
    }
    original_count("evf-races",completed);
    store(&race_stop,1); RACE_EQ(call(544,wait_id,8,0),0);
    RACE_EQ(wait_for(&done,1),1); RACE_EQ(gone(tid),1);
    RACE_EQ(load(&race_errors),0); RACE_EQ(load(&race_cycles)>0,1);
#undef RACE_EQ
    wait_cleanup();
    check(ok,"r97 1000 evf timeout reentry and completion races preserve context and retail errors");
}

struct teardown_state { volatile i64 ready; };
static struct teardown_state *teardown;
static int teardown_mode;
static i64 teardown_main;
static void teardown_worker(void *unused)
{
    (void)unused;
    if (teardown_mode==0) {
        i64 q=call(362,0,0,0);
        store(&teardown->ready,1);
        /* Indefinite native wait must acknowledge without leaving kqread. */
        u64 event[4]; int f; sc6(363,q,0,0,(i64)event,1,0,&f);
    } else if (teardown_mode==2) {
        struct sce_thread_context c;
        int ok=call(632,teardown_main,0,0)==0 &&
            call(634,teardown_main,(i64)&c,0)==0;
        store(&teardown->ready,ok ? 2 : -1);
    } else {
        gc_worker(0);
    }
    for (;;) tick();
}
static int native_signal(i64 pid,const char *signal)
{
    i64 helper=call(2,0,0,0);
    if (helper==0) {
        char target[24]; int i=sizeof target-1; target[i]=0;
        do { target[--i]='0'+pid%10; pid/=10; } while (pid);
        char *args[]={"./process_signal_native",target+i,(char *)signal,0};
        call(59,(i64)args[0],(i64)args,(i64)envp); sys_exit(74);
    }
    return helper>0 && wait_child(helper,0);
}
static int kill_child(i64 pid)
{
    if (!native_signal(pid,"9")) return 0;
    for (int i=0;i<3000;i++) {
        int status=-1; i64 waited=call(7,pid,(i64)&status,1);
        if (waited==pid) return (status&127)==9;
        if (waited<0) return 0;
        tick();
    }
    return 0;
}
static void external_kill_tests(void)
{
    int f; teardown=(void *)sc6(477,0,0x4000,3,0x1001,-1,0,&f);
    if (f) { check(0,"native kill fixture shared mapping"); return; }
    for (int kind=0;kind<5;kind++) {
        int ok=1;
        for (int repeat=0;repeat<3 && ok;repeat++) {
            teardown->ready=0;
            teardown_mode=kind==3 ? 1 : kind==4 ? 0 : kind;
            i64 pid=call(2,0,0,0);
            if (pid==0) {
                init_gc(); call(432,(i64)&teardown_main,0,0);
                if (!start_worker(teardown_worker)) sys_exit(75);
                if (teardown_mode==0) {
                    if (!wait_for(&teardown->ready,1)) sys_exit(76);
                    struct sce_thread_context c;
                    if (call(632,tid,0,0) || !get(&c) || c.rax!=363) sys_exit(77);
                    store(&teardown->ready,2);
                } else if (teardown_mode==1) {
                    struct sce_thread_context c;
                    if (!cv_waiting() || call(632,tid,0,0) || !get(&c)) sys_exit(78);
                    store(&teardown->ready,2);
                }
                for (;;) tick();
            }
            ok=pid>0 && wait_for(&teardown->ready,2);
            for (int i=0;i<30;i++) tick();
            if (kind>=3) {
                ok &= native_signal(pid,"17");
                for (int i=0;i<30;i++) tick();
            }
            ok &= kill_child(pid);
        }
        check(ok,kind==0 ? "native kill -9 terminates a process with an acknowledged syscall sleeper" :
            kind==1 ? "native kill -9 terminates a process with an acknowledged CV sleeper" :
            kind==2 ? "native kill -9 terminates a process whose main thread is parked by another thread" :
            kind==3 ? "harness SIGSTOP then SIGKILL drains a suspended CV syscall" :
            "harness SIGSTOP then SIGKILL drains a suspended native syscall");
    }
    call(73,(i64)teardown,0x4000,0);
}

static void sleeping_lifecycle_tests(void)
{
    int f; teardown=(void *)sc6(477,0,0x4000,3,0x1001,-1,0,&f);
    if (f) { check(0,"sleeping lifecycle shared mapping"); return; }
    for (int action=0;action<4;action++) {
        int ok=1;
        for (int kind=0;kind<8 && ok;kind++) {
            teardown->ready=0;
            i64 pid=call(2,0,0,0);
            if (pid==0) {
                if (!wait_setup(kind) || !start_worker(wait_worker) || !wait_for(&wait_stage,1)) sys_exit(81);
                for (int j=0;j<5;j++) tick();
                struct sce_thread_context c;
                if (call(632,tid,0,0) || !get(&c)) sys_exit(82);
                /* Alternate in-syscall and completed-but-parked targets. */
                if (kind%2==0) { if (!wait_complete()) sys_exit(83); for (int j=0;j<5;j++) tick(); }
                if (load(&wait_stage)!=1) sys_exit(84);
                if (action==0) sys_exit(0);
                if (action==1) {
                    char *args[]={"./thread_suspend","exec-done",0};
                    call(59,(i64)args[0],(i64)args,(i64)envp); sys_exit(85);
                }
                store(&teardown->ready,2); for (;;) tick();
            }
            ok=pid>0;
            if (action<2) ok &= wait_child(pid,0);
            else {
                ok &= wait_for(&teardown->ready,2);
                if (action==3) { ok &= native_signal(pid,"17"); for (int j=0;j<30;j++) tick(); }
                ok &= kill_child(pid);
            }
        }
        check(ok,action==0 ? "exit drains all eight suspended syscall wait families" :
            action==1 ? "exec drains all eight suspended syscall wait families" :
            action==2 ? "kill -9 during stop the world drains every suspended syscall wait family" :
            "SIGSTOP then kill -9 drains every suspended syscall wait family");
    }
    call(73,(i64)teardown,0x4000,0);
}

static int pending_fd, pending_write;
static char pending_action;
static volatile i64 pending_gate;
static int number(const char *p) { int n=0;while (*p>='0' && *p<='9') n=n*10+*p++-'0';return n; }
/* PT_ATTACH can interrupt sleep admission with EINTR without a signal
 * handler. Retry only untransferred pipe bytes; never retry syscall 632. */
static int pending_io(int nr,int fd,void *buf,i64 size)
{
    i64 at=0;
    while(at<size) {
        i64 n=call(nr,fd,(i64)((char *)buf+at),size-at);
        if(n==-4)continue; /* EINTR: no bytes transferred. */
        if(n<=0)return 0;
        at+=n;
    }
    return 1;
}
static void pending_actor(void *unused)
{
    (void)unused;while(!load(&pending_gate))tick();
    char ch;if(!pending_io(3,pending_fd,&ch,1) || ch!='X')sys_exit(91);
    if(pending_action=='i')sys_exit(0);
    char *args[]={"./thread_suspend","exec-done",0};
    call(59,(i64)args[0],(i64)args,(i64)envp);sys_exit(92);
}
static int pending_child(char **argv)
{
    pending_fd=number(argv[2]);pending_write=number(argv[3]);pending_action=argv[4][2];
    if(!spawn())return 93;
    i64 target=load(&tid);
    if(!pending_io(4,pending_write,&target,sizeof target))return 93;
    pending_gate=0;
    struct thr_param p={.entry=pending_actor,.stack=owner_stack,.stack_size=sizeof owner_stack,
        .ctid=&owner_tid,.ptid=&owner_tid};
    if(call(455,(i64)&p,sizeof p,0))return 94;
    char ch;if(!pending_io(3,pending_fd,&ch,1) || ch!='G')return 95;
    store(&pending_gate,1);ch='S';
    if(!pending_io(4,pending_write,&ch,1))return 95;
    call(632,tid,0,0);
    ch='F';pending_io(4,pending_write,&ch,1);return 96;
}
static void pending_lifecycle_tests(void)
{
    const char *actions[]={"exit","exec","kill"};
    for(int i=0;i<3;i++) {
        i64 pid=call(2,0,0,0);
        if(pid==0) {
            char *args[]={"./thread_suspend_debug_native",(char *)actions[i],0};
            call(59,(i64)args[0],(i64)args,(i64)envp);sys_exit(97);
        }
        check(pid>0 && wait_child(pid,0),i==0 ?
            "exit1 aborts pending 632 against a debugger suspended user thread" : i==1 ?
            "exec thread_single aborts pending 632 against a debugger suspended user thread" :
            "native kill -9 aborts pending 632 against a debugger suspended user thread");
    }
}

static void spin_read_signal_tests(void)
{
    i64 self=0; call(432,(i64)&self,0,0);
    struct sce_thread_context ctx, again;
    int ok=call(632,self,0,0)==-EDEADLK;
    for (int nr=632;nr<=634;nr++) {
        ok &= call(nr,-1,(i64)&ctx,0)==-ESRCH;
        ok &= call(nr,0x7fffffff,(i64)&ctx,0)==-ESRCH;
    }
    check(ok,"632 user context suspension rejects self and missing threads");
    check(spawn(),"two Sony threads advance before suspension");
    check(call(634,tid,(i64)&ctx,0)==-EINVAL && call(633,tid,0,0)==-EINVAL,
        "running target has no suspended context and resume returns EINVAL");
    ok=call(632,tid,0,0)==0 && stopped() && get(&ctx) && registers(&ctx);
    ok &= get(&again) && same(&ctx,&again,sizeof ctx);
    check(ok,"634 user context suspension captures stable spin RIP RSP RBP all GPRs and XMM15");
    struct { u64 before; struct sce_thread_context context; u64 after; } guard;
    guard.before=guard.after=0xfeedca11deadbeefUL;
    check(call(634,tid,(i64)&guard.context,0)==0 &&
        guard.before==0xfeedca11deadbeefUL && guard.after==0xfeedca11deadbeefUL &&
        same(&ctx,&guard.context,sizeof ctx) && guard.context.rsp>=(u64)stack &&
        guard.context.rsp<(u64)(stack+sizeof stack),
        "retail 634 preserves context guards and reports RSP in the suspended targets stack");
    check(call(634,tid,1,0)==-EFAULT && get(&again) && same(&ctx,&again,sizeof ctx),
        "634 bad copyout leaves suspension and snapshot intact");
    check(call(632,tid,0,0)==-EINVAL && stopped() && get(&again) && same(&ctx,&again,sizeof ctx),
        "duplicate suspend returns EINVAL and preserves the one suspended context");
    check(call(633,tid,0,0)==0 && progresses() && call(633,tid,0,0)==-EINVAL,
        "633 user context suspension resumes original frame and progress");

    original_case("spin");
    ok=1;
    int spin_completed=0;
    for (int i=0;i<original_limit(300) && ok;i++) {
        ok=call(632,tid,0,0)==0 && get(&ctx) && registers(&ctx);
        i64 h=load(&heartbeat);
        ok &= call(632,tid,0,0)==-EINVAL && h==load(&heartbeat);
        ok &= get(&again) && same(&ctx,&again,sizeof ctx);
        ok &= call(633,tid,0,0)==0 && progresses() && call(633,tid,0,0)==-EINVAL;
        if (ok) spin_completed++;
    }
    original_count("spin",spin_completed);
    check(ok,"stress 300 spin cycles reject duplicate suspend and second resume with EINVAL");

    original_case("read");
    check(make_pipe(),"blocking syscall pipe created");
    store(&mode,1); ok=wait_for(&stage,1);
    for (int i=0;i<10;i++) tick();
    ok &= call(632,tid,0,0)==0 && get(&ctx) && ctx.rax==3;
    const unsigned char *ip=(const unsigned char *)ctx.rip;
    ok &= ip[-2]==0x0f && ip[-1]==0x05 && ctx.rdi==(u64)pipefd[0];
    i64 h=load(&heartbeat); char go='G';
    ok &= call(4,pipefd[1],(i64)&go,1)==1;
    for (int i=0;i<10;i++) tick();
    ok &= load(&stage)==1 && h==load(&heartbeat);
    ok &= call(633,tid,0,0)==0 && wait_for(&stage,2) && !load(&visible_error);
    check(ok,"blocked read exposes unchanged syscall entry frame and resumes transparently with one byte");
    ok=same(xmm_after,xmm_value,sizeof xmm_after);
    original_case("nanosleep");
    int blocked_snapshots=0,nanosleep_completed=0;
    for (int i=0;i<original_limit(100) && ok;i++) {
        tick(); ok=call(632,tid,0,0)==0 && get(&ctx);
        const unsigned char *at=(const unsigned char *)ctx.rip;
        if (ctx.rax==240 && at[-2]==0x0f && at[-1]==0x05) blocked_snapshots++;
        ok &= call(633,tid,0,0)==0 && progresses() && !load(&visible_error);
        if (ok) nanosleep_completed++;
    }
    original_count("nanosleep",nanosleep_completed);
    ok &= blocked_snapshots>=(original_sample ? ORIGINAL_SAMPLE_N/2 : 50);
    check(ok,"stress 100 nanosleep suspends never expose EINTR to the target");
    store(&mode,2); check(wait_for(&done,1) && gone(tid),"normal target exit releases suspend state");
    check(call(632,tid,0,0)==-ESRCH && call(634,tid,(i64)&ctx,0)==-ESRCH,
        "exited thread cannot return a stale context");
    call(6,pipefd[0],0,0); call(6,pipefd[1],0,0);

    original_case("signal");
    struct action sa={signal_handler,0,{0,0,0,0}};
    ok=call(416,30,(i64)&sa,0)==0;
    if(!ok)out("M3T2-DIAG 1 signal install-failed\n");
    if(ok) { ok=spawn(); if(!ok)out("M3T2-DIAG 1 signal spawn-failed\n"); }
    if(ok) { ok=call(632,tid,0,0)==0; if(!ok)out("M3T2-DIAG 1 signal suspend-failed\n"); }
    int sent=call(433,tid,30,0)==0;
    if(!sent)out("M3T2-DIAG 1 signal send-failed\n");
    ok &= sent;
    for (int i=0;i<20;i++) tick();
    int held=!load(&handled) && stopped();
    if(!held)out("M3T2-DIAG 1 signal hold-failed\n");
    ok &= held;
    int resumed=call(633,tid,0,0)==0;
    if(!resumed)out("M3T2-DIAG 1 signal resume-failed\n");
    int delivered=resumed && wait_for(&handled,30);
    if(resumed && !delivered)out("M3T2-DIAG 1 signal delivery-failed\n");
    int retired=delivered && gone(tid);
    if(delivered && !retired)out("M3T2-DIAG 1 signal retirement-failed\n");
    ok &= retired;
    check(ok,"signal handler waits for resume then exits the target without sigreturn");

}

static void lifecycle_tests(char **argv)
{
    struct sce_thread_context ctx;
    int ok=1;
    for (int i=0;i<12 && ok;i++) {
        i64 pid=call(2,0,0,0);
        if (pid==0) {
            if (!spawn() || call(632,tid,0,0)) sys_exit(71);
            if (i%3==1) {
                char *args[]={argv[0],"exec-done",0};
                call(59,(i64)argv[0],(i64)args,(i64)envp); sys_exit(72);
            }
            if (i%3==2) {
                i64 me=0; call(432,(i64)&me,0,0); call(433,me,9,0); sys_exit(73);
            }
            sys_exit(0);
        }
        ok=pid>0 && wait_child(pid,i%3==2 ? 9 : 0);
    }
    check(ok,"exit exec and SIGKILL drain suspended siblings in 12 lifecycle stress runs");

    /* A child process's valid TID is still outside the caller's scope. */
    int f; volatile i64 *foreign=(void *)sc6(477,0,0x4000,3,0x1001,-1,0,&f);
    ok=!f;
    if (ok) {
        *foreign=0; i64 pid=call(2,0,0,0);
        if (pid==0) {
            i64 me=0; call(432,(i64)&me,0,0); store(foreign,me);
            while (load(foreign)!=-1) tick(); sys_exit(0);
        }
        for (int i=0;i<3000 && load(foreign)==0;i++) tick();
        i64 id=load(foreign);
        ok=pid>0 && id>0 && call(632,id,0,0)==-ESRCH &&
            call(633,id,0,0)==-ESRCH && call(634,id,(i64)&ctx,0)==-ESRCH;
        store(foreign,-1); ok &= wait_child(pid,0);
    }
    check(ok,"valid thread in another process returns ESRCH for all three calls");
    external_kill_tests();
    sleeping_lifecycle_tests();
    pending_lifecycle_tests();
}

static void original_case(const char *name)
{
    char line[96]; const char *prefix="M3T2-CASE 1 "; unsigned n=0;
    while (*prefix) line[n++]=*prefix++;
    while (*name && n<sizeof(line)-2) line[n++]=*name++;
    line[n++]='\n'; line[n]=0; out(line);
}
static void original_count(const char *name,int completed)
{
    out(original_sample ? "M3T2-SAMPLE-COUNT 1 " : "M3T2-STRESS 1 ");
    out(name); out(" "); wait_number(completed); out("\n");
}

static int selected(const char *name,const char *value)
{ return slen(name)==slen(value) && same(name,value,slen(name)); }
static void original_marker(const char *cell,const char *phase)
{
    out(original_sample ? "M3T2-SAMPLE 1 original " : "M3T2 1 original "); out(cell); out(" "); out(phase); out("\n");
}
/* Selection changes allocation only. The full default retains every assertion;
 * core explicitly leaves guest fork/exec/debugger acceptance to M3t-3. */
static int original_run(const char *selection,char **argv)
{
    int full=selected(selection,"full"),core=selected(selection,"core");
    int spin=full || core || selected(selection,"spin-read-signal");
    int waits=full || core || selected(selection,"waits") || selected(selection,"wait-entry-race");
    int gc=full || core || selected(selection,"gc");
    int owner=full || core || selected(selection,"owner") || selected(selection,"lifecycle");
    int evf=full || core || selected(selection,"evf-races");
    int lifecycle=full || selected(selection,"lifecycle");
    if (!(spin || waits || gc || owner || evf || lifecycle)) {
        original_marker("selection","fail"); return 1;
    }
    wait_entry_delay=selected(selection,"wait-entry-race");
#define ORIGINAL(cell,body) do { \
    int before=fails; original_case(cell); original_marker(cell,"begin"); body; \
    original_marker(cell,fails==before ? "pass" : "fail"); \
} while (0)
    if (spin) ORIGINAL("spin-read-signal",spin_read_signal_tests());
    if (lifecycle) ORIGINAL("lifecycle",lifecycle_tests(argv));
    if (waits) ORIGINAL("waits",syscall_wait_tests());
    if (gc) ORIGINAL("gc",gc_sequence_tests());
    if (owner) {
        ORIGINAL("owner",owner_exit_tests(lifecycle));
        ORIGINAL("sleeping-owner",sleeping_owner_exit_tests());
    }
    if (evf) ORIGINAL("evf-races",evf_race_tests());
#undef ORIGINAL
    if (core && !original_sample) out("M3T2 full-suite BLOCKED M3t-3 guest fork exec debugger lifecycle\n");
    check(!fails,full ? "thread suspend complete" : "thread suspend selected cases complete");
    return fails;
}
int main(long *ap)
{
    char **argv=(char **)(ap+1); envp=argv+*ap+1;
    if (*ap==2 && selected(argv[1],"exec-done")) {
        out("M3T3 1 fixture original-exec entry\n"); return 0;
    }
    if (*ap==5 && selected(argv[1],"pending")) return pending_child(argv);
    if (*ap>2) { original_marker("selection","fail"); return 1; }
    if (*ap==2 && selected(argv[1],"core")) {
        original_sample=1;
        out("M3T2-OBS 1 sample\n");
        if (original_run("core",argv)) return fails;
        original_sample=0;
        out("M3T2-OBS 1 stress\n");
    }
    return original_run(*ap==2 ? argv[1] : "full",argv);
}
