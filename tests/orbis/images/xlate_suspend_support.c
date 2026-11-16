/* SPDX-License-Identifier: BSD-2-Clause */
#include "xlate_suspend_common.h"
#ifndef IPMI_PUBLIC_ENTRY
static unsigned char child_stack[65536] __attribute__((aligned(16384)));
#endif
volatile i64 sf_target_tid;
static volatile i64 child_done;
#ifdef IPMI_PUBLIC_ENTRY
/* A public pthread is opaque. Only scePthreadCreate supplies this handle;
 * the raw TID is obtained by the child, never cast to a public handle. */
typedef void *SfPthread;
extern int scePthreadCreate(SfPthread *,const void *,void *(*)(void *),void *,const char *);
extern int scePthreadJoin(SfPthread,void **);
extern int pthread_suspend_user_context_np(SfPthread);
extern int pthread_resume_user_context_np(SfPthread);
extern int pthread_get_user_context_np(SfPthread,void *);
static SfPthread child_handle;
#endif
static void (*child_entry)(void *);
void *memcpy(void *d,const void *s,u64 n)
{ unsigned char *x=d; const unsigned char *y=s; while(n--)*x++=*y++; return d; }
void *memset(void *d,int v,u64 n)
{ unsigned char *x=d; while(n--)*x++=(unsigned char)v; return d; }
int sf_equal(const void *a,const void *b,u64 n)
{ const unsigned char *x=a,*y=b; while(n--)if(*x++!=*y++)return 0; return 1; }
i64 sf_call(i64 nr,i64 a,i64 b,i64 c)
{ int f; i64 r=sc6(nr,a,b,c,0,0,0,&f); return f ? -r : r; }
void sf_event(const char *cell,const char *phase)
{
    char line[160]; u64 n=0;
    const char *parts[]={"M3T2 1 suspend ",cell," ",phase,"\n"};
    for(unsigned i=0;i<5;i++)for(const char *s=parts[i];*s;s++) {
        if(n==sizeof line)sys_exit(1);
        line[n++]=*s;
    }
    if(sf_call(4,1,(i64)line,n)!=(i64)n)sys_exit(1);
}
void sf_require(int ok)
{ if(!ok) { sf_event("setup","fail"); sys_exit(1); } }
int sf_result(const char *cell,int ok)
{ sf_event(cell,ok ? "pass" : "fail"); return !ok; }
void sf_tick(void)
{ const i64 ts[2]={0,1000000}; sf_require(!sf_call(240,(i64)ts,0,0)); }
int sf_await(volatile u64 *p,u64 n)
{ for(unsigned i=0;i<3000;i++) { if(sf_load(p)==n)return 1; sf_tick(); } return 0; }
i64 sf_tid(void)
{ i64 id=0; sf_require(!sf_call(432,(i64)&id,0,0) && id>0); return id; }
static void child(void *unused)
{
    (void)unused; __atomic_store_n(&sf_target_tid,sf_tid(),__ATOMIC_RELEASE);
    child_entry(0); sf_exit();
}
#ifdef IPMI_PUBLIC_ENTRY
static void *public_child(void *unused) { child(unused); return 0; }
#endif
int sf_spawn(void (*entry)(void *))
{
    sf_target_tid=child_done=0; child_entry=entry;
#ifdef IPMI_PUBLIC_ENTRY
    if(scePthreadCreate(&child_handle,0,public_child,0,"m3t2-owned"))return 0;
#else
    struct sf_thread p={.entry=child,.stack=child_stack,.stack_size=sizeof child_stack,
        .ctid=&sf_target_tid,.ptid=&sf_target_tid};
    if(sf_call(455,(i64)&p,sizeof p,0))return 0;
#endif
    for(unsigned i=0;i<3000;i++) {
        if(__atomic_load_n(&sf_target_tid,__ATOMIC_ACQUIRE)>0)return 1;
        sf_tick();
    }
    return 0;
}
void sf_exit(void)
{
#ifdef IPMI_PUBLIC_ENTRY
    extern void scePthreadExit(void *) __attribute__((noreturn));
    scePthreadExit(0);
#else
    sf_call(431,(i64)&child_done,0,0); sys_exit(1);
#endif
}
void sf_join(void)
{
#ifdef IPMI_PUBLIC_ENTRY
    sf_require(!scePthreadJoin(child_handle,0)); child_handle=0;
#else
    for(unsigned i=0;i<3000 && !__atomic_load_n(&child_done,__ATOMIC_ACQUIRE);i++)sf_tick();
    sf_require(child_done!=0);
#endif
    for(unsigned i=0;i<3000;i++) {
        if(sf_call(433,sf_target_tid,0,0)==-3)return;
        sf_tick();
    }
    sf_require(0);
}
int sf_suspend(void)
{
#ifdef IPMI_PUBLIC_ENTRY
    return -pthread_suspend_user_context_np(child_handle);
#else
    return (int)sf_call(632,sf_target_tid,0,0);
#endif
}
int sf_resume(void)
{
#ifdef IPMI_PUBLIC_ENTRY
    return -pthread_resume_user_context_np(child_handle);
#else
    return (int)sf_call(633,sf_target_tid,0,0);
#endif
}
int sf_get(struct sce_thread_context *c)
{
#ifdef IPMI_PUBLIC_ENTRY
    return -pthread_get_user_context_np(child_handle,c);
#else
    return (int)sf_call(634,sf_target_tid,(i64)c,0);
#endif
}
int sf_avx(void)
{
    unsigned a=1,b,c,d;
    __asm__ volatile("cpuid" : "+a"(a),"=b"(b),"=c"(c),"=d"(d));
    if((c&0x1c000000U)!=0x1c000000U)return 0;
    __asm__ volatile("xgetbv" : "=a"(a),"=d"(d) : "c"(0));
    return (a&6)==6;
}
