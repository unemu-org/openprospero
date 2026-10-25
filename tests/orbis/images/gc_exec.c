/* Real no-draw runtime probe; enabled only by tests/vhost/run_nodraw.py. */
#include "freebsd_test.h"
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
    return register_event(0x41)&&register_event(0x84);
}
static int visible_event(void) {
    struct kev e={0};i64 n=wait_event(&e,1000000000);
    return success(n)&&n==1&&e.filter==-14&&e.ident==0x41&&e.udata==0xfeedbeef1234UL&&
        e.fflags==0&&(e.data&0xffff)==0x41&&(e.data>>16)>0&&labels[0]==0x12345678&&labels[1]!=0;
}
static int isolated(void *unused) {
    (void)unused;
    struct orbis_gc_submit request={3,1,(u64)&ib};
    if(!error(S(54,gc,ORBIS_GC_SUBMIT,&request),1)) return 1;
    close_fd(gc);gc=S(5,"/dev/gc",2,0);kq=S(362,0,0,0);
    /* Do not touch the inherited GPU pages: export must break private COW
     * itself and must never write the parent's physical label allocation. */
    if(gc<0||kq<0||!register_event(0x41)||!submit_unchanged()||!visible_event()) return 2;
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
int main(long *ap) {
    (void)same;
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
        "gc_exec child COW mapping event isolation and exit retirement");
    check(child_ok(do_exec)&&labels[1]==before&&wait_event(&e,0)==0&&!failed,
        "gc_exec Sony exec retires old context without parent notification");
    check(concurrent_unmap(),"gc_exec concurrent unmap revokes safely and replacement gets no late writes/events");
    struct orbis_gc_ib oversized[129];for(unsigned i=0;i<129;i++) oversized[i]=ib;
    struct orbis_gc_submit shape={3,129,(u64)oversized};
    check(error(S(54,gc,ORBIS_GC_SUBMIT,&shape),7),"gc_exec more than 128 IBs refused before transport");
    shape=(struct orbis_gc_submit){3,0,0};
    check(success(S(54,gc,ORBIS_GC_SUBMIT,&shape))&&wait_event(&e,0)==0&&!failed,
        "gc_exec zero work does not emit malformed wire SUBMIT");
    shape=(struct orbis_gc_submit){0,1,(u64)&ib};
    check(error(S(54,gc,ORBIS_GC_SUBMIT,&shape),22),"gc_exec unsupported queue has no runtime side effects");
    check(success(S(73,labels,0x4000,0))&&success(S(73,commands,0x4000,0)),"gc_exec completed mappings revoke before unmap");
    out(failures?"gc_exec FAIL\n":"gc_exec PASS\n");return failures;
}
