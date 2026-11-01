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
static i64 named_create(const char *name, u32 attr, u64 bits)
{
    int f;
    i64 r=sc6(538,PTR(name),attr,bits,0,0,0,&f);
    return f ? -r : r;
}
static i64 create(void) { return named_create("OpGuestEvf",0x21,0); }
static i64 named_open(const char *name)
{
    int f;
    i64 r=sc6(540,PTR(name),0,0,0,0,0,&f);
    return f ? -r : r;
}
static i64 opened(void) { return named_open("OpGuestEvf"); }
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
    const u64 *mc=(const u64 *)((char *)context+0x40);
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
static void named_local(void)
{
    u64 bits=~0UL;
    i64 c=named_create("OpNamedLocal",0x120,5);
    i64 a=named_open("OpNamedLocal"), b=named_open("OpNamedLocal");
    check(c>0 && a>0 && b>0 && a!=b && a!=c && b!=c,
          "evf each open returns a distinct handle");
    check(call(541,c,0,0,0,0)==-1 && call(539,a,0,0,0,0)==-1,
          "evf creator close and opener delete return measured EPERM");
    check(named_create("OpNamedLocal",0x120,0)==-1,
          "evf duplicate create returns measured EPERM");
    check(!call(544,a,8,0,0,0) && !call(543,c,1,2,&bits,0) && bits==13,
          "evf opener and creator share bits");
    check(!call(541,a,0,0,0,0) && call(544,a,1,0,0,0)==-3 &&
          !call(543,b,1,2,&bits,0) && bits==13,
          "evf opener close releases only its handle");
    check(!call(539,c,0,0,0,0) && named_open("OpNamedLocal")==-3 &&
          call(544,b,1,0,0,0)==-3 && !call(541,b,0,0,0,0),
          "evf creator delete unpublishes and stales openers (assumed stale close)");
    int bad=0;
    const u32 attrs[]={0,1,2,0x10,0x20,0x21,0x100,0x120,0x121};
    for(u32 i=0;i<sizeof(attrs)/sizeof(attrs[0]);i++) {
        c=named_create("OpAttr",attrs[i],0);a=named_open("OpAttr");
        bad += c<=0 || ((attrs[i]&0x100) ? a<=0 : a!=-3);
        if(a>0)bad += call(541,a,0,0,0,0)!=0;
        if(c>0)bad += call(539,c,0,0,0,0)!=0;
    }
    check(!bad,"evf measured attributes publish only with 0x100");
    const u32 invalid[]={3,0x30,0x200,0x400,0x1000};bad=0;
    for(u32 i=0;i<sizeof(invalid)/sizeof(invalid[0]);i++)
        bad += named_create("OpBadAttr",invalid[i],0)!=-22;
    check(!bad,"evf measured invalid create attributes return EINVAL");
    char name[65];bad=0;
    for(int n=1;n<=64;n++) {
        for(int i=0;i<n;i++)name[i]='x';
        name[n]=0;c=named_create(name,0x120,0);a=named_open(name);
        if(n<=31) {
            bad += c<=0 || a<=0;
            if(a>0)bad += call(541,a,0,0,0,0)!=0;
            if(c>0)bad += call(539,c,0,0,0,0)!=0;
        } else bad += c!=-63 || a!=-63;
    }
    check(!bad,"evf measured 31 byte name limit without truncation");
    c=named_create("",0x21,0);
    check(c>0 && named_open("")==-3 && call(541,c,0,0,0,0)==-1 &&
          !call(539,c,0,0,0,0),
          "evf private empty name creates and empty open returns measured ESRCH");
    const u32 pairs[][2]={{0x21,0x21},{0x21,0x121},{0x121,0x21}};bad=0;
    for(u32 i=0;i<sizeof(pairs)/sizeof(pairs[0]);i++) {
        c=named_create("OpMixed",pairs[i][0],1);
        a=named_create("OpMixed",pairs[i][1],2);
        b=named_open("OpMixed");
        bad += c<=0 || a<=0 || c==a;
        if(i==0)bad += b!=-3;
        else {
            u64 shared_bits=(pairs[i][0]&0x100) ? 1 : 2;
            bad += b<=0 || call(543,b,shared_bits,2,&bits,0)!=0 || bits!=shared_bits;
            if(b>0)bad += call(541,b,0,0,0,0)!=0;
        }
        if(c>0)bad += call(541,c,0,0,0,0)!=-1 || call(539,c,0,0,0,0)!=0;
        if(a>0)bad += call(541,a,0,0,0,0)!=-1 || call(539,a,0,0,0,0)!=0;
    }
    check(!bad,"evf measured private names never collide with private or shared flags");
    c=named_open("SceBootStatusFlags");
    check(c>0 && call(543,c,~0UL,2,&bits,0)==-16 && bits==0,
          "evf kernel boot flag exists with zero bits");
    bits=~0UL;
    check(call(543,c,0,2,&bits,0)==-22 && bits==~0UL,
          "evf zero mask poll returns measured EINVAL");
    check(call(539,c,0,0,0,0)==-1,"evf boot flag delete returns EPERM (assumed)");
    check(!call(544,c,2,0,0,0) && !call(543,c,2,1,&bits,0) && bits==2 &&
          !call(545,c,0,0,0,0) && !call(541,c,0,0,0,0) &&
          (a=named_open("SceBootStatusFlags"))>0 &&
          call(543,a,~0UL,2,&bits,0)==-16 && !call(541,a,0,0,0,0),
          "evf boot flag open set close sequence preserves domain object");
}

int main(u64 *stack)
{
    const char *mode=stack[0]>1 ? (const char *)stack[2] : "local";
    if(is(mode,"peer")) {
        u64 bits=0;
        i64 a=named_open("OpGuestEvfShared"),b=named_open("OpGuestEvfShared");
        check(a>0 && b>0 && a!=b,"evf second Sony process opens distinct shared handles");
        check(!call(543,a,1,2,&bits,0) && bits==5 && !call(544,a,8,0,0,0),
              "evf peer reads creator bits and sets shared bits");
        check(call(539,b,0,0,0,0)==-1,"evf peer delete returns measured EPERM");
        check(!call(541,a,0,0,0,0) && call(544,a,1,0,0,0)==-3 &&
              !call(543,b,1,2,&bits,0) && bits==13 && !call(541,b,0,0,0,0),
              "evf peer close preserves other handles and shared object");
        i64 exit_handle=named_open("OpGuestEvfShared");
        check(exit_handle>0 && exit_handle!=a && exit_handle!=b,
              "evf peer leaves a distinct opener for exit cleanup");
        return fails;
    }
    id=is(mode,"owner") ? named_create("OpGuestEvfShared",0x120,5) :
       is(mode,"close") ? named_create("OpGuestEvf",0x121,0) : create();
    i64 creator=id;
    check(id>0,"evf create returns a signed positive KID");
    if(id<=0)return 80;
    if(is(mode,"owner")) {
        out("EVF-READY\n");
        if(!input())return 81;
        u64 bits=0;
        check(!call(543,id,1,2,&bits,0) && bits==13,
              "evf owner observes peer bits after peer exit");
        check(call(541,id,0,0,0,0)==-1 && !call(539,id,0,0,0,0) &&
              named_open("OpGuestEvfShared")==-3,
              "evf owner deletes shared named object");
        return fails;
    }
    if(is(mode,"local")) {
        u64 bits=~0UL;u32 us=0;int n=-1;
        check(opened()==-3,"evf attr 0x21 named open returns measured ESRCH");
        check(call(543,id,1,1,&bits,0)==-16 && bits==0,
              "evf failed poll writes measured current bits");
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
        check(!call(544,id,0x15,0,0,0) &&
              call(542,id,0x100,2,&bits,&us)==-60 && !us && bits==0x15,
              "evf timeout writes measured current bits and zero remaining time");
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
        named_local();
        /* Exit/exec teardown must remove this object, checked by vmstat in runner. */
        return fails || create()<=0;
    }
    if(is(mode,"signal")) {
        struct {u64 handler;int flags;unsigned mask[4];} sa={PTR(interrupted),0x40,{0}};
        int f;sc6(416,30,PTR(&sa),0,0,0,0,&f);if(f)return 82;
    }
    if(is(mode,"close")) {
        id=opened();
        if(id<=0)return 85;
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
    if(is(mode,"close"))call(539,creator,0,0,0,0);
    return fails;
}
