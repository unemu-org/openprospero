/* Production adapter fault/locking doubles; these do not model a scheduler. */
#include <assert.h>
#include <stdbool.h>
#include <stdio.h>
#include <errno.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/queue.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
typedef unsigned int u_int;
#define MA_OWNED 1
#define MTX_DEF 0
#define M_NOWAIT 1
#define M_ZERO 2
#define MALLOC_DEFINE(a,b,c) int a __unused
#define SYSINIT(a,b,c,d,e) static void *a##_init_ref __unused = (void *)&d
#define SYSUNINIT(a,b,c,d,e) static void *a##_fini_ref __unused = (void *)&d
#define NOTE_SIGNAL 0x08000000
#define NOTE_EXEC 0x20000000
#define KN_DETACHED 8
#define EVENTHANDLER_PRI_ANY 0
#define EVENTHANDLER_REGISTER(a,b,c,d) (b)
#define EVENTHANDLER_DEREGISTER(a,b) do { assert(b); \
    assert(SLIST_EMPTY(&remote_notes.kl_list) && SLIST_EMPTY(&current_notes.kl_list)); } while(0)
struct proc;
typedef void (*eventhandler_tag)(void *, struct proc *);
struct kqueue { int kq_lock; };
struct knote;
struct filterops { int (*f_event)(struct knote *, long); };
struct knote {
    SLIST_ENTRY(knote) kn_selnext;
    struct kqueue *kn_kq;
    const struct filterops *kn_fop;
    struct { struct proc *p_proc; } kn_ptr;
    void *kn_hook;
    int kn_status, kn_influx;
};
struct knlist { SLIST_HEAD(,knote) kl_list; };
static void *host_alloc(size_t n) { return calloc(1,n); }
static void host_free(void *p) { free(p); }
#define malloc(n,t,f) host_alloc(n)
#define free(p,t) host_free(p)
static void mtx_init(int *m,const char *n,void *v,int f) { (void)n;(void)v;(void)f; *m=1; }
static void mtx_destroy(int *m) { assert(*m); *m=0; }
static void knlist_add(struct knlist *l,struct knote *k,int locked) {
    assert(locked && k->kn_influx==1 && k->kn_status==KN_DETACHED);
    SLIST_INSERT_HEAD(&l->kl_list,k,kn_selnext); k->kn_status=0;
}
static void knlist_remove(struct knlist *l,struct knote *k,int locked) {
    assert(locked && k->kn_influx==1);
    SLIST_REMOVE(&l->kl_list,k,knote,kn_selnext); k->kn_status=KN_DETACHED;
}
#define P_WEXIT 1
#define P_TRACED 2
#define P_STOPPED_TRACE 4
#define P_STOPPED_SINGLE 8
#define P_PPWAIT 16
#define P_STOPPED_SIG 32
#define P_INEXEC 64
#define P2_WEXIT 1
#define PRS_NORMAL 1
#define SIGSTOP 17
#define SIGCONT 19
#define SIGKILL 9
#define PWAIT 0x20
#define PCATCH 0x100
struct sx { int locked; };
struct sce_proc { struct sx lock; bool title; int ptype, refs; bool suspended, suspend_busy; };
struct proc { int p_state,p_flag,p_flag2,p_suspcount,p_numthreads,p_mtx,held; struct sce_proc *p_emuldata; struct knlist *p_klist; };
struct thread { struct proc *td_proc; long td_retval[2]; };
struct orbis_suspend_process_args { int pid; };
struct orbis_resume_process_args { int pid; };
struct orbis_prepare_to_suspend_process_args { int pid; };
struct orbis_prepare_to_resume_process_args { int pid; };
int sys_orbis_suspend_process(struct thread *,struct orbis_suspend_process_args *);
int sys_orbis_resume_process(struct thread *,struct orbis_resume_process_args *);
int sys_orbis_prepare_to_suspend_process(struct thread *,struct orbis_prepare_to_suspend_process_args *);
int sys_orbis_prepare_to_resume_process(struct thread *,struct orbis_prepare_to_resume_process_args *);
static struct sce_proc self, target, replacement;
static struct proc current, remote;
static struct thread td;
static struct knlist current_notes, remote_notes;
static struct sx allproc_lock;
#define FOREACH_PROC_IN_SYSTEM(p) for(p=&remote;p!=NULL;p=p==&remote?&current:NULL)
static int permission, stops, continues, waits, mode;
static void sx_slock(struct sx *s) { assert(!s->locked); s->locked=1; }
static void sx_sunlock(struct sx *s) { assert(s->locked); s->locked=0; }
static void lock(struct proc *p) { assert(!p->p_mtx); p->p_mtx=1; }
static void unlock(struct proc *p) { assert(p->p_mtx); p->p_mtx=0; }
#define PROC_UNLOCK(p) unlock(p)
#define PROC_LOCK(p) lock(p)
#define PROC_LOCK_ASSERT(p,f) assert((p)->p_mtx && (f)==MA_OWNED)
#define PROC_SLOCK(p) assert((p)->p_mtx)
#define PROC_SUNLOCK(p) assert((p)->p_mtx)
#define _PHOLD(p) ((p)->held++)
#define _PRELE(p) do { assert((p)->held>=1); (p)->held--; } while(0)
static struct sce_proc *sce_proc_get(struct proc *p) { return p->p_emuldata; }
static struct proc *pfind(int pid) {
    struct proc *p=pid==123?&remote:pid==1?&current:NULL;
    if(p) lock(p); return p;
}
static struct sce_proc *sce_proc_hold(struct proc *p) {
    assert(p->p_mtx); if(p->p_emuldata) p->p_emuldata->refs++; return p->p_emuldata;
}
static void sce_proc_release(struct sce_proc *s) { assert(s->refs>1); s->refs--; }
static int p_cansignal(struct thread *t,struct proc *p,int sig) {
    assert(t==&td && p->p_mtx && sig==17); return permission;
}
static void notify(struct proc *p,long hint) {
    struct knote *kn;
    assert(p->p_mtx);
    SLIST_FOREACH(kn,&p->p_klist->kl_list,kn_selnext) {
        assert(kn->kn_influx==0 && kn->kn_kq->kq_lock);
        assert(kn->kn_fop->f_event(kn,hint)==0);
    }
}
static void kern_psignal(struct proc *p,int sig) {
    assert(p->p_mtx && !self.lock.locked && !target.lock.locked);
    notify(p,NOTE_SIGNAL|sig);
    if(sig==17) { stops++; p->p_flag|=P_STOPPED_SIG; }
    else { assert(sig==19); continues++; p->p_flag&=~P_STOPPED_SIG; }
}
static int invoke(int nr,int pid);
static void sce_stop_exit(void *,struct proc *);
static int msleep(void *ident,int *mtx,int flags,const char *name,int ticks) {
    assert(ident==&target && mtx==&remote.p_mtx && flags==(PWAIT|PCATCH) && ticks==1 && name);
    assert(remote.held>=1 && target.refs>=2 && !self.lock.locked && !target.lock.locked);
    waits++;
    if(mode==1) return EINTR;
    if(mode==2) {
        remote.p_flag|=P_WEXIT;
        unlock(&remote); sce_stop_exit(NULL,&remote); lock(&remote);
    }
    /* Deterministic lock-drop injections, before the adapter rechecks even
     * a fully suspended target. Exec preserves the native signal-stop bit. */
    else if(mode==3) {
        assert(remote.p_numthreads==1);
        remote.p_emuldata=&replacement;
        remote.p_suspcount=1;
    }
    else if(mode==4) kern_psignal(&remote,SIGCONT);
    else if(mode==5 || mode==6) {
        remote.p_flag|=mode==5?P_INEXEC:P_STOPPED_SINGLE;
        remote.p_suspcount=remote.p_numthreads;
    }
    else if(mode>=7 && mode<=11) {
        int injection=mode;
        /* msleep drops PROC_LOCK; each native operation retakes it. */
        unlock(&remote); lock(&remote);
        if(injection==9 || injection==10) {
            remote.p_flag|=P_TRACED;
            remote.p_flag&=~P_STOPPED_SIG; /* PT_ATTACH release */
            kern_psignal(&remote,SIGSTOP); /* traced notification revokes */
            remote.p_flag&=~(P_STOPPED_SIG|P_TRACED); /* PT_DETACH/CONT, no signal */
        } else kern_psignal(&remote,SIGCONT);
        if(injection!=11) remote.p_emuldata=&replacement;
        remote.p_suspcount=0;
        if(injection==7 || injection==9 || injection==11)
            kern_psignal(&remote,SIGSTOP);
        else {
            /* A fresh Sony owner completes before the abandoned waiter. */
            unlock(&remote); mode=0;
            remote.p_suspcount=remote.p_numthreads;
            assert(invoke(561,123)==0);
            lock(&remote);
        }
        remote.p_suspcount=remote.p_numthreads;
    }
    else remote.p_suspcount=remote.p_numthreads;
    return EWOULDBLOCK;
}
/* The test runner concatenates the production source here. */
