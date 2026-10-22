/* op-mol.21: own raw ABI tests, no Sony code or libc. Native twin runs 454
 * through FreeBSD's own syscall table. Each blocking case is bounded by the
 * runner's process timeout; handshakes observe kernel-written waiter state. */
#include "sce_test.h"
#define EFAULT 14
#define EBUSY 16
#define EPERM 1
#define ETIMEDOUT 60
#define EOPNOTSUPP 45
struct ts { i64 sec, nsec; };
struct mutex { unsigned owner, flags, ceiling[2], spare[4]; };
struct cond { unsigned waiters, flags, clock, spare; };
struct rw { unsigned state, flags, readers, writers, spare[4]; };
struct sem { unsigned waiters, count, flags; };
struct param {
    void (*entry)(void *); void *arg, *stack; u64 stack_size; void *tls; u64 tls_size;
    volatile i64 *ctid, *ptid; int flags; void *rtp, *spare[3];
};
static int failures;
static struct mutex m;
static struct cond cv;
static struct rw rw;
static struct sem sem;
static unsigned char stack[65536] __attribute__((aligned(16384)));
static volatile i64 child_tid, parent_tid, done;
static int mode, entered, result;
static struct ts zero;
static unsigned me;
static i64 call(int nr, i64 a, i64 b, i64 c, i64 d, i64 e) {
    int f; i64 r=sc6(nr,a,b,c,d,e,nr==454?0x1010001:0,&f); return f ? -r : r;
}
static i64 um(void *obj, int op, u64 val, void *a, void *b) {
    return call(454,(i64)obj,op,(i64)val,(i64)a,(i64)b);
}
static void check(int ok, const char *name) {
    out(ok ? "ok   " : "FAIL "); out(name); out("\n"); if(!ok) failures=1;
}
static void yield(void) { (void)call(331,0,0,0,0,0); }
static void pause_ms(void) { struct ts t={0,1000000}; (void)call(240,(i64)&t,0,0,0,0); }
static unsigned self(void) {
    i64 tid=0; if(call(432,(i64)&tid,0,0,0,0)!=0) return 0; return (unsigned)tid;
}
static int lock(struct mutex *p) { return um(p,5,0,0,0)==0; }
static int unlock(struct mutex *p) { return um(p,6,0,0,0)==0; }
static void worker(void *unused) {
    (void)unused;
    unsigned tid=self(); int ok=0;
    __atomic_store_n(&entered,1,__ATOMIC_RELEASE);
    if(mode==17 || mode==18) {
        ok=um(&m,17,0,0,0)==0;
        unsigned expected=mode==18?__atomic_load_n(&m.owner,__ATOMIC_ACQUIRE):0;
        ok &= (expected&~0x80000000U)==0;
        ok &= __atomic_compare_exchange_n(&m.owner,&expected,tid|expected,0,__ATOMIC_ACQUIRE,__ATOMIC_RELAXED);
        if(ok) ok=unlock(&m);
    } else if(mode==8) {
        ok=lock(&m);
        if(ok) ok=um(&cv,8,0,&m,0)==0;
        /* CV_WAIT releases, but does not reacquire the associated mutex. */
        if(ok) ok=lock(&m) && unlock(&m);
    } else if(mode==12) {
        ok=um(&rw,12,0,0,0)==0;
        if(ok) ok=um(&rw,14,0,0,0)==0;
    } else if(mode==19) {
        ok=um(&sem,19,0,0,0)==0 && __atomic_load_n(&sem.count,__ATOMIC_ACQUIRE)==1;
    }
    __atomic_store_n(&result,ok,__ATOMIC_RELEASE);
    (void)call(431,(i64)&done,0,0,0,0);
    /* Returning is a failure and keeps the TID live for the parent's oracle. */
    for(;;) yield();
}
static int spawn(int which) {
    mode=which; entered=result=0; done=child_tid=parent_tid=0;
    struct param p={.entry=worker,.stack=stack,.stack_size=sizeof(stack),
                    .ctid=&child_tid,.ptid=&parent_tid};
    return call(455,(i64)&p,sizeof(p),0,0,0)==0 && parent_tid>0;
}
static int join(void) {
    for(int i=0;i<3000;i++) {
        i64 r=call(433,parent_tid,0,0,0,0);
        if(r==-3) return done==1 && result==1;
        if(r!=0) return 0;
        pause_ms();
    }
    return 0;
}
static int wait_field(unsigned *field, unsigned mask) {
    for(int i=0;i<3000;i++) {
        if(__atomic_load_n(field,__ATOMIC_ACQUIRE)&mask)
            return __atomic_load_n(&entered,__ATOMIC_ACQUIRE) && !done;
        if(done) return 0;
        pause_ms();
    }
    return 0;
}
static int wake_mutex(void) {
#ifdef NATIVE
    return um(&m,22,m.flags,0,0)==0;
#else
    return um(&m,23,m.flags,0,0)==0;
#endif
}
static int contention(void) {
    m=(struct mutex){.owner=me};
    if(!spawn(17)) return 0;
    int blocked=wait_field(&m.owner,0x80000000U);
    __atomic_store_n(&m.owner,0,__ATOMIC_RELEASE);
    int woke=wake_mutex();
    return join() && blocked && woke;
}
static int legacy_wake_waiter(void) {
    m=(struct mutex){.owner=me};
#ifndef NATIVE
    m.flags=0x100; /* READ: the library selects Sony 18 in this mode. */
#endif
    if(!spawn(18)) return 0;
    int blocked=wait_field(&m.owner,0x80000000U);
    /* Match the library's deprecated normal-mutex release preparation. */
    __atomic_store_n(&m.owner,0x80000000U,__ATOMIC_RELEASE);
    int woke=um(&m,18,0,0,0)==0;
    return join() && blocked && woke;
}
static int legacy_wake_empty(void) {
    int ok=1;
#ifndef NATIVE
    m=(struct mutex){0};
    ok=um(&m,18,0,0,0)==0 && m.owner==0;
    /* The syscall return itself is the regression oracle (op-ddb.1). */
#endif
    /* Native 18 must only see this contested case; never unowned (op-ddb.1). */
    m=(struct mutex){.owner=0x80000000U};
    ok &= um(&m,18,0,0,0)==0 && (m.owner&~0x80000000U)==0;
    m=(struct mutex){.owner=me|0x80000000U};
    ok &= um(&m,18,0,0,0)==0 && m.owner==(me|0x80000000U);
    /* Native retains its legacy hint clearing; WAKE2 may leave it set. */
    m=(struct mutex){0};
    return ok;
}
static int cond_wait(int signal) {
    m=(struct mutex){0}; cv=(struct cond){0};
    if(!spawn(8)) return 0;
    int blocked=wait_field(&cv.waiters,1);
    int held=lock(&m);
    int zero_count=1;
#ifndef NATIVE
    if(signal==22) zero_count=um(&cv,22,0,0,0)==0 && cv.waiters==1;
#endif
    int signalled=um(&cv,signal,signal==22?1:0,0,0)==0 && zero_count;
    int released=held && unlock(&m);
    return join() && blocked && held && signalled && released;
}
#ifndef NATIVE
#define CV_THREADS 4
static unsigned char cv_stacks[CV_THREADS][65536] __attribute__((aligned(16384)));
static volatile i64 cv_ctids[CV_THREADS], cv_ptids[CV_THREADS], cv_done[CV_THREADS];
static unsigned cv_ready, cv_woke, cv_errors;
static void counted_worker(void *arg) {
    unsigned slot=(unsigned)(u64)arg;
    int ok=lock(&m);
    if(ok) {
        __atomic_add_fetch(&cv_ready,1,__ATOMIC_RELEASE);
        ok=um(&cv,8,0,&m,0)==0;
        /* Record the raw CV return before reacquiring: the parent keeps m
         * locked while checking precisely how many native waits returned. */
        if(ok) __atomic_add_fetch(&cv_woke,1,__ATOMIC_RELEASE);
        if(ok) ok=lock(&m) && unlock(&m);
    }
    if(!ok) __atomic_add_fetch(&cv_errors,1,__ATOMIC_RELEASE);
    (void)call(431,(i64)&cv_done[slot],0,0,0,0);
    for(;;) yield();
}
static int counted_waiters(unsigned count, unsigned waiters) {
    m=(struct mutex){0}; cv=(struct cond){0}; cv_ready=cv_woke=cv_errors=0;
    for(unsigned i=0;i<waiters;i++) {
        cv_ctids[i]=cv_ptids[i]=cv_done[i]=0;
        struct param p={.entry=counted_worker,.arg=(void *)(u64)i,
            .stack=cv_stacks[i],.stack_size=sizeof(cv_stacks[i]),
            .ctid=&cv_ctids[i],.ptid=&cv_ptids[i]};
        if(call(455,(i64)&p,sizeof(p),0,0,0)!=0 || cv_ptids[i]<=0) return 0;
    }
    for(int i=0;i<3000 && __atomic_load_n(&cv_ready,__ATOMIC_ACQUIRE)!=waiters;i++) pause_ms();
    /* Last waiter increments ready while holding m. Acquiring m after ready
     * reaches waiters proves the last CV_WAIT released it and enqueued. */
    if(__atomic_load_n(&cv_ready,__ATOMIC_ACQUIRE)!=waiters || !lock(&m)) return 0;
    unsigned expected=count<waiters?count:waiters;
    int ok=um(&cv,22,count,0,0)==0;
    for(int i=0;i<3000 && __atomic_load_n(&cv_woke,__ATOMIC_ACQUIRE)<expected;i++) pause_ms();
    for(int i=0;i<20;i++) pause_ms();
    ok &= __atomic_load_n(&cv_woke,__ATOMIC_ACQUIRE)==expected;
    ok &= __atomic_load_n(&cv.waiters,__ATOMIC_ACQUIRE)==(expected<waiters);
    /* Drain the remainder even if the count assertion failed. */
    ok &= um(&cv,10,0,0,0)==0;
    ok &= unlock(&m);
    for(unsigned slot=0;slot<waiters;slot++) {
        int exited=0;
        for(int i=0;i<3000;i++) {
            if(call(433,cv_ptids[slot],0,0,0,0)==-3) { exited=cv_done[slot]==1; break; }
            pause_ms();
        }
        ok &= exited;
    }
    return ok && cv_woke==waiters && cv_errors==0;
}
#endif
/* All previous workers and fork children have joined before this guard starts;
 * the remaining checks must complete in seconds, independently of the runner. */
static void timeout_watchdog(void *unused) {
    (void)unused;
    struct ts limit={5,0};
    (void)call(240,(i64)&limit,0,0,0,0);
    out("FAIL umtx final checks exceeded five seconds\n");
    sys_exit(1);
}
static int start_timeout_watchdog(void) {
    child_tid=parent_tid=0;
    struct param p={.entry=timeout_watchdog,.stack=stack,.stack_size=sizeof(stack),
                    .ctid=&child_tid,.ptid=&parent_tid};
    return call(455,(i64)&p,sizeof(p),0,0,0)==0 && parent_tid>0;
}
static int future_timeout(void) {
    struct ts deadline, after;
    cv=(struct cond){.clock=4}; m=(struct mutex){0};
    if(!lock(&m)) return 0;
    if(call(232,4,(i64)&deadline,0,0,0)!=0) return 0;
    deadline.nsec+=50000000;
    if(deadline.nsec>=1000000000) { deadline.sec++; deadline.nsec-=1000000000; }
    i64 answer=um(&cv,8,6,&m,&deadline);
    if(call(232,4,(i64)&after,0,0,0)!=0) return 0;
    return answer==-ETIMEDOUT && m.owner==0 &&
        (after.sec>deadline.sec || (after.sec==deadline.sec && after.nsec>=deadline.nsec));
}
static int rw_wait(void) {
    rw=(struct rw){0};
    if(um(&rw,13,0,0,0)!=0 || !spawn(12)) return 0;
    int blocked=wait_field(&rw.readers,~0U);
    int released=um(&rw,14,0,0,0)==0;
    return join() && blocked && released;
}
static int sem_wait(void) {
    sem=(struct sem){0};
    if(!spawn(19)) return 0;
    int blocked=wait_field(&sem.waiters,1);
    __atomic_store_n(&sem.count,1,__ATOMIC_RELEASE);
    int woke=um(&sem,20,0,0,0)==0;
    return join() && blocked && woke;
}
struct shared_wait { u64 word; unsigned entered, finished; i64 answer; };
static struct shared_wait *shared;
extern i64 fork_child(i64, i64, void *, int (*)(void *), void *);
static int process_waiter(void *arg) {
    int private=arg!=0;
    struct ts t={0,100000000};
    __atomic_store_n(&shared->entered,1,__ATOMIC_RELEASE);
    shared->answer=um(&shared->word,private?15:11,1,0,private?&t:0);
    __atomic_store_n(&shared->finished,1,__ATOMIC_RELEASE);
    return 0;
}
static int process_sharing(int private) {
    /* A shared anonymous mapping across a copying fork; native pipe/file
     * tricks cannot accidentally make PRIVATE keys share a process identity. */
    i64 addr=call(477,0,16384,3,0x1001,-1);
    if(addr<0) return 0;
    shared=(struct shared_wait *)addr; shared->word=1;
    i64 pid=fork_child(2,0,stack+sizeof(stack),process_waiter,(void *)(u64)private);
    if(pid<=0) return 0;
    for(int i=0;i<3000 && !__atomic_load_n(&shared->finished,__ATOMIC_ACQUIRE);i++) {
        (void)um(&shared->word,private?16:3,1,0,0);
        pause_ms();
    }
    int ok=shared->entered && shared->finished && shared->answer==(private?-ETIMEDOUT:0);
    int status=-1;
    ok &= call(7,pid,(i64)&status,0,0,0)==pid && status==0;
    (void)call(73,addr,16384,0,0,0);
    return ok;
}
int main(void) {
    me=self(); int ok=me!=0;
    u64 word=1; void *words[2]={&word,&word};
    m=(struct mutex){0}; cv=(struct cond){0}; rw=(struct rw){0}; sem=(struct sem){.count=1};
    ok &= um(&word,2,0,0,0)==0 && um(&word,3,1,0,0)==0;
    ok &= um(&m,4,0,0,0)==0 && m.owner==me && unlock(&m);
    ok &= lock(&m) && m.owner==me && unlock(&m);
    ok &= um(&cv,9,0,0,0)==0 && um(&cv,10,0,0,0)==0;
    ok &= um(&word,11,0,0,0)==0;
    ok &= um(&rw,12,0,0,0)==0 && um(&rw,14,0,0,0)==0;
    ok &= um(&rw,13,0,0,0)==0 && um(&rw,14,0,0,0)==0;
    ok &= um(&word,15,0,0,0)==0 && um(&word,16,1,0,0)==0;
    ok &= um(&m,17,0,0,0)==0;
    ok &= legacy_wake_empty();
    ok &= um(&sem,19,0,0,0)==0 && um(&sem,20,0,0,0)==0;
    ok &= um(words,21,2,0,0)==0;
#ifdef NATIVE
    struct { unsigned count, flags; } sem2={1,0};
    ok &= um(&m,22,0,0,0)==0 && um(&sem2,23,0,0,0)==0;
    check(ok,"native umtx uncontended operations preserve FreeBSD numbering");
#else
    ok &= um(&cv,22,0,0,0)==0 && um(&m,23,0,0,0)==0;
    check(ok,"Orbis umtx uncontended selectors 2-6 and 9-23");
#endif
    check(contention(),"umtx operation 17 blocks a real thread until mutex release");
    check(legacy_wake_waiter(),"umtx operation 18 wakes a contested mutex waiter");
#ifndef NATIVE
    check(legacy_wake_empty(),"Orbis operation 18 returns on unowned and contested mutexes without waiters");
#endif
    check(cond_wait(9),"umtx condition wait releases mutex and signal wakes waiter");
#ifndef NATIVE
    check(cond_wait(22),"Orbis counted condition signal wakes a queued waiter");
    check(counted_waiters(2,4),"Orbis counted CV wakes exactly two of four waiters");
    check(counted_waiters(7,3),"Orbis counted CV stops after all three waiters drain");
#endif
    check(rw_wait(),"umtx rwlock writer release wakes blocked reader");
    check(sem_wait(),"umtx legacy semaphore waits for count then wakes");
    check(process_sharing(0),"umtx shared word wakes across processes");
    check(process_sharing(1),"umtx private word does not wake across processes");
    word=1;
    ok=um(&word,2,1,0,&zero)==-ETIMEDOUT && um(&word,11,1,0,&zero)==-ETIMEDOUT &&
       um(&word,15,1,(void *)16,&zero)==-ETIMEDOUT;
    m=(struct mutex){.owner=me};
    ok &= um(&m,17,0,0,&zero)==-ETIMEDOUT;
    cv=(struct cond){0}; m=(struct mutex){0};
    ok &= lock(&m) && um(&cv,8,0,&m,&zero)==-ETIMEDOUT && m.owner==0;
    rw=(struct rw){.state=0x80000000U};
    ok &= um(&rw,12,0,0,&zero)==-ETIMEDOUT;
    sem=(struct sem){0}; ok &= um(&sem,19,0,0,&zero)==-ETIMEDOUT;
    check(ok,"umtx legacy timespec expires word mutex cv rwlock and semaphore waits");
    int guarded=start_timeout_watchdog();
    check(guarded,"umtx final-check watchdog starts");
    if(!guarded) return 1;
    /* Positive expired absolute time; exclude the zero case (op-ddb.1). */
    struct ts past={0,1}, now;
    cv=(struct cond){.clock=4}; m=(struct mutex){0};
    check(call(232,4,(i64)&now,0,0,0)==0 &&
          (now.sec>0 || now.nsec>past.nsec) &&
          lock(&m) && um(&cv,8,6,&m,&past)==-ETIMEDOUT && m.owner==0,
          "umtx absolute condition timeout uses the object clock");
    check(future_timeout(),"umtx future absolute CV deadline expires after the deadline");
    struct ts bad={0,1000000000};
    ok=um(0,4,0,0,0)==-EFAULT && um(&word,2,1,0,&bad)==-EINVAL;
    m=(struct mutex){.owner=me+1}; ok &= um(&m,6,0,0,0)==-EPERM;
    m=(struct mutex){.owner=me}; ok &= um(&m,4,0,0,0)==-EBUSY;
    check(ok,"umtx rejects bad pointers timeouts owners and busy trylock");
#ifndef NATIVE
    m=(struct mutex){.flags=8,.ceiling={256,~0U}};
    unsigned old=0x12345678;
    ok=um(&m,5,0,0,0)==-EOPNOTSUPP && m.owner==0;
    ok &= um(&m,7,272,&old,0)==-EOPNOTSUPP && old==0x12345678 && m.ceiling[0]==256;
    cv=(struct cond){0}; m.owner=me;
    ok &= um(&cv,8,0,&m,&zero)==-EOPNOTSUPP && m.owner==me;
    check(ok,"Orbis PP lock ceiling and CV mutex are refused without changing state");
    m=(struct mutex){.flags=0x780};
    ok=lock(&m) && unlock(&m) && m.flags==0x780;
    m.flags=0x10; ok &= um(&m,4,0,0,0)==-EOPNOTSUPP;
    m.flags=0x800; ok &= um(&m,4,0,0,0)==-EINVAL;
    ok &= um(&word,2,1,(void *)24,&zero)==-EINVAL;
    cv.clock=18; m=(struct mutex){0};
    ok &= lock(&m) && um(&cv,8,6,&m,&zero)==-EINVAL && m.owner==me && unlock(&m);
    for(int op=0;op<=100;op++) if(op<2 || op>23)
        ok &= um(0,op,0,0,0)==-ENOSYS;
    ok &= um(0,0x40000002,0,0,0)==-ENOSYS && um(0,(int)0x80000002U,0,0,0)==-ENOSYS;
    check(ok,"Orbis rejects native-only selectors flags and extended timeout ABI");
    check(!failures,"Orbis umtx operation family");
#else
    m=(struct mutex){.flags=8,.owner=0x80000000U,.ceiling={31,~0U}};
    unsigned old=0;
    check(um(&m,7,30,&old,0)==0 && old==31 && m.ceiling[0]==30,
          "native umtx keeps native ceiling domain");
    struct { struct ts timeout; unsigned flags, clock; } extended={{0,0},0,0};
    i64 minimum=-1;
    word=1; m=(struct mutex){.flags=16};
    check(um(&word,2,1,(void *)24,&extended)==-ETIMEDOUT &&
          um(0,27,0,&minimum,0)==0 && minimum>=0 &&
          um(&m,4,0,0,0)==0 && unlock(&m) && um(0,40,0,0,0)==-EINVAL,
          "native umtx retains extended timeouts robust flags and native-only selectors");
    check(!failures,"native umtx operation family");
#endif
    return failures;
}
