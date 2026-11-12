/* Synthetic live display test, only tests/vhost/run_nodraw.py; no firmware. */
#include "freebsd_test.h"
typedef unsigned int uint32_t;
typedef u64 uint64_t;
#include <compat/orbis/dev/gc/graphics.h>
static i64 dce, gc, kq, vkq;
static u64 handle, token, accepted[2];
static uint32_t *commands;
static volatile u64 *labels;
static struct orbis_gc_ib ib;
static unsigned char child_stack[65536] __attribute__((aligned(16384)));
extern i64 fork_child(i64,i64,void *,int (*)(void *),void *);
struct kev {u64 ident;short filter;unsigned short flags;uint32_t fflags;i64 data;u64 udata;};
struct status {u64 argument,reserved,count,time,tsc;uint32_t current,pending,gc,other;u64 submitted,zero;};
static i64 wait_event(i64 queue,struct kev *e,i64 ns) {
    struct fb_time t={ns/1000000000,ns%1000000000};
    return C(363,queue,0,0,e,1,&t);
}
static int add(i64 queue,int filter,u64 ident,u64 user) {
    struct kev e={ident,(short)filter,0x21,0,0,user};
    return success(C(363,queue,&e,1,0,0,0));
}
static int request(unsigned op,u64 a,u64 b,u64 c) {
    struct orbis_dce_request r={op,0,op?handle:0,a,b,c,0};
    return success(S(54,dce,ORBIS_DCE_REQUEST,&r));
}
static int getstatus(struct status *s) {return request(0xa,(u64)s,72,0);}
static int retired_status(struct status *s) {
    for(unsigned i=0;i<1000;i++) {
        if(!getstatus(s))return 0;
        if(!s->pending)return 1;
        struct fb_time pause={0,1000000};S(240,&pause,0,0);
    }
    return 0;
}
static int doflip(u64 index,unsigned mode,u64 argument,unsigned eop) {
    struct orbis_dce_flip f={.handle=handle,.index=index,.mode=mode,.argument=argument,
        .eop=eop,.token_out=(u64)&token,.status_out=(u64)accepted};
    return success(S(54,dce,ORBIS_DCE_FLIP,&f));
}
static int submit_token(u64 t) {
    /* READ title GnmDriver: queue 0 and zero +24; +28 is unused stack data. */
    struct orbis_gc_submit_flip s={0,1,(u64)&ib,t,0,0xa5a5a5a5};
    return success(S(54,gc,ORBIS_GC_SUBMIT_FLIP,&s));
}
static int flip_event(u64 argument) {
    struct kev e={0};
    return wait_event(kq,&e,1000000000)==1&&!failed&&e.filter==-13&&
        e.ident==((6UL<<48)|(1UL<<40))&&e.udata==0xfeedbeef&&
        (u64)e.data==(argument<<16|0x1000)&&e.fflags==0;
}
/* Name the first failing setup step so a runner failure is diagnosable. */
static i64 setup_rc;
static int setup_fail(const char *step) {
    char digits[24];int n=sizeof(digits)-1;u64 v=setup_rc<0?(u64)-setup_rc:(u64)setup_rc;
    digits[n]=0;do{digits[--n]=(char)('0'+v%10);v/=10;}while(v&&n>0);
    out("setup step failed: ");out(step);out(failed?" errno ":" rc ");out(digits+n);out("\n");return 0;
}
static int setup(void) {
    dce=S(5,"/dev/dce",2,0);gc=S(5,"/dev/gc",2,0);kq=S(362,0,0,0);vkq=S(362,0,0,0);
    if(dce<0||gc<0||kq<0||vkq<0) return setup_fail("open dce/gc or kqueue");
    if(!request(0,1,0,(u64)&handle)) return setup_fail("port open");
    if(handle!=2) return setup_fail("port handle is not 2");
    i64 va=C(477,0x210000000UL,0x4000,0x33,0x1012,-1,0);
    if(!success(va)||va!=0x210000000UL) return setup_fail("command page map");
    commands=(void *)va;
    u64 offset=0,size=0;
    if(!request(9,(u64)&offset,(u64)&size,0)||size!=0x4000||offset!=0x4000)
        return setup_fail("label area query");
    i64 page=C(477,0x210004000UL,0x4000,0x33,0x11,dce,offset);
    if(!success(page)||page!=0x210004000UL) return setup_fail("label page map");
    labels=(void *)(page+0xa0);
    if(!request(0x1f,12,(u64)labels,0)) return setup_fail("label register");
    uint32_t attr[12]={2,0,0,0x80000000,0,1920,1920,1080,0,0,0,0};
    /* Registration exports the whole 1920x1080x4 surface (op-hdt.16), so it
     * needs its own mapping; the 16 KiB command page is far too small. */
    i64 surface=C(477,0x220000000UL,0x800000,0x33,0x1012,-1,0);
    if(!success(surface)||surface!=0x220000000UL) return setup_fail("surface map");
    struct orbis_dce_buffer buffer={.handle=handle,.address=(u64)surface};
    if(!success(S(54,dce,ORBIS_DCE_ATTRIBUTE,attr))) return setup_fail("buffer attribute");
    setup_rc=S(54,dce,ORBIS_DCE_BUFFER,&buffer);
    if(!success(setup_rc)) return setup_fail("buffer register");
    /* Unmatched synthetic port 2 stays idle; retail app G3 rejects port 0. */
    if(!add(kq,-13,(6UL<<48)|(1UL<<40),0xfeedbeef)||!add(kq,-13,(6UL<<48)|(2UL<<40),0xbad))
        return setup_fail("flip event add");
    if(!add(kq,-14,0x40,0x1234)) return setup_fail("EOP event add");
    if(!add(vkq,-13,(7UL<<48)|(1UL<<40),0x5678)) return setup_fail("vblank event add");
    return 1;
}
static void packets_buffer(unsigned interrupt,unsigned index) {
    u64 label=(u64)&labels[index];
    uint32_t w[]={0xc0033700,0x500,(uint32_t)label,(uint32_t)(label>>32),1,
        0xc0044700,0x514,(uint32_t)((u64)labels+8),(uint32_t)(((u64)labels+8)>>32)|(4U<<29)|(interrupt<<24),0,0};
    for(unsigned i=0;i<11;i++) commands[i]=w[i];
    ib=(struct orbis_gc_ib){0xc0023f00,(uint32_t)(u64)commands,(uint32_t)((u64)commands>>32),11};
}
static void packets(unsigned interrupt) {packets_buffer(interrupt,0);}
static int isolated(void *unused) {
    (void)unused;
    struct status s;
    struct orbis_dce_request status={0xa,0,handle,(u64)&s,72,0,0};
    if(!error(S(54,dce,ORBIS_DCE_REQUEST,&status),1)) return 1;
    close_fd(gc);gc=S(5,"/dev/gc",2,0);
    struct orbis_gc_submit_flip q={3,1,(u64)&ib,token,0,0};
    if(!error(S(54,gc,ORBIS_GC_SUBMIT_FLIP,&q),22)) return 2;
    close_fd(dce);close_fd(kq);close_fd(vkq);
    if(!setup()||!doflip(0,1,42,0)||!flip_event(42)) return 3;
    /* Exit with a pending token and a live vblank timer. */
    return !doflip(0,1,44,1);
}
static int shared_isolated(void *unused) {
    (void)unused;
    struct status s;struct orbis_dce_request r={0xa,0,handle,(u64)&s,72,0,0};
    struct orbis_gc_submit_flip q={3,1,(u64)&ib,token,0,0};
    return !(error(S(54,dce,ORBIS_DCE_REQUEST,&r),1)&&error(S(54,gc,ORBIS_GC_SUBMIT_FLIP,&q),22));
}
static int native_exec_child(void *unused) {
    (void)unused;
    close_fd(dce);close_fd(gc);close_fd(kq);close_fd(vkq);
    if(!setup()||!doflip(0,1,99,1)) return 1;
    char *argv[]={"gc_boot_native",0},*env[]={0};
    S(59,"/root/orbis/gc_boot_native",argv,env);return 2;
}
static int child_ok(int (*fn)(void *)) {
    i64 pid=fork_child(2,0,child_stack+sizeof(child_stack),fn,0);int s=-1;
    return pid>0&&C(7,pid,&s,0,0,0,0)==pid&&!failed&&s==0;
}
static int exec_child(void *unused) {
    (void)unused;
    close_fd(dce);close_fd(gc);close_fd(kq);close_fd(vkq);
    if(!setup()||!doflip(0,1,11,0)||!flip_event(11)||!doflip(0,1,12,1)) return 1;
    char fd[12];unsigned n=0;u64 v=dce;
    do{fd[n++]=(char)('0'+v%10);v/=10;}while(v);
    for(unsigned i=0;i<n/2;i++){char c=fd[i];fd[i]=fd[n-1-i];fd[n-1-i]=c;}fd[n]=0;
    char *argv[]={"dce_exec",fd,0},*env[]={0};
    S(59,"/root/orbis/dce_exec",argv,env);return 2;
}
int main(long *ap) {
    (void)same;
    if(ap[0]>1) {
        const char *a=(const char *)ap[2];i64 fd=0;while(*a)fd=fd*10+*a++-'0';
        struct orbis_dce_request r={0xa,0,2,0,72,0,0};
        check(error(S(54,fd,ORBIS_DCE_REQUEST,&r),1),"dce_exec exec rejects old file and pending token");close_fd(fd);
        check(setup()&&doflip(0,1,77,0)&&flip_event(77),"dce_exec exec fresh context has its own display events");
        return failures;
    }
    check(setup(),"dce_exec live port one handle two and DCE label MAP");if(failures)return 1;
    struct status s;struct kev e={0};
    check(getstatus(&s)&&s.count==0&&s.pending==0&&s.current==0xffffffff,"dce_exec initial flip status");
    check(doflip(0,1,1,0)&&accepted[0]==0x58&&flip_event(1),"dce_exec ordinary flip completes on actual port preserving udata");
    check(retired_status(&s)&&s.argument==1&&s.count==1&&s.current==0&&s.pending==0&&s.time&&s.tsc&&s.submitted,
        "dce_exec completion status count time current pending");
    check(doflip(0,3,(u64)-7,0)&&flip_event((u64)-7)&&doflip(0,1,(u64)-7,0)&&flip_event((u64)-7),
        "dce_exec immediate repeated negative arguments");
    check(doflip((u64)-1,1,0,0)&&flip_event(0)&&retired_status(&s)&&s.current==0xffffffff&&s.count==4,
        "dce_exec blank minus one requires no registered surface");
    check(wait_event(vkq,&e,100000000)==1&&!failed&&e.ident==((7UL<<48)|(1UL<<40))&&e.udata==0x5678&&
        wait_event(vkq,&e,100000000)==1&&!failed,"dce_exec separate paced vblank preserves port and udata");
    struct {u64 count,time,tsc,flags,reserved,guard;} vs={0,0,0,0,0,0xa5a5a5a5a5a5a5a5UL};
    struct orbis_dce_request query={.op=0xb,.handle=handle,.a=(u64)&vs,.b=40};
    check(success(S(54,dce,ORBIS_DCE_REQUEST,&query)) && vs.count>=2 && vs.time && vs.tsc &&
        !vs.flags && !vs.reserved && vs.guard==0xa5a5a5a5a5a5a5a5UL,
        "dce_exec vblank status reports actual timer callbacks with exact extent");
    u64 count=vs.count;
    query=(struct orbis_dce_request){.op=0x12,.a=1,.b=(u64)&vs,.c=40};
    check(success(S(54,dce,ORBIS_DCE_REQUEST,&query)) && vs.count>=count &&
        getstatus(&s) && s.count==4 && !s.pending,
        "dce_exec Sys vblank snapshot shares bus port timer without completing flips");
    struct status sys;
    query=(struct orbis_dce_request){.op=0xa,.a=(u64)&sys,.b=72,.c=1};
    check(success(S(54,dce,ORBIS_DCE_REQUEST,&query)) && same(&sys,&s,72),
        "dce_exec Sys flip snapshot equals completed port state");
    check(wait_event(kq,&e,0)==0&&!failed,"dce_exec EV_CLEAR duplicate flip and other port silent");
    packets(2);labels[0]=0xaaaaaaaa;labels[1]=0;
    check(doflip(0,1,123,1)&&token&&getstatus(&s)&&s.pending==1&&s.count==4&&wait_event(kq,&e,1000000)==0,
        "dce_exec EOP token stays pending before submit");
    uint32_t done=0;
    check(success(S(54,gc,ORBIS_GC_SUBMIT_DONE,&done)) && getstatus(&s) && s.pending==1 && s.count==4 &&
        wait_event(kq,&e,0)==0&&!failed,
        "dce_exec title SubmitDone leaves pending EOP token and flip event untouched");
    check(!request(1,0,0,0),"dce_exec close refuses outstanding token");
    packets(0);
    check(submit_token(0)&&getstatus(&s)&&s.pending==1&&s.count==4&&wait_event(kq,&e,0)==0,
        "dce_exec token zero submit cannot retire an unpaired pending flip");
    for(unsigned i=0;labels[1]==0&&i<5000;i++) {
        struct fb_time pause={0,1000000};S(240,&pause,0,0);
    }
    check(labels[1]!=0,"dce_exec silent token-zero submit completes before root reuse");
    labels[0]=0xaaaaaaaa;labels[1]=0;packets(2);
    i64 peer=fork_child(251,0x34,child_stack+sizeof(child_stack),shared_isolated,0);int peer_status=-1;
    check(peer>0&&C(7,peer,&peer_status,0,0,0,0)==peer&&!failed&&peer_status==0,
        "dce_exec RFMEM shared address space preserves process event and token ownership");
    check(child_ok(isolated)&&labels[0]==0xaaaaaaaa&&labels[1]==0&&wait_event(kq,&e,0)==0&&!failed,
        "dce_exec process isolation foreign token and child exit timer cleanup");
    check(submit_token(token),"dce_exec accepts owned submit and flip descriptors");
    check(wait_event(kq,&e,100000000)==1&&!failed&&e.filter==-14&&e.ident==0x40&&
        (e.data&0xffff)==0x40&&e.udata==0x1234&&
        flip_event(123)&&labels[0]==1&&labels[1]!=0,"dce_exec LABEL interrupt before dependent FLIP_DONE with published payload");
    check(!submit_token(token)&&retired_status(&s)&&s.pending==0&&s.count==5&&wait_event(kq,&e,0)==0,
        "dce_exec one use token cannot double retire");
    packets(0);
    check(doflip(0,1,124,1)&&submit_token(token)&&flip_event(124)&&wait_event(kq,&e,0)==0,
        "dce_exec int_sel zero stays silent while flip still completes");
    check(retired_status(&s),"dce_exec previous flip node retired before registration");
    /* Title-style submit-and-flip publishes 1, then the next completed flip
     * releases the superseded slot. Use slot 15 to cover VideoOut's full 16. */
    struct orbis_dce_buffer second={.handle=handle,.index=15,.address=0x220000000UL};
    check(success(S(54,dce,ORBIS_DCE_BUFFER,&second)),"dce_exec second buffer slot fifteen registers");
    labels[14]=0xfeedfacecafebeefUL;labels[15]=0;packets_buffer(0,15);
    check(doflip(15,1,125,1)&&submit_token(token)&&flip_event(125)&&labels[15]==1&&labels[0]==0&&
        labels[14]==0xfeedfacecafebeefUL,
        "dce_exec title next flip releases previous buffer label and preserves unflipped slot");
    /* Both halves must clear, even though Gnm's publication writes one dword. */
    labels[15]=0x1234567800000001UL;packets(0);
    check(doflip(0,1,126,1)&&submit_token(token)&&flip_event(126)&&labels[0]==1&&labels[15]==0,
        "dce_exec title rotation releases full eight byte slot fifteen");
    check(child_ok(exec_child)&&wait_event(kq,&e,0)==0&&!failed,"dce_exec Sony exec retires pending token and old display owner");
    check(child_ok(native_exec_child)&&wait_event(kq,&e,0)==0&&!failed,
        "dce_exec native exec retires old timer and pending token");
    check(retired_status(&s)&&request(1,0,0,0),"dce_exec drained port closes and stops vblank timer");
    close_fd(vkq);close_fd(kq);close_fd(gc);close_fd(dce);
    return failures;
}
