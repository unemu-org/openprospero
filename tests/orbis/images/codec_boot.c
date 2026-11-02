/* Own Sony codec boot fixture. No codec execution or original firmware. */
#include "freebsd_test.h"
#include "dmem_select.h"
typedef unsigned int uint32_t;
typedef int int32_t;
typedef u64 uint64_t;
typedef unsigned char uint8_t;
#define __offsetof(type, field) __builtin_offsetof(type, field)
#include <compat/orbis/dev/uvd/codec.h>
#include <compat/sce/sce_net.h>
static int peers[2];
static i64 parent_pid;
static i64 files[2];
static unsigned char stack[65536] __attribute__((aligned(16384)));
extern i64 fork_child(i64,i64,void *,int (*)(void *),void *);
static i64 io(i64 fd,u64 cmd,void *p) { return S(54,fd,cmd,p); }
static int zero(const void *p,u64 size) {
    const unsigned char *b=p;for(u64 i=0;i<size;i++) if(b[i]) return 0;return 1;
}
static int wait_child(i64 pid) {
    int status=-1;return pid>0 && C(7,pid,&status,0,0,0,0)==pid && !failed && status==0;
}
static int inherited(void *arg) {
    int pid=0;
    if(!success(io(peers[0],SCE_LOCAL_PEER_PID,&pid)) || pid!=parent_pid) return 2;
    for(unsigned i=0;i<2;i++) {
        uint32_t value=0;
        i64 result=io(files[i],i?ORBIS_VCE_VERSION:ORBIS_UVD_VERSION,&value);
        if((i64)arg ? !success(result) : !error(result,1)) return 1;
    }
    return 0;
}
static int execute(void *arg) {
    char *sony[]={"codec_boot","inherited",0},*native[]={"codec_boot_native","inherited",0},*env[]={0};
    S(59,(i64)arg ? "/root/orbis/codec_boot_native" : "/root/orbis/codec_boot",(i64)arg ? native : sony,env);
    return 1;
}
int main(long *ap) {
    (void)same;
    if(ap[0]>1) {
        uint32_t value;
        return !(error(io(3,ORBIS_UVD_VERSION,&value),1) && error(io(4,ORBIS_VCE_VERSION,&value),1));
    }
    parent_pid=S(20,0,0,0);
    /* Peer PID is the connection-time parent, even in a copying child. */
    check(success(C(135,1,1,0,peers,0,0)),"codec_boot native Unix socketpair");
    uint32_t enable=1;struct { int32_t pid; uint32_t guard; } peer={0,0xa5};
    check(success(io(peers[0],SCE_LOCAL_PEER_ENABLE,&enable)) &&
          success(io(peers[1],SCE_LOCAL_PEER_PID,&peer.pid)) && peer.pid==parent_pid && peer.guard==0xa5,
          "codec_boot local peer PID is real and exact width");
    enable=0;check(error(io(peers[0],SCE_LOCAL_PEER_ENABLE,&enable),22) &&
          error(io(peers[0],SCE_LOCAL_PEER_PID,(void *)1),14),"codec_boot local peer malformed controls and pointer");
    i64 unconnected=S(97,1,1,0),inet=S(97,2,1,0);
    check(error(io(unconnected,SCE_LOCAL_PEER_PID,&peer.pid),57) &&
          error(io(inet,SCE_LOCAL_PEER_PID,&peer.pid),45),"codec_boot peer query preserves unconnected and foreign socket errors");
    close_fd(unconnected);close_fd(inet);
    /* Keep codec descriptors at the expected exec-test slots 3 and 4. */
    S(90,peers[0],20,0);S(90,peers[1],21,0);close_fd(peers[0]);close_fd(peers[1]);peers[0]=20;peers[1]=21;
    files[0]=S(5,"/dev/uvd",2,0);files[1]=S(5,"/dev/vce",2,0);
    check(files[0]==3 && files[1]==4,"codec_boot Sony opens both nodes");
    if(failures) return 1;
    check(wait_child(fork_child(2,0,stack+sizeof(stack),inherited,0)),"codec_boot copying fork refuses inherited admission");
    check(wait_child(fork_child(251,0x34,stack+sizeof(stack),inherited,(void *)1)),"codec_boot RFMEM shares admission");
    check(wait_child(fork_child(2,0,stack+sizeof(stack),execute,0)),"codec_boot Sony exec invalidates admission");
    check(wait_child(fork_child(2,0,stack+sizeof(stack),execute,(void *)1)),"codec_boot native exec invalidates admission");
    uint32_t version[2]={0,0xa5};u64 base[2]={0,0xa5};
    check(success(io(files[0],ORBIS_UVD_VERSION,version)) && version[0]==0x20000 && version[1]==0xa5,"codec_boot UVD exact version width");
    check(success(io(files[0],ORBIS_UVD_BASE,base)) && base[0]==ORBIS_UVD_HEAP && base[1]==0xa5,"codec_boot UVD aligned heap hint width");
    check(success(io(files[1],ORBIS_VCE_VERSION,version)) && version[0]==0x700 && version[1]==0xa5,"codec_boot VCE exact version width");
    check(success(io(files[0],ORBIS_UVD_START,0)) && success(io(files[0],ORBIS_UVD_START,0)),"codec_boot UVD idempotent idle start");
    const u64 cmds[]={ORBIS_UVD_VERSION,ORBIS_UVD_BASE,ORBIS_UVD_START,ORBIS_UVD_STOP,
        ORBIS_VCE_VERSION,ORBIS_VCE_CONFIG,ORBIS_VCE_EVENT,ORBIS_VCE_UNEVENT,ORBIS_VCE_STOP,ORBIS_VCE_SCANIN};
    unsigned char payload[128]={0};
    for(unsigned i=0;i<sizeof(cmds)/sizeof(cmds[0]);i++) {
        i64 fd=files[i<4?0:1];
        check(error(io(fd,cmds[i]^0x10000,payload),25) && error(io(fd,cmds[i]^0x40000000,payload),25),"codec_boot altered command size and direction refused");
    }
    check(error(io(files[0],ORBIS_UVD_VERSION,(void *)1),14) && error(io(files[1],ORBIS_VCE_CONFIG,(void *)1),14),"codec_boot inline pointers fault");
    for(unsigned i=0;i<2;i++) {
        check(error(C(477,0,0x4000,3,1,files[i],0),22),"codec_boot codec fd mmap refused");
        check(error(S(3,files[i],payload,1),19) && error(S(4,files[i],payload,1),19),"codec_boot read write unsupported");
    }
    struct orbis_vce_event event={.handle=-1};
    check(error(io(files[1],ORBIS_VCE_EVENT,&event),22),"codec_boot VCE event requires configuration");
    struct orbis_vce_config config={0};
    check(error(io(files[1],ORBIS_VCE_CONFIG,&config),22),"codec_boot malformed VCE configuration");
    i64 firmware=C(477,0,0x108000,0x33,0x1002,-1,0);
    check(success(firmware),"codec_boot caller allocates firmware RAM");
    if(failures) return 1;
    config.address=firmware;config.word[4]=0x1000;config.word[5]=0x101000;
    config.word[6]=64;config.word[7]=8;config.word[8]=0xca58;config.word[14]=2;
    ((volatile unsigned char *)firmware)[0]=0xa5;
    check(success(io(files[1],ORBIS_VCE_CONFIG,&config)) && ((volatile unsigned char *)firmware)[0]==0xa5,"codec_boot valid inert VCE configuration preserves RAM");
    config.word[8]=0x100001;
    check(error(io(files[1],ORBIS_VCE_CONFIG,&config),22),"codec_boot firmware extent bounded");config.word[8]=0xca58;
    config.address=1;
    check(error(io(files[1],ORBIS_VCE_CONFIG,&config),22),"codec_boot firmware alignment validated");config.address=firmware;
    check(success(io(files[1],ORBIS_VCE_EVENT,&event)) && event.handle==0 &&
          success(io(files[1],ORBIS_VCE_EVENT,&event)),"codec_boot idle event handle repeatable");
    event.selector=1;check(error(io(files[1],ORBIS_VCE_EVENT,&event),22),"codec_boot unknown event selector refused");event.selector=0;
    u64 regions[13];for(unsigned i=0;i<13;i++) regions[i]=~0UL;
    check(success(io(files[1],ORBIS_VCE_SCANIN,regions)) && zero(regions,96) && regions[12]==~0UL,"codec_boot exact empty scanin regions");
    struct kev { u64 ident; short filter; unsigned short flags; unsigned fflags; i64 data; void *udata; };
    i64 queue=S(362,0,0,0);struct kev changes[2]={{0,-16,1,0,0,0},{0,-17,1,0,0,0}},events[2];
    check(success(queue) && C(363,queue,changes,2,0,0,0)==0 && !failed,"codec_boot both idle completion subscriptions accepted");
    for(unsigned i=0;i<128;i++) payload[i]=0xff;
    check(error(io(files[0],0x80188308,payload),25) && error(io(files[1],0xc0308403,payload),25),"codec_boot decode encode submissions rejected without nested access");
    struct fb_time timeout={0,0};
    check(C(363,queue,0,0,events,2,&timeout)==0 && !failed,"codec_boot rejected submissions produce no completions");
    i64 duplicate=S(41,files[1],0,0);close_fd(files[1]);files[1]=duplicate;
    check(success(io(duplicate,ORBIS_VCE_SCANIN,regions)),"codec_boot duplicate retains configuration after close");
    i64 fresh=S(5,"/dev/vce",2,0);
    check(error(io(fresh,ORBIS_VCE_SCANIN,regions),22),"codec_boot new open has independent admission");close_fd(fresh);
    uint32_t handle=1;check(error(io(files[1],ORBIS_VCE_UNEVENT,&handle),22),"codec_boot invalid event handle refused");
    handle=0;check(success(io(files[1],ORBIS_VCE_UNEVENT,&handle)) && error(io(files[1],ORBIS_VCE_UNEVENT,&handle),22),"codec_boot event release state");
    check(success(io(files[1],ORBIS_VCE_STOP,&handle)) && error(io(files[1],ORBIS_VCE_SCANIN,regions),22),"codec_boot VCE stop invalidates configuration");
    check(success(io(files[0],ORBIS_UVD_STOP,0)),"codec_boot UVD idle stop");
    /* DCE closes before a real direct map, matching original VencProxy. */
    i64 dce=S(5,"/dev/dce",2,0);struct orbis_codec_scanin scan,again;
    check(success(dce) && success(io(dce,ORBIS_DCE_SCANIN,&scan)) && scan.size==0x4000 &&
          zero(scan.reserved,16) && scan.pad==0,"codec_boot DCE owned scanin layout");
    check(error(io(dce,ORBIS_DCE_SCANIN^0x10000,&again),25) && error(io(dce,ORBIS_DCE_SCANIN^0x40000000,&again),25),"codec_boot DCE scanin full command identity");
    close_fd(dce);dce=S(5,"/dev/dce",2,0);
    check(success(io(dce,ORBIS_DCE_SCANIN,&again)) && same(&scan,&again,sizeof(scan)),"codec_boot scanin stable across DCE close");close_fd(dce);
    struct dmem_selection selected;
    i64 dmem=dmem_select(&selected,&failed);
    i64 mapping=C(477,0,scan.size,0x11,1,dmem,scan.token);
    check(success(mapping) && zero((void *)mapping,scan.size),"codec_boot scanin maps owned zero RAM after DCE close");
    u64 release[2]={scan.token,scan.size};
    check(error(io(dmem,0x80108002,release),16),"codec_boot scanin reserved until domain exit");
    if(mapping>=0 && (u64)mapping>0x4000) S(73,mapping,scan.size,0);
    close_fd(peers[0]);close_fd(peers[1]);close_fd(dmem);close_fd(queue);close_fd(files[0]);close_fd(files[1]);S(73,firmware,0x108000,0);
    return failures;
}
