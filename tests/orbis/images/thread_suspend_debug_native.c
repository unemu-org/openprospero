/* Native parent/debugger: hold exactly one owned Sony LWP at a user
 * boundary, forcing its sibling's 632 to wait for acknowledgement. */
#include "sce_test.h"
static i64 C(i64 n,i64 a,i64 b,i64 c,i64 d)
{ int f;i64 r=sc6(n,a,b,c,d,0,0,&f);return f ? -r : r; }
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
    do {tmp[n++]='0'+value%10;value/=10;} while(value);
    while(n)b[i++]=tmp[--n];b[i]=0;
}
static void tick(void) { i64 ts[2]={0,10000000};C(240,(i64)ts,0,0,0); }
static int readable(int fd,int ms)
{
    struct {int fd;short events,revents;} p={fd,1,0};
    return C(209,(i64)&p,1,ms,0)>0 && (p.revents&1);
}
int main(long *ap)
{
    char **argv=(char **)(ap+1),**envp=argv+*ap+1;
    if(*ap!=2)return 2;
    int to[2],from[2],status=-1,ok=1;
    if(!pipe_pair(to)||!pipe_pair(from))return 3;
    i64 pid=C(2,0,0,0,0);
    if(pid==0) {
        C(6,to[1],0,0,0);C(6,from[0],0,0,0);
        char rd[24],wr[24];decimal(rd,to[0]);decimal(wr,from[1]);
        char *args[]={"./thread_suspend","pending",rd,wr,argv[1],0};
        C(59,(i64)args[0],(i64)args,(i64)envp,0);sys_exit(90);
    }
    if(pid<0)return 4;
    C(6,to[0],0,0,0);C(6,from[1],0,0,0);
    i64 tid=0;
    ok=readable(from[0],3000) && C(3,from[0],(i64)&tid,8,0)==8;
    if(!ok || C(26,10,pid,0,0))goto fail; /* PT_ATTACH */
    if(C(7,pid,(i64)&status,0,0)!=pid || (status&255)!=127)goto fail;
    if(C(26,18,tid,0,0) || C(26,7,pid,1,0))goto fail; /* SUSPEND LWP; CONTINUE process */
    char ch='G';if(C(4,to[1],(i64)&ch,1,0)!=1)goto fail;
    if(!readable(from[0],3000) || C(3,from[0],(i64)&ch,1,0)!=1 || ch!='S')goto fail;
    for(int i=0;i<5;i++)tick();
    if(readable(from[0],0))goto fail; /* 632 must still be outstanding. */
    if(argv[1][0]=='k') {if(C(37,pid,9,0,0))goto fail;}
    else {ch='X';if(C(4,to[1],(i64)&ch,1,0)!=1)goto fail;}
    for(int i=0;i<500;i++) {
        i64 r=C(7,pid,(i64)&status,1,0);
        if(r==pid) {
            if((status&255)==127) { /* exec/exit debugger event */
                if(C(26,7,pid,1,argv[1][0]=='k'?9:0))goto fail;
            } else {
                C(6,to[1],0,0,0);C(6,from[0],0,0,0);
                return argv[1][0]=='k' ? (status&127)!=9 : status!=0;
            }
        } else if(r<0)goto fail;
        tick();
    }
fail:
    C(37,pid,9,0,0);C(26,8,pid,0,0); /* best-effort PT_KILL on failure */
    return 5;
}
