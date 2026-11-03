/* S26 TARGET contract; own Sony process, no firmware or executor. */
#include "freebsd_test.h"
#include "dmem_select.h"
typedef unsigned int uint32_t;
typedef int int32_t;
typedef u64 uint64_t;
#include <compat/orbis/dev/gc/graphics.h>
#include <compat/sce/sce_vm_query.h>
#define __offsetof(s,f) __builtin_offsetof(s,f)
#include <compat/sce/sce_dmem.h>
static i64 files[3];
static const char *const nodes[]={"/dev/gc","/dev/gbase","/dev/dce"};
static unsigned char stack[65536] __attribute__((aligned(16384)));
extern i64 fork_child(i64,i64,void *,int (*)(void *),void *);
static i64 io(i64 fd,u64 cmd,void *p) { return S(54,fd,cmd,p); }
static int zero(const void *p,u64 size) {
    const unsigned char *b=p;for(u64 i=0;i<size;i++) if(b[i]) return 0;return 1;
}
void *memcpy(void *dst,const void *src,u64 size)
{
    unsigned char *d=dst;const unsigned char *s=src;
    for(u64 i=0;i<size;i++) d[i]=s[i];
    return dst;
}
static void title_init_checks(i64 fd)
{
    unsigned done[2]={0,0xa5a5a5a5};
    check(success(io(fd,ORBIS_GC_SUBMIT_DONE,done)) && success(io(fd,ORBIS_GC_SUBMIT_DONE,done)) &&
          done[0]==0 && done[1]==0xa5a5a5a5,"gc_boot title SubmitDone exact zero word repeated without GPU work");
    done[0]=1;
    check(error(io(fd,ORBIS_GC_SUBMIT_DONE,done),22) && done[0]==1 &&
          error(io(fd,ORBIS_GC_SUBMIT_DONE^0x10000,done),25) &&
          error(io(fd,ORBIS_GC_SUBMIT_DONE^0x80000000,done),25) &&
          error(io(fd,ORBIS_GC_SUBMIT_DONE,0),14),"gc_boot title SubmitDone malformed identities input and copy fault");
    const u64 commands[]={ORBIS_GC_TCA_CONFIG,ORBIS_GC_RING_SIZES,ORBIS_GC_MIP_STATS,
        ORBIS_GC_SUBMIT_STATUS,ORBIS_GC_CU_MASK};
    unsigned payload[35],saved[35];
    for(unsigned i=0;i<sizeof(commands)/sizeof(commands[0]);i++) {
        for(unsigned j=0;j<35;j++) payload[j]=saved[j]=0xa5a5a5a5;
        check(error(io(fd,commands[i]^0x10000,payload+1),25) &&
              error(io(fd,commands[i]^0x80000000,payload+1),25) && same(payload,saved,sizeof(payload)),
              "gc_boot title init altered identities leave output intact");
        check(error(io(fd,commands[i],0),14),"gc_boot title init null inline argument EFAULT");
    }
    unsigned tca[3]={0xa5,~0U,0xa5};
    check(error(io(fd,ORBIS_GC_TCA_CONFIG,tca+1),19) && tca[0]==0xa5 && tca[1]==~0U && tca[2]==0xa5,
          "gc_boot title init TCA config measured ENODEV leaves caller word and guards untouched");
    unsigned mask[6]={0xa5,~0U,~0U,~0U,~0U,0xa5};
    check(success(io(fd,ORBIS_GC_CU_MASK,mask+1)) && mask[0]==0xa5 && mask[5]==0xa5 &&
          mask[1]==0x200 && mask[2]==0x200 && !mask[3] && !mask[4],
          "gc_boot title init CU masks match S01 and T6 retail records");
    struct orbis_gc_ring_sizes rings={0x4000,0x4000,0},old=rings;
    check(success(io(fd,ORBIS_GC_RING_SIZES,&rings)) && same(&rings,&old,sizeof(rings)),
          "gc_boot title init default GS ring size admission preserves envelope");
    rings.reserved=1;
    int ok=error(io(fd,ORBIS_GC_RING_SIZES,&rings),22);rings=old;rings.esgs=0x4001;
    ok &= error(io(fd,ORBIS_GC_RING_SIZES,&rings),22);
    check(ok,"gc_boot title init invalid ring sizes rejected");
    struct orbis_gc_mip_stats mip={.operation=0x10001},copy=mip;
    check(success(io(fd,ORBIS_GC_MIP_STATS,&mip)) && same(&mip,&copy,sizeof(mip)),
          "gc_boot title init MipStats disable admitted with no report producer");
    mip.operation=0x18001;ok=error(io(fd,ORBIS_GC_MIP_STATS,&mip),25);
    mip=copy;mip.control=1;ok &= error(io(fd,ORBIS_GC_MIP_STATS,&mip),25);
    mip=copy;mip.reserved[28]=1;ok &= error(io(fd,ORBIS_GC_MIP_STATS,&mip),22);
    check(ok,"gc_boot title init MipStats enable report and malformed disable refused");
    /* Synthetic GPU-visible neighbor at GNM's direct-memory VA. This
     * checks virtual separation; this fixture's backing is anonymous. */
    i64 neighbor=C(477,0xfe0000000UL,0x10000,0x33,0x1012,-1,0);
    ok=success(neighbor) && neighbor==0xfe0000000UL;
    check(ok,"gc_boot title init neighboring GNM virtual range admitted");
    if(!ok) return;
    *(volatile unsigned *)neighbor=0x12345678;
    /* Before the first getter, a foreign occupied slot must fail closed. */
    i64 occupied=C(477,0xfe0100000ULL,0x4000,3,0x1012,-1,0);
    ok=success(occupied) && (u64)occupied==0xfe0100000ULL;
    check(ok,"gc_boot title init occupied status slot fixture mapped");
    if(!ok) return;
    *(volatile unsigned *)occupied=0xaabbccdd;
    u64 refused=~0UL;
    check(error(io(fd,ORBIS_GC_SUBMIT_STATUS,&refused),12) && refused==~0UL &&
          *(volatile unsigned *)occupied==0xaabbccdd,
          "gc_boot title init first query refuses occupied retail VA without overwrite or output");
    check(success(S(73,occupied,0x4000,0)),"gc_boot title init occupied slot released before first successful getter");
    u64 status[3]={0xa5,~0UL,0xa5},another=0;
    ok=success(io(fd,ORBIS_GC_SUBMIT_STATUS,status+1)) && status[1]==0xfe0100000ULL &&
        status[0]==0xa5 && status[2]==0xa5;
    check(ok,"gc_boot title init status query returns measured retail VA and exact eight byte reply");
    if(!ok) return;
    check(zero((void *)status[1],0x4000),"gc_boot title init returned status is readable demand zero memory");
    check(error(S(74,status[1],0x4000,3),13) && error(S(74,status[1],0x4000,5),13),
          "gc_boot title init status maximum protection refuses write and execute");
    i64 doorbell=C(477,0,0x4000,3,1,fd,0);
    ok=success(doorbell);
    if(ok) {
        *(volatile unsigned *)doorbell=1;
        ok &= *(volatile unsigned *)status[1]==0;
        *(volatile unsigned *)doorbell=0;
        ok &= success(S(73,doorbell,0x4000,0));
    }
    check(ok,"gc_boot title init status does not alias writable doorbell");
    ok=success(io(fd,ORBIS_GC_SUBMIT_STATUS,&another)) && another==0xfe0100000ULL;
    check(ok && *(volatile unsigned *)another==0,
          "gc_boot title init repeated getter returns the same measured zero status area");
    i64 extra=S(5,"/dev/gc",2,0);u64 lifetime=0;
    ok=extra>=0 && success(io(extra,ORBIS_GC_SUBMIT_STATUS,&lifetime)) && lifetime==0xfe0100000ULL;
    if(extra>=0) ok &= success(S(6,extra,0,0));
    check(ok && zero((void *)lifetime,0x4000),
          "gc_boot title init second fd returns same area which survives its close");
    lifetime=0;
    check(success(io(fd,ORBIS_GC_SUBMIT_STATUS,&lifetime)) && lifetime==0xfe0100000ULL &&
          *(volatile unsigned *)lifetime==0,
          "gc_boot title init original fd still returns measured area after peer close");
    /* Leave status mapped until process teardown, as Gnm DT_INIT does. */
    check(*(volatile unsigned *)neighbor==0x12345678 && success(S(73,neighbor,0x10000,0)),
          "gc_boot title init adjacent GPU range survives status creation and repeated getters");
}
static void dce_status_checks(i64 fd)
{
    unsigned resolution[13],first[11];
    unsigned char status[80];
    for(unsigned bus=0;bus<2;bus++) {
        for(unsigned i=0;i<13;i++) resolution[i]=0xa5a5a5a5;
        struct orbis_dce_request r={.op=0x13,.pad=0xa5a5a5a5,
            .a=(u64)&resolution[1],.b=44,.c=bus,.d=~0UL},saved=r;
        check(success(io(fd,ORBIS_DCE_REQUEST,&r)) && same(&r,&saved,sizeof(r)) &&
            resolution[0]==0xa5a5a5a5 && resolution[12]==0xa5a5a5a5 &&
            resolution[1]==1920 && resolution[2]==1080 && resolution[3]==1920 &&
            resolution[4]==1080 && resolution[5]==0x426fc28f && zero(&resolution[6],24),
            "gc_boot DCE Sys resolution before open exact 44 byte 1080P5994 reply both buses");
        if(bus==0) for(unsigned i=0;i<11;i++) first[i]=resolution[i+1];
        else check(same(first,&resolution[1],44),"gc_boot DCE Sys resolution bus values agree");
        int ok=1;
        r.b=43;ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),22);r.b=45;
        ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),22);r=saved;
        r.c=2;ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),22);r.c=~0UL;
        ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),22);r=saved;
        r.handle=2;ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),22);r=saved;
        r.a=0;ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),14);r.a=1;
        ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),14);
        check(ok,"gc_boot DCE Sys resolution invalid bus sizes unopened handle and pointers");
        for(unsigned kind=0;kind<2;kind++) {
            unsigned size=kind?40:72;
            for(unsigned i=0;i<80;i++) status[i]=0xa5;
            r=(struct orbis_dce_request){.op=kind?0x12:0xa,.pad=0xa5a5a5a5,
                .a=kind?bus:(u64)&status[4],.b=kind?(u64)&status[4]:size,
                .c=kind?size:bus,.d=~0UL};saved=r;
            ok=success(io(fd,ORBIS_DCE_REQUEST,&r)) && same(&r,&saved,sizeof(r));
            for(unsigned i=0;i<80;i++) ok &= status[i]==
                (i<4 || i>=size+4?0xa5:!kind && i>=44 && i<48?0xff:0);
            check(ok,"gc_boot DCE Sys flip vblank before open exact inert output and preserved envelope");
            if(kind) r.c--;else r.b--;
            ok=error(io(fd,ORBIS_DCE_REQUEST,&r),22);
            if(kind) r.c+=2;else r.b+=2;
            ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),22);r=saved;
            if(kind) r.a=2;else r.c=2;
            ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),22);r=saved;
            r.handle=~0UL;ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),22);r=saved;
            if(kind) r.b=0;else r.a=0;
            ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),14);
            if(kind) r.b=1;else r.a=1;
            ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),14);
            check(ok,"gc_boot DCE Sys status layout-specific size bus handle and copyout validation");
        }
    }
}
static void dce_mode_checks(i64 fd)
{
    unsigned mode[23],first[21];
    for(unsigned i=0;i<23;i++) mode[i]=0xa5a5a5a5;
    struct orbis_dce_request r={.op=0x1e,.pad=0xa5a5a5a5,
        .a=(u64)&mode[1],.b=84,.d=~0UL},saved=r;
    check(success(io(fd,ORBIS_DCE_REQUEST,&r)) && same(&r,&saved,sizeof(r)) &&
          mode[0]==0xa5a5a5a5 && mode[22]==0xa5a5a5a5,
          "gc_boot DCE global mode before port open writes exactly 84 bytes and preserves envelope");
    check(mode[1]==0 && mode[4]==8 && mode[5]==14836 && mode[6]==2199 &&
          mode[7]==1124 && mode[8]==1920 && mode[9]==1080 && mode[10]==0 &&
          mode[12]==0 && mode[13]==0 && mode[15]==0x426fc28f &&
          mode[18]==((2997U<<16)|41) && mode[19]==0 && mode[20]==0 && mode[21]==0,
          "gc_boot DCE disconnected progressive 1080P5994 RGB444 24bpp timing and PSM flags");
    for(unsigned i=0;i<21;i++) first[i]=mode[i+1];
    r.c=1;
    check(success(io(fd,ORBIS_DCE_REQUEST,&r)) && same(first,&mode[1],84),
          "gc_boot DCE bus indices zero and one share virtual mode without a handle");
    r.c=2;int ok=error(io(fd,ORBIS_DCE_REQUEST,&r),22);r.c=~0UL;
    ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),22);r.c=0;
    r.handle=1;ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),22);r.handle=0;
    r.b=83;ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),22);r.b=85;
    ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),22);r.b=84;
    r.a=1;ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),14);r.a=0;
    ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),14);
    check(ok,"gc_boot DCE bus handle sizes and nested output faults rejected");
    r=(struct orbis_dce_request){.op=0x10,.pad=0xa5a5a5a5,.d=~0UL};
    check(success(io(fd,ORBIS_DCE_REQUEST,&r)) && success(io(fd,ORBIS_DCE_REQUEST,&r)),
          "gc_boot DCE global flip-control finish admits repeated empty calls");
    ok=1;
    for(unsigned i=0;i<4;i++) {
        r=(struct orbis_dce_request){.op=0x10,.handle=i==0,.a=i==1,.b=i==2,.c=i==3};
        ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),22);
    }
    check(ok,"gc_boot DCE flip-control finish refuses payloads and port handles");
    static const unsigned refused[]={0xf,0x14,0x15,0x24,0x25,0xff};ok=1;
    for(unsigned i=0;i<sizeof(refused)/sizeof(refused[0]);i++) {
        r=(struct orbis_dce_request){.op=refused[i],.handle=~0UL};
        ok &= error(io(fd,ORBIS_DCE_REQUEST,&r),25);
    }
    check(ok,"gc_boot DCE unestablished mode publication recovery and other selectors stay ENOTTY");
}
static int wait_child(i64 pid) {
    int status=-1;return pid>0 && C(7,pid,&status,0,0,0,0)==pid && !failed && status==0;
}
static int inherited(void *arg) {
    int shared=(i64)arg;
    unsigned done=0;i64 boundary=io(files[0],ORBIS_GC_SUBMIT_DONE,&done);
    if(shared ? !success(boundary) : !error(boundary,1)) return 1;
    u64 cmds[]={ORBIS_GC_CLIENT,ORBIS_GBASE_CLOCK,ORBIS_DCE_REQUEST};
    for(unsigned i=0;i<3;i++) {
        uint32_t data[12]={0};
        i64 n=io(files[i],cmds[i],data);
        if(shared ? !success(n) && !(i==2 && error(n,14)) : !error(n,1)) return 1;
        i64 mapping=C(477,0,0x4000,1,1,files[i],0);
        if(shared) {
            if(!success(mapping)) return 1;
            S(73,mapping,0x4000,0);
        } else if(!error(mapping,1)) return 1;
    }
    /* A copying fork inherits the page even though the old fd is foreign;
     * RFMEM shares both the page and its creation state. */
    i64 own=S(5,"/dev/gc",2,0);u64 status=0;
    int ok=own>=0 && success(io(own,ORBIS_GC_SUBMIT_STATUS,&status)) &&
        status==0xfe0100000ULL && *(volatile unsigned *)status==0;
    if(own>=0) ok &= success(S(6,own,0,0));
    if(!ok) return 1;
    return 0;
}
static int execute(void *arg) {
    char *sony[]={"gc_boot","inherited",0},*native[]={"gc_boot_native","inherited",0},*env[]={0};
    S(59,(i64)arg ? "/root/orbis/gc_boot_native" : "/root/orbis/gc_boot",(i64)arg ? native : sony,env);
    return 1;
}
int main(long *ap) {
    (void)same;
    if(ap[0]>1) {
        /* Fresh Sony image must reject all inherited cdevpriv identities. */
        uint32_t data[12]={0};int ok=1;
        ok &= error(io(3,ORBIS_GC_SUBMIT_DONE,data),1);
        u64 cmds[]={ORBIS_GC_CLIENT,ORBIS_GBASE_CLOCK,ORBIS_DCE_REQUEST};
        for(unsigned i=0;i<3;i++) {
            ok &= error(io(3+i,cmds[i],data),1);
            ok &= error(C(477,0,0x4000,1,1,3+i,0),1);
        }
        i64 own=S(5,"/dev/gc",2,0);u64 status=0;
        ok &= own>=0 && success(io(own,ORBIS_GC_SUBMIT_STATUS,&status)) &&
            status==0xfe0100000ULL && *(volatile unsigned *)status==0;
        if(own>=0) ok &= success(S(6,own,0,0));
        return !ok;
    }
    for(unsigned i=0;i<3;i++) files[i]=S(5,nodes[i],2,0);
    check(files[0]==3 && files[1]==4 && files[2]==5,"gc_boot opens three Sony nodes");
    if(failures) return 1;
    title_init_checks(files[0]);
    check(wait_child(fork_child(2,0,stack+sizeof(stack),inherited,0)),"gc_boot copying fork refuses inherited ioctls");
    check(wait_child(fork_child(251,0x34,stack+sizeof(stack),inherited,(void *)1)),"gc_boot RFMEM fork shares opening identity");
    check(wait_child(fork_child(2,0,stack+sizeof(stack),execute,0)),"gc_boot Sony exec refuses inherited files");
    check(wait_child(fork_child(2,0,stack+sizeof(stack),execute,(void *)1)),"gc_boot native exec refuses inherited files");
    /* Every admitted full command rejects altered size AND direction. */
    const u64 commands[]={ORBIS_GC_PREPARE,ORBIS_GC_SUBMIT,ORBIS_GC_CLIENT,ORBIS_GC_EXCEPTION,
        ORBIS_GBASE_CLOCK,ORBIS_GBASE_GET_PSTATE,ORBIS_GBASE_SET_PSTATE,
        ORBIS_DCE_REQUEST,ORBIS_DCE_ATTRIBUTE,ORBIS_DCE_BUFFER,ORBIS_DCE_FLIP,ORBIS_DCE_EVENT_PAGE};
    unsigned char payload[128]={0};
    for(unsigned i=0;i<sizeof(commands)/sizeof(commands[0]);i++) {
        i64 fd=files[i<4?0:i<7?1:2];
        check(error(io(fd,commands[i]^0x10000,payload),25) &&
              error(io(fd,commands[i]^0x80000000,payload),25),"gc_boot altered command size and direction ENOTTY");
    }
    uint32_t query[13];for(unsigned i=0;i<13;i++) query[i]=~0U;
    check(success(io(files[1],ORBIS_GBASE_CLOCK,query)) && query[4]==27000000 &&
          zero(query,16) && zero(query+5,28) && query[12]==~0U,"gc_boot exact coherent 48 byte clock reply");
    uint32_t client[2]={0,0xa5};
    check(success(io(files[0],ORBIS_GC_CLIENT,client)) && client[0]==1 && client[1]==0xa5,"gc_boot client exact four bytes");
    client[0]=~0U;
    check(success(io(files[0],ORBIS_GC_IS_GAME_CLOSED,client)) && client[0]==0 && client[1]==0xa5,
          "gc_boot open client closed-status overwrites stale output exactly four bytes");
    check(error(io(files[0],ORBIS_GC_IS_GAME_CLOSED,(void *)1),14),"gc_boot closed-status inline copy fault");
    u64 prepare=3;
    check(success(io(files[0],ORBIS_GC_PREPARE,&prepare)) && prepare==3,"gc_boot prepare preserves input");
    client[0]=1;
    check(success(io(files[0],ORBIS_GC_EXCEPTION,client)) && client[0]==1,"gc_boot exception admission inert");
    check(error(io(files[0],ORBIS_GC_CLIENT,(void *)1),14),"gc_boot inline copy fault");
    close_fd(files[1]);close_fd(0);
    files[1]=S(5,nodes[1],0,0);
    uint32_t state[3]={~0U,~0U,0xa5};
    check(files[1]==0 && success(io(0,ORBIS_GBASE_GET_PSTATE,state)) && state[0]==0 && state[1]==0 && state[2]==0xa5,"gc_boot O_RDONLY fd zero pstate exact eight bytes");
    close_fd(files[1]);files[1]=S(5,nodes[1],2,0);
    for(unsigned value=0;value<256;value+=255) {
        state[0]=value;
        check(success(io(files[1],ORBIS_GBASE_SET_PSTATE,state)) && state[0]==value,"gc_boot pstate boundary set preserves input");
    }
    close_fd(files[1]);files[1]=S(5,nodes[1],0,0);
    check(success(io(files[1],ORBIS_GBASE_GET_PSTATE,state)) && state[0]==255 && state[1]==0,"gc_boot pstate survives close reopen");
    state[0]=256;check(error(io(files[1],ORBIS_GBASE_SET_PSTATE,state),22),"gc_boot invalid pstate rejected");
    check(success(io(files[1],ORBIS_GBASE_GET_PSTATE,state)) && state[0]==255,"gc_boot rejected pstate leaves virtual state");
    state[0]=0;check(success(io(files[1],ORBIS_GBASE_SET_PSTATE,state)),"gc_boot reset virtual pstate");
    close_fd(files[1]);files[1]=S(5,nodes[1],2,0);
    /* RAM aliases, zero fill, separation, and object lifetime after last fd. */
    i64 pages[3];
    for(unsigned i=0;i<3;i++) {
        pages[i]=C(477,0,0x4000,0x33,1,files[i],i==2?0x4000:0);
        i64 alias=C(477,0,0x4000,0x33,1,files[i],i==2?0x4000:0);
        check(success(alias) && pages[i]>0 && zero((void *)pages[i],0x4000),"gc_boot shared page starts entirely zero");
        check(error(S(74,pages[i],0x4000,5),13),"gc_boot mprotect RX denied by maximum protection");
        check(error(S(74,pages[i],0x4000,7),13),"gc_boot mprotect RWX denied by maximum protection");
        check(success(S(74,pages[i],0x4000,1)) && success(S(74,pages[i],0x4000,3)),
              "gc_boot mprotect R then RW remains allowed");
        check(error(C(477,0,0x4000,5,1,files[i],0),22),"gc_boot executable mmap rejected");
        if(alias>0 && pages[i]>0) {
            *(volatile unsigned char *)pages[i]=0x36;
            check(*(volatile unsigned char *)alias==0x36,"gc_boot RAM aliases share bytes");
            *(volatile unsigned char *)pages[i]=0;S(73,alias,0x4000,0);
        }
        check(error(C(477,0,0x4000,1,2,files[i],0),22) &&
              error(C(477,0,0x8000,1,1,files[i],0),22),"gc_boot private and oversized mappings rejected");
        check(error(C(477,0,0x4000,1,1,files[i],i==2?0x20000:0x4000),22),"gc_boot mapping offset bound");
    }
    if(failures) return 1;
    struct orbis_dce_event_page event={.port=1};
    check(success(io(files[2],ORBIS_DCE_EVENT_PAGE,&event)) && event.offset==0x14000 && event.size==0x4000 && zero(event.reserved,64),"gc_boot event area exact reply");
    i64 eventva=C(477,0,0x4000,0x33,1,files[2],event.offset);
    check(success(eventva) && zero((void *)eventva,0x4000),"gc_boot event page zero and separate");
    check(error(S(74,eventva,0x4000,5),13) && error(S(74,eventva,0x4000,7),13),
          "gc_boot event page cannot become executable");
    check(error(io(files[2],ORBIS_DCE_EVENT_PAGE,&event),16),"gc_boot duplicate event area refused");
    event.op=1;check(success(io(files[2],ORBIS_DCE_EVENT_PAGE,&event)),"gc_boot event area release");
    event.op=2;check(error(io(files[2],ORBIS_DCE_EVENT_PAGE,&event),25),"gc_boot event data unsupported");
    u64 handle=0,off=~0UL,len=0;
    dce_mode_checks(files[2]);
    dce_status_checks(files[2]);
    struct orbis_dce_request r={.op=0,.a=1,.c=1};
    check(error(io(files[2],ORBIS_DCE_REQUEST,&r),14),"gc_boot nested port copy fault rolls back");
    r.c=(u64)&handle;
    check(success(io(files[2],ORBIS_DCE_REQUEST,&r)) && handle==2,"gc_boot port one handle");
    unsigned char vblank[48];for(unsigned i=0;i<48;i++) vblank[i]=0xa5;
    r=(struct orbis_dce_request){.op=0xb,.handle=handle,.a=(u64)&vblank[4],.b=40};
    check(success(io(files[2],ORBIS_DCE_REQUEST,&r)) && zero(&vblank[4],40) &&
        vblank[0]==0xa5 && vblank[3]==0xa5 && vblank[44]==0xa5 && vblank[47]==0xa5,
        "gc_boot DCE port vblank exact inert 40 bytes without runtime");
    r.b=39;int valid=error(io(files[2],ORBIS_DCE_REQUEST,&r),22);r.b=41;
    valid &= error(io(files[2],ORBIS_DCE_REQUEST,&r),22);r.b=40;r.a=1;
    valid &= error(io(files[2],ORBIS_DCE_REQUEST,&r),14);r.handle=0;
    valid &= error(io(files[2],ORBIS_DCE_REQUEST,&r),22);
    check(valid,"gc_boot DCE port vblank size pointer and handle validation");
    r=(struct orbis_dce_request){.op=9,.handle=handle,.a=(u64)&off,.b=(u64)&len};
    check(success(io(files[2],ORBIS_DCE_REQUEST,&r)) && off==0x4000 && len==0x4000,"gc_boot label page query");
    r=(struct orbis_dce_request){.op=0x1f,.handle=handle,.a=12,.b=pages[2]+0xa0};
    check(success(io(files[2],ORBIS_DCE_REQUEST,&r)),"gc_boot full width label registration");
    r.b++;check(error(io(files[2],ORBIS_DCE_REQUEST,&r),22),"gc_boot misaligned labels refused");
    r=(struct orbis_dce_request){.op=6,.handle=handle,.a=0};
    check(success(io(files[2],ORBIS_DCE_REQUEST,&r)),"gc_boot flip rate zero");
    r.a=3;check(error(io(files[2],ORBIS_DCE_REQUEST,&r),22),"gc_boot invalid flip rate");
    r=(struct orbis_dce_request){.op=0x1f,.handle=handle,.a=2,.b=1};
    check(success(io(files[2],ORBIS_DCE_REQUEST,&r)),"gc_boot blank after resume");
    r.b=2;check(error(io(files[2],ORBIS_DCE_REQUEST,&r),22),"gc_boot malformed blank selector");
    r.a=9;r.b=1;r.c=2;check(success(io(files[2],ORBIS_DCE_REQUEST,&r)),"gc_boot pipe port mode");
    r.b=0;check(error(io(files[2],ORBIS_DCE_REQUEST,&r),22),"gc_boot pipe wrong port");
    unsigned char reply[80];
    for(unsigned op=0;op<3;op++) {
        unsigned operation=op==0?0xc:op==1?0x13:0xa,size=op==0?64:op==1?44:72;
        for(unsigned j=0;j<80;j++) reply[j]=0xa5;
        r=(struct orbis_dce_request){.op=operation,.handle=handle,.a=(u64)reply,.b=size};
        check(success(io(files[2],ORBIS_DCE_REQUEST,&r)) && reply[size]==0xa5 &&
              (op==0?zero(reply,size):op==1?*(uint32_t *)reply==1920:*(int32_t *)(reply+40)==-1),"gc_boot configuration geometry status exact nested extent");
        r.b--;check(error(io(files[2],ORBIS_DCE_REQUEST,&r),22),"gc_boot malformed nested output size");
        r.b=size;r.a=1;check(error(io(files[2],ORBIS_DCE_REQUEST,&r),14),"gc_boot nested reply copy fault");
    }
    /* Actual direct buffer query, split metadata and live object ownership. */
    struct dmem_selection selected;
    i64 dmem=dmem_select(&selected,&failed);
    struct sce_dmem_alloc_args allocation={0,selected.capacity,0x8000,0x4000,3,0};
    check(success(io(dmem,SCE_DMEM_ALLOCATE,&allocation)),"gc_boot direct allocation");
    i64 direct=C(477,0x200000000,0x8000,0x33,0x11,dmem,allocation.start);
    struct sce_vm_query q;
    check(success(direct) && C(572,direct,0,&q,sizeof(q),0,0)==0 && !failed &&
          q.start==(u64)direct && q.end==(u64)direct+0x8000 && q.offset==allocation.start &&
          q.prot==0x33 && q.mtype==3 && q.flags==0x12,"572 direct query follows live mapping");
    check(error(C(572,direct,2,&q,72,0,0),22) && error(C(572,direct,0,&q,71,0,0),22),"gc_boot query flags sizes refused");
    check(error(C(572,direct,0,1,72,0,0),14) && error(C(572,pages[2],0,&q,72,0,0),45),"gc_boot query output fault and non direct refusal");
    check(success(S(74,direct+0x4000,0x4000,0x11)) &&
          success(C(572,direct+0x4000,0,&q,72,0,0)) && q.start==(u64)direct+0x4000 &&
          q.offset==allocation.start+0x4000 && q.prot==0x11,"gc_boot query tracks split protection and offset");
    u64 attr[6]={handle,0x8000000000000000UL,0,0,0,0};
    check(success(io(files[2],ORBIS_DCE_ATTRIBUTE,attr)),"gc_boot attribute high bits and slot zero");
    attr[1]=4;check(error(io(files[2],ORBIS_DCE_ATTRIBUTE,attr),22),"gc_boot invalid attribute slot");
    struct orbis_dce_buffer b={.handle=handle,.address=direct};
    check(success(io(files[2],ORBIS_DCE_BUFFER,&b)),"gc_boot one direct buffer per request");
    b.index=8;b.attribute=1;attr[1]=1;
    check(success(io(files[2],ORBIS_DCE_ATTRIBUTE,attr)) && success(io(files[2],ORBIS_DCE_BUFFER,&b)),"gc_boot second attribute and buffer eight");
    b.index=16;check(error(io(files[2],ORBIS_DCE_BUFFER,&b),22),"gc_boot buffer index bounded");
    i64 equeue=S(362,0,0,0);
    struct {u64 ident;short filter;unsigned short flags;unsigned fflags;i64 data;u64 udata;} changes[4]={
        {0x41,-14,1,0,0,0},{0x84,-14,1,0,0,0},
        {0x7010000000000UL,-13,1,0,0,0},{0x51000000000000UL,-13,1,0,0,0}};
    check(success(equeue) && success(C(363,equeue,changes,4,0,0,0)),"gc_boot original graphics display subscriptions admitted");
    struct orbis_gc_ib ib[2]={{0xc0023f00,(uint32_t)direct,0xffffff02,0xfff00005},{0xc0023300,(uint32_t)direct+16,2,4}};
    struct orbis_gc_submit submit={3,2,(u64)ib};
    /* Content deliberately includes a WRITE_DATA label target. The kernel
     * validates the IB envelope only; neither stream nor label is touched. */
    uint32_t *stream=(void *)direct;
    stream[0]=0xc0033700;stream[1]=0x500;stream[2]=(u64)pages[2]+0xa0;stream[3]=((u64)pages[2]+0xa0)>>32;stream[4]=1;
    check(success(io(files[0],ORBIS_GC_SUBMIT,&submit)) && ib[0].high==0xffffff02 && ib[0].words==0xfff00005,"gc_boot queue three DCB CCB masked snapshot input unchanged");
    submit.queue=0;
    check(success(io(files[0],ORBIS_GC_SUBMIT,&submit)) && ib[0].high==0xffffff02 && ib[0].words==0xfff00005,
          "gc_boot title queue zero uses same bounded DCB CCB admission without changing input");
    unsigned done=0;
    check(success(io(files[0],ORBIS_GC_SUBMIT_DONE,&done)) && !done,
          "gc_boot title SubmitDone after admission produces no label or event");
    submit.count=257;check(error(io(files[0],ORBIS_GC_SUBMIT,&submit),22),"gc_boot descriptor count bounded");
    submit.count=1;submit.descriptors=1;check(error(io(files[0],ORBIS_GC_SUBMIT,&submit),14),"gc_boot descriptor copy fault");
    submit.descriptors=(u64)ib;ib[0].header=0;check(error(io(files[0],ORBIS_GC_SUBMIT,&submit),22),"gc_boot invalid IB header");
    ib[0].header=0xc0023f00;ib[0].words=0;check(error(io(files[0],ORBIS_GC_SUBMIT,&submit),22),"gc_boot zero IB length");
    ib[0].words=4;ib[0].low++;check(error(io(files[0],ORBIS_GC_SUBMIT,&submit),22),"gc_boot unaligned IB address");
    ib[0].low=0x7ff8;check(error(io(files[0],ORBIS_GC_SUBMIT,&submit),13),"gc_boot whole IB range validated");
    ib[0].low=0;check(success(S(74,direct,0x4000,0x23)) && error(io(files[0],ORBIS_GC_SUBMIT,&submit),13),"gc_boot missing GPU read refused");
    check(success(S(74,direct,0x4000,0x10)) && success(io(files[0],ORBIS_GC_SUBMIT,&submit)),"gc_boot GPU only IB accepted without CPU read");
    uint64_t flipstatus[3]={0,0,0xa5};
    struct orbis_dce_flip flip={.handle=handle,.index=0,.mode=1,.status_out=(u64)flipstatus};
    check(success(io(files[2],ORBIS_DCE_FLIP,&flip)) && flipstatus[0]==0x58 && flipstatus[1]==0 && flipstatus[2]==0xa5,"gc_boot ordinary flip accepted with exact pending reply");
    r=(struct orbis_dce_request){.op=0xa,.handle=handle,.a=(u64)reply,.b=72};
    check(success(io(files[2],ORBIS_DCE_REQUEST,&r)) && *(uint32_t *)(reply+44)==1 &&
          zero((void *)pages[2],0x4000) && zero((void *)eventva,0x4000),"gc_boot flip remains pending labels events unchanged");
    r.handle=0;r.c=1;
    check(success(io(files[2],ORBIS_DCE_REQUEST,&r)) && *(uint32_t *)(reply+44)==1,
        "gc_boot DCE Sys flip shares real pending count with bus matching port");
    r.c=0;
    check(success(io(files[2],ORBIS_DCE_REQUEST,&r)) && *(uint32_t *)(reply+44)==0,
        "gc_boot DCE Sys flip other bus has no pending flips");
    r=(struct orbis_dce_request){.op=0x12,.a=1,.b=(u64)reply,.c=40};
    check(success(io(files[2],ORBIS_DCE_REQUEST,&r)) && zero(reply,40),
        "gc_boot DCE Sys vblank query does not complete pending flip");
    struct fb_time immediate={0};
    check(C(363,equeue,0,0,changes,4,&immediate)==0 && !failed,"gc_boot accepted submits and flips post no completion events");
    close_fd(equeue);
    flip.eop=1;check(error(io(files[2],ORBIS_DCE_FLIP,&flip),25),"gc_boot EOP token request outside boot");
    const u64 controls[]={0xc0044507,0xc0044508,0xc0044509,0xc004450a,
        0xc004450b,0xc004450c,0xc004450d,0xc004450e,0xc0044514};
    for(unsigned i=0;i<sizeof(controls)/sizeof(controls[0]);i++)
        check(error(io(files[1],controls[i],state),25),"gc_boot observed unimplemented clock controls ENOTTY");
    unsigned current[21];
    r=(struct orbis_dce_request){.op=0x10};
    int mode_ok=success(io(files[2],ORBIS_DCE_REQUEST,&r));
    r=(struct orbis_dce_request){.op=0x1e,.a=(u64)current,.b=84};
    mode_ok &= success(io(files[2],ORBIS_DCE_REQUEST,&r)) && current[7]==1920 && current[18]==0;
    r=(struct orbis_dce_request){.op=0xa,.handle=handle,.a=(u64)reply,.b=72};
    mode_ok &= success(io(files[2],ORBIS_DCE_REQUEST,&r)) && *(unsigned *)(reply+44)==1 &&
        zero((void *)pages[2],0x4000) && zero((void *)eventva,0x4000);
    check(mode_ok,"gc_boot DCE mode query and finish preserve pending flips labels and event pages");
    check(success(S(73,direct,0x8000,0)) && error(C(572,direct,0,&q,72,0,0),13),"gc_boot stale direct query refused");
    close_fd(dmem);
    for(unsigned i=0;i<3;i++) {
        close_fd(files[i]);
        check(zero((void *)pages[i],0x4000),"gc_boot mappings survive last close");
        i64 fresh=S(5,nodes[i],2,0),va=C(477,0,0x4000,3,1,fresh,i==2?0x4000:0);
        *(volatile unsigned char *)pages[i]=0x42;
        check(success(va) && zero((void *)va,0x4000),"gc_boot new file RAM isolated from closed file");
        S(73,va,0x4000,0);close_fd(fresh);S(73,pages[i],0x4000,0);
    }
    S(73,eventva,0x4000,0);
    return failures;
}
