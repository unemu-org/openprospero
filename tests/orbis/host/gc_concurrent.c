/* SPDX-License-Identifier: BSD-2-Clause
 * Real pthread graphics/aspace locks and a two-thread taskqueue. Production
 * admission, MAP publication, revoke, retirement, controls and teardown run
 * together; only VM page acquisition and the wire device are modeled.
 * GC_CONCURRENT_REAL_DCE also links production dce_exec.c/dce.c (no DCE
 * stubs): real ioctl admission of ordinary flips, token claim/retirement,
 * FLIP_DONE matching and explicit port close race with real GC retirement. */
#if defined(GC_CONCURRENT_REAL_DCE) || defined(GC_CONCURRENT_FORK_GATE)
#define GC_CONCURRENT_DCE 1 /* production dce_exec.c and dce.c linked */
#endif
#include <assert.h>
#include <errno.h>
#include <inttypes.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdatomic.h>
#include <time.h>
#ifdef GC_CONCURRENT_DCE
#include <strings.h>
#include <sys/queue.h>
#include <sys/time.h>
#endif
#ifdef GC_CONCURRENT_FORK_GATE
#include <stddef.h>
#include <sys/queue.h>
#endif
#ifndef ERESTART
#define ERESTART (-1)
#endif
typedef unsigned u_int;
typedef unsigned long u_long;
typedef int64_t sbintime_t;
typedef void *vm_object_t;
typedef uint64_t vm_page_t;
typedef uintptr_t vm_offset_t;
static vm_offset_t pmap_quick_enter_page(vm_page_t page) {return (uintptr_t)page;}
static void pmap_quick_remove_page(vm_offset_t alias) {(void)alias;}
#define atomic_load_acq_32(p) __atomic_load_n(p,__ATOMIC_ACQUIRE)
#define atomic_thread_fence_rel() __atomic_thread_fence(__ATOMIC_RELEASE)
static int suword32(volatile void *address, int32_t word) {(void)address;(void)word;abort();}
#define _KERNEL
#include <compat/orbis/dev/gc/graphics.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define __packed __attribute__((packed))
#define M_WAITOK 0
#define M_ZERO 0
#define M_GC_EXEC 0
#define PWAIT 0
#define PCATCH 1
#define SA_XLOCKED 1
#define PAGE_SIZE 4096ULL
#define PAGE_MASK (PAGE_SIZE-1)
#define atop(n) ((n)/PAGE_SIZE)
#define trunc_page(n) ((n)&~PAGE_MASK)
#define round_page(n) (((n)+PAGE_MASK)&~PAGE_MASK)
#define MIN(a,b) ((a)<(b)?(a):(b))
#define MAX(a,b) ((a)>(b)?(a):(b))
#define KASSERT(c,m) assert(c)
#define VM_PAGE_TO_PHYS(p) (p)
#define OPGPU_MAP_BATCH 16
#define SDT_PROBE3(a,b,c,d,e,f,g) ((void)0)
#define SDT_PROBE6(a,b,c,d,e,f,g,h,i,j) ((void)0)
#define atomic_add_int(p,n) __atomic_fetch_add(p,n,__ATOMIC_SEQ_CST)
#define atomic_subtract_int(p,n) __atomic_fetch_sub(p,n,__ATOMIC_SEQ_CST)
#define atomic_load_acq_int(p) __atomic_load_n(p,__ATOMIC_ACQUIRE)
#define atomic_store_rel_int(p,n) __atomic_store_n(p,n,__ATOMIC_RELEASE)
struct sx {pthread_mutex_t mutex;pthread_cond_t changed;};
/* EXPORT */
#ifdef GC_CONCURRENT_FORK_GATE
/* Only what production orbis_graphics_range() reads: Sony attributes, then
 * one VM entry. */
struct sce_mmap_attr {TAILQ_ENTRY(sce_mmap_attr) link;uint64_t start,end;int gpu_prot,kind;bool committed;};
#define SCE_MMAP_RESERVATION 1
#define SCE_MMAP_POOL 2
#define MAP_ENTRY_GUARD 1
#define MAP_ENTRY_IS_SUB_MAP 2
struct vm_map_entry {uint64_t start,end;unsigned eflags;};
typedef struct vm_map_entry *vm_map_entry_t;
struct vm_map {struct vm_map_entry header,entry;};
typedef struct vm_map *vm_map_t;
#endif
struct vmspace {
 unsigned unused;
#ifdef GC_CONCURRENT_FORK_GATE
 struct vm_map vm_map;
#endif
};
struct sce_aspace {
 struct sx lock;unsigned gpu_busy,fork_copies,gpu_revoke_drops;bool gpu_failed;
 void *gpu_changing;struct gc_export *gpu_exports,*gpu_revoking;
#ifdef GC_CONCURRENT_FORK_GATE
 TAILQ_HEAD(,sce_mmap_attr) mmap_attrs;
#endif
};
struct sce_proc {
 struct sce_aspace *aspace;uint32_t gpu_context;uint64_t gpu_epoch,gpu_submit;
 unsigned refs,gpu_retired,gpu_controls;bool gpu_faulted;struct gc_queue *gpu_queue;
#ifdef GC_CONCURRENT_DCE
 struct sx lock;unsigned gpu_flips;bool title;
#endif
};
struct proc {struct sce_proc *sp;int p_pid;struct vmspace *p_vmspace;};
#ifdef GC_CONCURRENT_DCE
struct prison {int pr_id;unsigned refs;};
struct ucred {struct prison *cr_prison;};
#else
struct ucred;
#endif
struct thread {struct proc *td_proc;struct ucred *td_ucred;};
struct gc_target {struct sce_proc *state;uint32_t execution_fault,eop_ident;};
struct opgpu_header {uint32_t magic;uint16_t version,type;uint32_t len,seq;};
struct opgpu_transfer {void *frame;size_t size;unsigned count;bool present,published;uint64_t epoch;uint32_t ctx;};
static struct sce_aspace space;
static pthread_mutex_t graphics_mutex=PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t graphics_changed=PTHREAD_COND_INITIALIZER;
static _Thread_local bool graphics;
static _Thread_local struct sx *held_sx;
static _Thread_local int identity;
#define curthread ((void *)&identity)
#define sx_assert(s,f) assert(held_sx==(s))
static atomic_uint revoke_waits,change_waits,control_waits;
static unsigned held_exports,held_pages,quarantined,gc_requests;
static pthread_mutex_t race_mutex=PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t race_changed=PTHREAD_COND_INITIALIZER;
static bool race_gap,race_admitted,race_mode;
static _Thread_local unsigned race_entries;
static _Thread_local bool race_flip;
#ifdef GC_CONCURRENT_REAL_DCE
/* Set by the modeled pin of the unmapped label page; the failing thread's next
 * graphics entry is its retirement re-entry (see admission_resume). */
static void admission_resume(void);
static _Thread_local bool failed_label_pin,close_armed;
static bool close_gap,close_done;
#endif
static void lock(pthread_mutex_t *m){assert(!pthread_mutex_lock(m));}
static void unlock(pthread_mutex_t *m){assert(!pthread_mutex_unlock(m));}
#ifdef GC_CONCURRENT_FORK_GATE
/* fork1()'s thread_single(SINGLE_BOUNDARY), as FreeBSD's weed_inhib() does
 * it: interruptible sleeps (sx_sleep PCATCH, a contended sx_xlock_sig) of a
 * sibling are aborted with ERESTART, and stay aborted until
 * thread_single_end. Uninterruptible waits (orbis_graphics_enter, sx_xlock)
 * cannot be aborted. graphics_lock names graphics sx, i.e. graphics_mutex. */
static struct sx graphics_lock;
static _Thread_local atomic_bool *single_abort;
static atomic_bool p_abort; /* the forking process P's pending single-threading */
static _Thread_local bool fork_submitter,fork_peer,fork_binder,binder_paused,binder_control;
static _Thread_local unsigned fork_entries;
static bool fork_window,peer_parked,gate_closed,at_boundary,single_ended;
static bool binder_holds_control,close_started,gate_closed2;
static atomic_uint gate_sleeps_holding_graphics,gate_sleeps_holding_control;
static struct sce_proc *q_image; /* the other process Q's image */
static bool aborted(void){return single_abort!=NULL&&atomic_load(single_abort);}
static void wait_flag(bool *flag){
 lock(&race_mutex);while(!*flag)assert(!pthread_cond_wait(&race_changed,&race_mutex));unlock(&race_mutex);
}
static void set_flag(bool *flag){
 lock(&race_mutex);*flag=true;assert(!pthread_cond_broadcast(&race_changed));unlock(&race_mutex);
}
#define sx_xlocked(s) ((s)==&graphics_lock?graphics:held_sx==(s))
#endif
static void sx_xlock(struct sx *s){
#ifdef GC_CONCURRENT_FORK_GATE
 if(s==&graphics_lock){orbis_graphics_enter();return;}
#endif
 assert(!held_sx);lock(&s->mutex);held_sx=s;
}
static int sx_try_xlock(struct sx *s) {
 assert(graphics&&!held_sx);int e=pthread_mutex_trylock(&s->mutex);
 if(e==EBUSY)return 0;assert(!e);held_sx=s;return 1;
}
static void sx_xunlock(struct sx *s){
#ifdef GC_CONCURRENT_FORK_GATE
 if(s==&graphics_lock){orbis_graphics_leave();return;}
#endif
 assert(held_sx==s);held_sx=NULL;unlock(&s->mutex);
}
static int sx_xlock_sig(struct sx *s){
#ifdef GC_CONCURRENT_FORK_GATE
 /* An uncontended acquisition succeeds even when aborted, as in FreeBSD.
  * graphics_ioctl's acquisition of graphics sx is the interruptible one. */
 pthread_mutex_t *m=s==&graphics_lock?&graphics_mutex:&s->mutex;
 assert(!held_sx&&(s!=&graphics_lock||!graphics));
 if(s!=&graphics_lock&&fork_binder&&!binder_paused){
  /* Q's bind holds graphics sx and Q's control, about to meet the gate. */
  binder_paused=binder_control=true; /* inside orbis_dce_bind after control_begin */
  set_flag(&binder_holds_control);wait_flag(&gate_closed2);
 }
 while(pthread_mutex_trylock(m)){
  if(aborted())return ERESTART;
  nanosleep(&(struct timespec){0,100000},NULL);
 }
 if(s==&graphics_lock)graphics=true;else held_sx=s;
 return 0;
#else
 sx_xlock(s);return 0;
#endif
}
/* Kernel malloc(9)/free(9). Like INVARIANTS trashing of freed items, free
 * overwrites the whole allocation, so a stale pointer traversal faults under
 * every sanitizer (ThreadSanitizer included), not only under ASan. */
static void *kernel_alloc(size_t n){size_t *h=calloc(1,2*sizeof(*h)+n);assert(h);h[0]=n;return h+2;}
static void kernel_free(void *p){
 if(p==NULL)return;
 size_t *h=(size_t *)p-2;memset(p,0xa5,h[0]);free(h);
}
void orbis_graphics_enter(void){
 assert(!graphics&&!held_sx);
#ifdef GC_CONCURRENT_FORK_GATE
 /* The submitter's reacquisition after gc_prepare_lock's aspace wait, before
  * gpu_busy (graphics_ioctl took graphics sx with sx_xlock_sig): hold it
  * until the peer sleeps on the closed fork gate. */
 if(fork_submitter&&++fork_entries==1){
  lock(&race_mutex);fork_window=true;assert(!pthread_cond_broadcast(&race_changed));
  while(!peer_parked)assert(!pthread_cond_wait(&race_changed,&race_mutex));unlock(&race_mutex);
 }
#endif
#ifdef GC_CONCURRENT_REAL_DCE
 admission_resume();
#endif
 if(race_flip&&++race_entries==2){
  lock(&race_mutex);race_gap=true;assert(!pthread_cond_broadcast(&race_changed));
  while(!race_admitted)assert(!pthread_cond_wait(&race_changed,&race_mutex));unlock(&race_mutex);
 }
 lock(&graphics_mutex);graphics=true;
}
void orbis_graphics_leave(void){assert(graphics);graphics=false;unlock(&graphics_mutex);}
void orbis_graphics_wait(void *p){
 (void)p;assert(graphics&&!held_sx);atomic_fetch_add(&control_waits,1);
 graphics=false;assert(!pthread_cond_wait(&graphics_changed,&graphics_mutex));graphics=true;
}
static void wakeup(void *p){
#ifdef GC_CONCURRENT_FORK_GATE
 if(fork_binder&&p==q_image)binder_control=false; /* orbis_gpu_control_end(Q) */
#endif
 (void)p;assert(!pthread_cond_broadcast(&space.lock.changed));
 assert(!pthread_cond_broadcast(&graphics_changed));
}
static int sx_sleep(void *p,struct sx *s,int flags,const char *why,int ticks){
 (void)p;(void)flags;(void)ticks;
#ifdef GC_CONCURRENT_FORK_GATE
 /* Without the fix a graphics sx holder sleeps here: let it, so the
  * negative control shows the real hang rather than this assertion. */
 assert(held_sx==s);
 if(!strcmp(why,"scefork")){
  if(graphics)atomic_fetch_add(&gate_sleeps_holding_graphics,1);
  if(fork_binder&&binder_control)atomic_fetch_add(&gate_sleeps_holding_control,1);
  if(fork_peer){lock(&race_mutex);peer_parked=true;assert(!pthread_cond_broadcast(&race_changed));unlock(&race_mutex);}
 }
 if((flags&PCATCH)&&aborted())return ERESTART;
#else
 assert(!graphics&&held_sx==s);
#endif
 if(!strcmp(why,"gcrevoke"))atomic_fetch_add(&revoke_waits,1);
 if(!strcmp(why,"gcchange"))atomic_fetch_add(&change_waits,1);
 held_sx=NULL;assert(!pthread_cond_wait(&s->changed,&s->mutex));held_sx=s;
#ifdef GC_CONCURRENT_FORK_GATE
 if((flags&PCATCH)&&aborted())return ERESTART;
#endif
 return 0;
}
static struct sce_proc *sce_proc_get(struct proc *p){return p->sp;}
/* GATE */
static void vm_object_reference(vm_object_t o){(void)o;}
static void vm_object_deallocate(vm_object_t o){(void)o;}
static void vm_page_unhold_pages(vm_page_t *p,unsigned n){(void)p;(void)n;}
static pthread_mutex_t wire_mutex=PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t wire_changed=PTHREAD_COND_INITIALIZER;
static unsigned entered[3],released[3],active[3],flips[3],destroyed[3],unmaps;
static bool mapped[3];
static unsigned capacity_refusals,capacity_retries;
static int opgpu_transfer(struct opgpu_transfer *x){
 if(!x->frame){x->present=true;x->epoch=1;return 0;}
 assert(!graphics&&!held_sx&&x->size==52);
 lock(&wire_mutex);assert(!destroyed[x->ctx]);
 if(x->ctx==2&&capacity_refusals){capacity_refusals--;capacity_retries++;x->published=false;unlock(&wire_mutex);return EBUSY;}
 mapped[x->ctx]=true;x->published=true;unlock(&wire_mutex);return 0;
}
static int gc_send(uint64_t epoch,uint32_t ctx,uint16_t type,const void *body,
 size_t size,uint64_t id,struct gc_target *target){
 (void)body;(void)size;(void)id;(void)target;assert(!graphics&&!held_sx&&epoch==1&&ctx&&ctx<3);
 lock(&wire_mutex);assert(!destroyed[ctx]);
 if(type==0x30){
  assert(mapped[ctx]&&!active[ctx]);active[ctx]++;entered[ctx]++;
  assert(!pthread_cond_broadcast(&wire_changed));
  while(released[ctx]<entered[ctx])assert(!pthread_cond_wait(&wire_changed,&wire_mutex));
  active[ctx]--;
 }else if(type==0x21){assert(!active[1]&&!active[2]&&mapped[ctx]);if(!race_mode)mapped[ctx]=false;unmaps++;}
 else {assert(type==0x11&&!active[ctx]&&!mapped[ctx]);destroyed[ctx]++;}
 unlock(&wire_mutex);return 0;
}
#define hz 100
static void pause(const char *why,int ticks){assert(!graphics&&!held_sx&&!strcmp(why,"gcpcredit")&&ticks>0);nanosleep(&(struct timespec){0,1000000},NULL);}
/* CREDIT */
/* Modeled VM faulting creates one held page per context; cached plans and
 * actual production publication/revocation account and release those pages. */
/* Queue lifetime holds for the captured VM/credentials; modeled VM access
 * below never dereferences these pointers. */
static struct vmspace fallback_vm;
static struct vmspace *vmspace_acquire_ref(struct proc *p){return p->p_vmspace?p->p_vmspace:&fallback_vm;}
static void vmspace_free(struct vmspace *vm){assert(vm);}
static void crhold(struct ucred *cred){(void)cred;}
static void crfree(struct ucred *cred){(void)cred;}
static int gc_pin_vm(struct sce_proc *sp,struct vmspace *vm,struct ucred *cred,
 struct gc_export **list,uint64_t lo,uint64_t hi){
 (void)vm;(void)cred;assert(graphics&&held_sx&&space.gpu_busy&&lo<hi);
 uint64_t va=hi==UINT64_MAX?0x10000:lo;
#ifdef GC_CONCURRENT_REAL_DCE
 if(va==0x30000){failed_label_pin=true;return EFAULT;}
#endif
 for(struct gc_export *r=*list;r;r=r->next)if(r->ctx==sp->gpu_context&&r->va==va)
  return hi!=UINT64_MAX&&!(r->attr&0x10)?EACCES:0;
 struct gc_export *r=kernel_alloc(sizeof(*r));r->pages=kernel_alloc(sizeof(*r->pages));
 r->ctx=sp->gpu_context;r->epoch=1;r->va=va;r->size=4096;r->count=1;r->attr=0x13;
 r->pages[0]=0x100000+sp->gpu_context*4096;r->next=*list;*list=r;
 atomic_add_int(&held_exports,1);atomic_add_int(&held_pages,1);
 if(race_mode&&hi==UINT64_MAX){
  /* A GPU-write-only mapping over a CPU-readable scanout surface. */
  struct gc_export *w=kernel_alloc(sizeof(*w));*w=*r;
  w->pages=kernel_alloc(sizeof(*w->pages));w->pages[0]=0x200000;
  w->va=0x20000;w->attr=0x23;w->next=*list;*list=w;
  atomic_add_int(&held_exports,1);atomic_add_int(&held_pages,1);
 }
 return 0;
}
static int gc_pin(struct thread *td,struct gc_export **list,uint64_t lo,uint64_t hi){
 return gc_pin_vm(sce_proc_get(td->td_proc),td->td_proc->p_vmspace,td->td_ucred,list,lo,hi);
}
int orbis_gpu_context(struct thread *t){assert(graphics);return t->td_proc->sp->gpu_context?0:ENXIO;}
#ifndef GC_CONCURRENT_DCE
int orbis_dce_take(struct thread *t,uint64_t token){(void)t;(void)token;return 0;}
int orbis_dce_take_flip(struct thread *t,uint64_t token){return orbis_dce_take(t,token);}
int orbis_dce_surface(struct thread *t,uint64_t token,uint64_t *va,uint64_t *size,uint64_t *label,uint64_t *lsize){
 (void)t;*va=token==81?0x20000:0;*size=token==81?4096:0;*label=*lsize=0;return 0;
}
int orbis_dce_finish_image(struct sce_proc *sp,uint64_t token,uint64_t id,bool ok){
 (void)token;(void)id;assert(graphics);if(ok)flips[sp->gpu_context]++;return 0;
}
void orbis_dce_detach(struct sce_proc *sp){assert(graphics&&sp->gpu_retired);}
void orbis_dce_cancel_unclaimed(struct sce_proc *sp){assert(graphics&&sp->gpu_faulted);}
#endif
static unsigned display_events;
static int sce_event_post_table(struct sce_proc *sp,int f,uint64_t ident,int64_t data){
 /* Only real DCE FLIP_DONE delivery (-13); never a GPU exception (-20). */
 (void)sp;(void)ident;(void)data;assert(f==-13&&"unexpected fault");display_events++;return 1;
}
static void refcount_acquire(unsigned *p){assert(graphics);(*p)++;}
static void sce_proc_release(struct sce_proc *sp){assert(graphics&&sp->refs>1);sp->refs--;}
static sbintime_t sbinuptime(void){struct timespec t;assert(!clock_gettime(CLOCK_MONOTONIC,&t));return t.tv_sec*1000000000LL+t.tv_nsec;}
static void gc_phase(const char *n,uint64_t id,sbintime_t t){(void)n;(void)id;(void)t;}
struct task {void (*fn)(void *,int);void *arg;bool queued;unsigned running;};
struct timeout_task {struct task t; bool armed;};
#define TIMEOUT_TASK_INIT(q,t,p,f,a) do {(void)(q); TASK_INIT(&(t)->t,p,f,a);} while(0)
struct taskqueue;
static int taskqueue_enqueue_timeout(struct taskqueue *q,struct timeout_task *t,int ticks);
static int taskqueue_cancel_timeout(struct taskqueue *q,struct timeout_task *t,unsigned *n);
static void taskqueue_drain_timeout(struct taskqueue *q,struct timeout_task *t);
struct taskqueue {int unused;};static struct taskqueue service,poll_service;
static pthread_mutex_t tasks_mutex=PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t tasks_changed=PTHREAD_COND_INITIALIZER;
static struct task *tasks[4096];static unsigned first_task,last_task;static bool stopping;
static pthread_t workers[2];
#define TASK_INIT(t,p,f,a) do{(void)(p);(t)->fn=f;(t)->arg=a;}while(0)
static void taskqueue_thread_enqueue(void *p){(void)p;}
static struct taskqueue *taskqueue_create(const char *n,int f,void (*e)(void *),void *p){
 (void)f;(void)e;(void)p;return !strcmp(n,"orbis_gpu_poll")?&poll_service:&service;
}
static void *dispatch(void *p){
 (void)p;lock(&tasks_mutex);
 for(;;){
  while(first_task==last_task&&!stopping)assert(!pthread_cond_wait(&tasks_changed,&tasks_mutex));
  if(stopping)break;
  struct task *t=tasks[first_task++];t->queued=false;t->running++;
  unlock(&tasks_mutex);t->fn(t->arg,1);lock(&tasks_mutex);t->running--;
  assert(!pthread_cond_broadcast(&tasks_changed));
 }
 unlock(&tasks_mutex);return NULL;
}
static int taskqueue_start_threads(struct taskqueue **q,int n,int prio,const char *name){
 (void)prio;(void)name;if(*q==&poll_service){assert(n==1);return 0;}assert(*q==&service&&n>=2);
 for(unsigned i=0;i<2;i++)assert(!pthread_create(&workers[i],NULL,dispatch,NULL));return 0;
}
static void taskqueue_enqueue(struct taskqueue *q,struct task *t){
 assert(q==&service&&graphics);lock(&tasks_mutex);assert(!t->queued&&last_task<4096);
 t->queued=true;tasks[last_task++]=t;assert(!pthread_cond_broadcast(&tasks_changed));unlock(&tasks_mutex);
}
static void taskqueue_drain(struct taskqueue *q,struct task *t){
 assert(q==&service&&!graphics&&!held_sx);lock(&tasks_mutex);
 while(t->queued||t->running)assert(!pthread_cond_wait(&tasks_changed,&tasks_mutex));unlock(&tasks_mutex);
}
static void taskqueue_free(struct taskqueue *q){
 if(q==&poll_service)return;assert(q==&service);lock(&tasks_mutex);stopping=true;assert(!pthread_cond_broadcast(&tasks_changed));unlock(&tasks_mutex);
 for(unsigned i=0;i<2;i++)assert(!pthread_join(workers[i],NULL));
}
/* Timers are deterministic here; concurrency tests drive ordinary requests. */
static int taskqueue_enqueue_timeout(struct taskqueue *q,struct timeout_task *t,int ticks) {
 assert(q==&poll_service&&ticks>0); t->armed=true; return 0;
}
static int taskqueue_cancel_timeout(struct taskqueue *q,struct timeout_task *t,unsigned *n) {
 assert(q==&poll_service);if(n)*n=t->armed;t->armed=false;return 0;
}
static void taskqueue_drain_timeout(struct taskqueue *q,struct timeout_task *t) {
 assert(q==&poll_service);t->armed=false;assert(!t->t.queued&&!t->t.running);
}
void orbis_gc_queue_destroy(struct orbis_graphics_file *f) {(void)f;}
#ifdef GC_CONCURRENT_DCE
#include <compat/orbis/dev/uvd/codec.h>
#include <compat/sce/sce_hid.h>
#define M_DCE_EXEC 0
#define MTX_DEF 0
#define SBT_1S ((sbintime_t)1<<32)
#define C_ABSOLUTE 1
#define PROC_LOCK(p) ((void)(p))
#define PROC_UNLOCK(p) ((void)(p))
struct mtx {pthread_mutex_t m;};
#define MTX_SYSINIT(name,mtx,desc,opts) static void __attribute__((constructor)) \
 name##_init(void){assert(!pthread_mutex_init(&(mtx)->m,NULL));} extern int name##_sysinit
static void mtx_lock(struct mtx *m){lock(&m->m);}
static void mtx_unlock(struct mtx *m){unlock(&m->m);}
static void sx_slock(struct sx *s){lock(&s->mutex);}
static void sx_sunlock(struct sx *s){unlock(&s->mutex);}
/* The vblank timer never fires here; close still has to drain it. */
struct callout {bool armed;};
static unsigned callout_drains;
static void callout_init(struct callout *c,int mpsafe){assert(mpsafe);c->armed=false;}
static void callout_reset_sbt(struct callout *c,sbintime_t t,sbintime_t p,void (*f)(void *),void *a,int flags){
 (void)t;(void)p;(void)a;assert(f&&flags==C_ABSOLUTE);c->armed=true;
}
static void callout_drain(struct callout *c){assert(!graphics);c->armed=false;callout_drains++;}
static void prison_hold(struct prison *p){p->refs++;}
static void prison_free(struct prison *p){assert(p->refs);p->refs--;}
static struct sce_proc *sce_proc_hold(struct proc *p){assert(graphics);p->sp->refs++;return p->sp;}
void sce_hid_app_focus(struct prison *p,struct sce_hid_focus *f){(void)p;memset(f,0,sizeof(*f));}
static int ppsratecheck(struct timeval *t,int *n,int max){(void)t;(void)n;(void)max;return 0;}
static void microuptime(struct timeval *tv){tv->tv_sec=20;tv->tv_usec=100;}
static void getmicrouptime(struct timeval *tv){microuptime(tv);}
static uint64_t cpu_ticks(void){static _Atomic uint64_t t;return ++t;}
static int copyout(const void *s,void *d,size_t n){if(!d)return EFAULT;memcpy(d,s,n);return 0;}
int orbis_codec_scanin(struct thread *td,struct orbis_codec_scanin *s){(void)td;(void)s;return ENOTTY;}
#ifndef GC_CONCURRENT_FORK_GATE
int orbis_graphics_range(struct thread *td,uint64_t va,uint64_t size,int prot,bool ib){
 (void)td;assert(graphics&&va&&size==16*8&&prot==0x30&&!ib);return 0;
}
#endif
int orbis_gpu_scanout(struct thread *td,uint64_t va,uint64_t size){
 (void)td;(void)va;(void)size;assert(!"no registered scanout");return EIO;
}
int orbis_gpu_scanout_revoke(struct sce_proc *sp,uint64_t va,uint64_t size){
 (void)sp;(void)va;(void)size;assert(!"no registered scanout");return EIO;
}
/* Display wire: POLICY, then FLIP answered by its matching 36-byte FLIP_DONE
 * from inside the synchronous send, as C0 delivers it to dce_event. */
static unsigned policy_sends,flip_sends,label_flips;
int orbis_gpu_send_owned(struct sce_proc *sp,uint64_t epoch,uint32_t ctx,uint16_t type,
 const void *body,size_t size,uint64_t id,void (*receive)(void *,const void *,size_t),void *arg){
 (void)id;assert(!graphics&&!held_sx&&sp&&sp->gpu_context==ctx&&epoch==1&&ctx==1);
 if(type==0x42){assert(size==20&&!receive);policy_sends++;return 0;}
 assert(type==0x31&&(size==32||size==48)&&receive&&arg);
 unsigned char frame[36]={0};
 memcpy(frame+16,body,4);memcpy(frame+20,(const char *)body+4,8);memcpy(frame+28,(const char *)body+16,8);
 receive(arg,frame,36);flip_sends++;label_flips+=size==48;return 0;
}
int orbis_gpu_send(uint64_t epoch,uint32_t ctx,uint16_t type,const void *body,size_t size,
 uint64_t id,void (*receive)(void *,const void *,size_t),void *arg){
 (void)epoch;(void)ctx;(void)type;(void)body;(void)size;(void)id;(void)receive;(void)arg;
 assert(!"no unowned display control: nothing is registered");return EIO;
}
#endif
#define malloc(n,t,f) kernel_alloc(n)
#define free(p,t) kernel_free(p)
/* DCE_REAL */
/* UNPIN */
/* SPLIT_REVOKE */
/* RESULT */
/* RETIRE */
/* PLAN_PUBLISH */
/* UPGRADE */
/* QUEUE */
#undef malloc
#undef free
static atomic_bool revoked,detached,controlled;
static void *revoke_thread(void *p){
 (void)p;sx_xlock(&space.lock);assert(!gc_revoke(&space,0,UINT64_MAX,0,NULL));sx_xunlock(&space.lock);
 atomic_store(&revoked,true);return NULL;
}
static void *detach_thread(void *p){orbis_gc_detach(p);atomic_store(&detached,true);return NULL;}
static void *control_thread(void *p){
 orbis_graphics_enter();orbis_gpu_control_begin(p);orbis_gpu_control_end(p);orbis_graphics_leave();
 atomic_store(&controlled,true);return NULL;
}
static void await_counter(atomic_uint *p){
 sbintime_t until=sbinuptime()+5000000000LL;
 while(!atomic_load(p)){assert(sbinuptime()<until);nanosleep(&(struct timespec){0,1000000},NULL);}
}
static void await_wire(unsigned a,unsigned b){
 lock(&wire_mutex);while(entered[1]<a||entered[2]<b)assert(!pthread_cond_wait(&wire_changed,&wire_mutex));unlock(&wire_mutex);
}
static void release(unsigned ctx,unsigned n){lock(&wire_mutex);released[ctx]=n;assert(!pthread_cond_broadcast(&wire_changed));unlock(&wire_mutex);}
static void *race_admission(void *p){
 struct thread *td=p;
 lock(&race_mutex);while(!race_gap)assert(!pthread_cond_wait(&race_changed,&race_mutex));unlock(&race_mutex);
 struct orbis_gc_ib ib={.low=0x10000,.words=1};
 orbis_graphics_enter();assert(!orbis_gc_forward_flip(td,&ib,1,0,0));orbis_graphics_leave();
 lock(&race_mutex);race_admitted=true;assert(!pthread_cond_broadcast(&race_changed));unlock(&race_mutex);
 return NULL;
}
static void *race_scanout(void *p){
 race_flip=true;orbis_graphics_enter();assert(!orbis_gpu_flip(p,81));orbis_graphics_leave();return NULL;
}
static void scanout_race(struct sce_proc *sp,struct thread *td){
 pthread_t flip,admit;race_mode=true;released[1]=100;
 assert(!pthread_create(&admit,NULL,race_admission,td));
 assert(!pthread_create(&flip,NULL,race_scanout,td));
 assert(!pthread_join(admit,NULL));assert(!pthread_join(flip,NULL));
 taskqueue_drain(gc_tasks,&sp->gpu_queue->task);
 orbis_graphics_enter();assert(race_gap&&race_admitted&&!sp->gpu_faulted&&flips[1]==1&&!space.gpu_busy);orbis_graphics_leave();
 sx_xlock(&space.lock);assert(!gc_revoke(&space,0,UINT64_MAX,1,NULL));sx_xunlock(&space.lock);
 assert(!held_exports&&!held_pages&&!quarantined);
 race_mode=false;entered[1]=released[1]=flips[1]=unmaps=0;
 puts("GC concurrent scanout rechecks competing write-only admission PASS");
}
#if defined(GC_CONCURRENT_FORK_GATE)
/* graphics.c's real ioctl and last-close entry points. File plumbing is
 * modeled: each thread names the file its descriptor resolves to. gc.c is
 * stood in for by an adapter calling the same admission and range checks;
 * DCE ioctls are production dce.c/dce_exec.c. */
#define IOC_IN 0x80000000UL
#define IOC_DIRMASK 0xe0000000UL
#define IOCPARM_LEN(c) (((c)>>16)&0x1fff)
#define M_ORBIS_GRAPHICS 0
#define HARNESS_SUBMIT 1UL
#define HARNESS_RANGE 2UL
struct cdev;
typedef char *caddr_t;
static _Thread_local struct orbis_graphics_file *ioctl_file;
static u_int graphics_refs;
static void atomic_subtract_rel_int(u_int *p,u_int n){__atomic_fetch_sub(p,n,__ATOMIC_RELEASE);}
static void sce_aspace_release(struct sce_aspace *sa){(void)sa;}
static int graphics_file(struct thread *td,struct orbis_graphics_file **file){(void)td;*file=ioctl_file;return 0;}
static void graphics_diagnostic(struct thread *td,unsigned kind,u_long command){
 (void)td;(void)kind;(void)command;assert(!"unexpected ENOTTY");
}
void orbis_graphics_trace(enum orbis_graphics_kind kind,const char *phase,uint64_t command,uint64_t *words){
 (void)kind;(void)phase;(void)command;(void)words;
}
int orbis_gbase_ioctl(u_long command,void *data){(void)command;(void)data;return ENOTTY;}
int orbis_gc_ioctl(struct orbis_graphics_file *file,u_long command,void *data,struct thread *td){
 struct orbis_gc_ib ib={.low=0x10000,.words=1};(void)file;(void)data;
 if(command==HARNESS_SUBMIT)return orbis_gc_forward_flip(td,&ib,1,0,0);
 assert(command==HARNESS_RANGE);return orbis_graphics_range(td,0x10000,4,0x10,true);
}
static void vm_map_lock_read(vm_map_t m){(void)m;}
static void vm_map_unlock_read(vm_map_t m){(void)m;}
static bool vm_map_range_valid(vm_map_t m,uint64_t a,uint64_t e){(void)m;return a<e;}
static bool vm_map_lookup_entry(vm_map_t m,uint64_t a,vm_map_entry_t *e){
 *e=&m->entry;return m->entry.start<=a&&a<m->entry.end;
}
static vm_map_entry_t vm_map_entry_succ(vm_map_entry_t e){
 return &((struct vm_map *)((char *)e-offsetof(struct vm_map,entry)))->header;
}
#define free(p,t) kernel_free(p)
/* GRAPHICS_DESTROY */
/* GRAPHICS_IOCTL */
/* GRAPHICS_RANGE */
#undef free
static unsigned submitter_restarts,peer_restarts,binder_restarts;
/* One ioctl as the syscall layer runs it: ERESTART returns to the user
 * boundary, where a thread being single-threaded stays suspended until
 * thread_single_end; then the syscall is reissued. */
static int syscall_restarting(u_long command,void *data,struct thread *td,unsigned *restarts){
 int error;
 while((error=graphics_ioctl(NULL,command,data,0,td))==ERESTART){
  (*restarts)++;
  if(aborted()){set_flag(&at_boundary);wait_flag(&single_ended);}
 }
 return error;
}
/* sce_fork() of a copying fork whose fork1() single-threads (a process-group
 * signal makes the pg_killsx try-lock fail, kern_fork.c): revoke, close the
 * gate, abort P's interruptible sleeps (weed_inhib), wait until P's other
 * thread is at the user boundary, end single-threading, reopen the gate. */
struct fork_schedule {bool *start,*closed;};
static void *forker(void *p){
 struct fork_schedule *f=p;wait_flag(f->start);
 assert(!sx_xlock_sig(&space.lock));assert(!gc_revoke(&space,0,UINT64_MAX,0,NULL));
 space.fork_copies++;sx_xunlock(&space.lock);set_flag(f->closed);
 lock(&space.lock.mutex);atomic_store(&p_abort,true);
 assert(!pthread_cond_broadcast(&space.lock.changed));unlock(&space.lock.mutex);
 for(unsigned i=0;;i++){
  lock(&race_mutex);bool suspended=at_boundary;unlock(&race_mutex);
  if(suspended)break;
  if(i==3000){
   fprintf(stderr,"DEADLOCK: fork1 SINGLE_BOUNDARY cannot suspend the forking process's sibling "
    "(gate sleeps holding graphics sx %u, holding Q's image control %u; control waits %u)\n",
    atomic_load(&gate_sleeps_holding_graphics),atomic_load(&gate_sleeps_holding_control),
    atomic_load(&control_waits));
   _Exit(3);
  }
  nanosleep(&(struct timespec){0,1000000},NULL);
 }
 lock(&race_mutex);atomic_store(&p_abort,false);single_ended=true;
 assert(!pthread_cond_broadcast(&race_changed));unlock(&race_mutex);
 sx_xlock(&space.lock);space.fork_copies--;wakeup(&space);sx_xunlock(&space.lock);
 return NULL;
}
static struct orbis_graphics_file gc_file={.owner=&space,.kind=ORBIS_GC};
/* Schedule 1 (review 5): P's submitter reacquires graphics sx before gpu_busy
 * while an RFMEM peer validates a range under graphics sx. */
static void *submitter(void *p){
 single_abort=&p_abort;fork_submitter=true;ioctl_file=&gc_file;
 assert(!syscall_restarting(HARNESS_SUBMIT,NULL,p,&submitter_restarts));
 set_flag(&at_boundary);return NULL;
}
static void *peer(void *p){
 fork_peer=true;ioctl_file=&gc_file;wait_flag(&gate_closed);
 assert(!syscall_restarting(HARNESS_RANGE,NULL,p,&peer_restarts));return NULL;
}
/* Schedule 2 (review debt 1): Q binds labels through its file B, holding Q's
 * image control, while P's thread S drops the last reference to Q's file A
 * (inherited through RFMEM with a copied descriptor table). */
static struct orbis_graphics_file *file_a,*file_b;
static void *binder(void *p){
 struct orbis_dce_request bind={.op=0x1f,.handle=1,.a=12,.b=0x40000};
 fork_binder=true;ioctl_file=file_b;
 assert(!syscall_restarting(ORBIS_DCE_REQUEST,&bind,p,&binder_restarts));return NULL;
}
static void *closer(void *p){
 (void)p;single_abort=&p_abort;wait_flag(&binder_holds_control);
 set_flag(&close_started);graphics_destroy(file_a);
 set_flag(&at_boundary);if(aborted())wait_flag(&single_ended);
 return NULL;
}
static struct orbis_graphics_file *dce_file(void){
 struct orbis_graphics_file *f=kernel_alloc(sizeof(*f));f->owner=&space;f->kind=ORBIS_DCE;
 graphics_refs++;return f;
}
int main(void){
 assert(!pthread_mutex_init(&space.lock.mutex,NULL));assert(!pthread_cond_init(&space.lock.changed,NULL));
 static struct sce_mmap_attr root={.start=0x10000,.end=0x11000,.gpu_prot=0x10};
 static struct sce_mmap_attr label_page={.start=0x40000,.end=0x44000,.gpu_prot=0x30};
 static struct vmspace vm={.vm_map={.entry={0x10000,0x50000,0}}};
 TAILQ_INIT(&space.mmap_attrs);TAILQ_INSERT_TAIL(&space.mmap_attrs,&root,link);
 TAILQ_INSERT_TAIL(&space.mmap_attrs,&label_page,link);
 static struct prison jail={.pr_id=7};struct ucred cred={&jail};
 static struct sce_proc a={.aspace=&space,.gpu_context=1,.gpu_epoch=1,.refs=1};
 static struct sce_proc q={.aspace=&space,.gpu_context=2,.gpu_epoch=1,.refs=1,.title=true};
 assert(!pthread_mutex_init(&a.lock.mutex,NULL));assert(!pthread_mutex_init(&q.lock.mutex,NULL));
 q_image=&q;
 struct proc pa={.sp=&a,.p_pid=100,.p_vmspace=&vm},pq={.sp=&q,.p_pid=101,.p_vmspace=&vm};
 struct thread tp={.td_proc=&pa,.td_ucred=&cred},tq={.td_proc=&pq,.td_ucred=&cred};
 pthread_t sub,fork,other;struct fork_schedule f1={&fork_window,&gate_closed},f2={&close_started,&gate_closed2};
 released[1]=100;assert(!orbis_gc_service_load());
 assert(!pthread_create(&fork,NULL,forker,&f1));assert(!pthread_create(&other,NULL,peer,&tq));
 assert(!pthread_create(&sub,NULL,submitter,&tp));
 assert(!pthread_join(sub,NULL));assert(!pthread_join(other,NULL));assert(!pthread_join(fork,NULL));
 taskqueue_drain(gc_tasks,&a.gpu_queue->task);
 orbis_graphics_enter();
 assert(submitter_restarts>=1&&peer_restarts==1&&!atomic_load(&gate_sleeps_holding_graphics));
 assert(entered[1]==1&&!space.fork_copies&&!space.gpu_busy&&!gc_requests&&!a.gpu_faulted&&a.refs==1);
 orbis_graphics_leave();
 puts("GC copying fork SINGLE_BOUNDARY suspends a submitter reacquiring graphics sx PASS");
 fflush(stdout); /* a later deadlock exits with _Exit */
 at_boundary=single_ended=false;
 /* Q opens a display port on each of its files A and B. */
 file_a=dce_file();file_b=dce_file();uint64_t handle=0;
 struct orbis_dce_request open={.op=0,.a=0,.c=(uintptr_t)&handle};
 ioctl_file=file_a;assert(!graphics_ioctl(NULL,ORBIS_DCE_REQUEST,(caddr_t)&open,0,&tq)&&handle==1);
 ioctl_file=file_b;assert(!graphics_ioctl(NULL,ORBIS_DCE_REQUEST,(caddr_t)&open,0,&tq)&&handle==1);
 assert(file_a->port[0].live&&file_b->port[0].live&&q.refs==3);
 assert(!pthread_create(&fork,NULL,forker,&f2));assert(!pthread_create(&other,NULL,binder,&tq));
 assert(!pthread_create(&sub,NULL,closer,&tp));
 assert(!pthread_join(sub,NULL));assert(!pthread_join(other,NULL));assert(!pthread_join(fork,NULL));
 orbis_graphics_enter();
 assert(binder_restarts==1&&!atomic_load(&gate_sleeps_holding_graphics));
 assert(!atomic_load(&gate_sleeps_holding_control));
 assert(!q.gpu_controls&&q.refs==2&&graphics_refs==1&&!space.fork_copies);
 assert(file_b->port[0].labels&&file_b->port[0].label_base==0x40000&&!file_b->port[0].retiring);
 orbis_graphics_leave();
 graphics_destroy(file_b);assert(q.refs==1&&!graphics_refs&&!jail.refs&&!q.gpu_flips&&!dce_pending_count);
 orbis_graphics_enter();assert(TAILQ_EMPTY(&displays));orbis_graphics_leave();
 sx_xlock(&space.lock);assert(!gc_revoke(&space,0,UINT64_MAX,1,NULL));sx_xunlock(&space.lock);
 orbis_gc_detach(&a);orbis_gc_detach(&q);orbis_gc_service_unload();
 assert(!held_exports&&!held_pages&&!quarantined&&unmaps==1&&destroyed[1]==1&&destroyed[2]==1);
 assert(!capacity_retries&&!display_events&&callout_drains==2&&!policy_sends&&!flip_sends&&!label_flips);
 assert(!pthread_mutex_destroy(&space.lock.mutex));assert(!pthread_cond_destroy(&space.lock.changed));
 puts("GC copying fork SINGLE_BOUNDARY suspends a last close waiting for another process's control PASS");
 return 0;
}
#elif !defined(GC_CONCURRENT_REAL_DCE)
int main(void){
 assert(!pthread_mutex_init(&space.lock.mutex,NULL));assert(!pthread_cond_init(&space.lock.changed,NULL));
 struct sce_proc a={.aspace=&space,.gpu_context=1,.gpu_epoch=1,.refs=1},b={.aspace=&space,.gpu_context=2,.gpu_epoch=1,.refs=1};
 struct proc pa={.sp=&a},pb={.sp=&b};struct thread ta={.td_proc=&pa},tb={.td_proc=&pb};
 struct orbis_gc_ib ib={.low=0x10000,.words=1};pthread_t revoker,teardown,control;
 assert(!orbis_gc_service_load());scanout_race(&a,&ta);capacity_refusals=2;orbis_graphics_enter();
 for(unsigned i=0;i<2;i++){
  assert(!orbis_gc_forward_flip(&ta,&ib,1,0,11+i));
  assert(!orbis_gc_forward_flip(&tb,&ib,1,0,21+i));
 }
 orbis_graphics_leave();await_wire(1,1); /* Two actual workers blocked on the wire. */
 assert(!pthread_create(&revoker,NULL,revoke_thread,NULL));await_counter(&revoke_waits);
 assert(!pthread_create(&control,NULL,control_thread,&a));
 sbintime_t until=sbinuptime()+5000000000LL;
 for(;;){orbis_graphics_enter();bool waiting=a.gpu_controls!=0;orbis_graphics_leave();if(waiting)break;
  assert(sbinuptime()<until);nanosleep(&(struct timespec){0,1000000},NULL);}
 assert(!pthread_create(&teardown,NULL,detach_thread,&a));await_counter(&control_waits);
 assert(!atomic_load(&revoked)&&!atomic_load(&detached));
 lock(&wire_mutex);assert(active[1]&&active[2]&&!unmaps);unlock(&wire_mutex);
 release(1,1); /* Teardown cancels A's unpublished tail; B must still progress. */
 release(2,1);await_wire(1,2);
 assert(!atomic_load(&revoked));release(2,2);
 assert(!pthread_join(control,NULL));assert(!pthread_join(teardown,NULL));assert(!pthread_join(revoker,NULL));
 assert(atomic_load(&controlled)&&atomic_load(&detached)&&atomic_load(&revoked));
 orbis_graphics_enter();assert(!gc_requests&&!space.gpu_busy&&!space.gpu_exports&&!space.gpu_revoking);
 assert(!a.gpu_queue&&a.refs==1&&b.refs==1&&flips[2]==2);orbis_graphics_leave();
 assert(!held_exports&&!held_pages&&!quarantined&&unmaps==2&&destroyed[1]==1&&capacity_retries==2&&!b.gpu_faulted&&!display_events);
 orbis_gc_detach(&b);orbis_gc_service_unload();
 assert(!pthread_mutex_destroy(&space.lock.mutex));assert(!pthread_cond_destroy(&space.lock.changed));
 puts("GC pthread two workers revoke contended control teardown PASS");return 0;
}
#else
static struct orbis_graphics_file display_file;
static void admission_resume(void){
 /* The failed flip's first graphics re-entry follows its claimed token's
  * retirement and the failure revoke (gc_retire_submit): it holds no graphics,
  * aspace or display lock and its port has no pending node. Review 4's window. */
 if(!failed_label_pin)return;
 failed_label_pin=false;
 if(!close_armed)return;
 lock(&race_mutex);close_gap=true;assert(!pthread_cond_broadcast(&race_changed));
 while(!close_done)assert(!pthread_cond_wait(&race_changed,&race_mutex));unlock(&race_mutex);
}
static int dce_request(struct thread *td,uint32_t op,uint64_t handle,uint64_t a,uint64_t b,uint64_t c){
 struct orbis_dce_request r={.op=op,.handle=handle,.a=a,.b=b,.c=c};
 return orbis_dce_ioctl(&display_file,ORBIS_DCE_REQUEST,&r,td);
}
static int blank_flip(struct thread *td,uint64_t argument){
 uint64_t status[2]={0};
 struct orbis_dce_flip f={.handle=1,.index=UINT64_MAX,.mode=1,.argument=argument,.status_out=(uintptr_t)status};
 int error=orbis_dce_ioctl(&display_file,ORBIS_DCE_FLIP,&f,td);
 assert(error||(status[0]==0x58&&!status[1]));return error;
}
/* A sibling thread of the same image closes the port in the reviewed window. */
static void *close_thread(void *p){
 lock(&race_mutex);while(!close_gap)assert(!pthread_cond_wait(&race_changed,&race_mutex));unlock(&race_mutex);
 orbis_graphics_enter();assert(!dce_request(p,1,1,0,0,0));orbis_graphics_leave();
 lock(&race_mutex);close_done=true;assert(!pthread_cond_broadcast(&race_changed));unlock(&race_mutex);
 return NULL;
}
static void drain_display(struct sce_proc *sp){
 orbis_graphics_leave();taskqueue_drain(gc_tasks,&sp->gpu_queue->task);orbis_graphics_enter();
}
int main(void){
 assert(!pthread_mutex_init(&space.lock.mutex,NULL));assert(!pthread_cond_init(&space.lock.changed,NULL));
 static struct prison jail={.pr_id=7};struct ucred cred={&jail};
 struct sce_proc a={.aspace=&space,.gpu_context=1,.gpu_epoch=1,.refs=1,.title=true};
 assert(!pthread_mutex_init(&a.lock.mutex,NULL));assert(!pthread_cond_init(&a.lock.changed,NULL));
 struct proc pa={.sp=&a,.p_pid=100};
 struct thread ta={.td_proc=&pa,.td_ucred=&cred},tb={.td_proc=&pa,.td_ucred=&cred};
 struct orbis_graphics_port *port=&display_file.port[0];
 uint64_t handle=0;pthread_t closer;
 assert(!orbis_gc_service_load());orbis_graphics_enter();
 assert(!dce_request(&ta,0,0,0,0,(uintptr_t)&handle)&&handle==1&&port->open&&port->live&&a.refs==2);
 /* Admission returns; the worker's real POLICY/FLIP/FLIP_DONE retires it. */
 assert(!blank_flip(&ta,901));drain_display(&a);
 assert(display_events==1&&flip_sends==1&&policy_sends==1&&!label_flips);
 assert(port->live->count==1&&port->live->argument==901&&!port->pending&&!a.gpu_flips&&!dce_pending_count);
 /* A failure before the claim leaves the unclaimed node to the flip ioctl. */
 gc_requests=GC_GLOBAL_REQUESTS;assert(blank_flip(&ta,902)==EAGAIN);gc_requests=0;
 assert(!port->pending&&!a.gpu_flips&&!dce_pending_count&&TAILQ_EMPTY(&port->live->pending));
 /* Bound, unmapped label page: gc_admit claims, fails pinning and retires the
  * token; with nobody closing, the port stays live and usable. */
 assert(!dce_request(&ta,0x1f,1,12,0x30000,0)&&port->labels&&port->label_base==0x30000);
 assert(blank_flip(&ta,903)==EFAULT&&!port->pending&&!a.gpu_flips&&!dce_pending_count&&port->live);
 assert(!dce_request(&ta,0x1f,1,12,0x40000,0)&&!blank_flip(&ta,904));drain_display(&a);
 assert(display_events==2&&label_flips==1&&port->live->argument==904&&held_exports==1&&!port->pending);
 /* Review 4: the same failure while a sibling explicitly closes the port in
  * the retirement gap. The flip ioctl must not touch the freed display. */
 assert(!dce_request(&ta,0x1f,1,12,0x30000,0));orbis_graphics_leave();
 assert(!pthread_create(&closer,NULL,close_thread,&tb));
 close_armed=true;orbis_graphics_enter();
 assert(blank_flip(&ta,905)==EFAULT);
 orbis_graphics_leave();assert(!pthread_join(closer,NULL));orbis_graphics_enter();
 assert(close_gap&&close_done&&!port->live&&!port->open&&!port->pending&&callout_drains==1);
 assert(!a.gpu_flips&&!dce_pending_count&&TAILQ_EMPTY(&displays)&&a.refs==1&&!jail.refs);
 assert(!gc_requests&&!space.gpu_busy&&!space.gpu_exports&&!held_exports&&!held_pages&&unmaps==1);
 assert(display_events==2&&flip_sends==2&&!a.gpu_faulted&&!capacity_retries);
 orbis_graphics_leave();
 orbis_gc_detach(&a);assert(destroyed[1]==1&&!a.gpu_queue&&a.refs==1);orbis_gc_service_unload();
 assert(!pthread_mutex_destroy(&a.lock.mutex));assert(!pthread_cond_destroy(&a.lock.changed));
 assert(!pthread_mutex_destroy(&space.lock.mutex));assert(!pthread_cond_destroy(&space.lock.changed));
 puts("GC pthread real DCE failed ordinary flip survives concurrent port close PASS");return 0;
}
#endif
