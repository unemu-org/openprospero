/* Test-only, in-memory Mbus handle registry for the isolated AudioOut client.
 * SysCore supplies the actual Mbus service in S24. Here only READ methods
 * ce110007 (register a handle) and ce11000a (remove one) are admitted. No
 * devices, routing, focus, notifications or audio service replies are faked.
 * The ORIGINAL audiod remains the sole producer of AudioOut port results. */
#include "freebsd_test.h"
typedef unsigned int uint32_t;
typedef int int32_t;
typedef u64 uint64_t;
#define __offsetof __builtin_offsetof
#include <compat/sce/sce_ipmi.h>
static unsigned char server[256],sessions[8][256];
static struct { uint32_t kind,handle,pid,session; } handles[16];
static unsigned adds,removes,nsessions,unknown;
static void snapshot(void) {
    unsigned counts[3]={adds,removes,unknown};
    i64 fd=S(5,"/tmp/ajm-mbus-counts",0x601,0600);
    if(!success(fd) || S(4,fd,counts,sizeof(counts))!=(i64)sizeof(counts)) sys_exit(89);
    close_fd(fd);
}
static int call(unsigned op,int kid,void *args,u64 size,int *result) {
    return !success(C(622,op,kid,result,args,size,0));
}
static uint32_t word(const unsigned char *p) { uint32_t n;__builtin_memcpy(&n,p,4);return n; }
static int apply(uint32_t session,uint32_t method,const unsigned char *p,unsigned n) {
    unsigned i;
    if(method==0xce110007 && n==28) {
        uint32_t pid=word(p+24),handle=word(p+4),kind=word(p);
        if(!pid || !handle) return -22;
        for(i=0;i<16;i++) if(handles[i].handle==handle && handles[i].pid==pid) return -17;
        for(i=0;i<16;i++) if(!handles[i].handle) {
            handles[i].kind=kind;handles[i].handle=handle;handles[i].pid=pid;
            handles[i].session=session;adds++;return 0;
        }
        return -28;
    }
    if(method==0xce11000a && n==12) {
        for(i=0;i<16;i++) if(handles[i].kind==word(p) && handles[i].handle==word(p+4) &&
                              handles[i].pid==word(p+8)) {
            handles[i].handle=0;removes++;return 0;
        }
        return -2;
    }
    char hex[9];for(unsigned j=0;j<8;j++)hex[j]="0123456789abcdef"[(method>>(28-4*j))&15];hex[8]=0;
    out("unexpected Mbus method ");out(hex);out("\n");
    unknown++;check(0,"ajm_mbus unexpected method");return -78;
}
int main(long *ap) {
    (void)ap;(void)same;(void)error;
    struct sce_ipmi_server_config cfg={.size=0x38,.input_size=4096,.output_size=4096,
        .flags={0,1,0},.handler=1};
    struct sce_ipmi_create create={(u64)server,(u64)"SceMbusIpc",(u64)&cfg};
    int kid=-1,result=-1;
    if(call(0,-1,&create,sizeof(create),&kid)) return 81;
    snapshot();out("AJM-MBUS-READY\n");
    for(;;) {
        unsigned char data[4096];struct sce_ipmi_control ctl={0};
        struct sce_ipmi_receive rx={(u64)data,sizeof(data),(u64)&ctl,0};
        if(call(0x201,kid,&rx,sizeof(rx),&result)) return 82;
        if(ctl.kind==1) {
            if(nsessions==8) return 83;
            struct sce_ipmi_session_config sc={16,0};
            struct sce_ipmi_session session={(u64)sessions[nsessions++],(u64)&sc};
            int id=-1,zero=0;
            if(call(4,-1,&session,sizeof(session),&id) || call(0x212,ctl.kid,&zero,4,&result)) return 84;
        } else if(ctl.kind==0x8041 || ctl.kind==0x8051) {
            if(ctl.size<28 || word(data+16)!=1 || word(data+20)!=0 ||
               word(data+24)>ctl.size-28) return 85;
            int rc=apply(ctl.kid,word(data+12),data+28,word(data+24));snapshot();
            struct sce_ipmi_reply reply={rc,0,0,ctl.kind==0x8041,0};
            if(call(0x232,ctl.kid,&reply,sizeof(reply),&result)) return 86;
        } else if(ctl.kind==3) {
            int zero=0;if(call(0x222,ctl.kid,&zero,4,&result)) return 87;
            snapshot();
        } else if(ctl.kind==0xa0) {
            /* Native IPMI client-death notification: release its owned
             * session, then continue serving the next original client. */
            for(unsigned i=0;i<16;i++) if(handles[i].handle && handles[i].session==ctl.kid) {
                handles[i].handle=0;removes++;
            }
            snapshot();if(call(5,ctl.kid,0,0,&result)) return 88;
        } else if(ctl.kind!=0xb0) return 90; /* ordinary dispatcher wake */
    }
}
