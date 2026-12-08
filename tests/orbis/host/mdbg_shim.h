/* Only kernel primitives and unrelated binder/text paths are doubled. */
#include <assert.h>
#include <errno.h>
#include <limits.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/time.h>
#define SCE_MDBG_OUT_TEXT 7
#define SCE_MDBG_COREDUMP_WAIT 8
#define SCE_MDBG_COREDUMP_CANCEL 9
#define SCE_MDBG_COREDUMP_REGISTER 12
#define SCE_MDBG_LAZY_MISS 0x4f504c54
#define SCE_MDBG_LINE_MAX 1024
#ifdef ERESTART
#undef ERESTART
#endif
#define ERESTART 999
#ifndef ENAMETOOLONG
#define ENAMETOOLONG 63
#endif
#define P_WEXIT 1
#define P_INEXEC 2
#define P_SINGLE_EXIT 4
#define P2_WEXIT 1
#define PWAIT 0x20
#define PCATCH 0x100
#define MA_OWNED 1
#define M_TEMP 1
#define M_WAITOK 1
#define LOG_WARNING 4
#define SDT_PROVIDER_DEFINE(a)
#define SDT_PROBE_DEFINE2(a,b,c,d,e,f)
#define SDT_PROBE2(a,b,c,d,e,f) ((void)0)
#define KASSERT(c,m) assert(c)
#define __DECONST(t,p) ((t)(uintptr_t)(p))
struct sce_proc {
    uint32_t mdbg_logged;
    struct thread *mdbg_waiter;
    bool mdbg_busy_logged, mdbg_cancel_pending, mdbg_dead;
    int refs;
};
struct proc {
    int p_pid, p_oppid, p_mtx, p_flag, p_flag2;
    const char *p_comm;
    struct sce_proc *sp;
    struct thread *first;
};
struct sce_thread { bool mdbg_handler, mdbg_cancelled; };
struct thread {
    struct proc *td_proc;
    long td_retval[2];
    struct sce_thread state;
    struct thread *next;
};
#define FOREACH_THREAD_IN_PROC(p,td) for ((td)=(p)->first; (td); (td)=(td)->next)
static unsigned sce_thread_slot;
static void *osd_thread_get(struct thread *td,unsigned slot) {
    (void)slot; assert(td->td_proc->p_mtx); return &td->state;
}
static bool sce_thread_has_record_locked(struct thread *td) {
    return osd_thread_get(td,sce_thread_slot)!=NULL;
}
static struct sce_proc states[2];
static struct proc processes[2];
static struct thread threads[4];
static int allocations, messages, sleeps, wakes, faults, copies, fail_copy;
static void (*log_hook)(void);
static void (*copyout_hook)(void);
static int (*sleep_hook)(const void *);
static void host_lock(struct proc *p) { assert(!p->p_mtx); p->p_mtx=1; }
static void host_unlock(struct proc *p) { assert(p->p_mtx); p->p_mtx=0; }
#define PROC_LOCK(p) host_lock(p)
#define PROC_UNLOCK(p) host_unlock(p)
#define PROC_LOCK_ASSERT(p,f) assert((p)->p_mtx && (f)==MA_OWNED)
static void unlocked(void) { assert(!processes[0].p_mtx && !processes[1].p_mtx); }
static void *host_malloc(size_t n,int kind,int flags) {
    (void)kind; assert(flags==M_WAITOK); unlocked();
    void *p=calloc(1,n); assert(p); allocations++;
    return p;
}
static void host_free(void *p,int kind) { (void)kind; if(p) { allocations--;free(p); } }
#define malloc(n,t,f) host_malloc(n,t,f)
#define free(p,t) host_free(p,t)
static struct sce_proc *sce_proc_get(struct proc *p) { assert(p->sp); return p->sp; }
static struct sce_proc *sce_proc_hold(struct proc *p) {
    assert(p->p_mtx && p->sp); p->sp->refs++; return p->sp;
}
static void sce_proc_release(struct sce_proc *sp) { unlocked(); assert(sp->refs>1); sp->refs--; }
static int copyout(const void *src,void *dst,size_t n) {
    unlocked(); copies++;
    bool fail=copies==fail_copy;
    if(copyout_hook) { void (*fn)(void)=copyout_hook; copyout_hook=NULL; fn(); }
    if(!dst || fail) { faults++; return EFAULT; }
    memcpy(dst,src,n); return 0;
}
static int copyinstr(const void *src,void *dst,size_t n,size_t *len) {
    unlocked(); if(!src) return EFAULT;
    size_t size=strlen(src)+1; *len=size < n ? size : n;
    memcpy(dst,src,*len); return size <= n ? 0 : ENAMETOOLONG;
}
static int sce_dynlib_lazy_miss(struct thread *td,uintptr_t a,uintptr_t b) {
    (void)td;(void)a;(void)b; return EINVAL;
}
static int ppsratecheck(struct timeval *last,int *cur,int limit) {
    (void)last; return ++*cur <= limit;
}
static void host_log(int level,const char *fmt,...) {
    (void)level; (void)fmt; unlocked(); messages++;
    if(log_hook) { void (*fn)(void)=log_hook; log_hook=NULL; fn(); }
}
#define log host_log
static void wakeup(const void *channel) {
    assert((channel==&states[0].mdbg_waiter && processes[0].p_mtx) ||
           (channel==&states[1].mdbg_waiter && processes[1].p_mtx));
    wakes++;
}
static int msleep(const void *channel,int *mutex,int flags,const char *name,int timeout) {
    assert(mutex==&processes[0].p_mtx && *mutex);
    assert(flags==(PWAIT|PCATCH) && !strcmp(name,"scecore") && timeout==0);
    assert(channel==&states[0].mdbg_waiter && sleep_hook && sleeps<10);
    assert(states[0].mdbg_waiter && states[0].refs>=2);
    sleeps++; *mutex=0;
    int result=sleep_hook(channel);
    assert(!*mutex); *mutex=1; return result;
}
