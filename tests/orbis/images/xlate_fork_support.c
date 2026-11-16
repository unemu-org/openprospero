/* SPDX-License-Identifier: BSD-2-Clause */
#include "xlate_fork_common.h"
#ifndef IPMI_PUBLIC_ENTRY
struct ff_slot ff_slots[3];
static unsigned char stacks[3][65536] __attribute__((aligned(16384)));
#endif
void *memcpy(void *d,const void *s,u64 n)
{ unsigned char *x=d; const unsigned char *y=s; while(n--)*x++=*y++; return d; }
void *memset(void *d,int v,u64 n)
{ unsigned char *x=d; while(n--)*x++=(unsigned char)v; return d; }
int ff_equal(const void *a,const void *b,u64 n)
{ const unsigned char *x=a,*y=b; while(n--)if(*x++!=*y++)return 0; return 1; }
int ff_selected(const char *a,const char *b)
{ return slen(a)==slen(b) && ff_equal(a,b,slen(a)); }
i64 ff_call(i64 nr,i64 a,i64 b,i64 c)
{ int f; i64 r=sc6(nr,a,b,c,0,0,0,&f); return f ? -r : r; }
i64 ff_fork(void) { return ff_call(2,0,0,0); }
i64 ff_tid(void)
{ i64 t=0; ff_require(!ff_call(432,(i64)&t,0,0) && t>0); return t; }
void ff_event(const char *cell,const char *phase)
{
    char line[160]; u64 n=0;
    const char *parts[]={"M3T3 1 fixture ",cell," ",phase,"\n"};
    for(unsigned i=0;i<5;i++)for(const char *s=parts[i];*s;s++) {
        if(n==sizeof line)sys_exit(1);
        line[n++]=*s;
    }
    if(ff_call(4,1,(i64)line,n)!=(i64)n)sys_exit(1);
}
void ff_require(int ok) { if(!ok) { ff_event("setup","fail"); sys_exit(1); } }
int ff_result(const char *cell,int ok) { ff_event(cell,ok ? "pass" : "fail"); return !ok; }
void ff_tick(void)
{ const i64 ts[2]={0,1000000}; ff_require(!ff_call(240,(i64)ts,0,0)); }
int ff_await_ticks(volatile u64 *p,u64 n,unsigned ticks)
{ for(unsigned i=0;i<ticks;i++) { if(ff_load(p)==n)return 1; ff_tick(); } return 0; }
int ff_await(volatile u64 *p,u64 n) { return ff_await_ticks(p,n,3000); }
void *ff_map(int shared)
{
    int f; i64 p=sc6(477,0,FF_PAGE,3,MAP_ANON|(shared ? 1 : MAP_PRIVATE),-1,0,&f);
    if(f || p<=0)
        out(shared ? "M3T3-SETUP mmap-shared failed\n" : "M3T3-SETUP mmap-private failed\n");
    ff_require(!f && p>0); return (void *)p;
}
int ff_pipe(int fds[2])
{
    i64 a=42,b; unsigned char f;
    __asm__ volatile("syscall\nsetc %2" : "+a"(a),"=d"(b),"=r"(f)
        : : "rcx","r11","r8","r9","r10","memory","cc");
    if(f)return 0;
    fds[0]=a; fds[1]=b; return 1;
}
int ff_wait(i64 pid,int expected)
{
    if(pid<=0)return 0;
    for(unsigned i=0;i<5000;i++) {
        int status=-1; i64 r=ff_call(7,pid,(i64)&status,1);
        if(r==pid)return status==expected;
        if(r<0 && r!=-4)return 0;
        ff_tick();
    }
    /* A timeout fails. The independent native harness must reap descendants. */
    return 0;
}
int ff_nochild(void)
{ int status=-1; return ff_call(7,-1,(i64)&status,1)==-10; }
#ifndef IPMI_PUBLIC_ENTRY
static void start(void *arg)
{
    struct ff_slot *s=arg;
    __atomic_store_n(&s->tid,ff_tid(),__ATOMIC_RELEASE);
    s->entry(s->arg);
    ff_call(431,(i64)&s->done,0,0); sys_exit(1);
}
int ff_spawn(unsigned i,void (*entry)(void *),void *arg)
{
    if(i>=3)return 0;
    struct ff_slot *s=&ff_slots[i]; memset(s,0,sizeof *s); s->entry=entry; s->arg=arg;
    struct ff_thread p={.entry=start,.arg=s,.stack=stacks[i],.stack_size=sizeof stacks[i],
        .ctid=&s->tid,.ptid=&s->tid};
    if(ff_call(455,(i64)&p,sizeof p,0))return 0;
    for(unsigned j=0;j<3000;j++) {
        if(__atomic_load_n(&s->tid,__ATOMIC_ACQUIRE)>0)return 1;
        ff_tick();
    }
    return 0;
}
void ff_join(unsigned i)
{
    ff_require(i<3);
    for(unsigned j=0;j<3000;j++) {
        if(__atomic_load_n(&ff_slots[i].done,__ATOMIC_ACQUIRE) &&
            ff_call(433,ff_slots[i].tid,0,0)==-3)return;
        ff_tick();
    }
    out("M3T3-SETUP join failed\n"); sys_exit(96);
}
#endif
int ff_avx(void)
{
    unsigned a=1,b,c,d;
    __asm__ volatile("cpuid" : "+a"(a),"=b"(b),"=c"(c),"=d"(d));
    if((c&0x1c000000U)!=0x1c000000U)return 0;
    __asm__ volatile("xgetbv" : "=a"(a),"=d"(d) : "c"(0)); return (a&6)==6;
}
