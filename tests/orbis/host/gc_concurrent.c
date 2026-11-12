/* SPDX-License-Identifier: BSD-2-Clause
 * Real pthread graphics/aspace locks and a two-thread taskqueue. Production
 * admission, MAP publication, revoke, retirement, controls and teardown run
 * together; only VM page acquisition and the wire device are modeled.
 * GC_CONCURRENT_REAL_DCE also links production dce_exec.c/dce.c (no DCE
 * stubs): real ioctl admission of ordinary flips, token claim/retirement,
 * FLIP_DONE matching and explicit port close race with real GC retirement. */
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
#ifdef GC_CONCURRENT_REAL_DCE
#include <strings.h>
#include <sys/queue.h>
#include <sys/time.h>
#endif
typedef unsigned u_int;
typedef unsigned long u_long;
typedef int64_t sbintime_t;
typedef void *vm_object_t;
typedef uint64_t vm_page_t;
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
struct sce_aspace {
 struct sx lock;unsigned gpu_busy,fork_copies,gpu_revoke_drops;bool gpu_failed;
 void *gpu_changing;struct gc_export *gpu_exports,*gpu_revoking;
};
struct sce_proc {
 struct sce_aspace *aspace;uint32_t gpu_context;uint64_t gpu_epoch,gpu_submit;
 unsigned refs,gpu_retired,gpu_controls;bool gpu_faulted;struct gc_queue *gpu_queue;
#ifdef GC_CONCURRENT_REAL_DCE
 struct sx lock;unsigned gpu_flips;bool title;
#endif
};
struct proc {struct sce_proc *sp;int p_pid;};
#ifdef GC_CONCURRENT_REAL_DCE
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
static void sx_xlock(struct sx *s){assert(!held_sx);lock(&s->mutex);held_sx=s;}
static void sx_xunlock(struct sx *s){assert(held_sx==s);held_sx=NULL;unlock(&s->mutex);}
static int sx_xlock_sig(struct sx *s){sx_xlock(s);return 0;}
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
 (void)p;assert(!pthread_cond_broadcast(&space.lock.changed));
 assert(!pthread_cond_broadcast(&graphics_changed));
}
static int sx_sleep(void *p,struct sx *s,int flags,const char *why,int ticks){
 (void)p;(void)flags;(void)ticks;assert(!graphics&&held_sx==s);
 if(!strcmp(why,"gcrevoke"))atomic_fetch_add(&revoke_waits,1);
 if(!strcmp(why,"gcchange"))atomic_fetch_add(&change_waits,1);
 held_sx=NULL;assert(!pthread_cond_wait(&s->changed,&s->mutex));held_sx=s;return 0;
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
static int gc_pin(struct thread *td,struct gc_export **list,uint64_t lo,uint64_t hi){
 struct sce_proc *sp=sce_proc_get(td->td_proc);assert(graphics&&held_sx&&space.gpu_busy&&lo<hi);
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
int orbis_gpu_context(struct thread *t){assert(graphics);return t->td_proc->sp->gpu_context?0:ENXIO;}
#ifndef GC_CONCURRENT_REAL_DCE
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
struct taskqueue {int unused;};static struct taskqueue service;
static pthread_mutex_t tasks_mutex=PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t tasks_changed=PTHREAD_COND_INITIALIZER;
static struct task *tasks[4096];static unsigned first_task,last_task;static bool stopping;
static pthread_t workers[2];
#define TASK_INIT(t,p,f,a) do{(void)(p);(t)->fn=f;(t)->arg=a;}while(0)
static void taskqueue_thread_enqueue(void *p){(void)p;}
static struct taskqueue *taskqueue_create(const char *n,int f,void (*e)(void *),void *p){
 (void)n;(void)f;(void)e;(void)p;return &service;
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
 (void)prio;(void)name;assert(*q==&service&&n>=2);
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
 assert(q==&service);lock(&tasks_mutex);stopping=true;assert(!pthread_cond_broadcast(&tasks_changed));unlock(&tasks_mutex);
 for(unsigned i=0;i<2;i++)assert(!pthread_join(workers[i],NULL));
}
#ifdef GC_CONCURRENT_REAL_DCE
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
int orbis_graphics_range(struct thread *td,uint64_t va,uint64_t size,int prot,bool ib){
 (void)td;assert(graphics&&va&&size==16*8&&prot==0x30&&!ib);return 0;
}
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
#ifndef GC_CONCURRENT_REAL_DCE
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
