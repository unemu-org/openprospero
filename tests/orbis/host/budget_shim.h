/* Primitive doubles for the complete production budget implementation.
 * Track sleeping allocation and user access under locks; real kernel headers
 * and guest tests separately cover ABI and WITNESS behavior.
 */
#include <assert.h>
#include <errno.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#define _KERNEL
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#ifndef __offsetof
#define __offsetof(s,f) offsetof(s,f)
#endif
#include "compat/sce/sce_budget.h"
/* Same record as the production sce_proc; primitive doubles surround it. */
/* LAUNCH_RECORD */
#define KASSERT(c,m) assert(c)
#define M_WAITOK 1
#define M_ZERO 2
#define MALLOC_DEFINE(n,s,d) int n
#define MIN(a,b) ((a)<(b)?(a):(b))
#define PR_MAXMETHOD 1
#define PR_METHOD_ATTACH 0
#define SYSINIT(n,s,o,f,a)
#define SYSUNINIT(n,s,o,f,a)
#define LOG_WARNING 4
static _Thread_local int spinlocks, sxlocks;
static _Atomic int allocations, diagnostics;
static void *host_malloc(size_t size, int kind, int flags) {
    (void)kind; (void)flags; assert(!spinlocks && !sxlocks);
    void *p=calloc(1,size); assert(p); allocations++; return p;
}
static void host_free(void *p, int kind) { (void)kind; assert(!spinlocks); allocations--; free(p); }
#define malloc(n,k,f) host_malloc(n,k,f)
#define free(p,k) host_free(p,k)
#define MTX_DEF 0
struct mtx { pthread_mutex_t mutex; bool domain; };
static void mtx_init(struct mtx *m, const char *name, void *type, int opts) {
    (void)name; (void)type; (void)opts;
    assert(!spinlocks && !sxlocks); assert(!pthread_mutex_init(&m->mutex,NULL)); m->domain=true;
}
static void mtx_destroy(struct mtx *m) { assert(!spinlocks); assert(!pthread_mutex_destroy(&m->mutex)); }

static void mtx_lock(struct mtx *m) {
    assert(!spinlocks && (!sxlocks || m->domain)); assert(!pthread_mutex_lock(&m->mutex)); spinlocks++;
}
static void mtx_unlock(struct mtx *m) { spinlocks--; assert(!pthread_mutex_unlock(&m->mutex)); }
struct sx { pthread_mutex_t mutex; };
static _Thread_local void (*before_sx_lock)(void);
static void sx_xlock(struct sx *s) {
    assert(!spinlocks);
    if(before_sx_lock) { void (*hook)(void)=before_sx_lock; before_sx_lock=NULL; hook(); }
    assert(!pthread_mutex_lock(&s->mutex)); sxlocks++;
}
static void sx_xunlock(struct sx *s) { sxlocks--; assert(!pthread_mutex_unlock(&s->mutex)); }
#define sx_slock sx_xlock
#define sx_sunlock sx_xunlock
struct prison { struct prison *pr_parent; struct mtx pr_mtx; void *osd; };
static struct prison prison0={.pr_mtx={PTHREAD_MUTEX_INITIALIZER}};
struct ucred { struct prison *cr_prison; };
struct sce_proc {
    struct sx lock;
    struct sce_budget *budget;
    bool budget_set, title;
    int ptype;
    u_int budget_logged, refs;
    struct sce_launch_record launch;
    u_int launch_logged;
};
struct proc { struct mtx lock; struct sce_proc *p_emuldata; void *p_sysent; int p_pid; char p_comm[16]; };
struct thread { struct proc *td_proc; struct ucred *td_ucred; long td_retval[2]; };
#define PROC_LOCK(p) mtx_lock(&(p)->lock)
#define PROC_UNLOCK(p) mtx_unlock(&(p)->lock)
static void refcount_init(u_int *p, u_int n) { *p=n; }
static void refcount_acquire(u_int *p) { assert(__atomic_fetch_add(p,1,__ATOMIC_RELAXED)>0); }
static bool refcount_release(u_int *p) { u_int n=__atomic_fetch_sub(p,1,__ATOMIC_ACQ_REL); assert(n); return n==1; }
static struct sce_proc *sce_proc_get(struct proc *p) { assert(p->p_sysent==(void *)1); return p->p_emuldata; }
static struct sce_proc *sce_proc_hold(struct proc *p) {
    assert(spinlocks);
    if(p->p_sysent!=(void *)1 || !p->p_emuldata) return NULL;
    refcount_acquire(&p->p_emuldata->refs); return p->p_emuldata;
}
static void sce_proc_release(struct sce_proc *sp) { assert(!spinlocks); assert(!refcount_release(&sp->refs)); }
static bool atomic_testandset_int(u_int *p, u_int bit) { return __atomic_fetch_or(p,1U<<bit,__ATOMIC_RELAXED)&(1U<<bit); }
static void host_log(int level, const char *fmt, ...) { (void)level; (void)fmt; assert(!spinlocks && !sxlocks); diagnostics++; }
#define log host_log
static int copyin(const void *src, void *dst, size_t n) {
    assert(!spinlocks && !sxlocks); if((uintptr_t)src<4096) return EFAULT; memcpy(dst,src,n); return 0;
}
static int copyout(const void *src, void *dst, size_t n) {
    assert(!spinlocks && !sxlocks); if((uintptr_t)dst<4096) return EFAULT; memcpy(dst,src,n); return 0;
}
static int copyinstr(const void *src, void *dst, size_t n, size_t *done) {
    assert(!spinlocks && !sxlocks); if((uintptr_t)src<4096) return EFAULT;
    size_t len=strnlen(src,n); if(len==n) return ENAMETOOLONG;
    memcpy(dst,src,len+1); if(done) *done=len+1; return 0;
}
typedef int (*osd_method_t)(void *, void *);
static void (*domain_destructor)(void *);
static osd_method_t attach_method;
static int osd_jail_register(void (*drop)(void *), osd_method_t *methods) {
    domain_destructor=drop; attach_method=methods[0]; return 1;
}
static void osd_jail_deregister(int slot) { assert(slot==1); }
static void **osd_reserve(int slot) { assert(slot==1); assert(!spinlocks && !sxlocks); return (calloc)(1,sizeof(void *)); }
static void *osd_jail_get(struct prison *p, int slot) { assert(spinlocks && slot==1); return p->osd; }
static int osd_jail_set_reserved(struct prison *p, int slot, void **rsv, void *d) {
    assert(spinlocks && slot==1 && !p->osd); (free)(rsv); p->osd=d; return 0;
}
static void osd_free_reserved(void **rsv) { assert(!spinlocks); (free)(rsv); }
struct orbis_budget_getid_args { int dummy; };
struct orbis_budget_create_args { const char *name; int ptype; const void *entries; int count; void *granted; };
struct orbis_budget_delete_args { int id; };
struct orbis_budget_get_args { int id; void *entries; int *count; };
struct orbis_budget_set_args { int id; };
struct orbis_budget_get_ptype_of_budget_args { int id; };
struct orbis_app_state_change_args { int state; };
struct orbis_reserve_2mb_page_args { uint64_t amount; int mode; };
int sys_orbis_app_state_change(struct thread *, struct orbis_app_state_change_args *);
int sys_orbis_reserve_2mb_page(struct thread *, struct orbis_reserve_2mb_page_args *);
int sys_orbis_budget_getid(struct thread *, struct orbis_budget_getid_args *);
int sys_orbis_budget_create(struct thread *, struct orbis_budget_create_args *);
int sys_orbis_budget_delete(struct thread *, struct orbis_budget_delete_args *);
int sys_orbis_budget_get(struct thread *, struct orbis_budget_get_args *);
int sys_orbis_budget_set(struct thread *, struct orbis_budget_set_args *);
int sys_orbis_budget_get_ptype_of_budget(struct thread *, struct orbis_budget_get_ptype_of_budget_args *);
