/* SPDX-License-Identifier: BSD-2-Clause
 * Native prison0 owner, independent of guest fork/signals. FreeBSD procctl
 * layouts from sys/sys/procctl.h at the project's FreeBSD pin. No libc/SDK.
 * argv: directory, seconds, process cap, executable, arguments... . The child writes pid,
 * waits for the observer's go file, then execs. Parent always kills and reaps
 * surviving descendants; any forced cleanup is a failed test.
 */
#include "sce_test.h"
struct reap_status { unsigned flags,children,descendants; int reaper,pid; unsigned pad[15]; };
struct reap_kill { int sig; unsigned flags; int subtree; unsigned killed; int failed; unsigned pad[15]; };
/* stable/15 sys/resource.h: two timevals followed by fourteen long counters.
 * Native ru_maxrss is KiB. This does not read guest memory or need libc. */
struct native_rusage { i64 times[4],maxrss,counters[13]; };
_Static_assert(sizeof(struct native_rusage)==144,"native rusage");
_Static_assert(sizeof(struct reap_status)==80,"native reaper status");
_Static_assert(sizeof(struct reap_kill)==80,"native reaper kill");
static void path(char *dest,const char *dir,const char *name)
{
    unsigned n=0;
    for(;*dir && n<220;dir++)dest[n++]=*dir;
    dest[n++]='/'; for(;*name && n<254;name++)dest[n++]=*name;
    dest[n]=0;
}
static void number(i64 n)
{
    char s[32]; unsigned at=sizeof s; s[--at]=' ';
    do { s[--at]='0'+n%10; n/=10; } while(n);
    int f; sc6(4,1,(i64)(s+at),sizeof s-at,0,0,0,&f);
}
static void tick(void)
{
    i64 ts[2]={0,10000000}; int f;
    sc6(240,(i64)ts,0,0,0,0,0,&f);
}
static int now(u64 *ns)
{
    i64 ts[2]; int f;
    sc6(232,4,(i64)ts,0,0,0,0,&f); /* native CLOCK_MONOTONIC */
    if(f || ts[0]<0 || ts[1]<0 || ts[1]>=1000000000)return 0;
    *ns=(u64)ts[0]*1000000000+(u64)ts[1]; return 1;
}
static unsigned decimal(const char *p,unsigned max)
{
    unsigned n=0;
    if(!*p)return 0;
    for(;*p;p++) {
        if(*p<'0'||*p>'9'||n>max/10)return 0;
        n=n*10+*p-'0'; if(n>max)return 0;
    }
    return n;
}
int main(long *ap)
{
    char **argv=(char **)(ap+1),**env=argv+*ap+1;
    if(*ap<5)return 2;
    int f,rc=0,forced=0,cleanup=0,reaped=0,status=0,done=0;
    unsigned seconds=decimal(argv[2],180),cap=decimal(argv[3],32),reason=0,peak=0;
    if(!seconds || !cap)return 2;
    u64 start,current;
    struct native_rusage usage={0}; i64 rss=0;
    if(!now(&start))return 2;
    sc6(544,0,0,2,0,0,0,&f); if(f)return 2; /* PROC_REAP_ACQUIRE */
    i64 child=sc6(2,0,0,0,0,0,0,&f); if(f)return 2;
    if(!child) {
        char file[256]; path(file,argv[1],"pid");
        i64 fd=sc6(5,(i64)file,0x601,0600,0,0,0,&f); if(f)return 2;
        i64 pid=sc6(20,0,0,0,0,0,0,&f);
        char s[32]; unsigned at=sizeof s; s[--at]='\n';
        do { s[--at]='0'+pid%10; pid/=10; } while(pid);
        sc6(4,fd,(i64)(s+at),sizeof s-at,0,0,0,&f); if(f)return 2;
        sc6(6,fd,0,0,0,0,0,&f);
        path(file,argv[1],"go");
        for(unsigned i=0;i<3000;i++) {
            fd=sc6(5,(i64)file,0,0,0,0,0,&f);
            if(!f) { sc6(6,fd,0,0,0,0,0,&f); break; }
            if(i==2999)return 2;
            tick();
        }
        sc6(59,(i64)argv[4],(i64)(argv+4),(i64)env,0,0,0,&f); return 2;
    }
    struct reap_status rs={0};
    /* WNOHANG also reaps orphaned grandchildren adopted by this reaper. */
    for(;;) {
        if(!now(&current)) { cleanup=1; reason=4; break; }
        if(current-start>=(u64)seconds*1000000000) { reason=1; break; }
        sc6(544,0,0,4,(i64)&rs,0,0,&f);
        if(f) { cleanup=1; reason=4; break; }
        if(rs.descendants>peak)peak=rs.descendants;
        if(rs.descendants>cap) { reason=2; break; }
        char cancel[256]; path(cancel,argv[1],"cancel");
        i64 fd=sc6(5,(i64)cancel,0,0,0,0,0,&f);
        if(!f) { sc6(6,fd,0,0,0,0,0,&f); reason=3; break; }
        i64 p=sc6(7,-1,(i64)&status,1,(i64)&usage,0,0,&f);
        if(!f && p>0 && usage.maxrss>rss)rss=usage.maxrss;
        if(!f && p>0) { reaped++; if(p==child) { done=1; rc=status; break; } }
        else if(f && p!=4 && p!=10) { cleanup=1; break; }
        tick();
    }
    if(!done)forced=1;
    sc6(544,0,0,4,(i64)&rs,0,0,&f); cleanup |= f;
    unsigned remaining=rs.descendants;
    if(remaining) {
        struct reap_kill rk={.sig=9};
        sc6(544,0,0,6,(i64)&rk,0,0,&f); cleanup |= f;
        if(rk.killed)forced=1;
    }
    u64 cleanup_start=0;
    if(!now(&cleanup_start))cleanup=1;
    for(unsigned i=0;i<500;i++) {
        i64 p=sc6(7,-1,(i64)&status,1,(i64)&usage,0,0,&f);
        if(!f && p>0 && usage.maxrss>rss)rss=usage.maxrss;
        if(!f && p>0) { reaped++; if(p==child)rc=status; }
        sc6(544,0,0,4,(i64)&rs,0,0,&f); cleanup |= f;
        if(!f && !rs.descendants)break;
        if(!now(&current) || current-cleanup_start>=5000000000UL) { cleanup=1; break; }
        tick();
    }
    cleanup |= rs.descendants!=0;
    out("M3T3-REAPER "); number(rc); number(forced); number(cleanup); number(rs.descendants); number(reaped); number(reason); number(peak); number(rss); out("\n");
    return rc || forced || cleanup;
}
