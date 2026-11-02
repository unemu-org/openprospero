/* Owned two-thread child, measured retail sequence, and an unlisted title
 * negative. The fixture uses the existing listed SysCore test path, like
 * budget.c; it never changes a credential or calls into original SysCore. */
#include "sce_test.h"
#include "memory_expect.h"
#define EBUSY 16
#define ESRCH 3
#define EPERM 1
struct shared { unsigned hb[2], ready; };
struct kev { u64 ident; short filter; unsigned short flags; unsigned fflags; i64 data; u64 udata; };
struct thr_param {
    void (*entry)(void *); void *arg, *stack; u64 stack_size;
    void *tls; u64 tls_size; i64 *ctid, *ptid; int flags; void *rtp, *spare[3];
};
_Static_assert(sizeof(struct thr_param)==104,"thr_param");
static unsigned char thread_stack[65536] __attribute__((aligned(16384)));
static int fails;
static char **helper_env;
static void check(int ok, const char *name) {
    out(ok ? "ok   " : "FAIL "); out(name); out("\n"); if(!ok) fails++;
}
static i64 call(i64 nr, i64 pid) {
    int f; i64 r=sc6(nr,pid,0,0,0,0,0,&f); return f?-r:r;
}
static i64 signal_child(i64 pid,int sig) {
    /* Only this native helper produces signals. The target is our unreaped
     * child, so its PID cannot be reused while the helper operates. */
    int f, status;
    i64 helper=call(2,0);
    if(helper<0) return helper;
    if(helper==0) {
        char target[24], signal[4];
        int i=sizeof target-1, j=sizeof signal-1;
        target[i]=signal[j]=0;
        do { target[--i]='0'+pid%10; pid/=10; } while(pid);
        do { signal[--j]='0'+sig%10; sig/=10; } while(sig);
        char *args[]={"./process_signal_native",target+i,signal+j,0};
        sc6(59,(i64)args[0],(i64)args,(i64)helper_env,0,0,0,&f);
        sys_exit(73);
    }
    i64 waited=sc6(7,helper,(i64)&status,0,0,0,0,&f);
    return !f && waited==helper && status==0 ? 0 : -1;
}
static void tick(void) { const i64 ts[2]={0,10000000}; call(240,(i64)ts); }
static unsigned count(struct shared *s,int i) { return __atomic_load_n(&s->hb[i],__ATOMIC_RELAXED); }
static void worker(void *arg) {
    struct shared *s=arg;
    __atomic_store_n(&s->ready,1,__ATOMIC_RELEASE);
    for(;;) { __atomic_fetch_add(&s->hb[1],1,__ATOMIC_RELAXED); tick(); }
}
static void child(struct shared *s) {
    struct thr_param p={.entry=worker,.arg=s,.stack=thread_stack,.stack_size=sizeof thread_stack};
    int f;
    sc6(455,(i64)&p,sizeof p,0,0,0,0,&f);
    if(f) sys_exit(72);
    for(;;) { __atomic_fetch_add(&s->hb[0],1,__ATOMIC_RELAXED); tick(); }
}
static int progresses(struct shared *s) {
    unsigned a=count(s,0),b=count(s,1);
    for(int i=0;i<100;i++) {
        tick(); if(count(s,0)!=a && count(s,1)!=b) return 1;
    }
    return 0;
}
static int frozen(struct shared *s) {
    unsigned a=count(s,0),b=count(s,1);
    for(int i=0;i<15;i++) tick();
    return a==count(s,0) && b==count(s,1);
}
static int no_events(i64 q) {
    struct kev e[4]; const i64 zero[2]={0,0}; int f;
    i64 n=sc6(363,q,0,0,(i64)e,4,(i64)zero,&f);
    return !f && n==0;
}
int main(long *ap) {
    int f, status=0, events=1;
    i64 me=call(20,0);
    /* Unlisted fixture invocation: ASSUMED gate, not a retail negative. */
    char **argv=(char **)(ap+1);
    helper_env=argv+*ap+1;
    int system=!(*ap>1 && argv[1][0]=='t');
    check(memory_profile_matches(system), "process suspend memory profile matches invocation mode");
    if(!system) {
        check(call(614,me)==-EPERM && call(561,me)==-EPERM &&
              call(651,me)==-EPERM && call(562,me)==-EPERM,
              "system-only process control denies the title profile ASSUMED");
        return fails;
    }
    check(call(610,me)==2, "system process fixture has ptype two");
    check(call(614,2147483647)==-ESRCH && call(561,2147483647)==-ESRCH &&
          call(651,2147483647)==-ESRCH && call(562,2147483647)==-ESRCH,
          "process lifecycle bad positive pid returns ESRCH MEASURED");
    struct shared *s=(struct shared *)sc6(477,0,0x4000,3,0x1001,-1,0,&f);
    if(f) return 71;
    s->hb[0]=s->hb[1]=s->ready=0;
    i64 pid=call(2,0);
    if(pid<0) return 72;
    if(pid==0) child(s);
    for(int i=0;i<100 && !__atomic_load_n(&s->ready,__ATOMIC_ACQUIRE);i++) tick();
    check(__atomic_load_n(&s->ready,__ATOMIC_ACQUIRE) && progresses(s),
          "two target threads both advance before suspension");
    i64 q=call(362,0);
    struct kev e={(u64)pid,-5,0x21,0x80000000U,0,0};
    i64 r=sc6(363,q,(i64)&e,1,0,0,0,&f);
    check(q>=0 && !f && r==0, "target NOTE_EXIT watcher is registered");
    check(call(562,pid)==-EBUSY && progresses(s),
          "562 running target returns EBUSY MEASURED"); events &= no_events(q);
    check(call(651,pid)==0 && call(651,pid)==0 && progresses(s),
          "651 preparation is repeatable in running and suspended states"); events &= no_events(q);
    check(call(562,pid)==-EBUSY && call(614,pid)==0 && call(614,pid)==0 && progresses(s),
          "614 preparation is repeatable and leaves the target running"); events &= no_events(q);
    int stopped=call(561,pid)==0 && frozen(s);
    check(stopped && call(561,pid)==-EBUSY && frozen(s),
          "561 freezes both target threads and duplicate suspend returns EBUSY"); events &= no_events(q);
    check(call(651,pid)==0 && call(651,pid)==0 && frozen(s),
          "651 keeps both suspended target threads frozen MEASURED"); events &= no_events(q);
    check(call(562,pid)==0 && progresses(s) && call(562,pid)==-EBUSY && progresses(s),
          "562 continues both target threads and running resume returns EBUSY"); events &= no_events(q);
    check(events && no_events(q), "lifecycle emits no NOTE_EXIT event MEASURED");
    /* Independent native stop remains effective when Sony resume has no
     * ownership. Overlap/error policy below is deliberately ASSUMED. */
    int native=signal_child(pid,17)==0;
    i64 waited=0;
    for(int i=0;i<100 && !waited;i++) {
        waited=sc6(7,pid,(i64)&status,3,0,0,0,&f); if(!waited) tick();
    }
    native &= waited==pid && !f && (status&255)==127 && frozen(s);
    native &= call(562,pid)==-EBUSY && call(561,pid)==-EBUSY && frozen(s);
    native &= signal_child(pid,19)==0 && progresses(s);
    check(native, "Sony control does not consume a pre-existing SIGSTOP ASSUMED");
    /* Native CONT can override a signal stop; reconcile ownership so an
     * unmatched Sony resume cannot continue a later ordinary signal stop. */
    check(call(561,pid)==0 && frozen(s) && signal_child(pid,19)==0 &&
          progresses(s) && call(562,pid)==-EBUSY,
          "native SIGCONT reconciliation returns running EBUSY ASSUMED");
    check(call(561,pid)==0 && frozen(s) && signal_child(pid,9)==0,
          "SIGKILL remains effective for a suspended target");
    waited=sc6(7,pid,(i64)&status,0,0,0,0,&f);
    check(waited==pid && !f && (status&127)==9 && call(614,pid)==-ESRCH &&
          call(561,pid)==-ESRCH && call(651,pid)==-ESRCH && call(562,pid)==-ESRCH,
          "target exit retires lifecycle state without a stale pid handle");
    struct kev exit_event;
    const i64 timeout[2]={1,0};
    r=sc6(363,q,0,0,(i64)&exit_event,1,(i64)timeout,&f);
    check(!f && r==1 && exit_event.ident==(u64)pid &&
          exit_event.filter==-5 && (exit_event.fflags&0x80000000U),
          "real target exit still delivers SysCore NOTE_EXIT");
    call(6,q);
    sc6(73,(i64)s,0x4000,0,0,0,0,&f);
    check(!f, "lifecycle fixture releases shared heartbeat backing");
    return fails;
}
