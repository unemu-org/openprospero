/* Real no-draw runtime probe; enabled only by tests/vhost/run_nodraw.py. */
#include "freebsd_test.h"
#include "dmem_select.h"
typedef unsigned int uint32_t;
typedef u64 uint64_t;
#include <compat/orbis/dev/gc/graphics.h>
static i64 gc, kq;
static volatile u64 *labels;
static uint32_t *commands;
static struct orbis_gc_ib ib;
static unsigned char child_stack[65536] __attribute__((aligned(16384)));
static volatile int unmap_start;
extern i64 fork_child(i64,i64,void *,int (*)(void *),void *);
struct kev {u64 ident;short filter;unsigned short flags;uint32_t fflags;i64 data;u64 udata;};
struct ts {i64 sec,nsec;};
static i64 wait_event(struct kev *event, i64 ns) {
    struct ts t={ns/1000000000,ns%1000000000};
    return C(363,kq,0,0,event,1,&t);
}
static int register_event(u64 ident) {
    struct kev k={ident,-14,0x21,0,0,0xfeedbeef1234UL};
    return success(C(363,kq,&k,1,0,0,0));
}
static int submit(unsigned interrupt) {
    commands[8]=(uint32_t)(((u64)labels+8)>>32)|(4U<<29)|(interrupt<<24);
    struct orbis_gc_submit request={3,1,(u64)&ib};
    return success(S(54,gc,ORBIS_GC_SUBMIT,&request));
}
static int submit_unchanged(void) {
    struct orbis_gc_submit request={3,1,(u64)&ib};
    return success(S(54,gc,ORBIS_GC_SUBMIT,&request));
}
static int setup(void) {
    gc=S(5,"/dev/gc",2,0);kq=S(362,0,0,0);
    i64 va=C(477,0x200000000UL,0x8000,0x33,0x1012,-1,0);
    if(!success(va)||va!=0x200000000UL||gc<0||kq<0) return 0;
    commands=(void *)va;labels=(void *)(va+0x4000);
    labels[0]=0;labels[1]=0;
    uint32_t w[]={0xc0033700,0x500,(uint32_t)(u64)labels,(uint32_t)((u64)labels>>32),0x12345678,
        0xc0044700,0x514,(uint32_t)((u64)labels+8),(uint32_t)(((u64)labels+8)>>32)|(4U<<29)|(2U<<24),0,0};
    for(unsigned i=0;i<11;i++) commands[i]=w[i];
    ib=(struct orbis_gc_ib){0xc0023f00,(uint32_t)va,(uint32_t)((u64)va>>32),11};
    return register_event(0x40)&&register_event(0x41)&&register_event(0x84);
}
static int visible_event_id(u64 ident) {
    struct kev e={0};i64 n=wait_event(&e,1000000000);
    return success(n)&&n==1&&e.filter==-14&&e.ident==ident&&e.udata==0xfeedbeef1234UL&&
        e.fflags==0&&(e.data&0xffff)==(i64)ident&&(e.data>>16)>0&&labels[0]==0x12345678&&labels[1]!=0;
}
static int visible_event(void) { return visible_event_id(0x41); }
static int isolated(void *unused) {
    (void)unused;
    struct orbis_gc_submit request={3,1,(u64)&ib};
    if(!error(S(54,gc,ORBIS_GC_SUBMIT,&request),1)) return 1;
    close_fd(gc);gc=S(5,"/dev/gc",2,0);kq=S(362,0,0,0);
    /* Do not touch the inherited GPU pages: export must break private COW
     * itself and must never write the parent's physical label allocation. */
    if(gc<0||kq<0||!register_event(0x41)||
       !success(S(74,commands,0x4000,0x13))||!submit_unchanged()||!visible_event()) return 2;
    /* GPU-R/CPU-W must materialize COW before caching the first export.
     * Only write the IB after that first submit, then reuse its MAP. */
    commands[4]=0x87654321;
    struct kev event={0};
    if(!submit_unchanged()||wait_event(&event,1000000000)!=1||failed||
       event.ident!=0x41||labels[0]!=0x87654321) return 3;
    commands[4]=0x12345678;
    if(!submit_unchanged()||!visible_event()) return 4;
    return 0;
}
static int do_exec(void *unused) {
    (void)unused;
    close_fd(gc);gc=S(5,"/dev/gc",2,0);kq=S(362,0,0,0);
    if(gc<0||!register_event(0x41)||!submit_unchanged()||!visible_event()) return 1;
    /* fd number is passed explicitly: the new image must reject its old
     * cdevpriv/aspace, then acquire a fresh runtime context. */
    char number[12];unsigned n=0;u64 v=gc;
    do{number[n++]=(char)('0'+v%10);v/=10;}while(v);
    for(unsigned i=0;i<n/2;i++){char c=number[i];number[i]=number[n-1-i];number[n-1-i]=c;}number[n]=0;
    char *args[]={"gc_exec",number,0},*env[]={0};
    S(59,"/root/orbis/gc_exec",args,env);return 2;
}
static int child_ok(int (*fn)(void *)) {
    i64 pid=fork_child(2,0,child_stack+sizeof(child_stack),fn,0);int status=-1;
    return pid>0&&C(7,pid,&status,0,0,0,0)==pid&&!failed&&status==0;
}
/* RFMEM sibling sharing the racing image's address space: its own stack and
 * errno flag, never the shared `failed` the racing submit is reading. */
static unsigned char unmap_stack[65536] __attribute__((aligned(16384)));
static int unmap_live(void *unused) {
    int f=0;(void)unused;
    while(!unmap_start) __asm__ volatile("pause");
    i64 r=sc6(73,(i64)labels,0x4000,0,0,0,0,&f);
    return f||r!=0;
}
/* Runs in a copying-fork child: a fresh image and context with private copies
 * of the mappings. Under early return the losing serialization ends in an
 * asynchronous address fault, which poisons only this disposable image. */
static int concurrent_unmap(void *unused) {
    (void)unused;
    struct kev event={0},exception={0,-20,0x21,0,0,0};int status=-1;
    close_fd(gc);gc=S(5,"/dev/gc",2,0);kq=S(362,0,0,0);
    if(gc<0||kq<0||!register_event(0x41)||!success(C(363,kq,&exception,1,0,0,0))) return 1;
    unmap_start=0;
    i64 pid=fork_child(251,0x34,unmap_stack+sizeof(unmap_stack),unmap_live,0);
    if(pid<=0) return 2;
    unmap_start=1;
    struct orbis_gc_submit request={3,1,(u64)&ib};
    i64 result=S(54,gc,ORBIS_GC_SUBMIT,&request);
    int accepted=!failed&&result==0;
    int refused=failed&&(result==14||result==13);
    if(C(7,pid,&status,0,0,0,0)!=pid||failed||status!=0) return 3;
    if(!accepted&&!refused) return 4;
    /* Acceptance is admission, not completion (ADR-019 early return). Three
     * serializations are valid: (a) revoke first and admission refuses;
     * (b) admission first: the revoke drained it, so its EOP was delivered
     * before munmap returned (already pending now); (c) admission waited for
     * the revoke and its plan has no label MAP: the backend refuses the write
     * as unmapped, the EOP is suppressed and the image gets the provisional
     * GPU exception (-20), now or later. Classify before any replacement. */
    i64 n=wait_event(&event,0);
    int drained=0,faulted=0;
    if(failed||n<0||n>1||(refused&&n!=0)) return 5;
    if(n==1) {
        drained=event.filter==-14&&event.ident==0x41&&event.udata==0xfeedbeef1234UL;
        faulted=event.filter==-20&&event.ident==0;
        if(!drained&&!faulted) return 6;
    }
    /* The label page is gone. Put a replacement at the same VA before a
     * pending (c) executes, so its late GPU write would land in it. Never
     * touch the unmapped label itself. */
    i64 replacement=C(477,(u64)labels,0x4000,0x33,0x1012,-1,0);
    if(!success(replacement)||replacement!=(i64)labels) return 7;
    labels[0]=0xa5a5a5a5;labels[1]=0;
    if(accepted&&n==0) {
        /* Only the exception may follow: an EOP now would be a late event. */
        n=wait_event(&event,2000000000);
        if(failed||n!=1||event.filter!=-20||event.ident!=0) return 8;
        faulted=1; /* the faulting submit has retired */
    }
    if(wait_event(&event,1000000)!=0||failed||labels[0]!=0xa5a5a5a5||labels[1]!=0) return 9;
    /* (c): the poisoned image refuses younger work before acceptance. */
    if(faulted) return error(S(54,gc,ORBIS_GC_SUBMIT,&request),5)?0:10;
    /* (a)/(b): the replacement is exported afresh and really written. */
    return submit(2)&&visible_event()?0:11;
}
/* True thr_new siblings, with a GPU-written marker proving that SUBMIT is
 * executing before either mmap or munmap begins. No shared syscall errno. */
struct thr_param {
    void (*entry)(void *); void *arg, *stack; u64 stack_size;
    void *tls; u64 tls_size; volatile i64 *child_tid, *parent_tid;
    int flags; void *rtp, *spare[3];
};
static unsigned char worker_stack[2][65536] __attribute__((aligned(16384)));
static volatile i64 worker_tid[2], worker_done[2];
static volatile int entered, returned, worker_bad;
static void pause_ms(int ms) {
    struct ts t={0,(i64)ms*1000000};int f;
    sc6(240,(i64)&t,0,0,0,0,0,&f);
}
static int await_flag(volatile int *flag) {
    for(int i=0;i<5000;i++) { if(*flag) return 1; pause_ms(1); }
    return 0;
}
static void mapping_worker(void *arg) {
    int f=0, op=(int)(u64)arg, slot=op==3; i64 r;
    if(op==3) {
        if(!await_flag(&entered)) worker_bad=1;
        pause_ms(50);
        if(returned) worker_bad=1; /* revoke must still wait for completion */
    } else {
        int seen=0;
        for(int i=0;i<5000;i++) { if(labels[2]==1) {seen=1;break;} pause_ms(1); }
        if(!seen) worker_bad=1;
    }
    if(!worker_bad && op==2) {
        entered=1;
        r=sc6(73,(i64)labels,0x4000,0,0,0,0,&f);
        if(f||r!=0) worker_bad=1;
        returned=1;
    } else if(!worker_bad) {
        r=sc6(477,0x300000000UL,0x4000,3,0x1012,-1,0,&f);
        if(f||r!=0x300000000UL) worker_bad=1;
        if(!f) {
            *(volatile u64 *)r=0xabc;
            sc6(73,r,0x4000,0,0,0,0,&f);
            if(f) worker_bad=1;
        }
        labels[3]=1; /* executor cannot retire before mmap returned */
    }
    sc6(431,(i64)&worker_done[slot],0,0,0,0,0,&f);
    for(;;) __asm__ volatile("pause");
}
static int start_worker(int op) {
    unsigned slot=op==3; int f;
    worker_done[slot]=0;
    struct thr_param param={.entry=mapping_worker,.arg=(void *)(u64)op,
        .stack=worker_stack[slot],.stack_size=sizeof(worker_stack[slot]),
        .child_tid=&worker_tid[slot],.parent_tid=&worker_tid[slot]};
    sc6(455,(i64)&param,sizeof(param),0,0,0,0,&f);
    return !f;
}
static int join_worker(unsigned slot) {
    int f;
    for(int i=0;i<10000;i++) {
        sc6(433,worker_tid[slot],0,0,0,0,0,&f);
        if(f) return worker_done[slot]!=0;
        pause_ms(1);
    }
    return 0;
}
static void lifetime_commands(void) {
    labels[2]=labels[3]=0;
    uint32_t w[]={0xc0033700,0x500,(uint32_t)((u64)labels+16),(uint32_t)((u64)labels>>32),1,
        0xc0053c00,0x13,(uint32_t)((u64)labels+24),(uint32_t)((u64)labels>>32),1,0xffffffff,10,
        0xc0044700,0x514,(uint32_t)((u64)labels+8),
        (uint32_t)(((u64)labels+8)>>32)|(4U<<29)|(2U<<24),0,0};
    for(unsigned i=0;i<18;i++) commands[i]=w[i];
    ib.words=18;
}
static int lifetime_probe(void) {
    check(setup(),"lifetime setup");if(failures)return 1;
    /* Identical exports survive distinct submits; the host trace checks that
     * no MAP/UNMAP appears between them. */
    check(submit(2)&&visible_event()&&submit(2)&&visible_event(),"lifetime unchanged submits reuse exports");
    lifetime_commands();worker_bad=entered=returned=0;
    check(start_worker(1)&&submit_unchanged()&&join_worker(0)&&!worker_bad,
        "lifetime another thread mmap completes while GPU submit is in flight");
    struct kev e={0};
    check(wait_event(&e,1000000000)==1&&!failed&&e.ident==0x41,"lifetime mmap submit EOP delivered");
    lifetime_commands();worker_bad=entered=returned=0;
    int started=start_worker(2)&&start_worker(3);
    int submitted=started&&submit_unchanged();
    check(submitted&&join_worker(0)&&join_worker(1)&&!worker_bad&&returned,
        "lifetime unmap waits for confirmation while sibling mmap proceeds");
    check(wait_event(&e,1000000000)==1&&!failed&&e.ident==0x41,"lifetime unmap-in-flight EOP delivered once");
    i64 replacement=C(477,(u64)labels,0x4000,0x33,0x1012,-1,0);
    check(success(replacement)&&replacement==(i64)labels,"lifetime replacement admitted after revoke");
    if(!failures) {
        labels[0]=0x5555;labels[1]=0xaaaa;pause_ms(20);
        check(labels[0]==0x5555&&labels[1]==0xaaaa&&wait_event(&e,0)==0&&!failed,
            "lifetime replacement has no late GPU write or event");
    }
    out(failures?"lifetime FAIL\n":"lifetime PASS\n");return failures;
}
/* Small synthetic throughput probe: force independent MAPs, then exercise
 * cached submits and real EOPs. Wall times include TCG and scheduler overhead. */
static u64 now_us(void) {
    struct ts t={0};
    if(!success(S(232,4,&t,0))) { failures=1; return 0; }
    return (u64)t.sec*1000000+(u64)t.nsec/1000;
}
static void decimal(u64 n) {
    char b[24];unsigned i=0;
    do {b[i++]=(char)('0'+n%10);n/=10;} while(n);
    while(i) {char c[2]={b[--i],0};out(c);}
}
static int latency_probe(void) {
    check(setup(),"latency setup");if(failures)return 1;
    for(unsigned i=0;i<64;i++) {
        u64 va=0x400000000UL+(u64)i*0x8000;
        i64 r=C(477,va,0x4000,0x33,0x1012,-1,0);
        if(!success(r)||r!=(i64)va)return 1;
    }
    u64 t=now_us();
    check(submit(2)&&visible_event(),"latency fragmented MAPs and initial EOP");
    u64 initial=now_us()-t, samples[256],total=0;
    for(unsigned i=0;i<256;i++) {
        t=now_us();
        if(!submit(2)||!visible_event())return 1;
        samples[i]=now_us()-t;total+=samples[i];
        if(wait_event(&(struct kev){0},0)!=0||failed)return 1;
    }
    for(unsigned i=1;i<256;i++)for(unsigned j=i;j>0&&samples[j]<samples[j-1];j--) {
        u64 v=samples[j];samples[j]=samples[j-1];samples[j-1]=v;
    }
    out("latency n=256 initial_us=");decimal(initial);
    out(" p50_us=");decimal(samples[127]);out(" p99_us=");decimal(samples[253]);
    out(" max_us=");decimal(samples[255]);out(" mean_us=");decimal(total/256);
    out(" submits_per_s=");decimal(256000000UL/(total?total:1));out("\n");
    check(total<5120000UL&&samples[253]<50000&&initial<2000000UL,
        "latency warm throughput >50/s p99 <50ms initial <2s");
    out(failures?"latency FAIL\n":"latency PASS\n");return failures;
}
static int budget_probe(void) {
    /* READ sce_dmem.c: a title selects dmem1 with 4608 MiB capacity.
     * ASSUMED test VM policy: MEM=4G leaves room for 1280 MiB of pins under
     * the half-managed-pages guard. Populate by CPU writes to every native
     * 4 KiB page in ascending VA order before pinning, as a title heap does.
     * This probe requires no draw backend. */
    const u64 length=1280UL<<20, base=0x300000000UL, stride=0x100000000UL;
    gc=-1;
    struct dmem_selection selected;
    int f;
    i64 fd=dmem_select(&selected,&f);
    check(!f&&fd>=0&&selected.unit==1&&selected.capacity==0x120000000UL,
        "gc_exec budget title profile selects dmem1 4608 MiB");
    if(failures) { close_fd(fd);return 1; }
    struct { u64 start,end,len,align;uint32_t type,pad; } allocation=
        {0,selected.capacity,length,0x4000,3,0};
    check(success(S(54,fd,0xc0288001UL,&allocation)),
        "gc_exec budget allocates 1280 MiB direct memory");
    if(failures) { close_fd(fd);return 1; }
    unsigned mapped=0;
    i64 va=C(477,base,length,0x13,0x11,fd,allocation.start);
    check(success(va)&&(u64)va==base,"gc_exec budget maps 1280 MiB GPU-readable direct memory");
    if(!failures) {
        mapped=1;
        for(u64 offset=0;offset<length;offset+=0x1000)
            *(volatile uint32_t *)(base+offset)=0;
        *(volatile uint32_t *)base=0x80000000U; /* READ PM4 type-2 NOP. */
        gc=S(5,"/dev/gc",2,0);
        check(success(gc),"gc_exec budget opens title GPU context");
        struct orbis_gc_ib nop={0xc0023f00,(uint32_t)base,(uint32_t)(base>>32),1};
        struct orbis_gc_submit request={0,1,(u64)&nop};
        if(!failures) check(success(S(54,gc,ORBIS_GC_SUBMIT,&request)),
            "gc_exec budget queue 0 submits more than 1 GiB successfully");
        /* READ gc_pin: aliases count per VA. Four aliases total 5120 MiB,
         * above the title's 5056 MiB direct+flexible budget at any RAM size.
         * All share the same 1280 MiB backing, so this E2BIG control needs
         * no additional physical data pages, even if the guard wins first. */
        for(unsigned i=1;!failures&&i<4;i++) {
            va=C(477,base+i*stride,length,0x13,0x11,fd,allocation.start);
            check(success(va)&&(u64)va==base+i*stride,"gc_exec budget maps direct alias without new backing");
            if(!failures) mapped++;
        }
        if(!failures) check(error(S(54,gc,ORBIS_GC_SUBMIT,&request),7),
            "gc_exec budget cumulative aliases above min(profile, guard) return E2BIG");
    }
    for(unsigned i=0;i<mapped;i++)
        check(success(S(73,base+i*stride,length,0)),"gc_exec budget unmaps direct GPU range");
    struct { u64 start,len; } release={allocation.start,length};
    check(success(S(54,fd,0x80108002UL,&release)),"gc_exec budget releases direct allocation");
    close_fd(fd);close_fd(gc);
    out(failures?"gc_exec budget FAIL\n":"gc_exec budget PASS\n");return failures;
}
/* A separate RFMEM process owns a second image/context while sharing the
 * test flags. Keep local descriptors and errno: the parent runs concurrently.
 * Do not exit until the parent's queued work drains, since image teardown
 * revokes the shared aspace and correctly waits for all its accepted owners. */
static volatile int early_child_ready,early_child_start,early_child_progress;
static volatile int early_child_fault,early_child_done;
static int early_other_context(void *unused) {
    (void)unused;int f=0; i64 r,other_gc,other_kq,display;
#define CHILD_CALL(n,a,b,c,d,e,g) sc6(n,(i64)(a),(i64)(b),(i64)(c),(i64)(d),(i64)(e),(i64)(g),&f)
    other_gc=CHILD_CALL(5,"/dev/gc",2,0,0,0,0);if(f)return 10;
    other_kq=CHILD_CALL(362,0,0,0,0,0,0);if(f)return 11;
    display=CHILD_CALL(5,"/dev/dce",2,0,0,0,0);if(f)return 12;
    r=CHILD_CALL(477,0x210000000UL,0x8000,0x33,0x1012,-1,0);
    if(f||r!=0x210000000UL)return 13;
    uint32_t *root=(void *)r;volatile u64 *label=(void *)(r+0x4000);
    uint32_t w[]={0xc0033700,0x500,(uint32_t)(u64)label,(uint32_t)((u64)label>>32),0x87654321,
        0xc0044700,0x514,(uint32_t)((u64)label+8),
        (uint32_t)(((u64)label+8)>>32)|(4U<<29)|(2U<<24),0,0};
    for(unsigned i=0;i<11;i++)root[i]=w[i];label[0]=label[1]=0;
    struct orbis_gc_ib other_ib={0xc0023f00,(uint32_t)r,(uint32_t)((u64)r>>32),11};
    struct orbis_gc_submit request={3,1,(u64)&other_ib};
    struct kev subscriptions[3]={{0x41,-14,0x21,0,0,0},{0,-20,0x21,0,0,0},
        {(6UL<<48)|(1UL<<40),-13,0x21,0,0,0}},event={0};
    CHILD_CALL(363,other_kq,subscriptions,3,0,0,0);if(f)return 14;
    u64 handle=0,token=0,status[2]={0};
    struct orbis_dce_request open={.op=0,.a=1,.c=(u64)&handle};
    CHILD_CALL(54,display,ORBIS_DCE_REQUEST,&open,0,0,0);if(f||handle!=2)return 15;
    early_child_ready=1;
    if(!await_flag(&early_child_start))return 16;
    CHILD_CALL(54,other_gc,ORBIS_GC_SUBMIT,&request,0,0,0);if(f)return 17;
    r=CHILD_CALL(363,other_kq,0,0,&event,1,(&(struct ts){2,0}));
    if(f||r!=1||event.filter!=-14||label[0]!=0x87654321||!label[1])return 18;
    early_child_progress=1;
    if(!await_flag(&early_child_fault))return 19;
    /* A valid prefix store, then a deferred invalid destination. Preserve
     * exactly that prefix; suppress the suffix EOP and dependent blank flip. */
    root[4]=0x13579bdf;
    uint32_t bad[]={0xc0033700,0x500,0,7,0xaaaaaaaa};
    for(unsigned i=0;i<5;i++)root[5+i]=bad[i];
    for(unsigned i=0;i<6;i++)root[10+i]=w[5+i];
    /* Hold this older submit in real execution while reserving its next
     * EOP. Poisoning must release that unclaimed node as well as the
     * faulting submit's claimed flip, before explicit close can succeed. */
    for(unsigned i=16;i>0;i--)root[11+i]=root[i-1];
    uint32_t gate[]={0xc0033700,0x500,(uint32_t)((u64)label+16),(uint32_t)((u64)label>>32),1,
        0xc0053c00,0x13,(uint32_t)((u64)label+24),(uint32_t)((u64)label>>32),1,0xffffffff,10};
    for(unsigned i=0;i<12;i++)root[i]=gate[i];
    other_ib.words=28;label[1]=label[2]=label[3]=0;
    struct orbis_dce_flip flip={.handle=handle,.index=(u64)-1,.mode=1,.argument=903,
        .eop=1,.token_out=(u64)&token,.status_out=(u64)status};
    CHILD_CALL(54,display,ORBIS_DCE_FLIP,&flip,0,0,0);if(f)return 20;
    struct orbis_gc_submit_flip fault={3,1,(u64)&other_ib,token,0,0};
    CHILD_CALL(54,other_gc,ORBIS_GC_SUBMIT_FLIP,&fault,0,0,0);if(f)return 21;
    for(int i=0;!label[2]&&i<5000;i++)pause_ms(1);
    if(!label[2]){label[3]=1;return 27;}
    CHILD_CALL(54,display,ORBIS_DCE_FLIP,&flip,0,0,0);if(f){label[3]=1;return 28;}
    label[3]=1;
    r=CHILD_CALL(363,other_kq,0,0,&event,1,(&(struct ts){2,0}));
    if(f||r!=1||event.filter!=-20||event.ident!=0||label[0]!=0x13579bdf||label[1]!=0)return 22;
    r=CHILD_CALL(363,other_kq,0,0,&event,1,(&(struct ts){0,0}));
    if(f||r!=0)return 26;
    r=CHILD_CALL(54,other_gc,ORBIS_GC_SUBMIT,&request,0,0,0);
    if(!f||r!=5)return 23; /* Poisoned image: EIO before acceptance. */
    token=0xabcdef;status[0]=0x123456;status[1]=0x654321;
    r=CHILD_CALL(54,display,ORBIS_DCE_FLIP,&flip,0,0,0);
    if(!f||r!=5||token!=0xabcdef||status[0]!=0x123456||status[1]!=0x654321)return 24;
    open=(struct orbis_dce_request){.op=1,.handle=handle};
    CHILD_CALL(54,display,ORBIS_DCE_REQUEST,&open,0,0,0);if(f)return 25;
    early_child_done=1;
    CHILD_CALL(6,display,0,0,0,0,0);CHILD_CALL(6,other_kq,0,0,0,0,0);CHILD_CALL(6,other_gc,0,0,0,0,0);
#undef CHILD_CALL
    return 0;
}
/* Put a separate WAIT submit between the two flips. Keep its gate closed
 * until 901 has been consumed: one EV_CLEAR knote cannot then coalesce 901
 * and 902, even if the parent is descheduled for multiple display ticks. */
static struct orbis_gc_ib early_order_barrier(void) {
    uint32_t *barrier=commands+64;
    labels[4]=labels[5]=0;
    uint32_t w[]={0xc0033700,0x500,(uint32_t)((u64)labels+32),(uint32_t)((u64)labels>>32),1,
        0xc0053c00,0x13,(uint32_t)((u64)labels+40),(uint32_t)((u64)labels>>32),1,0xffffffff,10};
    for(unsigned i=0;i<12;i++)barrier[i]=w[i];
    return (struct orbis_gc_ib){0xc0023f00,(uint32_t)(u64)barrier,(uint32_t)((u64)barrier>>32),12};
}
static void early_complete_flips(i64 flips) {
    struct kev event={0};
    check(C(363,flips,0,0,&event,1,(&(struct ts){2,0}))==1&&!failed&&
        (u64)event.data==(901UL<<16|0x1000),"early dependent flip completes first");
    for(int i=0;!labels[4]&&i<5000;i++)pause_ms(1);
    check(labels[4]==1&&!labels[5]&&
        C(363,flips,0,0,&event,1,(&(struct ts){0,0}))==0&&!failed,
        "early completion barrier holds ordinary flip until composite observed");
    labels[5]=1;
    check(C(363,flips,0,0,&event,1,(&(struct ts){2,0}))==1&&!failed&&
        (u64)event.data==(902UL<<16|0x1000),"early ordinary flip completes after composite");
}
/* Run only with the lifetime backend's extended WAIT budget. The CPU
 * releases execution after both ioctls returned. A synchronous adapter cannot
 * pass this test by merely scheduling the title later or manufacturing EOPs. */
static int early_probe(void) {
    check(setup(),"early setup");if(failures)return 1;
    early_child_ready=early_child_start=early_child_progress=early_child_fault=early_child_done=0;
    i64 child=fork_child(251,0x34,child_stack+sizeof(child_stack),early_other_context,0);
    check(child>0&&await_flag(&early_child_ready),"early second image prepares its independent context before blocking");
    if(failures){early_child_start=early_child_fault=1;return 1;}
    i64 display=S(5,"/dev/dce",2,0),flips=S(362,0,0,0);u64 handle=0,token=0,accepted[2];
    struct orbis_dce_request open={.op=0,.a=1,.c=(u64)&handle};
    struct kev subscription={(6UL<<48)|(1UL<<40),-13,0x21,0,0,0x1234};
    check(display>=0&&flips>=0&&success(S(54,display,ORBIS_DCE_REQUEST,&open))&&handle==2&&
        success(C(363,flips,&subscription,1,0,0,0)),"early display shares context");
    if(failures)return 1;
    lifetime_commands();commands[18]=0x80000000U;ib.words=19;
    struct orbis_gc_ib barrier=early_order_barrier();
    struct orbis_dce_flip f={.handle=handle,.index=(u64)-1,.mode=1,.argument=901,
        .eop=1,.token_out=(u64)&token,.status_out=(u64)accepted};
    check(success(S(54,display,ORBIS_DCE_FLIP,&f)),"early composite token reserved");
    struct orbis_gc_ib local=ib;
    struct orbis_gc_submit_flip submit={3,1,(u64)&local,token,0,0};
    u64 start=now_us();int admitted=success(S(54,gc,ORBIS_GC_SUBMIT_FLIP,&submit));
    u64 elapsed=now_us()-start;
    local=(struct orbis_gc_ib){0}; /* descriptor array may be recycled now */
    check(admitted,"early GC returns while command WAIT is unreleased");
    if(!admitted){labels[3]=1;return failures;}
    struct orbis_gc_submit order={3,1,(u64)&barrier};
    check(success(S(54,gc,ORBIS_GC_SUBMIT,&order)),"early completion barrier admitted before ordinary flip");
    f.eop=0;f.argument=902;
    check(success(S(54,display,ORBIS_DCE_FLIP,&f)),"early ordinary flip returns behind blocked composite");
    for(int i=0;!labels[2]&&i<5000;i++)pause_ms(1);
    struct kev event={0};
    check(labels[2]==1&&!labels[1]&&wait_event(&event,0)==0&&!failed,
        "early real execution marker precedes CPU release but EOP remains absent");
    check(C(363,flips,0,0,&event,1,(&(struct ts){0,0}))==0&&!failed,
        "early no FLIP_DONE before execution release");
    /* Composite + barrier + ordinary flip consume three slots; remaining
     * requests share pins and roots. The next admission must fail locally. */
    for(unsigned i=0;i<61;i++)check(submit_unchanged(),"early FIFO capacity accepted prefix");
    struct orbis_gc_submit extra={3,1,(u64)&ib};
    check(error(S(54,gc,ORBIS_GC_SUBMIT,&extra),35),"early saturated FIFO returns EAGAIN before commitment");
    labels[3]=1;
    early_complete_flips(flips);
    check(success(S(74,commands,0x4000,0x13)),"early VM revoke drains every accepted request");
    check(labels[1]!=0&&wait_event(&event,1000000000)==1&&!failed&&event.ident==0x41,
        "early only real EOP delivers GRAPHICS after execution release");
    /* WAIT_REG_MEM holds the serial backend executor: the independent
     * context cannot execute until it ends. Test C5 progress separately with
     * paced blank flips, which yield that executor. A bounded burst gives TCG
     * time to schedule the child; it must finish before the burst drains.
     * EV_CLEAR can coalesce flips, so compare the latest argument, not counts. */
    f.eop=0;f.mode=1;
    for(unsigned i=0;i<64;i++) {
        f.argument=1000+i;
        check(success(S(54,display,ORBIS_DCE_FLIP,&f)),"early paced display burst admitted");
    }
    early_child_start=1;
    /* Keep the bounded FIFO supplied while the child runs. This avoids a
     * requirement that a TCG-scheduled child finish within a single burst. */
    u64 next_argument=1064,progress_start=now_us();
    while(!early_child_progress&&now_us()-progress_start<5000000) {
        f.argument=next_argument;
        i64 r=S(54,display,ORBIS_DCE_FLIP,&f);
        if(success(r))next_argument++;
        else if(!error(r,35)){check(0,"early pacing refill refuses only EAGAIN");break;}
        pause_ms(1);
    }
    check(early_child_progress,"early independent context completes during display pacing");
    u64 last_argument=next_argument-1,latest=0;
    while(C(363,flips,0,0,&event,1,(&(struct ts){0,0}))==1&&!failed)
        latest=(u64)event.data>>16;
    check(!failed&&latest!=last_argument,"early display FIFO still pending when independent context completes");
    while(latest!=last_argument) {
        i64 n=C(363,flips,0,0,&event,1,(&(struct ts){2,0}));
        if(failed||n!=1){check(0,"early paced display burst drains");break;}
        latest=(u64)event.data>>16;
    }
    /* Event delivery can precede node retirement. Drain without modifying
     * either context's command bytes, then require explicit port close. */
    check(success(S(74,commands,0x4000,0x13)),"early paced flips retire before close");
    open=(struct orbis_dce_request){.op=1,.handle=handle};
    check(success(S(54,display,ORBIS_DCE_REQUEST,&open)),"early drained display closes");
    early_child_fault=1;
    check(await_flag(&early_child_done),"early second context reports deferred fault and refuses orphan EOP token");
    int child_status=-1;
    check(C(7,child,&child_status,0,0,0,0)==child&&!failed&&child_status==0,
        "early second context teardown drains without blocking healthy image");
    check(submit_unchanged()&&wait_event(&event,1000000000)==1&&!failed&&event.filter==-14,
        "early first context still completes after second image is poisoned");
    out("early admission_us=");decimal(elapsed);out("\n");
    close_fd(flips);close_fd(display);close_fd(kq);close_fd(gc);
    out(failures?"early FAIL\n":"early PASS\n");return failures;
}
int main(long *ap) {
    (void)same;
    if(ap[0]>1&&((char *)ap[2])[0]=='e') return early_probe();
    if(ap[0]>1&&((char *)ap[2])[0]=='b'&&((char *)ap[2])[1]=='u') return budget_probe();
    if(ap[0]>1&&((char *)ap[2])[0]=='b') return latency_probe();
    if(ap[0]>1&&((char *)ap[2])[0]=='l') return lifetime_probe();
    if(ap[0]>1) {
        const char *arg=(const char *)ap[2];int inherited=0;
        while(*arg) inherited=inherited*10+*arg++-'0';
        uint32_t client=0;
        check(error(S(54,inherited,ORBIS_GC_CLIENT,&client),1),"gc_exec exec rejects inherited GPU file");
        close_fd(inherited);
        check(setup()&&submit(2)&&visible_event(),"gc_exec exec uses fresh context and event owner");
        return failures;
    }
    check(setup(),"gc_exec synthetic Sony mappings and -14/0x41 subscription");
    if(failures) return 1;
    struct kev e={0};
    int silent=submit(0);
    for(int i=0;silent&&!labels[1]&&i<5000;i++) pause_ms(1);
    check(silent&&labels[0]==0x12345678&&labels[1]!=0,"gc_exec WRITE_DATA and synthetic timestamp reach guest RAM");
    check(wait_event(&e,1000000)==0&&!failed,"gc_exec int_sel 0 stays silent");
    check(submit(2)&&visible_event(),"gc_exec int_sel 2 event preserves udata and sees written label");
    check(wait_event(&e,0)==0&&!failed,"gc_exec EV_CLEAR and unrelated ident stay silent");
    check(success(S(74,labels,0x4000,0x30))&&submit(2)&&success(S(74,labels,0x4000,0x33))&&visible_event(),
        "gc_exec CPU PROT_NONE retains Sony GPU permissions");
    u64 before=labels[1];
    check(child_ok(isolated)&&labels[1]==before&&wait_event(&e,0)==0&&!failed,
        "gc_exec child GPU-R CPU-W cached COW coherence event isolation and exit retirement");
    check(child_ok(do_exec)&&labels[1]==before&&wait_event(&e,0)==0&&!failed,
        "gc_exec Sony exec retires old context without parent notification");
    before=labels[1];
    check(child_ok(concurrent_unmap)&&labels[1]==before&&wait_event(&e,0)==0&&!failed,
        "gc_exec concurrent unmap revokes safely and replacement gets no late writes/events");
    struct orbis_gc_ib oversized[129];for(unsigned i=0;i<129;i++) oversized[i]=ib;
    struct orbis_gc_submit shape={3,129,(u64)oversized};
    check(error(S(54,gc,ORBIS_GC_SUBMIT,&shape),7),"gc_exec more than 128 IBs refused before transport");
    shape=(struct orbis_gc_submit){3,0,0};
    check(success(S(54,gc,ORBIS_GC_SUBMIT,&shape))&&wait_event(&e,0)==0&&!failed,
        "gc_exec zero work does not emit malformed wire SUBMIT");
    shape=(struct orbis_gc_submit){0,1,(u64)&ib};labels[0]=0;labels[1]=0;
    check(success(S(54,gc,ORBIS_GC_SUBMIT,&shape))&&visible_event_id(0x40),
        "gc_exec title queue zero forwards real WRITE_DATA EOP and interrupt");
    uint32_t done[2]={0,0xa5a5a5a5};before=labels[1];
    check(success(S(54,gc,ORBIS_GC_SUBMIT_DONE,done)) && labels[1]==before && done[0]==0 &&
        done[1]==0xa5a5a5a5 && wait_event(&e,0)==0&&!failed,
        "gc_exec title SubmitDone does not replay work or fabricate completion events");
    shape=(struct orbis_gc_submit){7,1,(u64)&ib};
    check(error(S(54,gc,ORBIS_GC_SUBMIT,&shape),22),"gc_exec unsupported queue has no runtime side effects");
    check(success(S(73,labels,0x4000,0))&&success(S(73,commands,0x4000,0)),"gc_exec completed mappings revoke before unmap");
    out(failures?"gc_exec FAIL\n":"gc_exec PASS\n");return failures;
}
