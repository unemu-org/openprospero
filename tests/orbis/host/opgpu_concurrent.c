/* Production admission, wait, RX and used-ring reaping with real host threads. */
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>
#include <errno.h>
#include <pthread.h>
#include <time.h>
#include <stdatomic.h>
#include <stdlib.h>
#define __packed __attribute__((packed))
#define MAX(a,b) ((a)>(b)?(a):(b))
#define OPGPU_MAGIC 0x5047504f
#define atomic_thread_fence_acq() atomic_thread_fence(memory_order_acquire)
/* WIRE */
struct sglist { int unused; };
/* RECORDS */
struct opgpu_msg { uint8_t bytes[32]; };
struct opgpu_req {uint32_t cookie_kind;struct opgpu_msg rsp;int busy;};
struct ring {
 struct opgpu_live_slot *published[128],*used[128];
 unsigned published_count,used_count,used_at,fail_after;
};
struct opgpu_softc {
 pthread_mutex_t mtx;pthread_rwlock_t run;
 int dead,detaching,resetting,timeout_ms,submit_timeout_ms;
 uint64_t epoch,stale,next_order,next_published;
 struct ring *vq;unsigned nrx;uint32_t seq,event_seq;bool event_seen;
 struct opgpu_live_slot command[OPGPU_MAP_BATCH];
 struct opgpu_outstanding outstanding[OPGPU_NLIVE];
 uint64_t live_commands,live_batches,live_max_batch;
};
static pthread_cond_t changed=PTHREAD_COND_INITIALIZER;
static int hz=100;
static atomic_ullong clock_bias;
static _Thread_local uint32_t polling_ctx;
static unsigned control_polls;
static void mtx_lock(pthread_mutex_t *m){assert(!pthread_mutex_lock(m));}
static void mtx_unlock(pthread_mutex_t *m){assert(!pthread_mutex_unlock(m));}
static int sx_slock_sig(pthread_rwlock_t *l){return pthread_rwlock_rdlock(l);}
static void sx_sunlock(pthread_rwlock_t *l){assert(!pthread_rwlock_unlock(l));}
static void wakeup(void *s){(void)s;assert(!pthread_cond_broadcast(&changed));}
static uint64_t get_cyclecount(void){
 struct timespec t;assert(!clock_gettime(CLOCK_MONOTONIC,&t));
 return (uint64_t)t.tv_sec*1000000000+t.tv_nsec+atomic_load(&clock_bias);
}
#define OPGPU_CYCLE_FREQ 1000000000ULL
static int msleep(void *p,pthread_mutex_t *m,int flags,const char *why,int timeout){
 (void)p;(void)flags;(void)timeout;
 if(polling_ctx==9&&strcmp(why,"opgexec")==0)control_polls++;
 struct timespec t;assert(!clock_gettime(CLOCK_REALTIME,&t));
 t.tv_nsec+=1000000;if(t.tv_nsec>=1000000000){t.tv_sec++;t.tv_nsec-=1000000000;}
 int e=pthread_cond_timedwait(&changed,m,&t);assert(e==0||e==ETIMEDOUT);return e;
}
static unsigned virtqueue_size(struct ring *q){(void)q;return 64;}
static int virtqueue_enable_intr(struct ring *q){(void)q;return 0;}
static void virtqueue_notify(struct ring *q){(void)q;wakeup(q);}
static int virtqueue_enqueue(struct ring *q,struct opgpu_live_slot *slot,struct sglist *sg,int r,int w){
 (void)sg;assert(r==1&&w==0);assert(q->published_count<128);
 if(q->fail_after&&q->published_count==q->fail_after)return ENOSPC;
 q->published[q->published_count++]=slot;return 0;
}
static void *virtqueue_dequeue(struct ring *q,uint32_t *len){
 *len=0;return q->used_at==q->used_count?NULL:q->used[q->used_at++];
}
static void sglist_reset(struct sglist *sg){(void)sg;}
static int sglist_append(struct sglist *sg,void *p,size_t n){(void)sg;(void)p;(void)n;return 0;}
static int opgpu_live_post(struct opgpu_softc *s){(void)s;return 0;}
static void opgpu_set_dead(struct opgpu_softc *s,const char *why){(void)why;s->dead=1;wakeup(s);}
/* RX */
/* REAP */
/* CALL */
struct caller {struct opgpu_softc *s;struct opgpu_transfer x;bool done;unsigned labels;};
static void callback(void *arg,const void *b,size_t n){
 struct caller *c=arg;uint32_t ctx;assert(n==44);memcpy(&ctx,(const char *)b+16,4);
 assert(ctx==c->x.ctx&&!c->done);c->labels++;
}
static void *call(void *arg){
 struct caller *c=arg;polling_ctx=c->x.ctx;opgpu_transport_call(c->s,&c->x);
 mtx_lock(&c->s->mtx);c->done=true;wakeup(c->s);mtx_unlock(&c->s->mtx);return NULL;
}
static void event(struct opgpu_softc *s,uint16_t type,uint32_t seq,uint32_t ctx,uint64_t id){
 unsigned char b[44]={0};struct opgpu_header h={OPGPU_MAGIC,1,type,type==0x50?28:12,seq};
 memcpy(b,&h,16);memcpy(b+16,&ctx,4);memcpy(b+20,&id,8);
 opgpu_receive(s,b,type==0x50?44:28);wakeup(s);
}
static void wait_published(struct opgpu_softc *s,unsigned n){
 uint64_t until=get_cyclecount()+2000000000;
 while(s->vq->published_count<n){assert(get_cyclecount()<until);msleep(s,&s->mtx,0,"test",1);}
}
static void wait_done(struct caller *c){
 uint64_t until=get_cyclecount()+2000000000;
 while(!c->done){assert(get_cyclecount()<until);msleep(c->s,&c->s->mtx,0,"test",1);}
}
static void used(struct opgpu_softc *s,unsigned i){
 assert(s->vq->used_count<128);s->vq->used[s->vq->used_count++]=s->vq->published[i];wakeup(s);
}
/* GC */
static void scenario(unsigned mode){
 atomic_store(&clock_bias,0);control_polls=0;
 struct ring q={0};struct opgpu_softc s={.vq=&q,.epoch=7,.timeout_ms=2000,.submit_timeout_ms=2000};
 assert(!pthread_mutex_init(&s.mtx,NULL));assert(!pthread_rwlock_init(&s.run,NULL));
 unsigned char buffers[OPGPU_MAP_BATCH][OPGPU_FRAME_MAX]={0},frames[3][64]={{0}};
 struct sglist sg[OPGPU_MAP_BATCH];
 for(unsigned i=0;i<OPGPU_MAP_BATCH;i++)
  s.command[i]=(struct opgpu_live_slot){.cookie_kind=2,.buffer=buffers[i],.sg=&sg[i]};
 struct caller c[3];pthread_t threads[3];
 for(unsigned i=0;i<3;i++){
  struct opgpu_header h={.type=0x30};uint32_t ctx=i==2?8:8+i;uint64_t id=91+i;
  memcpy(frames[i],&h,16);memcpy(frames[i]+16,&ctx,4);memcpy(frames[i]+24,&id,8);
  c[i]=(struct caller){.s=&s,.x={.frame=frames[i],.size=64,.ctx=ctx,.epoch=7,.submit_id=id,.receive=callback}};
  c[i].x.arg=&c[i];
 }
 if(mode==4){
  s.timeout_ms=1000;s.submit_timeout_ms=60000;
  c[1].x.submit_id=0;c[1].x.size=52;((struct opgpu_header *)frames[1])->type=0x20;
 }
 assert(!pthread_create(&threads[0],NULL,call,&c[0]));
 mtx_lock(&s.mtx);wait_published(&s,1);mtx_unlock(&s.mtx);
 assert(!pthread_create(&threads[1],NULL,call,&c[1]));
 mtx_lock(&s.mtx);wait_published(&s,2);
 assert(q.published[0]!=q.published[1]);
 assert(q.published[0]->owner&&q.published[1]->owner&&q.published[0]->owner!=q.published[1]->owner);
 assert(((struct opgpu_header *)q.published[0]->buffer)->seq==1);
 assert(((struct opgpu_header *)q.published[1]->buffer)->seq==2);
 if(mode==0){
  /* Retire B while A is blocked. Reuse B's descriptor for another context,
   * without making A wait on that descriptor's new owner. */
  event(&s,0x50,1,9,0);event(&s,0x51,2,9,91);assert(!c[0].done&&!c[1].done);
  event(&s,0x51,3,9,92);used(&s,1);wait_done(&c[1]);
  assert(!c[0].done&&c[1].x.error==0&&c[1].labels==1);
  event(&s,0x50,4,9,0);assert(c[1].labels==1);
  assert(!pthread_join(threads[1],NULL));
  c[1].done=false;c[1].labels=0;c[1].x.ctx=10;c[1].x.submit_id=94;
  memcpy(frames[1]+16,&c[1].x.ctx,4);memcpy(frames[1]+24,&c[1].x.submit_id,8);
  mtx_unlock(&s.mtx);assert(!pthread_create(&threads[1],NULL,call,&c[1]));mtx_lock(&s.mtx);
  wait_published(&s,3);assert(q.published[2]==q.published[1]);
  assert(q.published[0]->owner->pending==1&&!c[0].done);
  event(&s,0x50,5,10,0);event(&s,0x51,6,10,94);used(&s,2);wait_done(&c[1]);
  assert(!c[0].done&&q.published[0]->owner->pending==1&&c[1].labels==1);
  /* Third request queues behind A in the same context. It must not
   * steal A's LABEL or publish before A's terminal retirement. */
  mtx_unlock(&s.mtx);assert(!pthread_create(&threads[2],NULL,call,&c[2]));mtx_lock(&s.mtx);
  uint64_t until=get_cyclecount()+2000000000;bool admitted=false;
  while(!admitted){
   for(unsigned i=0;i<OPGPU_NLIVE;i++)if(s.outstanding[i].transfer==&c[2].x)admitted=true;
   assert(get_cyclecount()<until);if(!admitted)msleep(&s,&s.mtx,0,"test",1);
  }
  assert(q.published_count==3);
  /* Reap A's command before COMPLETE: it still owns its callback. */
  used(&s,0);(void)opgpu_reap(&s,NULL);assert(!c[0].done);
  event(&s,0x50,7,8,0);assert(c[0].labels==1&&c[2].labels==0);
  event(&s,0x51,8,8,91);wait_done(&c[0]);wait_published(&s,4);
  event(&s,0x51,9,8,91);assert(!c[2].done); /* old submit, new event seq */
  event(&s,0x50,10,8,0);event(&s,0x51,11,8,93);used(&s,3);wait_done(&c[2]);
  assert(c[0].x.error==0&&c[2].x.error==0&&c[2].labels==1);
 }else if(mode==4){
  /* Short controls queued behind cold serial execution retain their own
   * execution budget. The preceding submit still has a bounded watchdog. */
  unsigned before=control_polls;
  atomic_store(&clock_bias,2000000000ULL);wakeup(&s);
  uint64_t until=get_cyclecount()+2000000000;
  while(control_polls==before){assert(get_cyclecount()<until);msleep(&s,&s.mtx,0,"test",1);}
  assert(!c[0].done&&!c[1].done&&!s.dead);
  event(&s,0x51,1,8,91);used(&s,0);wait_done(&c[0]);
  used(&s,1);wait_done(&c[1]);assert(!c[0].x.error&&!c[1].x.error&&!s.dead);
 }else{
  /* Timeout poisons all waiters. Reset/detach close admission and cancel
   * callbacks before exclusive teardown can drain descriptor storage. */
  if(mode==1)atomic_store(&clock_bias,3000000000ULL);
  if(mode==2)s.resetting=true;
  if(mode==3)s.detaching=true;
  wakeup(&s);wait_done(&c[0]);wait_done(&c[1]);
  assert(mode==1?(c[0].x.error==ETIMEDOUT||c[1].x.error==ETIMEDOUT):c[0].x.error==ENXIO);
  assert(c[0].x.error&&c[1].x.error);
  if(mode==3){
   assert(s.dead);s.detaching=0; /* Refused detach must remain fail-closed. */
   event(&s,0x50,9,8,0);assert(!c[0].labels);
  }
  for(unsigned i=0;i<OPGPU_NLIVE;i++)assert(s.outstanding[i].transfer==NULL);
  for(unsigned i=0;i<2;i++)assert(q.published[i]->busy&&q.published[i]->owner==NULL);
  event(&s,0x50,10,8,0);assert(!c[0].labels&&!c[1].labels);
  used(&s,0);used(&s,1);(void)opgpu_reap(&s,NULL);
  assert(!q.published[0]->busy&&!q.published[1]->busy);
 }
 mtx_unlock(&s.mtx);
 for(unsigned i=0;i<(mode==0?3u:2u);i++)assert(!pthread_join(threads[i],NULL));
 /* An exclusive reset/drain is possible after all synchronous holders leave. */
 assert(!pthread_rwlock_wrlock(&s.run));s.epoch++;s.dead=s.resetting=s.detaching=0;s.event_seen=false;s.seq=0;
 assert(!pthread_rwlock_unlock(&s.run));
 c[0].done=false;c[0].x.epoch=7;opgpu_transport_call(&s,&c[0].x);assert(c[0].x.error==ENXIO);
 assert(!pthread_mutex_destroy(&s.mtx));assert(!pthread_rwlock_destroy(&s.run));
}
int main(void){
 for(unsigned i=0;i<5;i++)scenario(i);
 for(unsigned i=0;i<4;i++)gc_scenario(i);
 puts("concurrent independent completion timeout reset detach PASS");
 puts("GC unpublished rollback FIFO capacity uncertain publication PASS");
}
