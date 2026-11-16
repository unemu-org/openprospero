/* SPDX-License-Identifier: BSD-2-Clause */
#include "xlate_signal_common.h"
static unsigned char thread_stack[65536] __attribute__((aligned(16384)));
static volatile i64 child_tid, child_done;
void *memcpy(void *to, const void *from, u64 n)
{ unsigned char *d=to; const unsigned char *s=from; while(n--)*d++=*s++; return to; }
void *memset(void *to, int value, u64 n)
{ unsigned char *d=to; while(n--)*d++=(unsigned char)value; return to; }
int m3_equal(const void *a, const void *b, u64 n)
{ const unsigned char *x=a,*y=b; while(n--)if(*x++!=*y++)return 0; return 1; }
i64 m3_call(i64 nr, i64 a, i64 b, i64 c)
{ int f; i64 r=sc6(nr,a,b,c,0,0,0,&f); return f ? -r : r; }
void m3_require(int ok) { if(!ok) { out("M3T1 1 setup setup fail\n"); sys_exit(1); } }
int m3_install(int sig, struct m3_action *a, struct m3_action *old)
{
#ifdef IPMI_PUBLIC_ENTRY
    extern int sigaction(int, const struct m3_action *, struct m3_action *);
    return sigaction(sig,a,old);
#else
    return (int)m3_call(416,sig,(i64)a,(i64)old);
#endif
}
unsigned m3_avx(void)
{
    unsigned a=1,b,c,d;
    __asm__ volatile("cpuid" : "+a"(a),"=b"(b),"=c"(c),"=d"(d));
    if((c&0x1c000000U)!=0x1c000000U)return 0;
    __asm__ volatile("xgetbv" : "=a"(a),"=d"(d) : "c"(0));
    return (a&6)==6;
}
void m3_event(const char *fixture, const char *cell, const char *phase)
{
    /* One write per record, including from handlers; never emit raw values. */
    char line[192]; u64 n=0;
    const char *parts[]={"M3T1 1 ",fixture," ",cell," ",phase,"\n"};
    for(unsigned p=0;p<7;p++)for(const char *s=parts[p];*s;s++) {
        if(n==sizeof(line))sys_exit(1);
        line[n++]=*s;
    }
    m3_require(m3_call(4,1,(i64)line,n)==(i64)n);
}
void m3_diagnostic(const char *fixture, const char *cell, const char *reason)
{
    /* Controlled failure names only. Stderr stays outside marker stdout;
     * its write and return remain part of the complete syscall comparison. */
    char line[192]; u64 n=0;
    const char *parts[]={"M3-CHECK 1 ",fixture," ",cell," ",reason,"\n"};
    for(unsigned p=0;p<7;p++)for(const char *s=parts[p];*s;s++) {
        if(n==sizeof(line))sys_exit(1);
        line[n++]=*s;
    }
    m3_require(m3_call(4,2,(i64)line,n)==(i64)n);
}
int m3_result(const char *fixture, const char *cell, int ok)
{ m3_event(fixture,cell,ok ? "pass" : "fail"); return !ok; }
void m3_tick(void)
{ const i64 ts[2]={0,1000000}; m3_require(m3_call(240,(i64)ts,0,0)==0); }
int m3_wait(volatile unsigned *p, unsigned value)
{
    /* The outer runner bounds the leg. Polling in user space avoids a
     * scheduling-dependent number of observable nanosleep syscalls. */
    while(m3_load(p)!=value)__asm__ volatile("pause" ::: "memory");
    return 1;
}
i64 m3_tid(void)
{ i64 tid=0; m3_require(m3_call(432,(i64)&tid,0,0)==0 && tid>0); return tid; }
int m3_spawn(void (*entry)(void *))
{
    child_tid=child_done=0;
    struct m3_thread p={.entry=entry,.stack=thread_stack,.stack_size=sizeof(thread_stack),
        .ctid=&child_tid,.ptid=&child_tid};
    return m3_call(455,(i64)&p,sizeof(p),0)==0;
}
void m3_thread_exit(void)
{ m3_call(431,(i64)&child_done,0,0); sys_exit(1); }
void m3_join(void)
{
    /* The completion word proves 431 reached native exit. Give teardown
     * one fixed grace interval, then independently require ESRCH. A slow
     * teardown is a failed fixture precondition, never an accepted live child. */
    while(!__atomic_load_n(&child_done,__ATOMIC_ACQUIRE))
        __asm__ volatile("pause" ::: "memory");
    for(unsigned i=0;i<20;i++)m3_tick();
    i64 tid=__atomic_load_n(&child_tid,__ATOMIC_ACQUIRE);
    m3_require(tid>0 && m3_call(433,tid,0,0)==-3);
}
void *m3_map(u64 hint, u64 size, int prot)
{
    int f; i64 p=sc6(477,hint,size,prot,MAP_PRIVATE|MAP_ANON,-1,0,&f);
    m3_require(!f && (u64)p>0x100000000UL);
    return (void *)p;
}
