/* Orbis 538-546. Provisional policy is identified in m3-evf.md.
 * No libc, fork or Sony library required. Runner starts us inside sony.
 */
#include "sce_test.h"
typedef unsigned int u32;
#define PTR(x) ((i64)(x))
static int fails;
static void check(int ok, const char *name)
{
    out(ok ? "ok   " : "FAIL "); out(name); out("\n");
    if (!ok) fails++;
}
static int is(const char *a, const char *b)
{ while (*a && *a==*b) {a++;b++;} return *a==*b; }
static i64 call(int nr, i64 id, u64 bits, u32 mode, void *result, void *timeout)
{
    int f;
    i64 r=sc6(nr,id,bits,mode,PTR(result),PTR(timeout),0,&f);
    return f ? -r : r;
}
static i64 create(void)
{
    int f;
    i64 r=sc6(538,PTR("OpGuestEvf"),0x21,0,0,0,0,&f);
    return f ? -r : r;
}
static i64 opened(void)
{
    int f;
    i64 r=sc6(540,PTR("OpGuestEvf"),0,0,0,0,0,&f);
    return f ? -r : r;
}
static void pause_ms(unsigned ms)
{
    i64 ts[2]={ms/1000,(ms%1000)*1000000};int f;
    sc6(240,PTR(ts),0,0,0,0,0,&f);
}
static int input(void)
{
    char c;int f;
    return sc6(3,0,PTR(&c),1,0,0,0,&f)==1 && !f;
}
static i64 id;
static struct {u64 pre,bits,post;} result={0x12345678,~0UL,0x87654321};
static struct {u32 pre,us,post;} timeout={0x11223344,2000000,0x55667788};
static volatile i64 done,ctid,ptid;
static i64 wait_result;
static unsigned char child_stack[32768] __attribute__((aligned(16384)));
static void finish(void)
{
    int f;sc6(431,PTR(&done),0,0,0,0,0,&f);
    __builtin_trap();
}
static void worker(void *unused)
{
    (void)unused;
    wait_result=call(542,id,8,2,&result.bits,&timeout.us);
    finish();
}
static void interrupted(int sig, void *info, void *context)
{
    const u64 *mc=(const u64 *)((char *)context+16);
    (void)sig;(void)info;
    check(mc[7]==4 && (mc[22]&1) && timeout.us>0 && timeout.us<2000000 &&
          result.bits==~0UL, "evf EINTR preserves result and remaining time");
    wait_result=-4;finish();
}
static int join(void)
{
    for(int n=0;n<300;n++) {
        int f;i64 r=sc6(433,ptid,0,0,0,0,0,&f);
        if(f && r==3)return done==1;
        pause_ms(10);
    }
    return 0;
}
int main(u64 *stack)
{
    const char *mode=stack[0]>1 ? (const char *)stack[2] : "local";
    if(is(mode,"peer")) {
        check(opened()==-3,"evf second Sony process named open returns measured ESRCH");
        return fails;
    }
    id=create();
    check(id>0,"evf create returns a signed positive KID");
    if(id<=0)return 80;
    if(is(mode,"owner")) {
        out("EVF-READY\n");
        if(!input())return 81;
        check(!call(539,id,0,0,0,0),"evf owner deletes private named object");
        return fails;
    }
    if(is(mode,"local")) {
        u64 bits=~0UL;u32 us=0;int n=-1;
        check(opened()==-3,"evf attr 0x21 named open returns measured ESRCH");
        check(call(543,id,1,1,&bits,0)==-16 && bits==~0UL,"evf empty poll returns EBUSY (provisional)");
        check(!call(544,id,0x800000000000000dUL,0,0,0),"evf set accepts 64 bits");
        check(!call(543,id,5,1,&bits,0) && bits==0x800000000000000dUL &&
              !call(543,id,6,2,&bits,0) && call(543,id,6,1,&bits,0)==-16,
              "evf AND and OR predicates (provisional)");
        check(!call(545,id,5,0,0,0) && !call(543,id,5,1,&bits,0) && bits==5,
              "evf clear uses a keep mask (provisional)");
        check(!call(542,id,1,0x21,&bits,&us) && bits==5 &&
              !call(543,id,4,2,&bits,0) && bits==4,
              "evf wait clears requested bits after snapshot (provisional)");
        check(!call(542,id,4,0x12,&bits,&us) && bits==4 &&
              call(543,id,4,2,&bits,0)==-16,
              "evf wait clear all mode (provisional)");
        bits=~0UL;us=10000;
        check(call(542,id,8,2,&bits,&us)==-60 && !us && bits==~0UL,
              "evf timeout updates microseconds and preserves result (provisional)");
        int f;i64 r=sc6(546,id,8,PTR(&n),0,0,0,&f);
        check(!f && !r && n==0 && !call(543,id,8,2,&bits,0) && bits==8,
              "evf cancel replaces bits and reports waiter count (provisional)");
        check(!call(539,id,0,0,0,0) && call(544,id,1,0,0,0)==-3,
              "evf delete invalidates handle");
        /* libSceNpManager 0x15966 creates SceNpMgrIpcC<pid> with attr 0x121. */
        int sf;i64 shared=sc6(538,PTR("OpGuestEvfShared"),0x121,0,0,0,0,&sf);
        if(sf)shared=-shared;
        check(shared>0 && !call(544,shared,2,0,0,0) && !call(543,shared,2,1,&bits,0) &&
              bits==2 && !call(539,shared,0,0,0,0),
              "evf attr 0x121 creates a usable flag (NpManager)");
        i64 bad=sc6(538,PTR("OpGuestEvfBad"),0x221,0,0,0,0,&sf);
        check(sf && bad==22,"evf attr bit 0x200 rejected with EINVAL (provisional)");
        id=create();
        check(id>0 && !call(541,id,0,0,0,0) && call(539,id,0,0,0,0)==-3,
              "evf close releases private handle (provisional)");
        /* Exit/exec teardown must remove this object, checked by vmstat in runner. */
        return fails || create()<=0;
    }
    if(is(mode,"signal")) {
        struct {u64 handler;int flags;unsigned mask[4];} sa={PTR(interrupted),0x40,{0}};
        int f;sc6(416,30,PTR(&sa),0,0,0,0,&f);if(f)return 82;
    }
    struct thr_param {
        void (*entry)(void *);void *arg,*stack;u64 stack_size;void *tls;u64 tls_size;
        volatile i64 *child_tid,*parent_tid;int flags;void *rtp,*spare[3];
    } param={.entry=worker,.stack=child_stack,.stack_size=sizeof(child_stack),
             .child_tid=&ctid,.parent_tid=&ptid};
    int f; i64 r=sc6(455,PTR(&param),sizeof(param),0,0,0,0,&f);
    if(f || r || ptid<=0)return 83;
    out("EVF-READY\n");
    /* Runner observes the worker's sceevf wchan before releasing the main thread. */
    if(!input())return 84;
    if(is(mode,"cancel")) {
        int n=-1;r=sc6(546,id,16,PTR(&n),0,0,0,&f);
        check(!f && !r && n==1,"evf cancel reports one queued waiter (provisional)");
    } else if(is(mode,"delete")) call(539,id,0,0,0,0);
    else if(is(mode,"close")) call(541,id,0,0,0,0);
    else if(is(mode,"signal")) sc6(433,ptid,30,0,0,0,0,&f);
    else call(544,id,8,0,0,0);
    int joined=join();
    check(joined && result.pre==0x12345678 && result.post==0x87654321 &&
          timeout.pre==0x11223344 && timeout.post==0x55667788,
          "evf waiter exits with output guards intact");
    if(is(mode,"cancel"))
        check(wait_result==-85 && result.bits==~0UL,"evf cancel wakes waiter with ECANCELED (provisional)");
    else if(is(mode,"delete") || is(mode,"close"))
        check(wait_result==-82 && result.bits==~0UL,"evf deleted waiter returns EIDRM (provisional)");
    else if(!is(mode,"signal"))
        check(!wait_result && result.bits==8 && timeout.us>0,"evf set wakes blocked waiter (provisional)");
    return fails;
}
