/* C46 retail seq 1–87, two independent Orbis images, own endpoints only.
 * Public variant uses original ClientImpl/SessionImpl methods and runtime.
 * No assertion of scheduler-exact microseconds or unmeasured queue behavior.
 */
#include "ipmi_test.h"
#define QSENT 0xa5a5a5a5a5a5a5a5UL
#define WSENT ((int)0xa5a5a5a5U)
#define GUARD 0x725149504d493436UL
struct quad { u64 pre, value, post; };
struct word { unsigned pre, value, post; };
struct window { u64 pre[2];unsigned char data[1280];u64 post[2]; };
struct observation { i64 rax;int carry,result,public_result;u64 bits,actual;unsigned remaining;int good; };
struct command { unsigned seq,k,index,op,mode,pub,size,budget,delay,sequence;u64 mask; };
struct api {
    void (*client_ctor)(void *),(*session_ctor)(void *);
    void (*client_dtor)(void *),(*session_dtor)(void *);
    int (*poll)(void *,unsigned,u64,unsigned,u64 *);
    int (*wait)(void *,unsigned,u64,unsigned,u64 *,unsigned *);
    int (*set)(void *,unsigned,u64);
    int (*get)(void *,unsigned,void *,u64 *,u64,unsigned *);
    int (*try_get)(void *,unsigned,void *,u64 *,u64);
    int (*send)(void *,unsigned,const void *,u64,unsigned *);
    int (*try_send)(void *,unsigned,const void *,u64);
};
static struct api api;
static int public_mode,handle=-1,kids[2];
static unsigned char objects[2][256] __attribute__((aligned(32)));
static const char *const name="SceOpC46Guest";
static void record(unsigned seq,int good)
{
    char text[48]="ipmi c46 seq ";unsigned off=13;
    if(seq>=10)text[off++]='0'+seq/10;
    text[off++]='0'+seq%10;text[off]=0;
    check(good,text);
}
static void require(int good)
{
    if(!good){out("FAIL ipmi c46 prerequisite\n");sys_exit(90);}
}
static void transfer(int fd,void *p,u64 n,int write)
{
    unsigned char *b=p;int f;
    while(n) {
        i64 got=sc6(write?4:3,fd,PTR(b),n,0,0,0,&f);
        require(!f && got>0 && (u64)got<=n);b+=got;n-=got;
    }
}
static void init_window(struct window *w)
{
    w->pre[0]=w->pre[1]=w->post[0]=w->post[1]=GUARD;
    fill(w->data,0xa5,sizeof(w->data));
}
static int window_ok(struct window *w,unsigned used)
{
    if(w->pre[0]!=GUARD || w->pre[1]!=GUARD || w->post[0]!=GUARD || w->post[1]!=GUARD)return 0;
    for(unsigned i=used;i<sizeof(w->data);i++)if(w->data[i]!=0xa5)return 0;
    return 1;
}
static struct observation raw(unsigned op,int kid,void *a,u64 n)
{
    struct { unsigned pre;int value;unsigned post; } r={0x12345678,WSENT,0x87654321};
    struct observation o={0};
    o.rax=sc6(622,op,kid,PTR(&r.value),PTR(a),n,COOKIE,&o.carry);o.result=r.value;
    o.good=r.pre==0x12345678 && r.post==0x87654321;
    return o;
}
static int status(struct observation o,int error,int pub)
{
    if(!o.good)return 0;
    if(pub && public_mode) {
        unsigned expected=error ? 0x80020000U+(unsigned)(error==35?60:error) : 0;
        return (unsigned)o.public_result==expected;
    }
    return error ? o.carry==1 && o.rax==error && o.result==WSENT :
        !o.carry && !o.rax && !o.result;
}
static int created(struct observation o)
{ return o.good && !o.carry && !o.rax && o.result>0; }
static void *symbol(const char *s)
{
    void *p=0;int f;sc6(591,handle,PTR(s),PTR(&p),0,0,0,&f);require(!f && p);return p;
}
static void load_api(void)
{
    int f;sc6(594,PTR("/system/common/lib/libSceIpmi.sprx"),0,PTR(&handle),0,0,0,&f);require(!f);
    api.client_ctor=symbol("_ZN4IPMI4impl10ClientImplC1Ev");
    api.client_dtor=symbol("_ZN4IPMI4impl10ClientImplD1Ev");
    api.session_ctor=symbol("_ZN4IPMI4impl11SessionImplC1Ev");
    api.session_dtor=symbol("_ZN4IPMI4impl11SessionImplD1Ev");
    api.poll=symbol("_ZN4IPMI4impl10ClientImpl13pollEventFlagEjmjPm");
    api.wait=symbol("_ZN4IPMI4impl10ClientImpl13waitEventFlagEjmjPmPj");
    api.set=symbol("_ZN4IPMI4impl11SessionImpl12setEventFlagEjm");
    api.get=symbol("_ZN4IPMI4impl10ClientImpl6getMsgEjPvPmmPj");
    api.try_get=symbol("_ZN4IPMI4impl10ClientImpl9tryGetMsgEjPvPmm");
    api.send=symbol("_ZN4IPMI4impl11SessionImpl7sendMsgEjPKvmPj");
    api.try_send=symbol("_ZN4IPMI4impl11SessionImpl10trySendMsgEjPKvm");
}
static int *public_errno(void)
{
#ifdef IPMI_PUBLIC_ENTRY
    extern int *__error(void);
    return __error();
#else
    require(!public_mode);return 0;
#endif
}
static void payload(unsigned char *p,unsigned size,unsigned seq)
{
    for(unsigned i=0;i<size;i++)p[i]=(unsigned char)(size>=4 && i<4?seq>>(8*i):seq+17*i);
}
static struct observation flags(unsigned op,unsigned k,unsigned index,u64 mask,unsigned mode,int pub,unsigned budget)
{
    struct quad bits={GUARD,QSENT,GUARD};
    struct word timeout={0x12345678,budget,0x87654321};
    u64 a[5]={index,mask,mode,PTR(&bits.value),PTR(&timeout.value)};
    struct observation o={.good=1};
    if(pub && public_mode) {
        int *error=public_errno();*error=0x5a5a;
        if(op==0x493)o.public_result=api.set(objects[k],index,mask);
        else if(op==0x491)o.public_result=api.poll(objects[k],index,mask,mode,&bits.value);
        else o.public_result=api.wait(objects[k],index,mask,mode,&bits.value,&timeout.value);
        o.good &= *error==(o.public_result?(op==0x491?16:35):0x5a5a);
    } else o=raw(op,kids[k],a,op==0x493?16:op==0x491?32:40);
    o.good &= bits.pre==GUARD && bits.post==GUARD && timeout.pre==0x12345678 && timeout.post==0x87654321;
    o.bits=bits.value;o.remaining=timeout.value;return o;
}
static struct observation message(unsigned op,unsigned k,unsigned index,unsigned size,unsigned seq,int pub,unsigned budget,int expect_match)
{
    struct window w;init_window(&w);
    struct quad actual={GUARD,QSENT,GUARD};struct word timeout={0x12345678,budget,0x87654321};
    int send=op==0x253 || op==0x254;
    if(send)payload(w.data,size,seq);
    u64 a[5]={index,PTR(w.data),send?size:PTR(&actual.value),send?PTR(&timeout.value):size,PTR(&timeout.value)};
    struct observation o={.good=1};
    if(pub && public_mode) {
        int *error=public_errno();*error=0x5a5a;
        if(op==0x253)o.public_result=api.send(objects[k],index,w.data,size,&timeout.value);
        else if(op==0x254)o.public_result=api.try_send(objects[k],index,w.data,size);
        else o.public_result=api.try_get(objects[k],index,w.data,&actual.value,size);
        o.good &= *error==0x5a5a; /* every measured public queue call succeeds */
    } else o=raw(op,kids[k],a,op==0x254?24:32);
    o.good &= actual.pre==GUARD && actual.post==GUARD && timeout.pre==0x12345678 && timeout.post==0x87654321 && window_ok(&w,size);
    if(expect_match) {
        unsigned char want[128];require(size<=sizeof(want));payload(want,size,seq);
        o.good &= actual.value==size && equal(w.data,want,size);
    }
    o.actual=actual.value;o.remaining=timeout.value;return o;
}
static struct observation request(struct command c)
{
    struct observation o;transfer(3,&c,sizeof(c),1);transfer(4,&o,sizeof(o),0);return o;
}
static void set(unsigned seq,unsigned k,unsigned index,u64 mask,int pub)
{
    struct command c={.seq=seq,.k=k,.index=index,.mask=mask,.op=0x493,.pub=(unsigned)pub};
    struct observation o=request(c);require(status(o,0,pub));
}
static void poll(unsigned seq,unsigned k,unsigned index,u64 mask,unsigned mode,int pub,int error,u64 want)
{
    struct observation o=flags(0x491,k,index,mask,mode,pub,0);
    record(seq,status(o,error,pub) && o.bits==want && o.remaining==0);
}
static void wait_flag(unsigned seq,unsigned k,unsigned index,u64 mask,unsigned mode,int pub,unsigned budget,int error,u64 want)
{
    struct observation o=flags(0x490,k,index,mask,mode,pub,budget);
    /* Retail timeout returns 0..500 us, not a scheduler-exact constant. */
    record(seq,status(o,error,pub) && o.bits==want && o.remaining<=budget &&
        (error?o.remaining<=1000:o.remaining>0 && o.remaining<budget));
}
static void send_msg(unsigned seq,unsigned op,unsigned size,unsigned payload_seq,int pub,unsigned budget)
{
    struct command c={.seq=seq,.op=op,.size=size,.sequence=payload_seq,.pub=(unsigned)pub,.budget=budget};
    struct observation o=request(c);require(status(o,0,pub) && o.actual==QSENT && o.remaining==budget);
}
static void recv_msg(unsigned seq,unsigned k,unsigned index,unsigned size,unsigned payload_seq,int pub,int error)
{
    struct observation o=message(0x252,k,index,size,payload_seq,pub,0,error==0);
    record(seq,status(o,error,pub) && o.remaining==0 && o.actual==(error?QSENT:size));
}
static int server(void)
{
    unsigned char identity[256];struct sce_ipmi_server_config cfg={.size=56,.input_size=1024,.output_size=1024,.flags={0,1,0}};
    struct sce_ipmi_create a={PTR(identity),PTR(name),PTR(&cfg)};
    struct observation o=raw(0,-1,&a,24);record(1,created(o));require(created(o));int server=o.result;
    out("IPMI-C46-READY\n");
    for(unsigned k=0;k<2;k++) {
        struct window data,control;init_window(&data);init_window(&control);
        struct sce_ipmi_receive rx={PTR(data.data),1280,PTR(control.data),0};o=raw(0x201,server,&rx,32);
        struct sce_ipmi_control ctl;__builtin_memcpy(&ctl,control.data,sizeof(ctl));
        record(k?8:3,status(o,0,0) && ctl.kind==1 && ctl.size==0x154 && window_ok(&data,0x154) && window_ok(&control,24));
        require(status(o,0,0) && ctl.kind==1);
        if(public_mode)api.session_ctor(objects[k]);
        struct sce_ipmi_session_config sc={16,0};struct sce_ipmi_session sa={PTR(objects[k]),PTR(&sc)};
        o=raw(4,-1,&sa,16);record(k?9:4,created(o));require(created(o));kids[k]=o.result;put32(objects[k]+8,(unsigned)kids[k]);
        int zero=0;o=raw(0x212,ctl.kid,&zero,4);record(k?10:5,status(o,0,0));require(status(o,0,0));
    }
    for(;;) {
        struct command c;transfer(3,&c,sizeof(c),0);
        if(c.op==0)break;
        require(c.k<2);
        if(c.delay)pause_ms(c.delay);
        if(c.op==0x493)o=flags(c.op,c.k,c.index,c.mask,0,c.pub,0);
        else o=message(c.op,c.k,c.index,c.size,c.sequence,c.pub,c.budget,0);
        if(c.op==0x493 && !c.mask) {
            check(status(o,78,0) && o.bits==QSENT && !o.remaining,
                "ipmi c46 zero set preserves canaries");
            transfer(4,&o,sizeof(o),1);continue;
        }
        if(c.seq)record(c.seq,status(o,0,c.pub) && o.actual==(c.op==0x493?0:QSENT) &&
            o.remaining==c.budget && (c.op!=0x493 || o.bits==QSENT));
        transfer(4,&o,sizeof(o),1);
    }
    int ok=1;
    for(unsigned k=0;k<2;k++) {
        ok &= simple(5,kids[k])==ENOENT;put32(objects[k]+8,(unsigned)-1);
        if(public_mode)api.session_dtor(objects[k]);
    }
    ok &= !simple(1,server);check(ok,"ipmi c46 server teardown");return fails;
}
struct worker {
    unsigned k;struct observation o;volatile i64 done;unsigned char stack[65536] __attribute__((aligned(16384)));
};
static struct worker workers[2];
static void worker(void *arg)
{
    struct worker *w=arg;w->o=flags(0x490,w->k,0,8,0x21,0,200000);
    int f;sc6(431,PTR(&w->done),0,0,0,0,0,&f);__builtin_trap();
}
static void start_worker(struct worker *w)
{
    struct thr_param { void (*entry)(void *);void *arg,*stack;u64 size;void *tls;u64 tls_size;i64 *ctid,*ptid;int flags;void *rtp,*spare[3]; };
    struct thr_param p={.entry=worker,.arg=w,.stack=w->stack,.size=sizeof(w->stack)};
    int f;sc6(455,PTR(&p),sizeof(p),0,0,0,0,&f);require(!f);
}
static void flag_matrix(void)
{
    const unsigned modes[]={1,2,0x21,0x22};
    for(unsigned i=0;i<4;i++) {
        unsigned seq=12+6*i;int pub=i&1;
        poll(seq,0,i,3,modes[i],pub,16,0);set(seq+1,0,i,3,pub);
        poll(seq+2,0,i,1,modes[i],pub,0,3);
        poll(seq+3,0,i,1,modes[i],pub,i<2?0:16,i<2?3:2);
        poll(seq+4,0,i,2,1,0,0,i<2?3:2);poll(seq+5,1,i,3,2,0,16,0);
    }
    for(unsigned i=0;i<4;i++) {
        unsigned seq=36+3*i,k=i==1?1:0,index=i<2?4:i+3;int pub=i&1;
        set(seq,k,index,1,0);poll(seq+1,k,index,3,modes[i],pub,i&1?0:16,1);
        poll(seq+2,k,index,3,modes[i],pub,i==1?0:16,i==3?0:1);
    }
    poll(48,1,5,8,2,0,16,0);
    wait_flag(49,1,5,0x100,0x21,0,100000,35,0);wait_flag(50,1,6,0x100,0x22,1,100000,35,0);
    set(51,1,1,0x200,1);wait_flag(52,1,1,0x200,0x21,0,200000,0,0x200);poll(53,1,1,0x200,1,0,16,0);
    for(unsigned n=0;n<2;n++) {
        struct command c={.seq=54+3*n,.k=1,.index=5+n,.mask=0x100,.op=0x493,.delay=20};
        transfer(3,&c,sizeof(c),1);
        wait_flag(55+3*n,1,5+n,0x100,n?0x22:0x21,!n,200000,0,0x100);
        struct observation o;transfer(4,&o,sizeof(o),0);require(status(o,0,0));
        poll(56+3*n,1,5+n,0x100,1,0,16,0);
    }
    /* Delayed competition: thread creation plus 20 ms does not establish
     * simultaneous kernel wait enrollment or a waiter ordering policy. */
    for(unsigned n=0;n<2;n++){workers[n].k=1;start_worker(&workers[n]);}
    struct command c={.seq=60,.k=1,.index=0,.mask=8,.op=0x493,.delay=20};
    struct observation o=request(c);require(status(o,0,0));
    for(unsigned i=0;i<1000 && (!__atomic_load_n(&workers[0].done,__ATOMIC_ACQUIRE) || !__atomic_load_n(&workers[1].done,__ATOMIC_ACQUIRE));i++)pause_ms(1);
    require(workers[0].done && workers[1].done);
    unsigned winner=status(workers[0].o,0,0)?0:1,loser=1-winner;
    record(61,status(workers[winner].o,0,0) && workers[winner].o.bits==8 && workers[winner].o.remaining>0 && workers[winner].o.remaining<200000);
    record(62,status(workers[loser].o,35,0) && workers[loser].o.bits==0 && workers[loser].o.remaining<=1000);
}
static void zero_masks(void)
{
    /* DESIGN rejection, separate from the 87 measured observations. */
    set(0,1,0,0x400,0);
    const unsigned modes[]={1,2,0x21,0x22};
    for(unsigned op=0x490;op<=0x491;op++)for(unsigned i=0;i<4;i++) {
        struct observation o=flags(op,1,0,0,modes[i],0,200000);
        check(status(o,78,0) && o.bits==QSENT && o.remaining==200000,
            "ipmi c46 zero wait poll preserves canaries");
    }
    struct command c={.k=1,.op=0x493};struct observation o=request(c);
    require(status(o,78,0) && o.bits==QSENT);
    o=flags(0x491,1,0,0x400,0x21,0,0);
    check(status(o,0,0) && o.bits==0x400,"ipmi c46 zero masks preserve state");
}
static int client(void)
{
    for(unsigned k=0;k<2;k++) {
        struct sce_ipmi_client_config cfg={.size=336,.sync_count=1,.sync_input=256,.sync_output=256,.queues=2,.queue_size={16384,16384},.parameter=7};
        if(public_mode)api.client_ctor(objects[k]);
        struct sce_ipmi_create a={PTR(objects[k]),PTR(name),PTR(&cfg)};
        struct observation o=raw(2,-1,&a,24);record(k?7:2,created(o));require(created(o));kids[k]=o.result;put32(objects[k]+8,(unsigned)kids[k]);
        struct word hs={0x12345678,(unsigned)WSENT,0x87654321},timeout={0x12345678,500000,0x87654321};
        struct sce_ipmi_connect co={0,0,PTR(&hs.value),PTR(&timeout.value)};o=raw(0x400,kids[k],&co,32);
        record(k?11:6,status(o,0,0) && !hs.value && hs.pre==0x12345678 && hs.post==0x87654321 && timeout.pre==0x12345678 && timeout.post==0x87654321 && timeout.value>0 && timeout.value<500000);
        require(status(o,0,0));
    }
    flag_matrix();zero_masks();
    recv_msg(63,0,0,8,0,0,35);
    const unsigned sizes[]={8,20,32,48,1,15,16,17};
    for(unsigned n=0;n<8;n++)send_msg(64+n,n>=6?0x253:0x254,sizes[n],n+1,n&1,n>=6?100000:0);
    recv_msg(72,0,1,48,0,0,35);recv_msg(73,1,0,48,0,0,35);
    for(unsigned n=0;n<8;n++)recv_msg(74+n,0,0,sizes[n],n+1,!(n&1),0);
    send_msg(82,0x254,17,0x60,0,0);recv_msg(83,0,0,16,0x60,0,89);recv_msg(84,0,0,17,0x60,0,0);
    struct observation o=message(0x252,0,0,128,0,0,0,0);
    record(85,status(o,35,0) && o.actual==QSENT);record(86,status(o,35,0) && o.actual==QSENT); /* duplicate report, no second syscall */
    send_msg(87,0x254,17,0x61,0,0);
    /* End at the recorded boundary; close while the final record is queued. */
    int ok=1;
    for(unsigned k=0;k<2;k++) {
        ok &= !simple(3,kids[k]);put32(objects[k]+8,(unsigned)-1);
        if(public_mode)api.client_dtor(objects[k]);
    }
    check(ok,"ipmi c46 client teardown");struct command done={0};transfer(3,&done,sizeof(done),1);return fails;
}
static int entry(u64 *stack)
{
#ifdef IPMI_PUBLIC_ENTRY
    extern int getpid(void);require(getpid()>0);
#endif
    require(stack[0]>=2);public_mode=stack[0]>2 && is((const char *)stack[3],"public");
    if(public_mode)load_api();int rc=is((const char *)stack[2],"server")?server():client();
    if(public_mode){int f;sc6(595,handle,0,0,0,0,0,&f);if(f)rc=93;}
    return rc;
}
#ifdef IPMI_PUBLIC_ENTRY
int main(int argc,char **argv)
{
    u64 stack[4]={(u64)argc,0,0,0};for(int i=0;i<argc && i<3;i++)stack[i+1]=PTR(argv[i]);return entry(stack);
}
#else
int main(u64 *stack) { return entry(stack); }
#endif
