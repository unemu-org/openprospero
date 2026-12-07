/* Checked FreeBSD KPI doubles for executing sce_ipmi.c on the host. */
#include <assert.h>
#include <setjmp.h>
#include <stdio.h>
#include <signal.h>
#include <errno.h>
#include <limits.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/queue.h>
#include <time.h>
#ifndef TAILQ_FOREACH_SAFE
#define TAILQ_FOREACH_SAFE(v,h,f,n) \
 for((v)=TAILQ_FIRST(h);(v)&&((n)=TAILQ_NEXT(v,f),1);(v)=(n))
#endif
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#ifndef __offsetof
#define __offsetof __builtin_offsetof
#endif
typedef unsigned int u_int;
#define MAX(a,b) ((a)>(b)?(a):(b))
#define KASSERT(c,m) assert(c)
#define MA_OWNED 1
#define MTX_DEF 0
#define M_WAITOK 1
#define M_ZERO 2
#define MALLOC_DEFINE(a,b,c) int a __unused
#define SI_SUB_EXEC 0
#define SI_ORDER_FIRST 0
#define SYSINIT(a,b,c,f,v) static void *a##_init_ref __unused = (void *)f
#define SYSUNINIT(a,b,c,f,v) static void *a##_uninit_ref __unused = (void *)f
#define PR_MAXMETHOD 5
#define PR_METHOD_ATTACH 4
#define C_ABSOLUTE 1
#define SBT_1S (1LL << 32)
#define SBT_1US (SBT_1S / 1000000)
#ifndef ERESTART
#define ERESTART 999
#endif
#ifndef ECONNRESET
#define ECONNRESET 54
#endif
typedef int lwpid_t;
typedef int64_t sbintime_t;
/* FreeBSD sys/sys/time.h: 32.32 seconds, decimal -> SBT rounds up,
 * SBT -> decimal rounds down. Split seconds to avoid overflow. Inputs here
 * are nonnegative monotonic times and uint32_t microsecond budgets. */
static inline __unused sbintime_t ustosbt(int64_t us) {
 return us/1000000*SBT_1S+(us%1000000*SBT_1S+999999)/1000000;
}
static inline __unused int64_t sbttous(sbintime_t sbt) {
 return sbt/SBT_1S*1000000+sbt%SBT_1S*1000000/SBT_1S;
}
static inline sbintime_t nstosbt(int64_t ns) {
 return ns/1000000000*SBT_1S+(ns%1000000000*SBT_1S+999999999)/1000000000;
}
static inline int64_t sbttons(sbintime_t sbt) {
 return sbt/SBT_1S*1000000000+sbt%SBT_1S*1000000000/SBT_1S;
}
#ifdef HOST_EVF_CLOCK
/* A frozen monotonic clock lets EVF tests inspect 71-minute deadlines without
 * waiting in real time; CVs still use pthreads and can be signalled normally. */
static _Atomic sbintime_t host_clock, host_deadline;
#endif
static _Thread_local int locks;
static _Atomic int allocations;
struct mtx { pthread_mutex_t m; };
struct cv { pthread_cond_t c;unsigned waiters; };
struct sx { pthread_mutex_t m; };
static void mtx_init(struct mtx *m,const char *n,void *p,int f) {
 (void)n;(void)p;(void)f;assert(!pthread_mutex_init(&m->m,0));
}
static void mtx_destroy(struct mtx *m) { assert(!pthread_mutex_destroy(&m->m)); }
static void mtx_lock(struct mtx *m) { assert(!pthread_mutex_lock(&m->m));locks++; }
static void mtx_unlock(struct mtx *m) { assert(locks>0);locks--;assert(!pthread_mutex_unlock(&m->m)); }
static void mtx_assert(struct mtx *m,int f) { (void)m;(void)f;assert(locks); }
static void sx_xlock(struct sx *s) { assert(!pthread_mutex_lock(&s->m));locks++; }
static void sx_xunlock(struct sx *s) { locks--;assert(!pthread_mutex_unlock(&s->m)); }
#define sx_slock sx_xlock
#define sx_sunlock sx_xunlock
static void cv_init(struct cv *c,const char *n) { (void)n;c->waiters=0;assert(!pthread_cond_init(&c->c,0)); }
static void cv_destroy(struct cv *c) { assert(!pthread_cond_destroy(&c->c)); }
static void cv_broadcast(struct cv *c) { assert(!pthread_cond_broadcast(&c->c)); }
static sbintime_t sbinuptime(void) {
#ifdef HOST_EVF_CLOCK
 sbintime_t now=atomic_load(&host_clock);if(now)return now;
#endif
 struct timespec t;clock_gettime(CLOCK_MONOTONIC,&t);return t.tv_sec*SBT_1S+nstosbt(t.tv_nsec);
}
struct prison { struct prison *pr_parent;struct mtx pr_mtx;void *osd; };
static struct prison prison0;
struct ucred { struct prison *cr_prison; };
struct sce_proc { struct sx lock;struct sce_ipmi_owner *ipmi;bool title; };
struct proc { void *p_sysent;struct sce_proc *p_emuldata;int p_pid; };
struct thread { struct proc *td_proc;struct ucred *td_ucred;int td_tid;long td_retval[2];_Atomic int interrupt;void *osd; };
static _Thread_local struct thread *current;
static int cv_wait_sig(struct cv *c,struct mtx *m) {
 int e=atomic_exchange(&current->interrupt,0);if(e)return e;
 c->waiters++;locks--;assert(!pthread_cond_wait(&c->c,&m->m));locks++;c->waiters--;
 return atomic_exchange(&current->interrupt,0);
}
static int cv_timedwait_sig_sbt(struct cv *c,struct mtx *m,sbintime_t d,int p,int f) {
 (void)p;(void)f;struct timespec t;clock_gettime(CLOCK_REALTIME,&t);
#ifdef HOST_EVF_CLOCK
 host_deadline=d;
#endif
 int64_t ns=t.tv_sec*1000000000LL+t.tv_nsec+sbttons(d-sbinuptime());t.tv_sec=ns/1000000000;t.tv_nsec=ns%1000000000;
 int e=atomic_exchange(&current->interrupt,0);if(e)return e;
 c->waiters++;locks--;e=pthread_cond_timedwait(&c->c,&m->m,&t);locks++;c->waiters--;
 int sig=atomic_exchange(&current->interrupt,0);return sig ? sig : e==ETIMEDOUT ? EWOULDBLOCK : e;
}
static void *kmalloc(size_t n,int flags) { assert(!locks);void *p=flags&M_ZERO?calloc(1,n):malloc(n);assert(p);allocations++;return p; }
static void kfree(void *p) { assert(!locks);if(p){allocations--;free(p);} }
#define malloc(n,t,f) kmalloc(n,f)
#define free(p,t) kfree(p)
static void refcount_init(unsigned *p,unsigned n) { __atomic_store_n(p,n,__ATOMIC_SEQ_CST); }
static void refcount_acquire(unsigned *p) { __atomic_add_fetch(p,1,__ATOMIC_SEQ_CST); }
static bool refcount_release(unsigned *p) { return __atomic_sub_fetch(p,1,__ATOMIC_SEQ_CST)==0; }
static _Atomic uintptr_t copy_gate_address;
static _Atomic int copy_gate_state;
static _Atomic uintptr_t copy_fault_address;
static pthread_mutex_t copy_gate_mutex=PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t copy_gate_cv=PTHREAD_COND_INITIALIZER;
static void copy_gate(const void *p) {
 if ((uintptr_t)p!=atomic_load(&copy_gate_address))return;
 pthread_mutex_lock(&copy_gate_mutex);
 atomic_store(&copy_gate_state,1);
 while(atomic_load(&copy_gate_state)!=2)pthread_cond_wait(&copy_gate_cv,&copy_gate_mutex);
 pthread_mutex_unlock(&copy_gate_mutex);
}
static int copyin(const void *p,void *d,size_t n) { assert(!locks);if((uintptr_t)p<4096)return EFAULT;copy_gate(p);memcpy(d,p,n);return 0; }
static int copyout(const void *p,void *d,size_t n) { assert(!locks);if((uintptr_t)d<4096)return EFAULT;copy_gate(d);if((uintptr_t)d==atomic_load(&copy_fault_address))return EFAULT;memcpy(d,p,n);return 0; }
static int copyinstr(const void *p,void *d,size_t n,size_t *done) {
 assert(!locks);if((uintptr_t)p<4096)return EFAULT;size_t len=strnlen(p,n);if(len==n)return ENAMETOOLONG;memcpy(d,p,len+1);if(done)*done=len+1;return 0;
}
static void *sce_exec_sysvec=(void *)42;
static _Thread_local bool proc_locked;
#define PROC_LOCK(p) do { (void)(p);assert(!proc_locked);proc_locked=true; } while (0)
#define PROC_UNLOCK(p) do { (void)(p);assert(proc_locked);proc_locked=false; } while (0)
static struct sce_proc *sce_proc_get(struct proc *p) { return p->p_emuldata; }
static struct sce_proc *sce_proc_hold(struct proc *p) { return p->p_emuldata; }
static void sce_proc_release(struct sce_proc *p) { (void)p; }
static void sce_unsupported(struct thread *t,const char *w,const char *f,...) { (void)t;(void)w;(void)f; }
typedef int (*osd_method_t)(void *,void *);
static void (*osd_destructor)(void *);
static int osd_jail_register(void (*f)(void *),osd_method_t *m) { (void)m;osd_destructor=f;return 1; }
static void osd_jail_deregister(int slot) { (void)slot; }
static void **osd_reserve(int slot) { (void)slot;return malloc(8,0,M_WAITOK); }
static void osd_free_reserved(void **p) { free(p,0); }
static void *osd_jail_get(struct prison *p,int s) { (void)s;return p->osd; }
/* Real reserved storage is consumed without allocating/freeing under pr_mtx. */
static _Thread_local void **consumed;
static int osd_jail_set_reserved(struct prison *p,int s,void **r,void *d) { (void)s;p->osd=d;consumed=r;return 0; }
#ifndef HOST_EVF_CLOCK
static void (*thread_osd_destructor)(void *);
static int osd_thread_register(void (*f)(void *)) { thread_osd_destructor=f;return 1; }
static void osd_thread_deregister(int s) { (void)s; }
static void *osd_thread_get(struct thread *td,int s) { (void)s;return td->osd; }
static int osd_thread_set_reserved(struct thread *td,int s,void **r,void *d) {
 (void)s;assert(!td->osd);td->osd=d;osd_free_reserved(r);return 0;
}
static void osd_thread_exit(struct thread *td) {
 if(td->osd){thread_osd_destructor(td->osd);td->osd=0;}
}
#endif
/* SDT double: records the last ipmi-diag firing (pid, kid, size, record). */
static _Atomic int diag_fired __unused;
static int diag_pid __unused;
static uint32_t diag_kid __unused;
static size_t diag_size __unused;
static uint64_t diag_record[8] __unused;
static void host_diag(int pid,uint32_t kid,size_t size,const uint64_t *record) {
 diag_pid=pid;diag_kid=kid;diag_size=size;memcpy(diag_record,record,sizeof(diag_record));diag_fired++;
}
#define SDT_PROVIDER_DECLARE(p)
#define SDT_PROBE_DEFINE4(p,m,f,n,...)
#define SDT_PROBE4(p,m,f,n,a0,a1,a2,a3) host_connect_failure(a0,a1,a2,a3)
#define SDT_PROBE_DEFINE6(p,m,f,n,...)
#define SDT_PROBE6(p,m,f,n,a0,a1,a2,a3,a4,a5) host_diag(a0,a1,a2,a5)
static pthread_mutex_t connect_failure_lock = PTHREAD_MUTEX_INITIALIZER;
static int connect_failure_count,connect_failure_pid,connect_failure_errno;
static uint32_t connect_failure_kid;
static char connect_failure_name[256];
static void host_connect_failure(int pid,uint32_t kid,const char *name,int error) {
 pthread_mutex_lock(&connect_failure_lock);
 connect_failure_pid=pid;connect_failure_kid=kid;connect_failure_errno=error;
 memcpy(connect_failure_name,name,sizeof(connect_failure_name));connect_failure_count++;
 pthread_mutex_unlock(&connect_failure_lock);
}
struct orbis_ipmimgr_call_args { uint32_t op,kid;int32_t *result;const void *args;size_t args_size;uint64_t cookie; };

static _Thread_local jmp_buf fatal_jump;
static _Atomic unsigned fatal_option __unused;
static void sigexit(struct thread *td, int sig) {
 (void)td;assert(sig==SIGABRT && proc_locked && !locks);proc_locked=false;longjmp(fatal_jump,1);
}
static int host_exception(const char *format, unsigned option) {
 (void)format;fatal_option=option;return 0;
}
#define printf host_exception
