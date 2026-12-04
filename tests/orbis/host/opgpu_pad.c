/* SPDX-License-Identifier: BSD-2-Clause */
#include <assert.h>
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#include <string.h>
#include <stdio.h>
#include <errno.h>
#include <stdlib.h>
#include <pthread.h>
#include <stdatomic.h>
#define OPGPU_MAGIC 0x5047504fU
#define OPGPU_VERSION 1
#define OPGPU_MSG_PING 3
#define OPGPU_MSG_SUM_SHM 5
#define OPGPU_MSG_SUM_RAM 7
#define OPGPU_NREQ 8
#define __packed __attribute__((packed))
#define CTASSERT(e) _Static_assert(e, #e)
#define MAX(a,b) ((a)>(b)?(a):(b))
/* WIRE */
/* MESSAGES */
struct prison { bool alive, attached; uint32_t buttons; unsigned refs, updates; };
static struct prison prison0, sony={.alive=true}, sibling={.alive=true};
static struct prison *named=&sony;
static int allprison_lock, hz=1000;
static atomic_uint_fast64_t clock_ticks;
#define OPGPU_CYCLE_FREQ tsc_freq
static uint64_t tsc_freq=1000000;
struct queue {void *done;uint32_t size;unsigned enqueues;int error;};
struct thread { int unused; };
struct opgpu_softc {
 struct queue *pad_vq,*vq; int dev;
 pthread_mutex_t pad_run,mtx,run;
 struct opgpu_req *reqs;
 int wait_poll,timeout_ms,submit_timeout_ms;
 uint32_t seq;
 struct opgpu_msg bad;
 struct thread *pad_thread;
 struct prison *pad_prison;void *pad_sg,*pad_buffer;
 bool pad_ready,pad_stop,pad_busy,pad_failed,pad_late,pad_bound,pad_neutral,pad_active;
 uint64_t epoch,pad_epoch,pad_sample,pad_deadline,pad_updates,pad_timeouts,pad_stale,pad_errors;
 uint32_t pad_seq;bool detaching,dead;
};
static _Thread_local pthread_mutex_t *held_mutex;
static void mtx_lock(pthread_mutex_t *p){assert(!held_mutex);assert(pthread_mutex_lock(p)==0);held_mutex=p;}
static void mtx_unlock(pthread_mutex_t *p){assert(held_mutex==p);held_mutex=NULL;assert(pthread_mutex_unlock(p)==0);}
#define MA_OWNED 1
static void mtx_assert(pthread_mutex_t *p,int what){assert(what==MA_OWNED&&held_mutex==p);}
static void sx_slock(int *p){(void)p;}static void sx_sunlock(int *p){(void)p;}
static void sx_xlock(pthread_mutex_t *p){assert(pthread_mutex_lock(p)==0);}
static void sx_xunlock(pthread_mutex_t *p){assert(pthread_mutex_unlock(p)==0);}
static struct prison *prison_find_name(struct prison *parent,const char *name){assert(parent==&prison0&&!strcmp(name,"sony"));return named;}
static void prison_hold_locked(struct prison *p){p->refs++;}
static void prison_unlock(struct prison *p){(void)p;}static void prison_lock(struct prison *p){(void)p;}
static bool prison_isalive(struct prison *p){return p->alive;}
static void prison_free(struct prison *p){assert(p->refs);p->refs--;}
static int fail_set;
static pthread_mutex_t *queue_mutex;
static int sce_hid_pad_set(struct prison *p,bool attached,uint32_t buttons){
 assert(p==&sony);assert(!(buttons&~OPGPU_PAD_BUTTONS));assert(queue_mutex&&held_mutex!=queue_mutex);
 if(fail_set)return fail_set;
 p->attached=attached;p->buttons=buttons;p->updates++;return 0;
}
static uint64_t get_cyclecount(void){return clock_ticks;}
static void *virtqueue_dequeue(struct queue *q,uint32_t *size){void *p=q->done;*size=q->size;q->done=NULL;return p;}
static int virtqueue_enqueue(struct queue *q,void *cookie,void *sg,int r,int w){(void)cookie;(void)sg;assert(r==1&&w==1);q->enqueues++;return q->error;}
static void virtqueue_notify(struct queue *q){(void)q;}
static int virtqueue_enable_intr(struct queue *q){(void)q;return 0;}
#define device_printf(...) ((void)0)
static void *expected_timer_channel;
static struct opgpu_softc *stopping;
static uint64_t benchmark_finish;
static bool thread_exited;
static unsigned joins, stops;
static void opgpu_pad_worker(void *);
static int msleep(void *p,pthread_mutex_t *lock,int flags,const char *why,int timeout){
 (void)flags;(void)why;
 if(benchmark_finish){
  assert(lock==&((struct opgpu_softc *)p)->mtx&&!strcmp(why,"opgping"));
  clock_ticks+=10000;return 0;
 }
 if(stopping) {
  assert(p==stopping->pad_thread&&lock==&stopping->mtx&&timeout==0);
  assert(stopping->pad_stop&&!thread_exited);
  /* Model the mutex/sleep interlock: the worker cannot observe stop until
   * msleep has enrolled on its thread-address channel and released mtx. */
  mtx_unlock(lock);opgpu_pad_worker(stopping);mtx_lock(lock);
  assert(thread_exited);joins++;return 0;
 }
 assert(lock&&p==expected_timer_channel&&timeout==hz/125);
 *(bool *)p=true;return 0;
}
static pthread_mutex_t poll_gate=PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t poll_cv=PTHREAD_COND_INITIALIZER;
static unsigned spins,allowed_spins;
static bool teardown_started;
static struct opgpu_softc *polling;
static void wakeup(void *p){
 if(p==polling){
  assert(pthread_mutex_lock(&poll_gate)==0);teardown_started=true;
  assert(pthread_cond_broadcast(&poll_cv)==0);
  assert(pthread_mutex_unlock(&poll_gate)==0);
 }
}
static void kthread_exit(void){thread_exited=true;}
typedef struct opgpu_softc *device_t;
static struct opgpu_softc *device_get_softc(device_t dev){return dev;}
static void virtio_stop(device_t dev){assert(!dev->pad_thread&&!sony.attached);stops++;}
/* HANDLERS */
/* LIFECYCLE */
static void cpu_spinwait(void){
 assert(pthread_mutex_lock(&poll_gate)==0);unsigned spin=++spins;
 assert(pthread_cond_broadcast(&poll_cv)==0);
 while(allowed_spins<spin)assert(pthread_cond_wait(&poll_cv,&poll_gate)==0);
 assert(pthread_mutex_unlock(&poll_gate)==0);
}
static struct opgpu_req *opgpu_reap(struct opgpu_softc *sc,struct opgpu_req *want){
 if(benchmark_finish&&want&&clock_ticks>=benchmark_finish){
  want->rsp=want->req;want->rsp.type++;want->busy=0;return want;
 }
 (void)sc;(void)want;return NULL; /* hold queue 0 pending until teardown */
}
static void opgpu_set_dead(struct opgpu_softc *sc,const char *why){(void)why;sc->dead=true;}
static uint64_t tsc_ns(uint64_t ticks){return ticks*1000;}
/* CALL */
static void benchmark_budgets(void){
 const uint16_t types[]={OPGPU_MSG_SUM_SHM,OPGPU_MSG_SUM_RAM,OPGPU_MSG_PING};
 for(unsigned i=0;i<sizeof(types)/sizeof(types[0]);i++)
  for(unsigned stalled=0;stalled<2;stalled++){
   struct queue q={0};struct opgpu_req reqs[OPGPU_NREQ]={0};
   struct opgpu_softc s={.vq=&q,.reqs=reqs,.timeout_ms=1000,.submit_timeout_ms=60000,
    .mtx=PTHREAD_MUTEX_INITIALIZER};
   clock_ticks=0;benchmark_finish=stalled?UINT64_MAX:1733653;
   uint64_t ns=0;mtx_lock(&s.mtx);
   int error=opgpu_call(&s,types[i],0,64ULL<<20,&ns,NULL);
   if(i==2){
    assert(error==ETIMEDOUT&&clock_ticks>1000000&&clock_ticks<1100000);
   }else if(stalled){
    assert(error==ETIMEDOUT&&clock_ticks>60000000&&clock_ticks<60100000);
   }else{
    assert(!error&&ns>=1733653000&&!reqs[0].busy);
   }
   if(error)assert(reqs[0].busy);
   assert(q.enqueues==1);mtx_unlock(&s.mtx);
   assert(!pthread_mutex_destroy(&s.mtx));
  }
 benchmark_finish=0;clock_ticks=0;
 puts("bulk benchmark execution budget and bounded timeout PASS");
}
static void *control_worker(void *arg){
 struct opgpu_softc *sc=arg;uint64_t ns;
 sx_xlock(&sc->run);mtx_lock(&sc->mtx);
 assert(opgpu_call(sc,OPGPU_MSG_PING,123,0,&ns,NULL)==ECANCELED);
 mtx_unlock(&sc->mtx);sx_xunlock(&sc->run);return NULL;
}
static void *producer_tick(void *arg){
 struct opgpu_softc *sc=arg;
 sx_xlock(&sc->pad_run);opgpu_pad_step(sc);sx_xunlock(&sc->pad_run);return NULL;
}
static void *shutdown_worker(void *arg){assert(opgpu_shutdown(arg)==0);return NULL;}
static void run_producer_tick(struct opgpu_softc *sc){
 pthread_t td;assert(pthread_create(&td,NULL,producer_tick,sc)==0);
 assert(pthread_join(td,NULL)==0);
}
static struct opgpu_pad_frame response(struct opgpu_softc *s,uint64_t sample,uint32_t buttons,bool attached){
 struct opgpu_pad_frame f={OPGPU_MAGIC,1,OPGPU_PAD_STATE,24,s->pad_seq,s->pad_epoch,sample,buttons,attached,0,1};return f;
}
static void complete(struct opgpu_softc *s,struct opgpu_pad_frame f){
 memcpy((char *)s->pad_buffer+128,&f,sizeof(f));s->pad_vq->done=s;s->pad_vq->size=sizeof(f);opgpu_pad_step(s);
}
static void boot_login_handoff(void){
 unsigned char buffer[256]={0};struct queue q={0};
 struct opgpu_softc s={.pad_buffer=buffer,.pad_vq=&q,.epoch=40,.pad_epoch=40,
  .mtx=PTHREAD_MUTEX_INITIALIZER,.run=PTHREAD_MUTEX_INITIALIZER,.pad_run=PTHREAD_MUTEX_INITIALIZER};
 queue_mutex=&s.mtx;
 /* The authored module writes the same slot, starting before host polling. */
 assert(sce_hid_pad_set(&sony,true,0x80000000)==0);
 unsigned writes=sony.updates;
 opgpu_pad_step(&s);complete(&s,response(&s,1,0,false));
 assert(s.pad_sample==1&&!s.pad_active&&sony.buttons==0x80000000&&sony.updates==writes);
 /* Idle polls, startup focus-loss (detached), and backend loss cannot release
  * the login producer, even when HID itself would reject a release. */
 complete(&s,response(&s,1,0,false));
 clock_ticks=s.pad_deadline+1;fail_set=ENOMEM;opgpu_pad_step(&s);
 assert(s.pad_late&&!s.pad_active&&sony.updates==writes&&!s.pad_errors);
 fail_set=0;complete(&s,response(&s,1,0,false));
 assert(!s.pad_late&&sony.updates==writes);
 opgpu_pad_release(&s);assert(!sony.refs&&sony.updates==writes);
 s.epoch++;opgpu_pad_step(&s);complete(&s,response(&s,1,0,false));
 assert(!s.pad_active&&sony.updates==writes);
 /* Subsequent scripted boot writes win until an attached keyboard sample. */
 assert(sce_hid_pad_set(&sony,true,0)==0);writes=sony.updates;
 complete(&s,response(&s,1,0,false));assert(sony.attached&&sony.updates==writes);
 fail_set=ENOMEM;complete(&s,response(&s,2,0,true));
 assert(!s.pad_active&&s.pad_sample==1&&sony.updates==writes);
 fail_set=0;complete(&s,response(&s,2,0,true));
 assert(s.pad_active&&sony.attached&&!sony.buttons&&s.pad_sample==2);
 complete(&s,response(&s,3,0x4000,true));assert(sony.buttons==0x4000);
 clock_ticks=s.pad_deadline+1;opgpu_pad_step(&s);
 assert(s.pad_neutral&&!sony.attached&&!sony.buttons);
 complete(&s,response(&s,3,0x4000,true));assert(sony.buttons==0x4000);
 complete(&s,response(&s,4,0,false));assert(!sony.attached&&s.pad_active);
 opgpu_pad_release(&s);assert(!s.pad_active&&!sony.refs);
 assert(pthread_mutex_destroy(&s.mtx)==0);
 assert(pthread_mutex_destroy(&s.run)==0);
 assert(pthread_mutex_destroy(&s.pad_run)==0);
 sony=(struct prison){.alive=true};clock_ticks=0;
 puts("boot login to keyboard handoff PASS");
}
int main(void){
 benchmark_budgets();
 boot_login_handoff();
 unsigned char buffer[256]={0};struct queue q={0};
 struct opgpu_softc s={.pad_buffer=buffer,.pad_vq=&q,.epoch=41,.pad_epoch=41,
  .mtx=PTHREAD_MUTEX_INITIALIZER,.run=PTHREAD_MUTEX_INITIALIZER,.pad_run=PTHREAD_MUTEX_INITIALIZER};
 assert(opgpu_attach_completed(&s)==0&&s.pad_ready);
 queue_mutex=&s.mtx;
 named=NULL;opgpu_pad_step(&s);assert(!s.pad_busy&&!s.pad_prison);
 /* A dying first lookup is not a binding. A live jail created under the
  * same exact name on the next tick must be eligible in this epoch. */
 sony.alive=false;named=&sony;opgpu_pad_step(&s);
 assert(!s.pad_bound&&!s.pad_prison&&!sony.refs&&!s.pad_busy);
 sony.alive=true;
 named=&sony;opgpu_pad_step(&s);assert(s.pad_busy&&s.pad_seq==1&&sony.refs==1);
 struct opgpu_pad_frame *poll=(void *)buffer;assert(poll->epoch==41&&poll->sample==0&&poll->type==OPGPU_PAD_POLL);
 complete(&s,response(&s,1,0,true));assert(sony.attached&&!sony.buttons&&s.pad_sample==1);
 /* No graphics context/active transfer exists. PS down/up and every admitted bit still reach this exact jail. */
 complete(&s,response(&s,2,0x80000000,true));assert(sony.buttons==0x80000000);
 complete(&s,response(&s,3,0,true));assert(!sony.buttons);
 complete(&s,response(&s,4,OPGPU_PAD_BUTTONS,true));assert(sony.buttons==OPGPU_PAD_BUTTONS);
 unsigned updates=sony.updates;complete(&s,response(&s,4,OPGPU_PAD_BUTTONS,true));assert(sony.updates==updates);
 struct opgpu_pad_frame good=response(&s,5,0,false),bad;
 for(unsigned i=0;i<15;i++) {
  bad=good;
  switch(i){case 0:bad.magic=0;break;case 1:bad.version=2;break;case 2:bad.type=OPGPU_PAD_POLL;break;
  case 3:bad.length=23;break;case 4:bad.seq--;break;case 5:bad.epoch--;break;
  case 6:bad.revision=2;break;case 7:bad.slot=1;break;case 8:bad.attached=2;break;
  case 9:bad.buttons=1;break;case 10:bad.sample=3;break;case 11:bad.buttons=0x4000;break;
  case 12:bad.seq++;break;case 13:bad.epoch=0;break;case 14:bad.sample=0;break;}
  assert(opgpu_pad_deliver(&s,&bad,sizeof(bad))==((i==4||i==5)?ESTALE:EPROTO)&&sony.updates==updates);
 }
 assert(opgpu_pad_deliver(&s,&good,39)==EPROTO);
 assert(opgpu_pad_deliver(&s,&good,41)==EPROTO);
 /* Delivery errors, including errno values used for bad wire frames, must
  * leave the transport running and its ACK unchanged. Retry on the next poll. */
 for(unsigned i=0;i<3;i++) {
  fail_set=(int[]){ENOMEM,EINVAL,EPROTO}[i];
  complete(&s,response(&s,5,0,false));
  assert(!s.pad_failed&&s.pad_busy&&s.pad_sample==4&&poll->sample==4);
  assert(sony.attached&&sony.buttons==OPGPU_PAD_BUTTONS);
 }
 assert(s.pad_errors==3);fail_set=0;
 good=response(&s,5,0,false);
 complete(&s,good);assert(!sony.attached&&!sony.buttons);
 /* A 19-second GPU stall cannot retire, overwrite or replace the host-owned
  * request. Even repeated late checks emit only one diagnostic per request. */
 complete(&s,response(&s,6,0x80000000,true));
 struct opgpu_pad_frame outstanding=*poll;
 unsigned enqueues=q.enqueues;
 for(unsigned i=1;i<=19;i++) {clock_ticks=i*tsc_freq+1;opgpu_pad_step(&s);}
 assert(!s.pad_failed&&s.pad_busy&&s.pad_late&&s.pad_timeouts==1);
 assert(q.enqueues==enqueues&&!memcmp(poll,&outstanding,sizeof(*poll)));
 assert(!sony.attached&&!sony.buttons&&sony.refs==1&&s.pad_neutral);
 /* A reply carrying the last applied sample must restore the state after
  * timeout neutralization, without dropping the exact prison or its cursor. */
 complete(&s,response(&s,6,0x80000000,true));
 assert(sony.attached&&sony.buttons==0x80000000&&!s.pad_neutral);
 complete(&s,response(&s,7,0,true));
 assert(!s.pad_failed&&s.pad_busy&&!s.pad_late&&s.pad_sample==7&&!sony.buttons);
 /* Old sequence/epoch responses are retired without HID application; the
  * current acknowledged sample and a fresh poll resynchronize the endpoint. */
 for(unsigned i=0;i<2;i++) {
  bad=response(&s,8,0x80000000,true);if(i)bad.epoch--;else bad.seq--;
  complete(&s,bad);assert(!s.pad_failed&&s.pad_busy&&s.pad_sample==7&&!sony.buttons);
 }
 assert(s.pad_stale==2);
 /* Enqueue errors retry, without disabling or falsely acknowledging input. */
 q.error=ENOSPC;complete(&s,response(&s,8,0,true));
 assert(!s.pad_busy&&!s.pad_failed&&s.pad_sample==8&&s.pad_errors==4);
 q.error=0;opgpu_pad_step(&s);assert(s.pad_busy&&poll->sample==8);
 /* Invalid protocol disables this epoch, releases held buttons, then a new
  * transport epoch recovers without a manual pad_failed reset. */
 complete(&s,response(&s,9,0x80000000,true));
 bad=response(&s,10,0,true);bad.revision=2;complete(&s,bad);
 assert(s.pad_failed&&!s.pad_busy&&!sony.attached&&!sony.buttons&&!sony.refs);
 enqueues=q.enqueues;opgpu_pad_step(&s);assert(q.enqueues==enqueues);
 s.epoch++;opgpu_pad_step(&s);
 assert(!s.pad_failed&&s.pad_busy&&s.pad_seq==1&&s.pad_sample==0&&sony.refs==1);
 complete(&s,response(&s,10,0x80000000,true));assert(sony.buttons==0x80000000);
 /* An epoch change with an outstanding descriptor must wait to retire it
  * before reusing the buffer; its late reply cannot reach the new session. */
 bad=response(&s,11,0x80000000,true);outstanding=*poll;enqueues=q.enqueues;
 s.epoch++;opgpu_pad_step(&s);
 assert(s.pad_busy&&q.enqueues==enqueues&&!memcmp(poll,&outstanding,sizeof(*poll)));
 complete(&s,bad);assert(!s.pad_failed&&s.pad_sample==0&&s.pad_seq==1&&!sony.attached);
 complete(&s,response(&s,12,0,true));assert(sony.attached&&!sony.buttons);
 /* Sequence comparison remains valid across u32 wrap. */
 s.pad_seq=UINT32_MAX;complete(&s,response(&s,13,0,true));assert(s.pad_seq==0);
 complete(&s,response(&s,14,0,true));assert(s.pad_sample==14);
 assert(!sibling.updates&&!prison0.updates);
 /* An attempted/refused detach cannot tear down an otherwise live
  * binding before the producer is actually stopped. */
 s.detaching=true;opgpu_pad_step(&s);assert(s.pad_prison==&sony&&sony.refs==1&&sony.attached);
 s.detaching=false;opgpu_pad_step(&s);assert(s.pad_prison==&sony);
 /* Neutralization failures retry outside the virtqueue mutex. */
 fail_set=EOVERFLOW;clock_ticks=s.pad_deadline+1;opgpu_pad_step(&s);
 assert(s.pad_late&&!s.pad_neutral&&sony.attached);
 fail_set=0;opgpu_pad_step(&s);assert(s.pad_neutral&&!sony.attached);
 complete(&s,response(&s,14,0,true));assert(!s.pad_neutral&&sony.attached);
 /* Persistent enqueue failure also expires the last successful request's
  * deadline; retries cannot keep a held button alive indefinitely. */
 q.error=ENOSPC;complete(&s,response(&s,15,OPGPU_PAD_BUTTONS,true));
 assert(!s.pad_busy&&sony.buttons==OPGPU_PAD_BUTTONS);
 clock_ticks=s.pad_deadline+1;opgpu_pad_step(&s);
 assert(s.pad_neutral&&!s.pad_busy&&!s.pad_failed&&!sony.attached);
 q.error=0;opgpu_pad_step(&s);complete(&s,response(&s,15,OPGPU_PAD_BUTTONS,true));
 assert(!s.pad_neutral&&sony.attached&&sony.buttons==OPGPU_PAD_BUTTONS);
 /* Unexpected completion cookies disable input without HID application. */
 struct opgpu_pad_frame unexpected=response(&s,15,0,true);
 memcpy(buffer+128,&unexpected,sizeof(unexpected));q.done=&q;q.size=sizeof(unexpected);
 opgpu_pad_step(&s);assert(s.pad_failed&&!s.pad_prison&&!sony.attached);
 s.epoch++;opgpu_pad_step(&s);complete(&s,response(&s,15,OPGPU_PAD_BUTTONS,true));
 /* Graphics declaring the transport dead releases to neutral on the next
  * bounded producer tick, even while an input descriptor is outstanding. */
 s.dead=true;opgpu_pad_step(&s);assert(!sony.attached&&!sony.buttons&&!sony.refs);
 s.dead=false;s.epoch++;opgpu_pad_step(&s);
 complete(&s,response(&s,16,OPGPU_PAD_BUTTONS,true));
 assert(sony.attached&&sony.buttons==OPGPU_PAD_BUTTONS);
 /* Neither an old sequence nor a wrong epoch can renew a held state's
  * lease, even if every stale reply is followed by a successful enqueue. */
 for(unsigned kind=0;kind<2;kind++) {
  complete(&s,response(&s,s.pad_sample+1,OPGPU_PAD_BUTTONS,true));
  assert(sony.attached&&sony.buttons==OPGPU_PAD_BUTTONS);
  uint64_t deadline=s.pad_deadline;
  for(unsigned tick=0;tick<250;tick++) {
   clock_ticks+=tsc_freq/125;
   bad=response(&s,s.pad_sample+1,OPGPU_PAD_BUTTONS,true);
   if(kind)bad.epoch--;else bad.seq--;
   complete(&s,bad);
   assert(s.pad_deadline==deadline);
  }
  assert(clock_ticks>deadline&&s.pad_neutral&&!sony.attached&&!sony.buttons);
  complete(&s,response(&s,s.pad_sample,OPGPU_PAD_BUTTONS,true));assert(!s.pad_neutral&&sony.attached);
 }
 /* A dead exact jail cannot be rebound to another instance in this epoch. */
 sony.alive=false;named=&sibling;opgpu_pad_step(&s);
 assert(!s.pad_failed&&!s.pad_prison&&!sony.refs&&!sibling.refs);
 opgpu_pad_step(&s);assert(!s.pad_prison&&!sibling.refs);
 sony.alive=true;named=&sony;
 /* Completion IRQs wake sc, so the timed producer must sleep on its own
  * stop channel instead of forming a self-triggered poll/interrupt loop. */
 s.pad_stop=false;expected_timer_channel=&s.pad_stop;thread_exited=false;
 opgpu_pad_worker(&s);assert(s.pad_stop&&thread_exited&&!sony.attached&&!sony.refs);
 /* Refusing suspend leaves input running, including an outstanding request.
  * Shutdown joins via kthread_exit's channel, neutralizes, then stops virtio.
  * Calling the stop path twice must not wait on an already exited thread. */
 s.pad_stop=false;s.epoch++;opgpu_pad_step(&s);
 complete(&s,response(&s,17,OPGPU_PAD_BUTTONS,true));
 struct thread td={0};s.pad_thread=&td;thread_exited=false;
 assert(opgpu_suspend(&s)==EBUSY&&!s.pad_stop&&s.pad_thread==&td&&sony.attached);
 stopping=&s;assert(opgpu_shutdown(&s)==0);
 assert(s.pad_stop&&!s.pad_thread&&thread_exited&&joins==1&&stops==1);
 assert(!sony.attached&&!sony.buttons&&!sony.refs&&s.detaching);
 assert(opgpu_shutdown(&s)==0&&joins==1&&stops==2);
 opgpu_pad_step(&s);assert(!sony.attached);
 stopping=NULL;
 /* A 60-second polling control request retains run, but must leave mtx
  * available to a producer on another thread, including its neutral lease
  * and shutdown's cancellation. The spin double gates the pending call so
  * all three actions must happen before it can finish its first poll. */
 struct opgpu_req reqs[OPGPU_NREQ]={0};struct queue control={0};
 s.reqs=reqs;s.vq=&control;s.wait_poll=1;s.timeout_ms=60000;
 s.detaching=s.pad_stop=false;s.epoch++;
 opgpu_pad_step(&s);
 struct opgpu_pad_frame incoming=response(&s,1,OPGPU_PAD_BUTTONS,true);
 memcpy(buffer+128,&incoming,sizeof(incoming));q.done=&s;q.size=sizeof(incoming);
 polling=&s;pthread_t ctl,teardown;
 assert(pthread_create(&ctl,NULL,control_worker,&s)==0);
 assert(pthread_mutex_lock(&poll_gate)==0);
 while(!spins)assert(pthread_cond_wait(&poll_cv,&poll_gate)==0);
 assert(pthread_mutex_unlock(&poll_gate)==0);
 run_producer_tick(&s);
 assert(sony.attached&&sony.buttons==OPGPU_PAD_BUTTONS&&s.pad_sample==1);
 clock_ticks=s.pad_deadline+1;run_producer_tick(&s);
 assert(s.pad_neutral&&!sony.attached&&!sony.buttons&&s.pad_busy);
 assert(pthread_create(&teardown,NULL,shutdown_worker,&s)==0);
 assert(pthread_mutex_lock(&poll_gate)==0);
 while(!teardown_started)assert(pthread_cond_wait(&poll_cv,&poll_gate)==0);
 assert(spins==1);allowed_spins=1;
 assert(pthread_cond_broadcast(&poll_cv)==0);
 assert(pthread_mutex_unlock(&poll_gate)==0);
 assert(pthread_join(ctl,NULL)==0);assert(pthread_join(teardown,NULL)==0);
 assert(s.detaching&&stops==3&&reqs[0].busy&&control.enqueues==1);
 opgpu_pad_release(&s);assert(!sony.refs);
 pthread_mutex_destroy(&s.mtx);pthread_mutex_destroy(&s.run);pthread_mutex_destroy(&s.pad_run);
 puts("opgpu polling control/input concurrency PASS");
 puts("opgpu pad production handlers PASS");return 0;
}
