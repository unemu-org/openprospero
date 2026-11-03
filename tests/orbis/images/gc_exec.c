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
static int unmap_live(void *unused) {
    (void)unused;
    while(!unmap_start) __asm__ volatile("pause");
    return !success(S(73,labels,0x4000,0));
}
static int concurrent_unmap(void) {
    struct kev event={0};int status=-1;
    unmap_start=0;
    i64 pid=fork_child(251,0x34,child_stack+sizeof(child_stack),unmap_live,0);
    if(pid<=0) return 0;
    unmap_start=1;
    struct orbis_gc_submit request={3,1,(u64)&ib};
    i64 result=S(54,gc,ORBIS_GC_SUBMIT,&request);
    int accepted=!failed&&result==0;
    int refused=failed&&(result==14||result==13);
    if(C(7,pid,&status,0,0,0,0)!=pid||failed||status!=0) return 0;
    /* Both serializations are valid: revoke before admission, or wait for
     * confirmed completion before unmapping. Never touch an unmapped label. */
    if(!accepted&&!refused) return 0;
    i64 n=wait_event(&event,0);
    if(failed||n!=(accepted?1:0)) return 0;
    i64 replacement=C(477,(u64)labels,0x4000,0x33,0x1012,-1,0);
    if(!success(replacement)||replacement!=(i64)labels) return 0;
    labels[0]=0xa5a5a5a5;labels[1]=0;
    if(wait_event(&event,1000000)!=0||failed||labels[0]!=0xa5a5a5a5) return 0;
    return submit(2)&&visible_event();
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
int main(long *ap) {
    (void)same;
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
    check(submit(0)&&labels[0]==0x12345678&&labels[1]!=0,"gc_exec WRITE_DATA and synthetic timestamp reach guest RAM");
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
    check(concurrent_unmap(),"gc_exec concurrent unmap revokes safely and replacement gets no late writes/events");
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
