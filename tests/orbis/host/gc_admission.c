/* SPDX-License-Identifier: BSD-2-Clause
 * Deterministic primitives; production admission, plans, FIFO, worker and
 * detach run below under ASan/UBSan. Execution starts only when dispatched. */
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef unsigned u_int;
typedef unsigned long u_long;
typedef void *vm_object_t;
typedef uintptr_t vm_offset_t;
typedef uint32_t *vm_page_t;
#define PAGE_MASK 4095ULL
#define atop(n) ((n)/4096)
#define atomic_load_acq_32(p) (*(p))
#define atomic_thread_fence_rel() ((void)0)
static bool store_error;
static uint32_t doorbell_page[1024];
static vm_page_t doorbell_pages[]={doorbell_page};
static vm_offset_t pmap_quick_enter_page(vm_page_t page) {return (uintptr_t)page;}
static void pmap_quick_remove_page(vm_offset_t alias) {(void)alias;}
static int suword32(volatile void *address, int32_t word) {
 assert((uintptr_t)address==0x12340000);
 if(store_error)return -1;
 doorbell_page[0]=(uint32_t)word;return 0;
}
typedef int64_t sbintime_t;
#define _KERNEL
#include <compat/orbis/dev/gc/graphics.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define M_WAITOK 0
#define M_ZERO 0
#define M_GC_EXEC 0
#define PWAIT 0
#define PCATCH 1
#define SA_XLOCKED 1
#define sx_assert(s,f) assert((s)->locked)
#define ERESTART 85 /* FreeBSD's -1 would read as a normal error here */
#define MIN(a,b) ((a)<(b)?(a):(b))
#define MAX(a,b) ((a)>(b)?(a):(b))
#define trunc_page(n) ((n)&~4095ULL)
#define round_page(n) (((n)+4095)&~4095ULL)
#define SDT_PROBE6(a,b,c,d,e,f,g,h,i,j) ((void)0)
#define KASSERT(c,m) assert(c)
#define atomic_add_int(p,n) (*(p)+=(n))
#define atomic_subtract_int(p,n) (*(p)-=(n))
#define atomic_load_acq_int(p) (*(p))
#define atomic_store_rel_int(p,n) (*(p)=(n))
struct sx {bool locked;};
struct gc_export {struct gc_export *next;uint64_t va,size,exported;uint32_t ctx,attr;vm_page_t *pages;};
struct sce_aspace {
 struct sx lock;unsigned gpu_busy,fork_copies;bool gpu_failed;
 void *gpu_changing;struct gc_export *gpu_exports;
};
struct sce_proc {
 struct sce_aspace *aspace;uint32_t gpu_context;uint64_t gpu_epoch,gpu_submit;
 unsigned refs,gpu_retired,gpu_controls;bool gpu_faulted;struct gc_queue *gpu_queue;
};
struct vmspace {unsigned refs;};
struct ucred {unsigned refs;};
struct proc {struct sce_proc *sp;struct vmspace *p_vmspace;};
struct thread {struct proc *td_proc;struct ucred *td_ucred;};
struct gc_target {struct sce_proc *state;uint32_t execution_fault,eop_ident;};
struct opgpu_transfer {bool present;uint64_t epoch;};
static struct sce_aspace space;
static struct sce_proc state={.aspace=&space,.gpu_context=1,.gpu_epoch=1,.refs=1};
static struct vmspace owner_vm={.refs=1};
static struct ucred owner_cred={.refs=1};
static struct proc process={&state,&owner_vm};static struct thread td={&process,&owner_cred};
static bool graphics=true;
static int interrupted,gate_error,fork_sleeps,submit_sleeps,pins,send_error,map_error;
static int sends,maps,finishes,exceptions,revokes;
static unsigned gc_requests;
static bool scanout_race, oversized;
static int revoke_error;
static uint64_t surface_va=0x10000,surface_size=0x4000,label_va,label_size;
static struct gc_export repin;
/* Modeled GPU mapping added after the initial DingDong. No ioctl exports it. */
static uint64_t new_va,required_va;
static unsigned completions;
static bool published_required;
static uint32_t announced_wptr, required_wptr;
static void (*during_send)(void);static uint32_t execution_fault;
static uint64_t sent_ids[1024],sent_tokens[1024],finish_ids[1024],finish_tokens[1024];
static bool finish_ok[1024];static unsigned sent_ident[1024],plan_sizes[1024];
static struct gc_export *first_plan[1024];
static struct sce_proc *sce_proc_get(struct proc *p) {return p->sp;}
/* graphics_lock names the modeled graphics sx (the graphics flag). */
static struct sx graphics_lock;
#define sx_xlocked(s) ((s)==&graphics_lock?graphics:(s)->locked)
void orbis_graphics_enter(void) {assert(!graphics);graphics=true;}
void orbis_graphics_leave(void) {assert(graphics);graphics=false;}
static void sx_xlock(struct sx *s) {
 if(s==&graphics_lock){orbis_graphics_enter();return;}
 assert(!s->locked);s->locked=true;
}
static void sx_xunlock(struct sx *s) {
 if(s==&graphics_lock){orbis_graphics_leave();return;}
 assert(s->locked);s->locked=false;
}
static int sx_try_xlock(struct sx *s) {if(s->locked)return 0;sx_xlock(s);return 1;}
static int sx_xlock_sig(struct sx *s) {if(interrupted)return interrupted;sx_xlock(s);return 0;}
void orbis_graphics_wait(void *p) {(void)p;assert(!"unexpected control contention");}
static int sx_sleep(void *chan,struct sx *s,int flags,const char *name,int ticks) {
 assert(chan==&space&&flags==PCATCH&&!ticks&&!graphics);sx_xunlock(s);
 if(!strcmp(name,"scefork")) {fork_sleeps++;space.fork_copies=0;if(scanout_race)space.gpu_exports=&repin;}
 else {assert(!strcmp(name,"gcsubmit"));submit_sleeps++;space.gpu_changing=NULL;space.fork_copies=1;}
 sx_xlock(s);return gate_error;
}
static void wakeup(void *p) {(void)p;}
/* GATE */
/* GRAPHICS_LOCK */
static int opgpu_transfer(struct opgpu_transfer *p) {p->present=true;p->epoch=1;return 0;}
int orbis_gpu_context(struct thread *t) {assert(graphics);return t->td_proc->sp->gpu_context?0:ENXIO;}
static struct vmspace *vmspace_acquire_ref(struct proc *p) {
 assert(graphics&&p->p_vmspace==&owner_vm);owner_vm.refs++;return &owner_vm;
}
static void vmspace_free(struct vmspace *vm) {
 assert(!graphics&&vm==&owner_vm&&vm->refs>1&&!gc_requests);vm->refs--;
}
static void crhold(struct ucred *cred) {assert(cred==&owner_cred);cred->refs++;}
static void crfree(struct ucred *cred) {assert(!graphics&&cred==&owner_cred&&cred->refs>1);cred->refs--;}
static struct gc_export roots[1024];static unsigned root_used;
static int gc_pin_vm(struct sce_proc *sp,struct vmspace *vm,struct ucred *cred,
 struct gc_export **out,uint64_t lo,uint64_t hi) {
 struct sce_aspace *sa=sp->aspace;
 assert(vm==&owner_vm&&cred==&owner_cred);
 assert(graphics&&sa->lock.locked&&sa->gpu_busy&&!sa->fork_copies&&!sa->gpu_changing);
 assert(out==&sa->gpu_exports&&lo<hi);pins++;
 if(oversized&&hi==UINT64_MAX)return E2BIG;
 uint64_t va=hi==UINT64_MAX?0x12340000:lo,size=hi==UINT64_MAX?16:hi-lo;
 struct gc_export *r;for(r=*out;r;r=r->next)
  if(r->ctx==sp->gpu_context&&r->va<=va&&va+size<=r->va+r->size)break;
 if(r&&hi!=UINT64_MAX&&!(r->attr&0x10))return EACCES;
 if(!r){assert(root_used<1024);r=&roots[root_used++];*r=(struct gc_export){.ctx=sp->gpu_context,.va=va,.size=size,.attr=0x30,.pages=doorbell_pages,.next=*out};*out=r;}
 if(new_va&&hi==UINT64_MAX) {
  for(r=*out;r;r=r->next)if(r->ctx==sp->gpu_context&&r->va==new_va)break;
  if(!r){assert(root_used<1024);r=&roots[root_used++];*r=(struct gc_export){.ctx=sp->gpu_context,.va=new_va,.size=4096,.attr=0x30,.next=*out};*out=r;}
 }
 return 0;
}
static int gc_pin(struct thread *t,struct gc_export **out,uint64_t lo,uint64_t hi) {
 return gc_pin_vm(sce_proc_get(t->td_proc),t->td_proc->p_vmspace,t->td_ucred,out,lo,hi);
}
static int gc_publish_plan(struct sce_proc *sp,struct gc_export **plan,unsigned n) {
 assert(!graphics&&sp->aspace->gpu_busy&&!sp->aspace->lock.locked);
 plan_sizes[maps]=n;first_plan[maps++]=n?plan[0]:NULL;
 for(unsigned i=0;i<n;i++)if(plan[i]->va==required_va)published_required=true;
 return map_error;
}
static int gc_submit_result(int error,uint32_t code) {return code==OPGPU_E_BAD_PACKET&&error==EINVAL?0:error;}
static int gc_retire_submit(struct sce_aspace *sa,uint32_t ctx,int error,uint32_t code) {
 (void)ctx;assert(graphics&&!sa->lock.locked&&sa->gpu_busy);sa->gpu_busy--;
 return code==OPGPU_E_BAD_PACKET&&error==EINVAL?0:error;
}
static int gc_revoke(struct sce_aspace *sa,uint64_t lo,uint64_t hi,uint32_t ctx,void *o) {
 assert(!graphics&&sa->lock.locked&&!sa->gpu_busy&&lo<hi&&ctx&&!o);revokes++;
 if(revoke_error)return revoke_error;
 struct gc_export **link=&sa->gpu_exports;
 while(*link){struct gc_export *r=*link;if(r->ctx==ctx&&lo<r->va+r->size&&r->va<hi)*link=r->next;else link=&r->next;}
 if(scanout_race&&revokes==1)sa->fork_copies=1;
 return 0;
}
static sbintime_t sbinuptime(void) {static sbintime_t t;return ++t;}
static void gc_phase(const char *name,uint64_t id,sbintime_t start) {(void)name;(void)id;(void)start;}
static int sce_event_post_table(struct sce_proc *sp,int f,uint64_t ident,int64_t data) {
 assert(sp==&state&&f==-20&&!ident&&!data);exceptions++;return 1;
}
static void refcount_acquire(unsigned *n) {(*n)++;}
static void sce_proc_release(struct sce_proc *sp) {assert(sp->refs>1);sp->refs--;}
int orbis_dce_take(struct thread *t,uint64_t token) {(void)t;return token==999?EINVAL:0;}
int orbis_dce_take_flip(struct thread *t,uint64_t token) {return orbis_dce_take(t,token);}
int orbis_dce_surface(struct thread *t,uint64_t token,uint64_t *va,uint64_t *size,uint64_t *label,uint64_t *lsize) {
 (void)t;(void)token;*va=surface_va;*size=surface_size;*label=label_va;*lsize=label_size;return 0;
}
int orbis_dce_finish_image(struct sce_proc *sp,uint64_t token,uint64_t id,bool ok) {
 assert(graphics&&sp);finish_tokens[finishes]=token;finish_ids[finishes]=id;finish_ok[finishes++]=ok;return 0;
}
void orbis_dce_detach(struct sce_proc *sp) {assert(graphics&&sp->gpu_retired);}
void orbis_dce_cancel_unclaimed(struct sce_proc *sp) {assert(graphics&&sp->gpu_faulted);}
static int gc_send(uint64_t epoch,uint32_t ctx,uint16_t type,const void *body,
 size_t size,uint64_t id,struct gc_target *target) {
 assert(!graphics&&!space.lock.locked&&epoch==1&&ctx);
 if(type==0x11) {assert(size==4&&!target);return 0;}
 if(type==0x33) {
  assert(size==12&&target&&space.gpu_busy);
  memcpy(&announced_wptr,(const char *)body+8,4);return 0;
 }
 assert(type==0x30&&(size==32||size==48)&&target&&space.gpu_busy);
 uint32_t count,words;uint64_t va,token;
 memcpy(&count,(const char *)body+28,4);memcpy(&va,(const char *)body+32,8);
 memcpy(&words,(const char *)body+40,4);memcpy(&token,(const char *)body+16,8);
 assert((count==0&&size==32)||(count==1&&va==0x12340000&&words==4));
 if(required_va&&announced_wptr>=required_wptr){assert(published_required);completions++;}
 sent_ids[sends]=id;sent_tokens[sends]=token;sent_ident[sends++]=target->eop_ident;
 target->execution_fault=execution_fault;
 if(during_send){void (*fn)(void)=during_send;during_send=NULL;fn();}
 return send_error;
}
struct task {void (*fn)(void *,int);void *arg;bool queued;};
struct timeout_task {struct task t;bool armed;};
#define hz 1000
#define TIMEOUT_TASK_INIT(q,t,p,f,a) do {(void)(q); TASK_INIT(&(t)->t,p,f,a);} while(0)
struct taskqueue {int unused;};static struct taskqueue service,poll_service;
static struct task *tasks[4096];static unsigned next_task,last_task;
#define TASK_INIT(t,p,f,a) do {(void)(p);(t)->fn=f;(t)->arg=a;} while(0)
static void taskqueue_thread_enqueue(void *p) {(void)p;}
static struct taskqueue *taskqueue_create(const char *n,int f,void (*enqueue)(void *),void *p) {
 (void)f;(void)enqueue;(void)p;return !strcmp(n,"orbis_gpu_poll")?&poll_service:&service;
}
static int taskqueue_start_threads(struct taskqueue **q,int n,int priority,const char *name) {
 assert((*q==&service&&n>1)||(*q==&poll_service&&n==1));(void)priority;(void)name;return 0;
}
static void taskqueue_free(struct taskqueue *q) {assert(q==&service||q==&poll_service);}
static void taskqueue_enqueue(struct taskqueue *q,struct task *t) {
 assert(q==&service&&!t->queued&&last_task<4096);t->queued=true;tasks[last_task++]=t;
}
static void dispatch(void) {
 assert(!graphics&&next_task<last_task);struct task *t=tasks[next_task++];t->queued=false;t->fn(t->arg,1);
}
static void taskqueue_drain(struct taskqueue *q,struct task *t) {
 assert(q==&service&&!graphics);while(t->queued)dispatch();
}
static int taskqueue_enqueue_timeout(struct taskqueue *q,struct timeout_task *t,int ticks) {
 assert(q==&poll_service&&ticks>0);t->armed=true;return 0;
}
static int taskqueue_cancel_timeout(struct taskqueue *q,struct timeout_task *t,unsigned *n) {
 assert(q==&poll_service);if(n)*n=t->armed;t->armed=false;return 0;
}
static void taskqueue_drain_timeout(struct taskqueue *q,struct timeout_task *t) {
 assert(q==&poll_service);t->armed=false;assert(!t->t.queued);
}
#define malloc(n,t,f) calloc(1,n)
#define free(p,t) free(p)
/* PLAN */
static int gc_publish(struct sce_proc *sp) {(void)sp;assert(!graphics);return 0;}
/* SCANOUT */
/* QUEUE */
#undef malloc
#undef free
static void run_all(void) {orbis_graphics_leave();while(next_task<last_task)dispatch();orbis_graphics_enter();}
static struct orbis_gc_ib ib={.low=0x12340000,.words=4};
static void reset(void) {
 run_all();if(state.gpu_queue){orbis_graphics_leave();orbis_gc_detach(&state);orbis_graphics_enter();}
 assert(state.refs==1&&!gc_requests&&!space.gpu_busy&&owner_vm.refs==1&&owner_cred.refs==1);
 memset(&space,0,sizeof(space));state=(struct sce_proc){.aspace=&space,.gpu_context=1,.gpu_epoch=1,.refs=1};
 interrupted=gate_error=fork_sleeps=submit_sleeps=pins=sends=maps=finishes=exceptions=revokes=send_error=map_error=0;
 new_va=required_va=0;completions=0;published_required=false;
 execution_fault=0;next_task=last_task=0;scanout_race=oversized=false;revoke_error=0;
 surface_va=0x10000;surface_size=0x4000;label_va=label_size=0;root_used=0;
}
static void admit_while_running(void) {
 assert(!graphics);orbis_graphics_enter();
 assert(!gc_admit(&td,&ib,1,3,22,false,false,NULL));
 assert(!state.gpu_queue->task.queued); /* a running head cannot be published twice */
 assert(state.gpu_queue->count==2&&space.gpu_busy==2);
 orbis_graphics_leave();
}
/* Called inside the production worker's synchronous SUBMIT transfer. */
static void late_producer_while_running(void) {
 assert(!graphics);orbis_graphics_enter();
 assert(state.gpu_queue->awaiting&&state.gpu_queue->count==1);
 /* Queue an ioctl kick with an older acquired bound; the timer must still
  * pass this occupied FIFO and supersede that bound without rewinding it. */
 assert(!orbis_gc_kick(&td,1,4,0x12340000));
 assert(state.gpu_queue->count==2&&space.gpu_busy==2);
 new_va=required_va=0x789a0000;required_wptr=doorbell_page[0]=8;
 published_required=false;
 unsigned old_sends=sends,old_maps=maps;
 orbis_graphics_leave();gc_poll(&state,1);orbis_graphics_enter();
 assert(sends==old_sends&&maps==old_maps+1&&published_required);
 assert(announced_wptr==8&&state.gpu_queue->count==2&&space.gpu_busy==2);
 assert(!state.gpu_queue->polling&&!state.gpu_queue->poll_error);
 assert(state.gpu_queue->head->next->wptr[0]==4);
 assert(state.gpu_queue->head->next->bell_generation!=state.gpu_queue->bell_generation);
 orbis_graphics_leave();
}
int main(void) {
 assert(!orbis_gc_service_load());
 /* Compute-only ioctl kick is a real empty SUBMIT in the existing FIFO.
  * Direct stores refresh mappings before a timer kick enters the FIFO. */
 assert(!orbis_gc_forward_flip(&td,NULL,0,0,0));
 assert(state.gpu_queue->count==1&&state.gpu_queue->head->submit.count==0);
 run_all();assert(sends==1&&sent_ids[0]==1&&!space.gpu_busy);
 orbis_gc_queue_watch(&state,1,0x12340000);
 assert(state.gpu_queue->poll.armed);
 orbis_graphics_leave();gc_poll(&state,1);orbis_graphics_enter();
 assert(state.gpu_queue->count==1&&space.gpu_busy==1);
 run_all();assert(sends==2&&sent_ids[1]==2&&!space.gpu_busy);
 /* Review 2: the next ring packet uses a GPU mapping created after a
  * successful ioctl kick. The CPU publishes only a direct doorbell store:
  * no gc_admit/forward call occurs between the new mapping and gc_poll.
  * Transport completion requires publication of the new extent first. */
 new_va=required_va=0x45670000;
 unsigned before_sends=sends,before_maps=maps;
 orbis_graphics_leave();gc_poll(&state,1);orbis_graphics_enter();
 assert(state.gpu_queue->head->nplan==2&&space.gpu_busy==1);
 assert(owner_vm.refs==2&&owner_cred.refs==2);
 assert(sends==before_sends&&maps==before_maps&&!published_required);
 run_all();assert(sends==before_sends+1&&published_required&&completions==1);
 /* A second mapping is refreshed on a later tick, without another ioctl. */
 new_va=required_va=0x56780000;published_required=false;
 orbis_graphics_leave();gc_poll(&state,1);orbis_graphics_enter();
 assert(state.gpu_queue->head->nplan==3);run_all();
 assert(published_required&&completions==2);
 /* Preparation failure must never submit stale authority or strand its
  * owner; the same watch retries successfully after pressure clears. */
 oversized=true;before_sends=sends;unsigned before_pins=pins;
 orbis_graphics_leave();gc_poll(&state,1);orbis_graphics_enter();
 assert(pins==before_pins+1&&!gc_requests&&!space.gpu_busy);
 assert(sends==before_sends&&!state.gpu_queue->count&&state.gpu_queue->poll.armed);
 oversized=false;
 /* Plan overflow after successful pinning releases the same reservation. */
 struct gc_export *saved=space.gpu_exports;
 struct gc_export *too_many=calloc(GC_PLAN_MAX,sizeof(*too_many));assert(too_many);
 for(unsigned i=0;i<GC_PLAN_MAX;i++)too_many[i]=(struct gc_export){
  .ctx=1,.va=0x80000000ULL+i*4096,.size=4096,.attr=0x10,
  .next=i+1<GC_PLAN_MAX?&too_many[i+1]:saved};
 space.gpu_exports=too_many;
 orbis_graphics_leave();gc_poll(&state,1);orbis_graphics_enter();
 assert(!gc_requests&&!space.gpu_busy&&!state.gpu_queue->count&&sends==before_sends);
 space.gpu_exports=saved;free(too_many);
 published_required=false;
 orbis_graphics_leave();gc_poll(&state,1);orbis_graphics_enter();run_all();
 assert(sends==before_sends+1&&published_required&&completions==3);
 required_va=0;
 puts("GC direct doorbell refreshes post-ioctl mappings before SUBMIT PASS");
 /* Review 3: freeze a poll's plan, then map a new buffer and publish a
  * direct doorbell using it. The worker must send its OLD acquired pointer,
  * despite the live page already holding newer work. The next poll pins
  * that buffer before announcing the new pointer and completing it. */
 doorbell_page[0]=4;
 orbis_graphics_leave();gc_poll(&state,1);orbis_graphics_enter();
 assert(state.gpu_queue->head->wptr[0]==4);
 unsigned before_completions=completions;
 new_va=required_va=0x67890000;required_wptr=doorbell_page[0]=8;published_required=false;
 run_all();assert(announced_wptr==4&&!published_required&&completions==before_completions);
 orbis_graphics_leave();gc_poll(&state,1);orbis_graphics_enter();
 assert(state.gpu_queue->head->wptr[0]==8);
 run_all();assert(announced_wptr==8&&published_required&&completions==before_completions+1);
 /* DingDong acquires the ioctl pointer before pinning and stores its word
  * before commitment. A failed admission/store must enqueue no request. */
 assert(!orbis_gc_kick(&td,1,12,0x12340000));
 assert(state.gpu_queue->head->wptr[0]==12&&doorbell_page[0]==12);
 run_all();assert(announced_wptr==12);
 state.gpu_controls=1;
 assert(orbis_gc_kick(&td,1,16,0x12340000)==EBUSY&&doorbell_page[0]==12&&!gc_requests);
 state.gpu_controls=0;store_error=true;
 assert(orbis_gc_kick(&td,1,16,0x12340000)==EFAULT&&doorbell_page[0]==12&&!gc_requests&&!space.gpu_busy);
 store_error=false;required_va=0;required_wptr=0;
 puts("GC doorbell work cannot outrun its acquired mapping plan PASS");
 /* Review 4: a late producer arrives while graphics owns the FIFO head. */
 during_send=late_producer_while_running;
 assert(!gc_admit(&td,&ib,1,0,0,false,false,NULL));run_all();
 assert(announced_wptr==8&&published_required&&!gc_requests&&!space.gpu_busy);
 assert(!state.gpu_queue->awaiting&&!state.gpu_queue->polling);
 required_va=0;required_wptr=0;
 puts("GC late compute producer passes occupied graphics FIFO without stale bell replay PASS");
 /* Fork/control gates defer timer work, with no sleeping or pinned owner. */
 before_pins=pins;space.fork_copies=1;
 orbis_graphics_leave();gc_poll(&state,1);orbis_graphics_enter();
 assert(!gc_requests&&!space.gpu_busy&&!fork_sleeps&&pins==before_pins);space.fork_copies=0;
 state.gpu_controls=1;
 orbis_graphics_leave();gc_poll(&state,1);orbis_graphics_enter();
 assert(!gc_requests&&!space.gpu_busy&&pins==before_pins);state.gpu_controls=0;
 space.gpu_changing=&td;
 orbis_graphics_leave();gc_poll(&state,1);orbis_graphics_enter();
 assert(!gc_requests&&!space.gpu_busy&&pins==before_pins);space.gpu_changing=NULL;
 orbis_gc_queue_watch(&state,1,0);assert(!state.gpu_queue->poll.armed);
 orbis_graphics_leave();gc_poll(&state,1);orbis_graphics_enter();
 assert(!gc_requests&&!state.gpu_queue->poll.armed);
 /* Exit stops a live watch and drains accepted kicks before task storage dies. */
 orbis_gc_queue_watch(&state,1,0x12340000);
 orbis_graphics_leave();orbis_gc_detach(&state);orbis_graphics_enter();
 assert(state.gpu_queue==NULL&&state.gpu_retired&&!gc_requests&&!space.gpu_busy);
 assert(owner_vm.refs==1&&owner_cred.refs==1);
 reset();
 /* Nothing below graphics_ioctl sleeps on a closed copying-fork gate (here
  * production scanout runs under an image control): it returns ERESTART at
  * once, owning nothing; graphics_ioctl awaits the gate. Interruption of the
  * aspace acquisition itself still propagates. */
 space.fork_copies=1;
 assert(orbis_gpu_scanout(&td,0x10000,0x4000)==ERESTART);
 assert(!fork_sleeps&&!revokes&&!pins&&space.fork_copies&&!space.gpu_busy&&!space.lock.locked&&graphics);
 reset();space.fork_copies=0;
 const int interruptions[]={EINTR,ERESTART};
 for(unsigned i=0;i<2;i++) {
  interrupted=interruptions[i];
  assert(orbis_gpu_scanout(&td,0x10000,0x4000)==interruptions[i]);
  assert(!fork_sleeps&&!revokes&&!pins&&!space.gpu_busy&&!space.lock.locked&&graphics);reset();
 }
 /* Production scanout's revoke/fork schedule: a fork closes its gate while
  * the upgrade revoke drops sx. The request restarts instead of sleeping on
  * the gate. After that fork repinned write-only authority, the restarted
  * request revokes again before pinning readable authority. */
 repin=(struct gc_export){.ctx=1,.va=0x10000,.size=0x4000,.attr=0x20};
 space.gpu_exports=&repin;scanout_race=true;
 assert(orbis_gpu_scanout(&td,0x10000,0x4000)==ERESTART);
 assert(revokes==1&&!fork_sleeps&&!pins&&space.fork_copies&&!space.gpu_busy&&!space.lock.locked&&graphics);
 space.fork_copies=0;space.gpu_exports=&repin;
 assert(!orbis_gpu_scanout(&td,0x10000,0x4000)&&revokes==2&&pins==1&&!fork_sleeps);
 assert(!space.gpu_busy&&!space.lock.locked&&graphics);reset();
 space.gpu_exports=&repin;revoke_error=EIO;
 assert(orbis_gpu_scanout(&td,0x10000,0x4000)==EIO&&!pins);reset();
 /* A GC write-only export is upgraded before ordinary-flip reservation.
  * Only the overlapping surface is revoked; no broad snapshot is attempted. */
 space.gpu_exports=&repin;oversized=true;
 assert(!orbis_gpu_flip(&td,71)&&revokes==1&&pins==1&&!sends&&!finishes);
 assert(state.gpu_queue->head->nplan==1&&(state.gpu_queue->head->plan[0]->attr&0x10));
 run_all();assert(finishes==1&&finish_ok[0]);reset();
 /* The same upgrade in queued admission restarts on a copying fork, never
  * claiming/committing the token or keeping a preparation owner. */
 space.gpu_exports=&repin;scanout_race=true;
 assert(orbis_gpu_flip(&td,75)==ERESTART);
 assert(revokes==1&&!fork_sleeps&&!pins&&!finishes&&!gc_requests&&!space.gpu_busy);
 space.fork_copies=0;space.gpu_exports=&repin;
 assert(!orbis_gpu_flip(&td,75)&&revokes==2&&pins==1);run_all();
 assert(finishes==1&&!space.gpu_busy&&!gc_requests&&!space.lock.locked&&graphics);reset();
 /* Blank flips need no surface. A huge unrelated GPU allocation must not
  * be pinned or even included in the bounded plan (including >4096 extents). */
 struct gc_export *unrelated=calloc(4097,sizeof(*unrelated));assert(unrelated);
 for(unsigned i=0;i<4097;i++)unrelated[i]=(struct gc_export){.ctx=1,.va=0x80000000ULL+i*4096,.size=4096,.attr=0x10,.next=i<4096?&unrelated[i+1]:NULL};
 space.gpu_exports=unrelated;surface_va=surface_size=0;oversized=true;
 assert(!orbis_gpu_flip(&td,72)&&!pins&&state.gpu_queue->head->nplan==0);
 run_all();assert(maps==1&&!plan_sizes[0]&&finish_ok[0]);
 /* A nonblank flip also ignores all those unrelated cached extents. */
 surface_va=0x10000;surface_size=0x4000;label_va=0x12340000;label_size=128;
 assert(!orbis_gpu_flip(&td,74)&&pins==2&&state.gpu_queue->head->nplan==2);
 run_all();assert(finish_ok[1]);
 space.gpu_exports=NULL;free(unrelated);reset();
 /* Label authority is prepared even for blank flips, without other pages. */
 surface_va=surface_size=0;label_va=0x12340000;label_size=128;oversized=true;
 assert(!orbis_gpu_flip(&td,73)&&pins==1&&state.gpu_queue->head->nplan==1);
 run_all();assert(finish_ok[0]);reset();
 /* Synchronous adapter still uses the same owned worker. */
 assert(!gc_admit(&td,&ib,1,0,10,false,true,NULL)&&sends==1&&finishes==1&&finish_ok[0]);
 assert(sent_ids[0]==1&&finish_ids[0]==1&&state.refs==1&&!space.gpu_busy);
 reset();
 /* Stable plans and descriptor ownership, no MAP/SUBMIT/event at return. */
 struct gc_export old={.ctx=1,.va=0x12340000,.size=16,.attr=0x10},added={.ctx=1,.va=0x55550000,.size=4096,.attr=0x10,.next=&old};space.gpu_exports=&old;
 surface_va=surface_size=0;
 struct orbis_gc_ib local=ib;
 assert(!gc_admit(&td,&local,1,0,11,false,false,NULL));local.low=0;local.words=99;
 assert(!sends&&!maps&&!finishes&&state.refs==2&&space.gpu_busy==1);
 space.gpu_exports=&added;
 assert(!gc_admit(&td,&ib,1,3,12,false,false,NULL)&&state.refs==3&&space.gpu_busy==2);
 assert(!gc_admit(&td,NULL,0,0,13,true,false,NULL));
 run_all();assert(sends==2&&finishes==3&&maps==3&&!space.gpu_busy&&state.refs==1);
 assert(plan_sizes[0]==1&&first_plan[0]==&old&&plan_sizes[1]==2&&first_plan[1]==&added);
 assert(sent_ids[0]==1&&sent_ids[1]==2&&sent_ident[0]==0x40&&sent_ident[1]==0x41);
 assert(finish_ids[0]==1&&finish_ids[1]==2&&finish_ids[2]==0&&finish_tokens[2]==13);
 reset();
 /* A later ioctl can commit while its older wire waiter still exists. */
 assert(!gc_admit(&td,&ib,1,0,21,false,false,NULL));during_send=admit_while_running;
 run_all();assert(sends==2&&finishes==2&&sent_tokens[0]==21&&sent_tokens[1]==22);
 assert(finish_ids[0]==1&&finish_ids[1]==2&&!space.gpu_busy);reset();
 /* Fork gate is rechecked after a revoke's dropped-lock wait: restart. */
 space.gpu_changing=&space;
 assert(gc_admit(&td,&ib,1,0,0,false,false,NULL)==ERESTART&&submit_sleeps==1&&!fork_sleeps);
 assert(space.fork_copies&&!gc_requests&&!space.gpu_busy&&!space.lock.locked&&graphics);
 space.fork_copies=0;assert(!gc_admit(&td,&ib,1,0,0,false,false,NULL));
 run_all();reset();
 const int errors[]={EINTR,85};
 for(unsigned i=0;i<2;i++) {
  interrupted=errors[i];assert(gc_admit(&td,&ib,1,0,0,false,false,NULL)==errors[i]);
  interrupted=0;gate_error=errors[i];space.fork_copies=1;
  assert(gc_admit(&td,&ib,1,0,0,false,false,NULL)==ERESTART&&!fork_sleeps);space.fork_copies=0;
  assert(!pins&&!sends&&!gc_requests&&!space.gpu_busy&&graphics&&!space.lock.locked);reset();
 }
 /* Bounded context/global capacity: reject before claiming or executing. */
 for(unsigned i=0;i<GC_CONTEXT_REQUESTS;i++)assert(!gc_admit(&td,&ib,1,0,0,false,false,NULL));
 assert(gc_admit(&td,&ib,1,0,0,false,false,NULL)==EAGAIN&&state.refs==65&&!sends);
 run_all();assert(sends==64&&state.refs==1);reset();
 struct sce_proc other[3];struct proc procs[3];struct thread threads[3];
 for(unsigned i=0;i<3;i++) {
  other[i]=(struct sce_proc){.aspace=&space,.gpu_context=i+2,.gpu_epoch=1,.refs=1};
  procs[i]=(struct proc){&other[i],&owner_vm};threads[i]=(struct thread){&procs[i],&owner_cred};
 }
 for(unsigned n=0;n<64;n++) {
  assert(!gc_admit(&td,&ib,1,0,0,false,false,NULL));
  for(unsigned i=0;i<3;i++)assert(!gc_admit(&threads[i],&ib,1,0,0,false,false,NULL));
 }
 assert(gc_requests==256&&gc_admit(&td,&ib,1,0,0,false,false,NULL)==EAGAIN);
 run_all();assert(sends==256&&!gc_requests&&!space.gpu_busy);
 for(unsigned i=0;i<3;i++){orbis_graphics_leave();orbis_gc_detach(&other[i]);orbis_graphics_enter();assert(other[i].refs==1);}
 reset();
 /* Controls drain the accepted prefix without retaining graphics sx. */
 assert(!gc_admit(&td,&ib,1,0,0,false,false,NULL));orbis_gpu_control_begin(&state);
 assert(sends==1&&!gc_requests&&gc_admit(&td,&ib,1,0,0,false,false,NULL)==EBUSY);
 orbis_gpu_control_end(&state);reset();
 /* Detach cancels unpublished work, drains callbacks before image release. */
 assert(!gc_admit(&td,&ib,1,0,14,false,false,NULL));
 orbis_graphics_leave();orbis_gc_detach(&state);orbis_graphics_enter();
 assert(!sends&&finishes==1&&!finish_ok[0]&&!gc_requests&&state.refs==1&&!state.gpu_queue);
 reset();
 assert(gc_admit(&td,&ib,1,0,999,false,false,NULL)==EINVAL&&!gc_requests&&!space.gpu_busy);
 run_all();reset();
 /* Public GC and ordinary-flip entry points both return admission. */
 assert(!orbis_gc_forward_flip(&td,&ib,1,0,31)&&!sends&&!finishes);
 assert(!orbis_gpu_flip(&td,32)&&!sends&&!finishes&&space.gpu_busy==2);
 run_all();assert(sends==1&&finishes==2&&finish_ids[0]==1&&finish_ids[1]==0);reset();
 /* Post-return BAD_PACKET cancels just its flip and keeps the context. */
 assert(!gc_admit(&td,&ib,1,0,40,false,false,NULL));send_error=EINVAL;execution_fault=OPGPU_E_BAD_PACKET;
 run_all();assert(sends==1&&finishes==1&&!finish_ok[0]&&!exceptions&&!state.gpu_faulted);
 send_error=0;execution_fault=0;
 assert(!gc_admit(&td,&ib,1,0,41,false,false,NULL));run_all();assert(finish_ok[1]&&sends==2);reset();
 /* MAP/address/transport errors notify this held image after admission.
  * Younger accepted requests cancel; no successful flip is manufactured. */
 for(unsigned kind=0;kind<3;kind++) {
  assert(!gc_admit(&td,&ib,1,0,50,false,false,NULL));
  assert(!gc_admit(&td,&ib,1,0,51,false,false,NULL));
  if(kind==0)map_error=EFAULT;
  else {send_error=kind==1?EFAULT:ETIMEDOUT;execution_fault=kind==1?OPGPU_E_BAD_ADDRESS:0;}
  run_all();assert(exceptions==2&&state.gpu_faulted&&finishes==2&&!finish_ok[0]&&!finish_ok[1]);
  assert(sends==(kind?1:0)&&!gc_requests&&!space.gpu_busy&&state.refs==1);
  assert(gc_admit(&td,&ib,1,0,0,false,false,NULL)==EIO);reset();
 }
 struct orbis_gc_ib stale=ib;stale.low=0x55550000;
 assert(gc_admit(&td,&stale,1,0,0,false,false,NULL)==EFAULT&&!sends&&!exceptions&&!state.gpu_faulted);
 reset();
 struct gc_export *many=calloc(GC_PLAN_MAX+1,sizeof(*many));assert(many);
 for(unsigned i=0;i<=GC_PLAN_MAX;i++)many[i]=(struct gc_export){.ctx=1,.va=0x12340000,.size=16,.attr=0x10,.next=i<GC_PLAN_MAX?&many[i+1]:NULL};
 space.gpu_exports=many;
 assert(gc_admit(&td,&ib,1,0,0,false,false,NULL)==E2BIG&&!sends&&!gc_requests&&!space.gpu_busy);
 space.gpu_exports=NULL;free(many);reset();
 orbis_gc_service_unload();puts("GC owned admission FIFO plans capacity fork controls detach PASS");return 0;
}
