/* Orbis 549-556. Provisional policy is identified in t2-sema.md.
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
static i64 call(int nr, i64 a, i64 b, i64 c, i64 d)
{
    int f;
    i64 r=sc6(nr,a,b,c,d,0,0,&f);
    return f ? -r : r;
}
static i64 create(const char *name, u32 attr, int init, int max)
{ return call(549,PTR(name),attr,init,max); }
static i64 opened(const char *name) { return call(551,PTR(name),0,0,0); }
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
    wait_result=call(553,id,1,PTR(&timeout.us),0);
    finish();
}
static void interrupted(int sig, void *info, void *context)
{
    const u64 *mc=(const u64 *)((char *)context+0x40);
    (void)sig;(void)info;
    check(mc[7]==4 && (mc[22]&1) && timeout.us>0 && timeout.us<2000000,
          "sema EINTR preserves remaining time");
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
static void local(void)
{
    u32 us;int n=-1;
    check(opened("OpGuestSema")==-3,"sema attr 1 named open returns measured ESRCH");
    check(call(554,id,1,0,0)==-16,"sema empty poll returns EBUSY (provisional)");
    check(!call(555,id,2,0,0) && !call(554,id,2,0,0) && call(554,id,1,0,0)==-16,
          "sema post and poll move the count");
    check(!call(555,id,3,0,0) && call(555,id,1,0,0)==-22 && !call(554,id,3,0,0),
          "sema post above max returns EINVAL (provisional)");
    check(call(554,id,4,0,0)==-22 && call(554,id,0,0,0)==-22 && call(555,id,-1,0,0)==-22,
          "sema need above max, zero need and negative post are EINVAL (provisional)");
    us=10000;
    check(call(553,id,1,PTR(&us),0)==-60 && !us,
          "sema timeout updates microseconds (provisional)");
    us=1000000;
    check(!call(555,id,1,0,0) && !call(553,id,1,PTR(&us),0) && us>0 && us<=1000000,
          "sema wait takes an available count and leaves the budget");
    int f;i64 r=sc6(556,id,2,PTR(&n),0,0,0,&f);
    check(!f && !r && n==0 && !call(554,id,2,0,0) && call(554,id,1,0,0)==-16,
          "sema cancel sets count and reports waiter count (provisional)");
    r=call(555,id,3,0,0);
    r|=sc6(556,id,-1,0,0,0,0,&f);
    check(!f && !r && call(554,id,1,0,0)==-16,
          "sema cancel -1 restores the initial count (provisional)");
    check(!call(550,id,0,0,0) && call(555,id,1,0,0)==-3,
          "sema delete invalidates handle");
    /* libSceHttp2 module start: SceHttp2PrxUnloadable, attr 1 (S24 run 7). */
    i64 h=create("SceHttp2PrxUnloadable",1,0,1);
    check(h>0 && !call(555,h,1,0,0) && !call(553,h,1,0,0) && !call(550,h,0,0,0),
          "sema create post wait delete sequence of libSceHttp2");
    i64 s=create("OpGuestSemaShared",0x101,0,1);
    i64 o=opened("OpGuestSemaShared");
    check(s>0 && o>0 && o!=s && !call(555,o,1,0,0) && !call(554,s,1,0,0),
          "sema attr 0x101 name opens in the creating process (provisional)");
    check(!call(552,o,0,0,0) && call(555,o,1,0,0)==-3 && !call(555,s,1,0,0) &&
          !call(554,s,1,0,0) && (o=opened("OpGuestSemaShared"))>0,
          "sema close of an opened handle keeps the object (provisional)");
    check(!call(550,s,0,0,0) && opened("OpGuestSemaShared")==-3 &&
          call(555,o,1,0,0)==-3 && !call(552,o,0,0,0),
          "sema delete unpublishes the name and stales other handles (provisional)");
    int bad=0;
    for (u32 a=0;a<0x103;a++) {
        if ((a&~0x103U)==0 && (a&3)!=3) continue;
        bad += create("OpGuestSemaBad",a,0,1)!=-22;
    }
    bad += create("OpGuestSemaBad",0x103,0,1)!=-22;
    bad += create("OpGuestSemaBad",0x200,0,1)!=-22;
    bad += create("OpGuestSemaBad",1,2,1)!=-22 || create("OpGuestSemaBad",1,0,0)!=-22 ||
           create("OpGuestSemaBad",1,-1,1)!=-22;
    const u32 good[]={0,1,2,0x100,0x101,0x102};
    for (int i=0;i<6;i++) {
        i64 g=create("OpGuestSemaAttr",good[i],0,0x7fffffff);
        bad += g<=0 || call(550,g,0,0,0)!=0;
    }
    check(!bad,"sema accepts exactly the 11.00 caller attrs (provisional)");
}
int main(u64 *stack)
{
    const char *mode=stack[0]>1 ? (const char *)stack[2] : "local";
    if(is(mode,"peer")) {
        i64 o=opened("OpGuestSemaShared");
        check(opened("OpGuestSema")==-3,"sema second Sony process private open returns ESRCH");
        check(o>0 && !call(555,o,1,0,0) && !call(552,o,0,0,0),
              "sema second Sony process opens and posts a shared semaphore (provisional)");
        return fails;
    }
    id=create("OpGuestSema",1,0,3);
    check(id>0,"sema create returns a signed positive KID");
    if(id<=0)return 80;
    if(is(mode,"local")) {
        local();
        /* Exit/exec teardown must remove these, checked by vmstat in runner. */
        return fails || create("OpGuestSemaLeft",0x101,0,1)<=0 ||
               opened("OpGuestSemaLeft")<=0;
    }
    if(is(mode,"owner")) {
        i64 s=create("OpGuestSemaShared",0x101,0,1);
        if(s<=0)return 81;
        out("SEMA-READY\n");
        if(!input())return 82;
        u32 us=0;
        check(!call(553,s,1,PTR(&us),0) && !call(550,s,0,0,0) && !call(550,id,0,0,0),
              "sema owner sees the peer post and deletes (provisional)");
        return fails;
    }
    if(is(mode,"signal")) {
        struct {u64 handler;int flags;unsigned mask[4];} sa={PTR(interrupted),0x40,{0}};
        int f;sc6(416,30,PTR(&sa),0,0,0,0,&f);if(f)return 83;
    }
    struct thr_param {
        void (*entry)(void *);void *arg,*stack;u64 stack_size;void *tls;u64 tls_size;
        volatile i64 *child_tid,*parent_tid;int flags;void *rtp,*spare[3];
    } param={.entry=worker,.stack=child_stack,.stack_size=sizeof(child_stack),
             .child_tid=&ctid,.parent_tid=&ptid};
    int f; i64 r=sc6(455,PTR(&param),sizeof(param),0,0,0,0,&f);
    if(f || r || ptid<=0)return 84;
    out("SEMA-READY\n");
    /* Runner observes the worker's scesem wchan before releasing the main thread. */
    if(!input())return 85;
    if(is(mode,"cancel")) {
        int n=-1;r=sc6(556,id,0,PTR(&n),0,0,0,&f);
        check(!f && !r && n==1,"sema cancel reports one queued waiter (provisional)");
    } else if(is(mode,"delete")) call(550,id,0,0,0);
    else if(is(mode,"close")) call(552,id,0,0,0);
    else if(is(mode,"signal")) sc6(433,ptid,30,0,0,0,0,&f);
    else call(555,id,1,0,0);
    int joined=join();
    check(joined && timeout.pre==0x11223344 && timeout.post==0x55667788,
          "sema waiter exits with output guards intact");
    if(is(mode,"cancel"))
        check(wait_result==-85,"sema cancel wakes waiter with ECANCELED (provisional)");
    else if(is(mode,"delete") || is(mode,"close"))
        check(wait_result==-13,"sema deleted waiter returns EACCES (provisional)");
    else if(!is(mode,"signal"))
        check(!wait_result && timeout.us>0 && call(554,id,1,0,0)==-16,
              "sema post wakes blocked waiter (provisional)");
    return fails;
}
