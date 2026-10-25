/* Optional focused original-proxy launch, inside the Sony jail. No SysCore.
 * Build with build_native + native_crt.S + fork_child.S. Keep an actual fd-3
 * UMD socket peer open, without sending work/events. Logs go to /tmp.
 * t2-uvd-vce-boot.md records the required CPU and private firmware staging. */
#include "freebsd_test.h"
static unsigned char child_stack[65536] __attribute__((aligned(16384)));
extern i64 fork_child(i64,i64,void *,int (*)(void *),void *);
static int pair[2];
static i64 peers[2],pids[2];
static void number(u64 n) {
    char buf[24];unsigned i=sizeof(buf);buf[--i]=0;
    do {buf[--i]='0'+n%10;n/=10;} while(n);
    out(buf+i);
}
static int launch(void *arg) {
    unsigned index=(u64)arg;
    const char *path=index?"/system/sys/SceVencProxy.elf":"/system/sys/SceVdecProxy.elf";
    char *args[]={(char *)path,0},*env[]={0};
    for(unsigned i=0;i<index;i++) close_fd(peers[i]);
    close_fd(pair[0]);
    if(!success(S(90,pair[1],3,0))) return 1;
    if(pair[1]!=3) close_fd(pair[1]);
    i64 log=S(5,index?"/tmp/codec-venc.log":"/tmp/codec-vdec.log",0x601,0600);
    if(!success(log)) return 2;
    S(90,log,1,0);S(90,log,2,0);if(log>3) close_fd(log);
    S(59,path,args,env);return 3;
}
int main(long *ap) {
    (void)ap;(void)same;(void)error;
    for(unsigned i=0;i<2;i++) {
        if(!success(C(135,1,1,0,pair,0,0))) return 1;
        pids[i]=fork_child(2,0,child_stack+sizeof(child_stack),launch,(void *)(u64)i);
        close_fd(pair[1]);peers[i]=pair[0];
        if(pids[i]<=0) return 2;
        out(i?"venc-pid=":"vdec-pid=");number(pids[i]);out("\n");
    }
    struct fb_time delay={30,0};S(240,&delay,0,0);
    for(unsigned i=0;i<2;i++) {
        int status=0;
        i64 result=C(7,pids[i],&status,1,0,0,0);
        check(result==0 && !failed,i?"codec_proxy original Venc alive after 30s":"codec_proxy original Vdec alive after 30s");
        S(37,pids[i],9,0);C(7,pids[i],&status,0,0,0,0);close_fd(peers[i]);
    }
    return failures;
}
