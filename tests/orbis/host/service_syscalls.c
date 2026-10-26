/* Production handlers appended after this shim by test_service_syscalls.
 * All in-memory data here is synthetic; no firmware bytes are fixtures.
 */
#include <assert.h>
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <limits.h>
#include <pthread.h>
#include <stdatomic.h>
#ifndef __offsetof
#define __offsetof offsetof
#endif
#include <compat/sce/sce_timezone.h>
#define MAXCOMLEN 19
#define PRS_NORMAL 1
#define P_WEXIT 1
#define PAGE_SIZE 4096
#define SCE_PAGE_SIZE 16384
#define howmany(x,y) (((x)+(y)-1)/(y))
#define PGET_NOTWEXIT 1
#define PGET_NOTID 2
#define M_TEMP 0
#define M_WAITOK 1
#define LOG_WARNING 4
typedef unsigned u_int;
#define MIN(a,b) ((a)<(b)?(a):(b))
#define MAX(a,b) ((a)>(b)?(a):(b))
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define SI_SUB_EXEC 0
#define SI_ORDER_FIRST 0
#define SYSINIT(a,b,c,d,e)
#define SYSUNINIT(a,b,c,d,e)
static _Thread_local int jail_locked;
struct prison { pthread_mutex_t pr_mtx; void *zone; };
static struct prison jail1={PTHREAD_MUTEX_INITIALIZER,NULL};
static struct prison jail2={PTHREAD_MUTEX_INITIALIZER,NULL};
struct ucred { struct prison *cr_prison; };
static struct ucred cred={&jail1},cred2={&jail2};
static void mtx_lock(pthread_mutex_t *m) { assert(!jail_locked);pthread_mutex_lock(m);jail_locked=1; }
static void mtx_unlock(pthread_mutex_t *m) { assert(jail_locked);jail_locked=0;pthread_mutex_unlock(m); }

struct vm_map { uint64_t size; int locked; };
struct vmspace { struct vm_map vm_map; unsigned resident, refs; };
struct proc { int p_pid,p_state,p_flag; void *p_sysent; int denied,locked,held,blocked; char p_comm[20]; struct vmspace *vm; };
struct thread { int td_tid; struct proc *td_proc; struct ucred *td_ucred; char td_name[20]; long td_retval[2]; };
static struct vmspace vm={{262144,0},8,0};
static struct proc own={20,1,0,(void *)1,0,0,0,0,"own-process",&vm};
static struct proc other={21,1,0,(void *)1,0,0,0,0,"other-process",&vm};
static struct thread td={100001,&own,&cred,"own-thread",{99,0}};
static struct thread foreign={100002,&other,&cred2,"other-thread",{0,0}};
static void *sce_exec_sysvec=(void *)1;
static void PROC_LOCK(struct proc *p) { assert(!p->locked);p->locked=1; }
static void PROC_UNLOCK(struct proc *p) { assert(p->locked);p->locked=0; }
static struct proc *pfind(int pid) {
 struct proc *p=pid==20?&own:pid==21?&other:NULL;if(p)PROC_LOCK(p);return p;
}
static int pget(int pid,int flags,struct proc **p) { (void)flags;*p=pfind(pid);return *p?0:ESRCH; }
static struct thread *tdfind(int tid,int pid) {
 (void)pid;struct thread *t=tid==td.td_tid?&td:tid==foreign.td_tid?&foreign:NULL;
 if(t)PROC_LOCK(t->td_proc);return t;
}
static int p_cansee(struct thread *t,struct proc *p) { (void)t;assert(p->locked);return p->denied?EPERM:0; }
static void _PHOLD(struct proc *p) { assert(p->locked);p->held++; }
static void _PRELE(struct proc *p) { assert(p->locked && p->held==1);p->held--; }
static void execve_block_wait(struct thread *t,struct proc *p) { (void)t;assert(p->locked);p->blocked++; }
static void execve_unblock(struct thread *t,struct proc *p) { (void)t;assert(p->locked && p->blocked==1);p->blocked--; }
static struct vmspace *vmspace_acquire_ref(struct proc *p) {
 assert(!p->locked && p->held && p->blocked);p->vm->refs++;return p->vm;
}
static void vmspace_free(struct vmspace *v) { assert(v->refs==1 && !v->vm_map.locked);v->refs--; }
static void vm_map_lock_read(struct vm_map *m) { assert(!own.locked && !other.locked && !m->locked);m->locked=1; }
static void vm_map_unlock_read(struct vm_map *m) { assert(m->locked);m->locked=0; }
static unsigned vmspace_resident_count(struct vmspace *v) { assert(v->vm_map.locked);return v->resident; }
struct orbis_thr_get_name_args { int id; char *name; };
struct orbis_get_resident_fmem_count_args { int pid; uint64_t *resident,*total; };
struct orbis_set_timezone_info_args { const void *records; uint32_t count; };
struct orbis_utc_to_localtime_args { int64_t seconds,*converted; void *info; int32_t *offset; };
struct orbis_localtime_to_utc_args { int64_t seconds; int hint; int64_t *converted; void *info; int32_t *offset; };
int sys_orbis_set_timezone_info(struct thread *,struct orbis_set_timezone_info_args *);
int sys_orbis_thr_get_name(struct thread *,struct orbis_thr_get_name_args *);
int sys_orbis_get_resident_fmem_count(struct thread *,struct orbis_get_resident_fmem_count_args *);
int sys_orbis_utc_to_localtime(struct thread *,struct orbis_utc_to_localtime_args *);
int sys_orbis_localtime_to_utc(struct thread *,struct orbis_localtime_to_utc_args *);
static int copyout(const void *s,void *d,size_t n) {
 assert(!jail_locked && !own.locked && !other.locked && !vm.vm_map.locked);
 if((uintptr_t)d<4096)return EFAULT;memcpy(d,s,n);return 0;
}
static size_t tstrlcpy(char *d,const char *s,size_t n) { size_t len=strlen(s);if(n){size_t k=len<n?len:n-1;memcpy(d,s,k);d[k]=0;}return len; }
#define strlcpy tstrlcpy
/* Jail OSD doubles retain the real mutex/publication discipline. */
static _Atomic int allocations,logs;
static int64_t time_second=1720051200;
static int copyin_error;
static void *copyin_mutate;
static int copyin(const void *s,void *d,size_t n) {
 assert(!jail_locked);
 if(copyin_error || (uintptr_t)s<4096 || (uintptr_t)s>UINTPTR_MAX-n)return EFAULT;
 memcpy(d,s,n);
 if(copyin_mutate)memset(copyin_mutate,0,n);
 return 0;
}
static void *kmalloc(size_t n,int type,int flags) {
 (void)type;(void)flags;assert(!jail_locked);allocations++;return calloc(1,n);
}
static void kfree(void *p,int type) { (void)type;if(p)allocations--;free(p); }
static void (*zone_drop)(void *);
static int osd_jail_register(void (*drop)(void *),const void *methods) {
 assert(!methods);zone_drop=drop;return 1;
}
static void osd_jail_deregister(int slot) {
 assert(slot==1);zone_drop(jail1.zone);zone_drop(jail2.zone);jail1.zone=jail2.zone=NULL;
}
static void **osd_reserve(int slot) {
 assert(slot==1 && !jail_locked);return kmalloc(sizeof(void *),0,0);
}
static void *osd_jail_get(struct prison *pr,int slot) { assert(slot==1 && jail_locked);return pr->zone; }
static int osd_jail_set_reserved(struct prison *pr,int slot,void **rsv,void *value) {
 assert(slot==1 && jail_locked);pr->zone=value;kfree(rsv,0);return 0;
}
static int atomic_testandset_int(u_int *p,u_int bit) {
 unsigned before=__atomic_fetch_or(p,1U<<bit,__ATOMIC_RELAXED);return (before>>bit)&1;
}
static void tlog(int pri,const char *fmt,...) { (void)pri;(void)fmt;assert(!jail_locked);logs++; }
#define log tlog
#define malloc(n,t,f) kmalloc(n,t,f)
#define free(p,t) kfree(p,t)
