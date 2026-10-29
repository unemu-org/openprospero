/* Test-only KLD authors neutral attachment in this isolated test jail. */
#include "freebsd_test.h"
typedef __UINT8_TYPE__ uint8_t;
typedef __UINT32_TYPE__ uint32_t;
typedef __UINT64_TYPE__ uint64_t;
typedef __INT32_TYPE__ int32_t;
#include <compat/sce/sce_hid.h>
int main(u64 *initial)
{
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
