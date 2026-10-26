/* Focused original audiod launch in the Sony jail. No SysCore, no S24.
 * UMD fd 3 is a real idle socket with a retained peer. Launch the original
 * AudioOut client only after audiod has published its IPMI service. */
#include "freebsd_test.h"
static unsigned char stack[65536] __attribute__((aligned(16384)));
extern i64 fork_child(i64,i64,void *,int (*)(void *),void *);
static int pair[2];
static int launch(void *arg) {
    const char *path=(u64)arg==2 ? "/root/orbis/ajm_mbus" :
        arg ? "/root/orbis/ajm_audio_public" : "/system/sys/orbis_audiod.elf";
    char *args[]={(char *)path,(u64)arg==3 ? "psm" : 0,0},*env[]={0};
    close_fd(pair[0]);
    if(!arg) {if(!success(S(90,pair[1],3,0))) return 81;if(pair[1]!=3) close_fd(pair[1]);}
    else close_fd(pair[1]);
    i64 log=S(5,(u64)arg==2 ? "/tmp/ajm-mbus.log" : (u64)arg==3 ? "/tmp/ajm-psm.log" : arg ? "/tmp/ajm-audio.log" : "/tmp/ajm-audiod.log",0x601,0600);
    if(!success(log)) return 82;
    S(90,log,1,0);S(90,log,2,0);if(log>3) close_fd(log);
    S(59,path,args,env);return 83;
}
int main(long *ap) {
    (void)ap;(void)same;(void)error;
    if(!success(C(135,1,1,0,pair,0,0))) return 1;
    i64 daemon=fork_child(2,0,stack+sizeof(stack),launch,0);
    if(daemon<=0) return 2;
    struct fb_time delay={5,0};S(240,&delay,0,0);
    i64 bus=fork_child(2,0,stack+sizeof(stack),launch,(void *)2);
    delay.sec=1;S(240,&delay,0,0);
    i64 client=fork_child(2,0,stack+sizeof(stack),launch,(void *)1);
    int status=-1;
    check(client>0 && C(7,client,&status,0,0,0,0)==client && !failed && status==0,
          "ajm_audiod original audio client finishes startup and close");
    client=fork_child(2,0,stack+sizeof(stack),launch,(void *)3);
    status=-1;
    check(client>0 && C(7,client,&status,0,0,0,0)==client && !failed && status==0,
          "ajm_audiod original PSM sound startup succeeds");
    delay.sec=5;S(240,&delay,0,0);
    status=-1;
    check(C(7,daemon,&status,1,0,0,0)==0 && !failed,"ajm_audiod original daemon survives client and remains live");
    unsigned counts[3]={0};
    i64 count_fd=S(5,"/tmp/ajm-mbus-counts",0,0);
    check(success(count_fd) && S(3,count_fd,counts,sizeof(counts))==(i64)sizeof(counts) &&
          counts[0]>=4 && counts[0]==counts[1] && counts[2]==0,
          "ajm_audiod test bus registrations balance without unknown methods");close_fd(count_fd);
    S(37,bus,9,0);C(7,bus,&status,0,0,0,0);
    S(37,daemon,9,0);C(7,daemon,&status,0,0,0,0);close_fd(pair[0]);close_fd(pair[1]);
    return failures;
}
