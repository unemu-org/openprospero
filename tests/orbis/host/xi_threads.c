/* SPDX-License-Identifier: BSD-2-Clause */
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>
#include <errno.h>
#include <limits.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <unistd.h>
#define KASSERT(c, m) assert(c)
#define PWAIT 0
#define PCATCH 1
#define VM_MAXUSER_ADDRESS (1UL << 47)
#define THR_SUSPENDED 1
#define RTP_PRIO_FIFO 10
#define RTP_PRIO_REALTIME 2
#define RTP_PRIO_NORMAL 3
#define RTP_PRIO_MAX 31
#define PRIV_SCHED_SETPOLICY 1
#define MAX(a,b) ((a) > (b) ? (a) : (b))
/* M3 witness reports in the extracted range: probes are inert on the host,
 * and witness images are copied from ordinary host memory. */
#define SDT_PROBE4(...) ((void)0)
static int copyin(const void *src, void *dst, size_t n) { memcpy(dst, src, n); return 0; }
#define FOREACH_THREAD_IN_PROC(p,t) for ((t)=&creator; (t); (t)=(t)==&creator ? &child : (t)==&child ? &internal : NULL)
#define PROC_LOCK(p) do { (void)(p); assert(!proc_owned); assert(!pthread_mutex_lock(&proc_mutex)); proc_owned=true; } while (0)
#define PROC_UNLOCK(p) do { (void)(p); assert(proc_owned); proc_owned=false; assert(!pthread_mutex_unlock(&proc_mutex)); } while (0)
typedef uint64_t syscallarg_t;
static pthread_mutex_t proc_mutex = PTHREAD_MUTEX_INITIALIZER;
static _Thread_local bool proc_owned, sx_owned;
#define MA_OWNED 1
#define PROC_LOCK_ASSERT(p, what) do { (void)(p); (void)(what); assert(proc_owned); } while (0)
struct sx { pthread_mutex_t mutex; pthread_cond_t cond; };
struct sce_xi_sigstate;
struct sce_thread { uint64_t xi_ctx; struct sce_xi_sigstate *signal; };
struct xi_prepared;
struct sce_proc;
struct proc { struct sce_proc *p_emuldata; };
struct thread {
    struct proc *td_proc;
    uint64_t td_tid, td_sigmask, td_rb_list, td_rbp_list, td_rb_inact, pending;
    struct sce_thread guest;
    bool ast;
    bool record;
};
struct rtprio { unsigned short type, prio; };
struct thr_param {
    void (*start_func)(void *);
    void *arg, *stack_base;
    size_t stack_size;
    void *tls_base;
    size_t tls_size;
    long *child_tid, *parent_tid;
    int flags;
};
static bool xi_lifecycle_gate(struct thread *td) { (void)td; return false; }

/* HOST TESTS */
struct sce_proc { struct sce_xi_proc xi; struct sx lock; struct xi_prepared *xi_prepared; };
static struct sce_proc sp = {.lock={PTHREAD_MUTEX_INITIALIZER, PTHREAD_COND_INITIALIZER}};
static struct proc proc = {.p_emuldata=&sp};
static struct thread creator = {.td_proc=&proc,.td_tid=1,.record=true};
static struct thread child = {.td_proc=&proc,.td_tid=2};
static struct thread internal = {.td_proc=&proc,.td_tid=3};
static struct xi_ctx contexts[3] __attribute__((aligned(64)));
/* Lifecycle fields and the M3 report boundary in the extracted source range. */
struct sce_xi_sigstate {
    struct xi_registration reg;
    struct thread *owner;
    uint64_t token;
    uint32_t host_reason;
    bool ready, dispatcher, reserved;
};
static struct xi_registration registrations[3];
static struct sce_xi_sigstate signals[3];
static unsigned reservations, releases, attachments;
static struct xi_start start;
static struct thr_param param;
static struct rtprio prio;
static uint64_t stack[4] __attribute__((aligned(16))), tids[2], state;
static atomic_uint cleanup, wakes, installs, native_exits, teardowns, refused;
static bool asynchronous;
static int fault, privilege, priority_error, sleep_mode, completion_interrupt;
static int hz = 100;
static int sce_xi_thr_adopt(struct thread *, struct rtprio *, struct thr_param *,
    void (*)(struct thread *, void *, uint64_t), void *);
static void sce_xi_thr_cancel(struct thread *);
static void install(struct thread *, void *, uint64_t);
static int sx_sleep(void *, struct sx *, int, const char *, int);
#undef XI_AMD64_BAND_LO
#undef XI_AMD64_BAND_HI
#define XI_AMD64_BAND_LO ((uintptr_t)&contexts[0])
#define XI_AMD64_BAND_HI ((uintptr_t)(&contexts[3]))
static void sx_xlock(struct sx *s) { assert(!sx_owned); assert(!pthread_mutex_lock(&s->mutex)); sx_owned=true; }
static void sx_xunlock(struct sx *s) { assert(sx_owned); sx_owned=false; assert(!pthread_mutex_unlock(&s->mutex)); }
static void wakeup(void *p) { assert(sx_owned); (void)p; assert(!pthread_cond_broadcast(&sp.lock.cond)); }
static bool sce_thread_has_record(struct thread *td) { assert(!proc_owned); return td->record; }
static bool sce_thread_has_record_locked(struct thread *td) { assert(proc_owned); return td->record; }
static uint64_t sce_thread_xi_ctx(struct thread *td) { assert(!proc_owned); return td->guest.xi_ctx; }
static bool sce_xi_translated(struct proc *p) { return p->p_emuldata->xi.translated; }
static int fueword32(const void *p, int32_t *v) {
    assert(!proc_owned); if(fault == 1) return -1; memcpy(v,p,4); return 0;
}
static int fueword64(const void *p, int64_t *v) {
    assert(!proc_owned); if(fault == 2) return -1; memcpy(v,p,8); return 0;
}
static int suword(void *p, long value) {
    assert(!proc_owned);
    if((fault == 3 && (p == &tids[0] || p == &tids[1])) ||
       (fault == 4 && p == &stack[3])) return -1;
    memcpy(p,&value,8); return 0;
}
static int suword32(void *p, int32_t value) {
    assert(!proc_owned); if(fault == 7) return -1; memcpy(p,&value,4); return 0;
}
static int copyout(const void *p, void *to, size_t n) {
    assert(!proc_owned); if(fault == 5) return EFAULT; memcpy(to,p,n); return 0;
}
static int sce_xi_signal_reserve(struct thread *td, uint64_t descriptor,
    uint64_t start_out, struct sce_xi_sigstate **result) {
    assert(!proc_owned && start_out == (uintptr_t)&start);
    *result = NULL;
    unsigned i = td->td_tid - 1;
    if (descriptor != (uintptr_t)&registrations[i]) return EINVAL;
    if (fault == 1) return EFAULT;
    const struct xi_registration *r = &registrations[i];
    if (r->xr_version != XI_VERSION || r->xr_size != sizeof(*r) ||
        r->xr_ctx != (uintptr_t)&contexts[i] ||
        contexts[i].xc_size != sizeof(struct xi_ctx)) return EINVAL;
    assert(r->xr_host_stack_size == XI_HOST_STACK_SIZE &&
        r->xr_slot_size == XI_HOST_SLOT_SIZE);
    assert(!signals[i].reserved);
    signals[i] = (struct sce_xi_sigstate){.reg=*r,.owner=td,.reserved=true};
    reservations++;
    *result = &signals[i]; return 0;
}
static void sce_xi_signal_release_locked(struct sce_xi_sigstate *ss) {
    assert(proc_owned && ss && ss->reserved);
    ss->ready=ss->dispatcher=ss->reserved=false; releases++;
}
static struct sce_xi_sigstate *sce_thread_xi_signal_locked(struct thread *td) {
    assert(proc_owned); return td->record ? td->guest.signal : NULL;
}
static int sce_thread_xi_signal_set_locked(struct thread *td, struct sce_xi_sigstate *ss) {
    assert(proc_owned && sx_owned && td->record && ss->owner == td && ss->reserved);
    assert(td->td_sigmask == ~0UL); /* Attach before guest eligibility. */
    td->guest.signal=ss; td->guest.xi_ctx=ss->reg.xr_ctx; attachments++; return 0;
}
static int priv_check(struct thread *td, int priv) {
    assert(td == &creator && priv == PRIV_SCHED_SETPOLICY); return privilege;
}
static void pri_to_rtp(struct thread *td, struct rtprio *r) {
    assert(proc_owned && td == &creator); r->type=RTP_PRIO_NORMAL; r->prio=0;
}
static int rtp_to_pri(struct rtprio *r, struct thread *td) {
    assert(proc_owned && (td == &child || td == &internal)); (void)r; return priority_error;
}
static int sce_xi_refused(struct thread *td, int error, uint32_t reason) {
    assert(td == &creator && reason == XI_REFUSE_ESCAPE); refused++; return error;
}
static void umtx_thread_exit(struct thread *td) {
    assert(td->td_rb_list && td->td_rbp_list && td->td_rb_inact); cleanup++;
}
static int kern_umtx_wake(struct thread *td, void *p, int n, int priv) {
    assert(td->td_rb_list == 0 && td->td_rbp_list == 0 && td->td_rb_inact == 0);
    assert(p == &state && state == 1 && n == INT_MAX && priv == 0);
    wakes++; return 0;
}
static int sce_thread_slot;
static struct sce_thread *osd_thread_get(struct thread *td, int slot) {
    (void)slot; assert(proc_owned); return td->record ? &td->guest : NULL;
}
/* LAST GUEST PREDICATE */
#define TDA_SIG 1
#define SIGPENDING(td) (((td)->pending & ~(td)->td_sigmask) != 0)
static void ast_sched(struct thread *td, int which) {
    assert(proc_owned && which == TDA_SIG); td->ast=true;
}
/* SIGNOTIFY */
static void sce_thread_exit(struct thread *td) {
    assert(proc_owned);
    if (td->guest.signal) { sce_xi_signal_release_locked(td->guest.signal); td->guest.signal=NULL; }
    td->record=false; td->guest.xi_ctx=0; teardowns++;
}
static int sys_thr_exit(struct thread *td, void *args) {
    (void)td; (void)args; native_exits++; return 0;
}
/* PRODUCTION */
static int adopt_result;
static struct xi_prepared late_waiter;
static void install(struct thread *td, void *arg, uint64_t ctx) {
    assert((td == &child || td == &internal) && arg == &param && sx_owned && !proc_owned);
    assert(!td->record && start.xs_tid == td->td_tid);
    PROC_LOCK(&proc);
    td->record=true; td->guest.xi_ctx=ctx; installs++;
    PROC_UNLOCK(&proc);
}
static int sx_sleep(void *chan, struct sx *lock, int pri, const char *name, int timo) {
    (void)chan; (void)pri; (void)name; (void)timo;
    assert(lock == &sp.lock && sx_owned);
    if (asynchronous) {
        sx_owned=false;
        assert(!pthread_cond_wait(&lock->cond, &lock->mutex));
        sx_owned=true;
        return 0;
    }
    if (chan == &sp.xi_prepared) {
        assert(timo > 0);
        sp.xi_prepared = &late_waiter;
        return 0;
    }
    sx_xunlock(lock);
    if(sleep_mode == 0)
        adopt_result=sce_xi_thr_adopt(&creator, &prio, &param, install, &param);
    else if(sleep_mode == 1)
        sce_xi_thr_cancel(&creator);
    sx_xlock(lock);
    return sleep_mode == 2 || completion_interrupt ? EINTR : 0;
}
static void reset(void) {
    assert(!sp.xi_prepared && !sx_owned && !proc_owned);
    memset(signals,0,sizeof(signals));
    child.guest.signal=internal.guest.signal=creator.guest.signal=NULL;
    internal.record=false; internal.guest.xi_ctx=0; internal.td_sigmask=~0UL;
    child.pending=0; child.ast=false;
    child.record=false; child.guest.xi_ctx=0; child.td_sigmask=~0UL;
    creator.guest.xi_ctx=(uintptr_t)&contexts[0]; creator.record=true; creator.td_sigmask=0x1234;
    memset(contexts,0,sizeof(contexts));
    contexts[0].xc_size=contexts[1].xc_size=contexts[2].xc_size=sizeof(struct xi_ctx);
    for (unsigned i=0;i<3;i++) registrations[i]=(struct xi_registration){
        .xr_version=XI_VERSION,.xr_size=sizeof(struct xi_registration),
        .xr_ctx=(uintptr_t)&contexts[i],.xr_host_stack_size=XI_HOST_STACK_SIZE,
        .xr_slot_size=XI_HOST_SLOT_SIZE};
    contexts[0].xc_aux[0]=child.td_tid;
    sp.xi.registered=sp.xi.translated=true;
    sp.xi.start=(struct xi_start){.xs_size=120,.xs_version=XI_VERSION,.xs_rflags=0x202,
        .xs_mxcsr=0x9fc0,.xs_fpucw=0x37f,.xs_flags=XI_START_RET_IRET|XI_START_PUBLISH_FP};
    param=(struct thr_param){.start_func=(void *)0x400100,.arg=(void *)0x1234,
        .stack_base=stack,.stack_size=sizeof(stack),.tls_base=(void *)0x5678,
        .child_tid=(void *)&tids[0],.parent_tid=(void *)&tids[1]};
    stack[3]=123; tids[0]=tids[1]=0;
    prio=(struct rtprio){RTP_PRIO_NORMAL,99};
    fault=privilege=priority_error=sleep_mode=completion_interrupt=0;
}
static int prepare(void) {
    uint64_t args[]={(uintptr_t)&registrations[1],(uintptr_t)&start,sizeof(start)};
    return xi_thr_prepare(&child,args);
}
static void asynchronous_checks(void);
int main(void) {
    reset(); assert(prepare() == 0 && adopt_result == 0 && installs == 1);
    assert(start.xs_rip == 0x400100 && start.xs_rsp == (uintptr_t)&stack[3]);
    assert(start.xs_rdi == 0x1234 && start.xs_fsbase == 0x5678);
    assert(start.xs_rflags == 0 && start.xs_mxcsr == 0 && start.xs_fpucw == 0);
    assert(stack[3] == 0 && tids[0] == 2 && tids[1] == 2 && child.td_sigmask == 0x1234);
    assert(child.record && child.guest.xi_ctx == (uintptr_t)&contexts[1]);
    assert(child.guest.signal == &signals[1] && signals[1].ready && signals[1].dispatcher);
    assert(reservations == 1 && attachments == 1 && releases == 0);
    for(int f=3;f<=5;f++) {
        reset(); fault=f; assert(prepare() == ECANCELED);
        assert(adopt_result == EFAULT && !child.record);
        assert(!signals[1].reserved && !signals[1].ready && !child.guest.signal);
    }
    reset(); param.tls_base=(void *)VM_MAXUSER_ADDRESS;
    assert(prepare() == ECANCELED && adopt_result == EINVAL && !child.record);
    reset(); param.flags=THR_SUSPENDED;
    assert(prepare() == ECANCELED && adopt_result == EINVAL && refused == 1);
    reset(); prio.type=RTP_PRIO_FIFO; prio.prio=32; privilege=EPERM;
    assert(prepare() == ECANCELED && adopt_result == EPERM);
    reset(); prio.type=RTP_PRIO_FIFO; prio.prio=32;
    assert(prepare() == ECANCELED && adopt_result == EINVAL);
    reset(); prio.type=99; assert(prepare() == ECANCELED && adopt_result == EINVAL);
    reset(); priority_error=EPERM; assert(prepare() == ECANCELED && !child.record);
    reset(); sleep_mode=1; assert(prepare() == ECANCELED && !child.record);
    assert(!signals[1].reserved && !signals[1].ready && !child.guest.signal);
    reset(); sleep_mode=2; assert(prepare() == ECANCELED && !child.record);
    assert(!signals[1].reserved && !signals[1].ready && !child.guest.signal);
    reset(); completion_interrupt=1; assert(prepare() == 0 && child.record);
    reset(); uint64_t args[]={(uintptr_t)&registrations[1],(uintptr_t)&start,120};
    child.record=true; assert(xi_thr_prepare(&child,args) == EINVAL); child.record=false;
    args[0]++; assert(xi_thr_prepare(&child,args) == EINVAL); args[0]--;
    args[2]--; assert(xi_thr_prepare(&child,args) == EINVAL); args[2]++;
    fault=1; assert(xi_thr_prepare(&child,args) == EFAULT); fault=0;
    contexts[1].xc_size--; assert(xi_thr_prepare(&child,args) == EINVAL);
    reset();
    struct sce_xi_sigstate *reserved;
    assert(!sce_xi_signal_reserve(&child,(uintptr_t)&registrations[1],(uintptr_t)&start,&reserved));
    late_waiter=(struct xi_prepared){.td=&child,.ctx=&contexts[1],.signal=&signals[1],.user_start=&start};
    assert(sce_xi_thr_adopt(&creator,NULL,&param,install,&param) == 0);
    assert(late_waiter.done && late_waiter.error == 0 && child.record);
    sp.xi_prepared=NULL;
    reset(); creator.guest.xi_ctx=0; assert(sce_xi_thr_adopt(&creator,NULL,&param,install,&param) == EINVAL);
    sce_xi_thr_cancel(&creator);
    reset(); assert(prepare() == 0);
    creator.td_rb_list=creator.td_rbp_list=creator.td_rb_inact=123;
    uint64_t exit_args[]={(uintptr_t)&state};
    assert(sce_xi_thr_exit(&creator,exit_args) == 0 && cleanup == 1 && wakes == 1);
    assert(!creator.record && contexts[0].xc_ret == XI_RET_THR_EXIT && teardowns == 1);
    child.td_rb_list=child.td_rbp_list=child.td_rb_inact=123;
    assert(sce_xi_thr_exit(&child,exit_args) == 0 && child.record);
    assert(contexts[1].xc_ret == 0 && cleanup == 2 && wakes == 2 && teardowns == 1);
    /* An unadopted internal thread cannot make the last guest non-last. */
    child.record=false; creator.record=true; creator.guest.xi_ctx=(uintptr_t)&contexts[0];
    creator.td_rb_list=creator.td_rbp_list=creator.td_rb_inact=123;
    assert(sce_xi_thr_exit(&creator,exit_args) == 0 && creator.record);
    fault=7; creator.td_rb_list=creator.td_rbp_list=creator.td_rb_inact=123;
    assert(sce_xi_thr_exit(&creator,exit_args) == EFAULT && creator.record);
    sp.xi.translated=false; assert(sce_xi_thr_exit(&creator,exit_args) == 0 && native_exits == 1);
    asynchronous_checks();
    puts("xi threads: prepare adopt cancel robust last and fault paths PASS");
}

/* Single-use barriers work on macOS too (which has no pthread_barrier_t). */
struct barrier {
    pthread_mutex_t mutex;
    pthread_cond_t cond;
    unsigned arrived, count;
};
static void barrier_init(struct barrier *b, unsigned count) {
    assert(!pthread_mutex_init(&b->mutex,NULL));
    assert(!pthread_cond_init(&b->cond,NULL));
    b->arrived=0; b->count=count;
}
static void barrier_wait(struct barrier *b) {
    assert(!pthread_mutex_lock(&b->mutex));
    if (++b->arrived == b->count) assert(!pthread_cond_broadcast(&b->cond));
    while (b->arrived < b->count) assert(!pthread_cond_wait(&b->cond, &b->mutex));
    assert(!pthread_mutex_unlock(&b->mutex));
}
static void barrier_destroy(struct barrier *b) {
    assert(!pthread_cond_destroy(&b->cond));
    assert(!pthread_mutex_destroy(&b->mutex));
}
struct task {
    struct thread *td;
    struct barrier *go, *before, *after;
    unsigned op;
    int result;
    unsigned delivered;
};
enum { PREPARE, CANCEL, EXIT };
static void *worker(void *arg) {
    struct task *t=arg;
    if (t->go) barrier_wait(t->go);
    if (t->before) barrier_wait(t->before);
    if (t->op == PREPARE) {
        uint64_t args[]={(uintptr_t)&registrations[t->td->td_tid-1], (uintptr_t)&start, sizeof(start)};
        t->result=xi_thr_prepare(t->td,args);
        /* AST consumption is doubled: the host has no FreeBSD user-return
         * path. The notifier and adoption code above are production code. */
        PROC_LOCK(&proc);
        if (t->td->ast) {
            t->delivered=!!SIGPENDING(t->td);
            t->td->pending=0; t->td->ast=false;
        }
        PROC_UNLOCK(&proc);
    } else if (t->op == CANCEL) {
        sce_xi_thr_cancel(t->td);
    } else {
        uint64_t args[]={0};
        t->td->td_rb_list=t->td->td_rbp_list=t->td->td_rb_inact=123;
        t->result=sce_xi_thr_exit(t->td,args);
    }
    if (t->after) barrier_wait(t->after);
    return NULL;
}
static pthread_t launch(struct task *t) {
    pthread_t thread;
    assert(!pthread_create(&thread,NULL,worker,t));
    return thread;
}
static void join(pthread_t thread) { assert(!pthread_join(thread,NULL)); }
static void await_prepared(void) {
    sx_xlock(&sp.lock);
    while (!sp.xi_prepared) {
        sx_owned=false;
        assert(!pthread_cond_wait(&sp.lock.cond,&sp.lock.mutex));
        sx_owned=true;
    }
    sx_xunlock(&sp.lock);
}
static void make_child_guest(void) {
    PROC_LOCK(&proc);
    child.record=true; child.guest.xi_ctx=(uintptr_t)&contexts[1];
    PROC_UNLOCK(&proc);
}
static void asynchronous_checks(void) {
    /* A live internal pthread must not keep the last guest alive. The subprocess
     * models libkernel's exit(status) after a last 431 returns zero. Counting
     * process threads would instead take the non-last branch and exit 99. */
    reset(); asynchronous=true;
    pid_t pid=fork(); assert(pid >= 0);
    if (pid == 0) {
        struct task prepared={.td=&internal,.op=PREPARE};
        (void)launch(&prepared); await_prepared();
        assert(!internal.record && sp.xi_prepared->td == &internal);
        uint64_t args[]={0};
        creator.td_rb_list=creator.td_rbp_list=creator.td_rb_inact=123;
        assert(sce_xi_thr_exit(&creator,args) == 0);
        _exit(contexts[0].xc_ret == 0 ? 37 : 99);
    }
    int status; assert(waitpid(pid,&status,0) == pid);
    assert(WIFEXITED(status) && WEXITSTATUS(status) == 37);

    /* A signal pending on the prepared H is blocked by its internal mask.
     * Adoption copies the creator's unblocked mask and production signotify
     * schedules its AST; H consumes exactly one signal after PREPARE returns. */
    reset(); child.pending=1UL << 10;
    struct task signal_child={.td=&child,.op=PREPARE};
    pthread_t signal_host=launch(&signal_child); await_prepared();
    assert(!SIGPENDING(&child) && !(creator.td_sigmask & child.pending));
    assert(sce_xi_thr_adopt(&creator,&prio,&param,install,&param) == 0);
    join(signal_host);
    assert(signal_child.result == 0 && signal_child.delivered == 1 && child.pending == 0);

    /* One barrier releases both guests into the actual production check/drop
     * critical section. Exactly one retains its record and returns as last. */
    for (unsigned iteration=0; iteration<64; iteration++) {
        reset(); make_child_guest();
        struct barrier go; barrier_init(&go,3);
        unsigned old_teardowns=teardowns;
        struct task a={.td=&creator,.go=&go,.op=EXIT}, b={.td=&child,.go=&go,.op=EXIT};
        pthread_t ta=launch(&a), tb=launch(&b);
        barrier_wait(&go); join(ta); join(tb); barrier_destroy(&go);
        assert(a.result == 0 && b.result == 0);
        assert((contexts[0].xc_ret == 0) + (contexts[1].xc_ret == 0) == 1);
        assert((contexts[0].xc_ret == XI_RET_THR_EXIT) +
            (contexts[1].xc_ret == XI_RET_THR_EXIT) == 1);
        assert(creator.record + child.record == 1 && teardowns == old_teardowns+1);
    }
    /* PREPARE -> creator exits before ADOPT: H is still internal, so the
     * creator leaves while the surviving guest cancels H. No guest is added
     * and PREPARE returns ECANCELED with no list node left behind. */
    reset(); make_child_guest();
    struct task prep={.td=&internal,.op=PREPARE};
    pthread_t h=launch(&prep); await_prepared();
    struct task exiting={.td=&creator,.op=EXIT};
    join(launch(&exiting));
    assert(exiting.result == 0 && contexts[0].xc_ret == XI_RET_THR_EXIT);
    contexts[1].xc_aux[0]=internal.td_tid;
    sce_xi_thr_cancel(&child); join(h);
    assert(prep.result == ECANCELED && !internal.record && !sp.xi_prepared);
    assert(!signals[2].reserved && !signals[2].ready && !internal.guest.signal);
    assert(child.record && !creator.record);
    exiting=(struct task){.td=&child,.op=EXIT}; join(launch(&exiting));
    assert(exiting.result == 0 && contexts[1].xc_ret == 0);

    /* Cancel H while the other guest exits: exercise both forced orders and
     * a common-barrier race. H is never a guest; the exiting child is non-last
     * and the cancelling creator remains the sole guest in every ordering. */
    for (unsigned order=0; order<3; order++) {
        reset(); make_child_guest(); contexts[0].xc_aux[0]=internal.td_tid;
        prep=(struct task){.td=&internal,.op=PREPARE}; h=launch(&prep); await_prepared();
        struct barrier go, sequenced; barrier_init(&go,3); barrier_init(&sequenced,2);
        struct task cancel={.td=&creator,.go=&go,.op=CANCEL};
        exiting=(struct task){.td=&child,.go=&go,.op=EXIT};
        if (order == 1) { cancel.after=&sequenced; exiting.before=&sequenced; }
        if (order == 2) { exiting.after=&sequenced; cancel.before=&sequenced; }
        pthread_t a=launch(&cancel), b=launch(&exiting);
        barrier_wait(&go); join(a); join(b); join(h);
        barrier_destroy(&go); barrier_destroy(&sequenced);
        assert(prep.result == ECANCELED && !sp.xi_prepared && !internal.record);
        assert(!signals[2].reserved && !signals[2].ready && !internal.guest.signal);
        assert(exiting.result == 0 && contexts[1].xc_ret == XI_RET_THR_EXIT);
        assert(creator.record && !child.record);
    }
    asynchronous=false;
    puts("xi threads: asynchronous last/internal, simultaneous exits, prepare/exit and cancel/exit PASS");
}
