/* Test-only KLD authors neutral attachment in this isolated test jail. */
#include "freebsd_test.h"
typedef __UINT8_TYPE__ uint8_t;
typedef __UINT16_TYPE__ uint16_t;
typedef __INT16_TYPE__ int16_t;
typedef __UINT32_TYPE__ uint32_t;
typedef __UINT64_TYPE__ uint64_t;
typedef __INT32_TYPE__ int32_t;
#include <compat/sce/sce_hid.h>
/* The harness installs this authored probe at the existing system-profile
 * fixture path, refuses to overwrite it, and removes it on every exit. */
static int controls(uint32_t base)
{
    i64 fd=S(5,"/dev/hid",0,0),peer=S(5,"/dev/hid",0,0);
    check(success(fd) && success(peer),"HID system profile opens control clients");
    if(failures) return 1;
    /* Independent ABI oracle: the scanner's type2 allocator uses this base. */
    struct sce_hid_port_request port={SCE_HID_PAD_KEY,base},saved=port;
    check(success(S(54,fd,SCE_HID_CONNECT_PORT,&port)) && same(&port,&saved,8) &&
          success(S(54,peer,SCE_HID_CONNECT_PORT,&port)),"HID system Pad route is idempotent and keeps input unchanged");
    port.port+=SCE_HID_PAD_PORTS-1;
    check(success(S(54,fd,SCE_HID_CONNECT_PORT,&port)),"HID system admits the last sourced Pad port slot");
    port.port++;
    check(error(S(54,fd,SCE_HID_CONNECT_PORT,&port),22),"HID system refuses out of range Pad port");
    port.port=3;
    check(error(S(54,fd,SCE_HID_DISCONNECT_PORT,&port),22),"HID system refuses class selector as encoded port");
    port.port=0x10010000;
    check(error(S(54,fd,SCE_HID_CONNECT_PORT,&port),22),"HID system refuses the unsourced Move port family");
    port.port=base;port.device_id=1;
    check(error(S(54,fd,SCE_HID_CONNECT_PORT,&port),19),"HID system refuses parent key for logical route");
    port.device_id=SCE_HID_PAD_KEY;
    check(success(S(54,peer,SCE_HID_DISCONNECT_PORT,&port)) &&
          success(S(54,fd,SCE_HID_DISCONNECT_PORT,&port)),"HID system route cleanup is shared and idempotent");
    /* Controller registration belongs to peer, control uses fd. This checks
     * the cross-fd lookup; the host test also uses a separate title image. */
    struct sce_hid_registration registration={~0U,3,0};
    i64 handle=S(54,peer,SCE_HID_REGISTER,&registration);
    check(success(handle),"HID target fd creates a registration");
    struct sce_hid_handle_request route={(int32_t)S(20,0,0,0),(uint32_t)handle,base};
    struct sce_hid_handle_request route_saved=route;
    check(error(S(54,fd,0x800c480a,&route),19),"HID handle cannot bind an unrouted port");
    check(success(S(54,fd,SCE_HID_CONNECT_PORT,&port)) &&
          success(S(54,fd,0x800c480a,&route)) && same(&route,&route_saved,12) &&
          success(S(54,fd,0x800c480a,&route)),"HID handle binds another fd with exact input and idempotence");
    struct { u64 before;struct sce_hid_raw_sample samples[2];u64 after; } arena;
    for(unsigned i=0;i<sizeof(arena);i++) ((unsigned char *)&arena)[i]=0xa5;
    uint32_t key[3]={0xa5a5a5a5,0,0xa5a5a5a5},conversion[3]={0xa5a5a5a5,0,0xa5a5a5a5};
    struct sce_hid_read_request read={(uint32_t)handle,0xa5a5a5a5,(u64)arena.samples,2,
        0xa5a5a5a5,(u64)&key[1],(u64)&conversion[1],0,0xa5a5a5a5},read_saved=read;
    struct sce_hid_read_request bad=read;bad.conversion=1;
    check(error(S(54,peer,0x8030482e,&bad),14),"HID raw nested scalar fault preserves history");
    i64 count=S(54,peer,0x8030482e,&read);
    int raw_ok=success(count) && count==1 && same(&read,&read_saved,48) && key[1]==2 && conversion[1]==1 &&
        arena.samples[0].timestamp>0 && arena.samples[0].buttons==0 && arena.samples[0].opaque8==0 &&
        arena.before==0xa5a5a5a5a5a5a5a5 && arena.after==arena.before;
    for(unsigned i=0;i<4;i++) raw_ok &= arena.samples[0].sticks[i]==128;
    for(unsigned i=20;i<168;i++) raw_ok &= ((unsigned char *)&arena.samples[0])[i]==0;
    for(unsigned i=168;i<336;i++) raw_ok &= ((unsigned char *)arena.samples)[i]==0xa5;
    raw_ok &= key[0]==0xa5a5a5a5 && key[2]==key[0] && conversion[0]==key[0] && conversion[2]==key[0];
    check(raw_ok,"HID raw exact 168 byte stride key conversion and neutral payload guards");
    count=S(54,peer,0x8030482e,&read);
    check(success(count) && count==0 && key[1]==2,"HID raw empty history retains attached device key");
    check(error(S(54,fd,0x8030482e,&read),9),"HID raw cannot borrow another fd registration");
    read.count=65;
    check(error(S(54,peer,0x8030482e,&read),22),"HID raw refuses oversized count");
    read.count=1;read.flags=3;
    check(error(S(54,peer,0x8030482e,&read),22),"HID raw diagnostic flags remain unsupported");
    read.flags=2;count=S(54,peer,0x8030482e,&read);
    check(success(count) && count==0,"HID raw ordinary flags two accepted");
    read.flags=4;count=S(54,peer,0x8030482e,&read);
    check(success(count) && count==0,"HID raw ordinary flags four accepted");
    check(error(S(54,peer,0x8030482e,1),14),"HID raw outer pointer fault");
    route.pid=0;
    check(error(S(54,fd,0x800c480a,&route),22),"HID handle refuses invalid target PID");
    route=route_saved;route.handle++;
    check(error(S(54,fd,0x800c480a,&route),9),"HID handle refuses unknown registration");
    route=route_saved;route.value=0x10010000;
    check(error(S(54,fd,0x800c480a,&route),22),"HID handle refuses unsourced port family");
    route.value=0;
    check(success(S(54,fd,0x800c480d,&route)),"HID handle retains sourced state zero");
    route.value=1;
    check(success(S(54,fd,0x800c480d,&route)),"HID handle retains sourced state one");
    route.value=2;
    check(error(S(54,fd,0x800c480d,&route),22) &&
          error(S(54,fd,0x800c480b,&route),22),"HID handle refuses unsourced state and disconnect tuple");
    route.value=~0U;
    check(success(S(54,fd,0x800c480b,&route)) &&
          success(S(54,fd,0x800c480b,&route)),"HID handle disconnect is idempotent");
    count=S(54,peer,0x8030482e,&read);
    check(success(count) && count==0 && key[1]==0,"HID raw disconnect publishes zero key without samples");
    check(error(S(54,fd,0x800c480a,1),14) && error(S(54,fd,0x800c480b,1),14) &&
          error(S(54,fd,0x800c480d,1),14),"HID handle controls reject bad outer pointers");
    struct sce_hid_unregistration unregister={3,(uint32_t)handle};
    check(success(S(54,peer,SCE_HID_UNREGISTER,&unregister)) &&
          error(S(54,fd,0x800c480b,&route),9),"HID unregister revokes system handle control");
    handle=S(54,peer,SCE_HID_REGISTER,&registration);
    check(success(handle),"HID target creates another registration");
    route.handle=(uint32_t)handle;
    close_fd(peer);peer=-1;
    check(error(S(54,fd,0x800c480b,&route),9),"HID final target fd close revokes registrations");
    peer=S(5,"/dev/hid",0,0);
    check(success(peer),"HID system reopens a control fd");
    struct sce_hid_vibration_request vibration={SCE_HID_PAD_KEY,1};
    check(success(S(54,fd,SCE_HID_DISABLE_VIBRATION,&vibration)),"HID system stores vibration disable policy");
    vibration.disabled=0;
    check(success(S(54,peer,SCE_HID_DISABLE_VIBRATION,&vibration)),"HID system clears vibration disable policy");
    vibration.disabled=2;
    check(error(S(54,fd,SCE_HID_DISABLE_VIBRATION,&vibration),22),"HID system refuses unsourced vibration value");
    check(error(S(54,fd,SCE_HID_CONNECT_PORT,1),14) &&
          error(S(54,fd,SCE_HID_DISABLE_VIBRATION,1),14),"HID system controls reject bad outer pointers");
    u64 battery=0xa5a5a5a5a5a5a5a5;
    struct sce_hid_device_request query={SCE_HID_PAD_KEY,1,(u64)&battery};
    check(error(S(54,fd,SCE_HID_BATTERY,&query),19) && battery==0xa5a5a5a5a5a5a5a5,
          "HID system battery reply remains unsourced with valid key and untouched output");
    close_fd(peer);close_fd(fd);
    return failures;
}
int main(u64 *initial)
{
    if (initial[0]>1 && ((const char *)initial[2])[0]=='c') {
        controls(0x10020000);
        return controls(0x10000000);
    }
    if (initial[0] > 1) {
        u64 elapsed;
        struct sce_hid_idle_request idle={(u64)&elapsed,3,0};
        check(error(S(54,63,SCE_HID_IDLE,&idle),9),"HID Sony exec invalidates inherited client");
        close_fd(63);
        i64 fresh=S(5,"/dev/hid",0,0);
        check(success(fresh) && success(S(54,fresh,SCE_HID_IDLE,&idle)),"HID new image opens a fresh client");
        check(success(S(90,fresh,63,0)),"HID prepares inherited fd for native exec");
        if(failures) return 1;
        const char *argv[]={"hid_native","inherited",0};
        S(59,"/root/orbis/hid_native",argv,0);
        out("FAIL HID native exec returned\n");return 1;
    }
    i64 fd=S(5,"/dev/hid",0,0), second=S(5,"/dev/hid",0,0);
    check(success(fd) && success(second),"HID attached pad permits independent opens");
    if(failures) return 1;
    struct sce_hid_port_request port={SCE_HID_PAD_KEY,SCE_HID_PAD_PORT_BASE};
    struct sce_hid_vibration_request vibration={SCE_HID_PAD_KEY,1};
    check(error(S(54,fd,SCE_HID_CONNECT_PORT,&port),1) &&
          error(S(54,fd,SCE_HID_DISCONNECT_PORT,&port),1) &&
          error(S(54,fd,SCE_HID_DISABLE_VIBRATION,&vibration),1),
          "HID title cannot mutate shared Pad routes or vibration policy");
    struct sce_hid_handle_request denied={(int32_t)S(20,0,0,0),1,0};
    check(error(S(54,fd,0x800c480a,&denied),1) &&
          error(S(54,fd,0x800c480b,&denied),1) &&
          error(S(54,fd,0x800c480d,&denied),1),"HID title cannot control process handle routes or states");
    unsigned char arena[512];
    struct sce_hid_pad_info info;
    struct sce_hid_device_request query={SCE_HID_PAD_KEY,0xa5a5a5a5,(u64)arena};
    int metadata_ok=1;
    for(unsigned fill=0;fill<2;fill++) {
        unsigned char value=fill ? 0x5a : 0xa5;
        for(unsigned i=0;i<512;i++) arena[i]=value;
        metadata_ok &= success(S(54,fd,SCE_HID_DEVICE_INFO,&query));
        for(unsigned i=0;i<64;i++) ((unsigned char *)&info)[i]=arena[i];
        metadata_ok &= info.type==1 && info.device_id==SCE_HID_PAD_KEY &&
            info.vendor==0x054c && info.product==0x05c4 && info.flags==0x1b7;
        for(unsigned i=64;i<512;i++) metadata_ok &= arena[i]==value;
        for(unsigned i=0;i<512;i++) arena[i]=value;
        metadata_ok &= success(S(54,fd,SCE_HID_CALIBRATION,&query));
        struct sce_hid_pad_calibration cal;
        for(unsigned i=0;i<42;i++) ((unsigned char *)&cal)[i]=arena[i];
        metadata_ok &= cal.speed_plus>0 && cal.speed_minus>0;
        for(unsigned i=0;i<3;i++) metadata_ok &= cal.gyro_plus[i]>cal.gyro_bias[i] &&
            cal.gyro_minus[i]<cal.gyro_bias[i] && cal.accel_plus[i]>0 && cal.accel_minus[i]<0;
        for(unsigned i=42;i<512;i++) metadata_ok &= arena[i]==value;
    }
    check(metadata_ok,"HID measured 64/42 byte extents and valid synthetic calibration");
    for(unsigned i=0;i<512;i++) arena[i]=0xa5;
    check(success(S(54,fd,0x80104831,&query)),"HID dedicated Pad calibration ratios available by logical key");
    struct sce_hid_calibration_ratios ratios;
    for(unsigned i=0;i<10;i++) ((unsigned char *)&ratios)[i]=arena[i];
    int ratio_ok=ratios.opaque0==0 && ratios.gyro_numerator==540 && ratios.gyro_denominator==8192 &&
        ratios.accel_numerator==1 && ratios.accel_denominator==8192;
    for(unsigned i=10;i<512;i++) ratio_ok &= arena[i]==0xa5;
    check(ratio_ok,"HID dedicated calibration finite nominal ratios and assumed ten byte extent");
    query.device_id=1;
    check(error(S(54,fd,0x80104831,&query),19),"HID dedicated calibration refuses parent key");
    query.device_id=SCE_HID_PAD_KEY;query.address=1;
    check(error(S(54,fd,0x80104831,&query),14),"HID dedicated calibration nested fault");
    query.address=(u64)arena;
    struct sce_hid_registration registration={3,~0U,0};
    check(error(S(54,fd,SCE_HID_REGISTER,&registration),22),"HID swapped raw registration tuple refused");
    registration=(struct sce_hid_registration){~0U,3,0};
    i64 handle=S(54,fd,SCE_HID_REGISTER,&registration);
    check(success(handle) && handle>SCE_HID_PAD_KEY,"HID registration returns a distinct positive handle");
    query.device_id=(unsigned)handle;
    for(unsigned i=0;i<512;i++) arena[i]=0xa5;
    check(success(S(54,fd,SCE_HID_CONTROLLER_INFO,&query)) && same(arena,&info,64) &&
          arena[64]==0xa5,"HID own handle resolves to the same logical metadata");
    check(error(S(54,second,SCE_HID_CONTROLLER_INFO,&query),9),"HID registrations cannot be borrowed through another fd");
    query.address=1;
    check(error(S(54,fd,SCE_HID_CONTROLLER_INFO,&query),14),"HID controller info nested fault");
    struct sce_hid_unregistration unregistration={3,(unsigned)handle};
    check(success(S(54,fd,SCE_HID_UNREGISTER,&unregistration)) &&
          error(S(54,fd,SCE_HID_UNREGISTER,&unregistration),9) &&
          error(S(54,fd,SCE_HID_CONTROLLER_INFO,&query),9),"HID close revokes registration without recycling it");
    query.device_id=SCE_HID_PAD_KEY;
    check(error(S(54,fd,SCE_HID_DEVICE_INFO,&query),14) &&
          error(S(54,fd,SCE_HID_CALIBRATION,&query),14),"HID device metadata nested faults");
    u64 buffer[3]={0xa5a5a5a5a5a5a5a5,~0UL,0x5a5a5a5a5a5a5a5a};
    struct sce_hid_idle_request idle={(u64)&buffer[1],3,0xa5a5a5a5}, original=idle;
    check(success(S(54,fd,SCE_HID_IDLE,&idle)) && same(&idle,&original,sizeof(idle)) &&
        buffer[1]!=~0UL && buffer[0]==0xa5a5a5a5a5a5a5a5 && buffer[2]==0x5a5a5a5a5a5a5a5a,
        "HID idle writes exactly eight nested bytes and ignores padding");
    u64 before=buffer[1];
    check(success(S(54,second,SCE_HID_IDLE,&idle)) && buffer[1]>=before,
        "HID clients query the same monotonic idle state");
    idle.address=1;
    check(error(S(54,fd,SCE_HID_IDLE,&idle),14) && error(S(54,fd,SCE_HID_IDLE,1),14),
        "HID attached idle bad nested and outer pointers return EFAULT");
    idle.address=(u64)&buffer[1];idle.selector=2;
    check(error(S(54,fd,SCE_HID_IDLE,&idle),22),"HID attached unknown idle selector refused");
    struct sce_hid_privilege_request privilege={3,1};
    check(error(S(54,fd,SCE_HID_PRIVILEGE,&privilege),1),"HID attachment grants no privilege to a title");
    close_fd(second);
    idle.selector=3;
    check(success(S(54,fd,SCE_HID_IDLE,&idle)),"HID another client close preserves pad state");
    check(success(S(90,fd,63,0)),"HID prepares surviving fd for Sony exec");
    close_fd(fd);
    if(failures) return 1;
    const char *argv[]={"hid_pad","exec",0};
    S(59,"/root/orbis/hid_pad",argv,0);
    out("FAIL HID Sony exec returned\n");return 1;
}
