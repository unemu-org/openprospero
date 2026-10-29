/* Isolated prison0 lifetime regression; no Sony services or dependent KLDs.
 * A Sony child execs this native image retaining its callback descriptor.
 * idle-unload is a terminal mode: race native ioctls with actual detach. */
#include "freebsd_test.h"
struct driver { char name[16]; u64 command, length; void *data; };

static int number(const char *p)
{
    int n=0;
    while (*p>='0' && *p<='9') n=n*10+*p++-'0';
    return n;
}

static int busy(i64 module)
{
    int ok=error(S(305,module,0,0),16);
    ok &= error(S(444,module,1,0),16); /* forced bypasses MOD_QUIESCE */
    return ok;
}

static int token(int fd, char send, char expect)
{
    char got=0;
    return S(4,fd,&send,1)==1 && !failed &&
        S(3,fd,&got,1)==1 && !failed && got==expect;
}

static int driver_queries(int may_detach, int channel)
{
    i64 query=S(97,2,2,0);
    unsigned int mode=99;
    struct driver d={.name="eth0",.command=0x40200001,.length=4,.data=&mode};
    int ok=query>=3 && !failed, observed_detach=0;
    ok &= success(S(54,query,0xc028697b,&d)) && mode==0;
    if (may_detach) {
        char ready='R';
        ok &= S(4,channel,&ready,1)==1 && !failed;
    }
    for (int i=0; ok && i<(may_detach ? 10000000 : 4096); i++) {
        d.data=(i&1) ? (void *)1 : &mode;
        i64 result=S(54,query,0xc028697b,&d);
        if (may_detach && error(result,6)) { observed_detach=1;break; }
        ok=(i&1) ? error(result,14) : success(result) && mode==0;
    }
    close_fd(query);
    return ok && (!may_detach || observed_detach);
}

int main(long *ap)
{
    char **argv=(char **)(ap+1);
    if (*ap==4 && same(argv[1],"hold",5)) {
        int fd=number(argv[2]), channel=number(argv[3]);
        i64 duplicate=S(41,fd,0,0);
        char c='R';
        if (duplicate<0 || failed || S(4,channel,&c,1)!=1 || failed) return 1;
        if (S(3,channel,&c,1)!=1 || failed || c!='I' || !driver_queries(0,-1)) return 1;
        c='I';S(4,channel,&c,1);
        if (S(3,channel,&c,1)!=1 || failed || c!='O') return 1;
        close_fd(fd);c='O';S(4,channel,&c,1);
        if (S(3,channel,&c,1)!=1 || failed || c!='C') return 1;
        close_fd(duplicate);c='C';S(4,channel,&c,1);
        close_fd(channel);
        return 0;
    }
    int idle=*ap==3 && same(argv[1],"idle-unload",12);
    int jid=*ap>1 ? number(argv[idle ? 2 : 1]) : 0;
    i64 module=S(306,"orbis.ko",0,0);
    int channel[2]={-1,-1};
    int ok=module>0 && !failed && jid>0 && success(C(135,1,1,0,channel,0,0));
    i64 child=ok ? S(2,0,0,0) : -1;
    ok &= child>=0 && !failed;
    if (child==0) {
        close_fd(channel[0]);
        if (!success(S(436,jid,0,0))) sys_exit(1);
        if (idle) {
            sys_exit(!driver_queries(1,channel[1]));
        }
        char text[24], *p=text+sizeof(text)-1;
        int fd=channel[1];*p=0;
        do { *--p='0'+fd%10; fd/=10; } while(fd);
        char *args[]={"netcheck","hold",p,0};
        S(59,"/root/orbis/netcheck",args,0);
        sys_exit(1);
    }
    close_fd(channel[1]);
    if (child>0) {
        char c=0;
        ok &= S(3,channel[0],&c,1)==1 && !failed && c=='R';
        if (idle) {
            ok &= success(S(305,module,0,0));
        } else {
            check(ok && busy(module),"native-held callback refuses normal and forced unload after Sony exec");
            ok &= token(channel[0],'I','I') && busy(module);
            ok &= token(channel[0],'O','O') && busy(module);
            check(ok,"duplicate callback retains unload protection across native driver ioctls");
            ok &= token(channel[0],'C','C');
        }
        int status=-1;
        ok &= C(7,child,&status,0,0,0,0)==child && !failed && status==0;
    }
    close_fd(channel[0]);
    if (idle) {
        if (ok) out("network idle unload and native ioctl drain PASS\n");
        return !ok;
    }
    check(ok,"native callback closes every descriptor before terminal idle unload");
    return failures || !ok;
}
