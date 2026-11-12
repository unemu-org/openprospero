/* Native parent/debugger: hold exactly one owned Sony LWP at a user
 * boundary, forcing its sibling's 632 to wait for acknowledgement. */
#include "sce_test.h"
static i64 last_nr,last_rc;
static i64 C(i64 n,i64 a,i64 b,i64 c,i64 d)
{
    int f;i64 r=sc6(n,a,b,c,d,0,0,&f);
    last_nr=n;last_rc=f ? -r : r;return last_rc;
}
static int pipe_pair(int p[2])
{
    i64 a=42,b;unsigned char f;
    __asm__ volatile("syscall; setc %2" : "+a"(a),"=d"(b),"=r"(f)
        : : "rcx","r11","r8","r9","r10","memory","cc");
    p[0]=a;p[1]=b;return !f;
}
static void decimal(char b[24],i64 value)
{
    char tmp[24];int n=0,i=0;
    u64 v=value<0 ? -(u64)value : (u64)value;
    if(value<0)b[i++]='-';
    do {tmp[n++]='0'+v%10;v/=10;} while(v);
    while(n)b[i++]=tmp[--n];b[i]=0;
}
static i64 now(void)
{
    i64 ts[2];
    if(C(232,4,(i64)ts,0,0))return -1; /* CLOCK_MONOTONIC */
    return ts[0]*1000+ts[1]/1000000;
}
/* FreeBSD PT_LWPINFO accepts this prefix of struct ptrace_lwpinfo.
 * The host header check verifies the layout and constants. */
struct lwpinfo_prefix { int tid,event,flags; };
struct debugger { i64 pid;int status,traced,reaped,flags,revents; };

/* Consume each wait status exactly once. A stop is an event to service,
 * never proof that a pipe handshake failed. PT_CONTINUE preserves the
 * target's PT_SUSPEND flag. Only synthetic SIGSTOP/exec SIGTRAP are eaten;
 * real signals (including faults) retain their normal effect on the child. */
static int resume_stop(struct debugger *d)
{
    if(!d->traced)return -1;
    struct lwpinfo_prefix info;
    if(C(26,13,d->pid,(i64)&info,sizeof info))return -1;
    d->flags=info.flags;
    int sig=(d->status>>8)&255;
    if(sig==17 || (sig==5 && (info.flags&0x10)))sig=0;
    if(C(26,7,d->pid,1,sig))return -1;
    return 1;
}
static int event(struct debugger *d)
{
    i64 r=C(7,d->pid,(i64)&d->status,1,0); /* WNOHANG */
    if(r==-4)return 0;
    if(r<0)return -1;
    if(!r)return 0;
    if((d->status&255)!=127) {d->reaped=1;return 2;}
    return resume_stop(d);
}
/* Read an exact message, or observe silence (size==0). Keep one deadline
 * across EINTR and stop events. POLLHUP/EOF is failure even without POLLIN;
 * the old helper discarded EOF and retained a stale SIGSTOP status. */
static int receive(struct debugger *d,int fd,void *buf,i64 size,int ms)
{
    i64 start=now(),at=0;
    if(start<0)return 0;
    for(;;) {
        if(event(d)<0 || d->reaped)return 0;
        i64 t=now();if(t<0)return 0;
        int expired=t-start>=ms;
        if(expired && size)return 0;
        /* Silence needs a successful final poll: repeated EINTR must not
         * turn unread F/EOF into a passing pending-632 assertion. */
        int left=expired ? 0 : (int)(ms-(t-start));if(left>10)left=10;
        struct {int fd;short events,revents;} p={fd,1,0};
        i64 r=C(209,(i64)&p,1,left,0);
        d->revents=p.revents;
        if(r==-4) {if(expired)return 0;continue;}
        if(r<0)return 0;
        if(p.revents&1) {
            if(!size)return 0; /* 632 returned before the lifecycle action. */
            r=C(3,fd,(i64)((char *)buf+at),size-at,0);
            if(r==-4)continue;
            if(r<=0)return 0;
            at+=r;if(at==size)return 1;
        } else if(p.revents)return 0; /* HUP, ERR or NVAL */
        else if(expired)return 1;
    }
}
static int send_byte(int fd,char ch)
{
    i64 r;
    do {r=C(4,fd,(i64)&ch,1,0);} while(r==-4);
    return r==1;
}
static int initial_stop(struct debugger *d)
{
    i64 start=now();if(start<0)return 0;
    for(;;) {
        i64 r=C(7,d->pid,(i64)&d->status,1,0);
        if(r==d->pid) {
            if((d->status&255)==127)return 1;
            d->reaped=1;return 0;
        }
        if(r<0 && r!=-4)return 0;
        i64 t=now();if(t<0 || t-start>=3000)return 0;
        C(209,0,0,1,0);
    }
}
static void diagnostic(const char *action,const char *phase,struct debugger *d)
{
    /* status is the last consumed event, not necessarily the failure cause. */
    i64 nr=last_nr,rc=last_rc;
    const char *names[]={" status="," reaped="," flags="," revents="," syscall="," rc="};
    i64 values[]={d->status,d->reaped,d->flags,d->revents,nr,rc};
    out("debugger action=");out(action);out(" phase=");out(phase);
    for(int i=0;i<6;i++) {char b[24];decimal(b,values[i]);out(names[i]);out(b);}
    out("\n");
}
int main(long *ap)
{
    char **argv=(char **)(ap+1),**envp=argv+*ap+1;
    if(*ap!=2)return 2;
    int to[2],from[2];
    if(!pipe_pair(to)||!pipe_pair(from))return 3;
    struct debugger d={.pid=C(2,0,0,0,0),.status=-1};
    if(d.pid==0) {
        C(6,to[1],0,0,0);C(6,from[0],0,0,0);
        char rd[24],wr[24];decimal(rd,to[0]);decimal(wr,from[1]);
        char *args[]={"./thread_suspend","pending",rd,wr,argv[1],0};
        C(59,(i64)args[0],(i64)args,(i64)envp,0);sys_exit(90);
    }
    if(d.pid<0)return 4;
    C(6,to[0],0,0,0);C(6,from[1],0,0,0);
    const char *phase="target";
    i64 tid=0;
    if(!receive(&d,from[0],&tid,sizeof tid,3000))goto fail;
    phase="attach";
    if(C(26,10,d.pid,0,0))goto fail; /* PT_ATTACH */
    d.traced=1;
    if(!initial_stop(&d))goto fail;
    phase="suspend";
    if(C(26,18,tid,0,0) || resume_stop(&d)<0)goto fail;
    phase="handshake";
    if(!send_byte(to[1],'G'))goto fail;
    char ch;
    if(!receive(&d,from[0],&ch,1,3000) || ch!='S')goto fail;
    phase="pending";
    if(!receive(&d,from[0],0,0,50))goto fail;
    phase="action";
    if(argv[1][0]=='k') {if(C(37,d.pid,9,0,0))goto fail;}
    else if(!send_byte(to[1],'X'))goto fail;
    phase="exit";
    i64 start=now();if(start<0)goto fail;
    while(!d.reaped) {
        if(event(&d)<0)goto fail;
        if(d.reaped)break;
        i64 t=now();if(t<0 || t-start>=5000)goto fail;
        C(209,0,0,10,0);
    }
    if(argv[1][0]=='k' ? (d.status&127)!=9 : d.status!=0)goto fail;
    C(6,to[1],0,0,0);C(6,from[0],0,0,0);
    return 0;
fail:
    diagnostic(argv[1],phase,&d);
    if(!d.reaped) {
        C(37,d.pid,9,0,0);C(26,8,d.pid,0,0); /* best-effort PT_KILL */
        /* Bounded drain: a failed fixture must not leave a traced child. */
        i64 cleanup=now();
        while(cleanup>=0 && !d.reaped) {
            if(event(&d)<0)break;
            i64 t=now();if(t<0 || t-cleanup>=1000)break;
            C(209,0,0,1,0);
        }
    }
    C(6,to[1],0,0,0);C(6,from[0],0,0,0);
    return 5;
}
