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
 uint64_t epoch,stale,next_order,next_published,completion_gen;
 struct ring *vq;unsigned nrx;uint32_t seq,event_seq;bool event_seen;
 struct opgpu_live_slot command[OPGPU_MAP_BATCH];
 struct opgpu_outstanding outstanding[OPGPU_NLIVE];
 uint64_t live_commands,live_batches,live_max_batch;
};
static pthread_cond_t changed=PTHREAD_COND_INITIALIZER;
static int hz=100;
static atomic_ullong clock_bias;
static _Thread_local uint32_t polling_ctx;
static unsigned control_polls,submit_polls;
static bool pause_control;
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
 if(strcmp(why,"opgexec")==0){
  if(polling_ctx==8)submit_polls++;
  if(polling_ctx==9){
   control_polls++;
   while(pause_control)assert(!pthread_cond_wait(&changed,m));
  }
 }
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
static void wait_poll(struct caller *c,unsigned *polls,unsigned before){
 uint64_t until=get_cyclecount()+2000000000;
 while(*polls==before){assert(!c->done&&get_cyclecount()<until);msleep(c->s,&c->s->mtx,0,"test",1);}
}
static void used(struct opgpu_softc *s,unsigned i){
 assert(s->vq->used_count<128);s->vq->used[s->vq->used_count++]=s->vq->published[i];wakeup(s);
}
/* GC */
static void scenario(unsigned mode){
 atomic_store(&clock_bias,0);control_polls=submit_polls=0;pause_control=mode==5;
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
 if((mode>=4&&mode<=6)||mode==8){
  s.timeout_ms=1000;s.submit_timeout_ms=60000;
  c[1].x.submit_id=0;c[1].x.size=28;((struct opgpu_header *)frames[1])->type=0x10;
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
 }else if(mode==4||mode==5){
  /* Short controls queued behind cold serial execution retain their own
   * execution budget. The preceding submit still has a bounded watchdog. */
  wait_poll(&c[1],&control_polls,0);
  unsigned before=control_polls;
  atomic_store(&clock_bias,18000000000ULL);wakeup(&s);
  if(mode==4)wait_poll(&c[1],&control_polls,before);
  assert(!c[0].done&&!c[1].done&&!s.dead);
  event(&s,0x51,1,8,91);used(&s,0);wait_done(&c[0]);
  if(mode==5){
   /* Another waiter reaps and retires the older request while the control
    * sleeps through its entire short budget. It must observe that progress. */
   pause_control=false;wakeup(&s);wait_poll(&c[1],&control_polls,before);
   assert(!c[1].done&&!s.dead);
  }
  used(&s,1);wait_done(&c[1]);assert(!c[0].x.error&&!c[1].x.error&&!s.dead);
 }else if(mode==8){
  /* A different context's control retirement renews the oldest submit's
   * watchdog, but queue notifications alone cannot keep renewing it. */
  unsigned before=submit_polls;
  atomic_store(&clock_bias,40000000000ULL);used(&s,1);wait_done(&c[1]);
  wait_poll(&c[0],&submit_polls,before);before=submit_polls;
  atomic_store(&clock_bias,80000000000ULL);wakeup(&s);
  wait_poll(&c[0],&submit_polls,before);assert(!c[0].done&&!s.dead);
  atomic_store(&clock_bias,101000000000ULL);wakeup(&s);wait_done(&c[0]);
  assert(c[0].x.error==ETIMEDOUT&&!c[1].x.error&&s.dead);
  assert(q.published[0]->busy&&q.published[0]->owner==NULL&&!q.published[1]->busy);
 }else{
  /* Timeout poisons all waiters. Reset/detach close admission and cancel
   * callbacks before exclusive teardown can drain descriptor storage. */
  if(mode==1)atomic_store(&clock_bias,3000000000ULL);
  if(mode==6)atomic_store(&clock_bias,61000000000ULL);
  if(mode==7){
   /* A matched LABEL is progress even before command/submit retirement.
    * Once labels stop, the oldest request must still exhaust its budget. */
   wait_poll(&c[0],&submit_polls,0);
   unsigned before=submit_polls;
   atomic_store(&clock_bias,1500000000ULL);event(&s,0x50,1,8,0);
   wait_poll(&c[0],&submit_polls,before);before=submit_polls;
   atomic_store(&clock_bias,2500000000ULL);wakeup(&s);
   wait_poll(&c[0],&submit_polls,before);
   assert(!c[0].done&&!s.dead&&c[0].labels==1);
   atomic_store(&clock_bias,4000000000ULL);
  }
  if(mode==2)s.resetting=true;
  if(mode==3)s.detaching=true;
  wakeup(&s);wait_done(&c[0]);wait_done(&c[1]);
  assert(mode==1||mode==6||mode==7?c[0].x.error==ETIMEDOUT:c[0].x.error==ENXIO);
  assert(c[0].x.error&&c[1].x.error);
  if(mode==3){
   assert(s.dead);s.detaching=0; /* Refused detach must remain fail-closed. */
   event(&s,0x50,9,8,0);assert(!c[0].labels);
  }
  for(unsigned i=0;i<OPGPU_NLIVE;i++)assert(s.outstanding[i].transfer==NULL);
  for(unsigned i=0;i<2;i++)assert(q.published[i]->busy&&q.published[i]->owner==NULL);
  unsigned labels=c[0].labels;
  event(&s,0x50,10,8,0);assert(c[0].labels==labels&&!c[1].labels);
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
static void complete(struct opgpu_softc *s,struct caller *c,unsigned head,uint32_t seq){
 if(c->x.submit_id)event(s,0x51,seq,c->x.ctx,c->x.submit_id);
 if(c->x.wait_flip){
  unsigned char b[36]={0};struct opgpu_header h={OPGPU_MAGIC,1,0x52,20,seq};
  memcpy(b,&h,16);memcpy(b+16,&c->x.ctx,4);memcpy(b+20,&c->x.videoout,4);
  memcpy(b+24,&c->x.buffer_index,4);memcpy(b+28,&c->x.flip_arg,8);
  opgpu_receive(s,b,sizeof(b));
 }
 used(s,head);
}
static void publisher_scenario(uint16_t older,uint16_t younger,bool stalled,unsigned age_s){
 atomic_store(&clock_bias,0);control_polls=submit_polls=0;pause_control=false;
 struct ring q={0};struct opgpu_softc s={.vq=&q,.epoch=7,.timeout_ms=1000,.submit_timeout_ms=60000};
 assert(!pthread_mutex_init(&s.mtx,NULL));assert(!pthread_rwlock_init(&s.run,NULL));
 unsigned char buffers[OPGPU_MAP_BATCH][OPGPU_FRAME_MAX]={0},frames[2][64]={{0}};
 struct sglist sg[OPGPU_MAP_BATCH];struct caller c[2];pthread_t threads[2];
 for(unsigned i=0;i<OPGPU_MAP_BATCH;i++)
  s.command[i]=(struct opgpu_live_slot){.cookie_kind=2,.buffer=buffers[i],.sg=&sg[i]};
 for(unsigned i=0;i<2;i++){
  uint16_t type=i?younger:older;struct opgpu_header h={.type=type};uint32_t ctx=8+i;
  size_t size=type==0x10||type==0x41?28:type==0x11?20:type==0x20?52:
   type==0x21||type==0x42?36:type==0x22?40:type==0x30?64:type==0x31?48:56;
  memcpy(frames[i],&h,16);memcpy(frames[i]+16,&ctx,4);
  c[i]=(struct caller){.s=&s,.x={.frame=frames[i],.size=size,.ctx=ctx,.epoch=7,
   .submit_id=type==0x30?91+i:0,.wait_flip=type==0x31,.videoout=2,.buffer_index=3,.flip_arg=99}};
  if(i)mtx_unlock(&s.mtx);
  assert(!pthread_create(&threads[i],NULL,call,&c[i]));
  mtx_lock(&s.mtx);wait_published(&s,i+1);
  if(i==0&&age_s){
   wait_poll(&c[0],&submit_polls,0);unsigned before=submit_polls;
   atomic_store(&clock_bias,(uint64_t)age_s*1000000000);wakeup(&s);
   wait_poll(&c[0],&submit_polls,before);assert(!c[0].done&&!s.dead);
  }
 }
 wait_poll(&c[0],&submit_polls,0);wait_poll(&c[1],&control_polls,0);
 /* The sole publisher cannot retire another context's request while GPU
  * execution or scanout-reader invalidation blocks its synchronous work. */
 unsigned executing=younger==0x10?0:1,blocked=1-executing;
 unsigned before[2]={submit_polls,control_polls};
 uint64_t start=(uint64_t)age_s*1000000000;
 atomic_store(&clock_bias,start+18000000000ULL);wakeup(&s);
 wait_poll(&c[0],&submit_polls,before[0]);wait_poll(&c[1],&control_polls,before[1]);
 assert(!s.dead&&!c[0].done&&!c[1].done);
 if(stalled){
  /* Mutual deferral would leave both threads polling forever here. */
  atomic_store(&clock_bias,start+61000000000ULL);wakeup(&s);
  wait_done(&c[0]);wait_done(&c[1]);
  assert(s.dead&&c[0].x.error&&c[1].x.error);
  assert(c[executing].x.error==ETIMEDOUT);
  for(unsigned i=0;i<2;i++)assert(q.published[i]->busy&&q.published[i]->owner==NULL);
  used(&s,0);used(&s,1);(void)opgpu_reap(&s,NULL);
 }else{
  complete(&s,&c[executing],executing,1);wait_done(&c[executing]);
  assert(!c[blocked].done&&!s.dead&&!c[executing].x.error);
  complete(&s,&c[blocked],blocked,2);wait_done(&c[blocked]);assert(!c[blocked].x.error&&!s.dead);
 }
 for(unsigned i=0;i<OPGPU_NLIVE;i++)assert(s.outstanding[i].transfer==NULL);
 mtx_unlock(&s.mtx);
 for(unsigned i=0;i<2;i++)assert(!pthread_join(threads[i],NULL));
 assert(!pthread_mutex_destroy(&s.mtx));assert(!pthread_rwlock_destroy(&s.run));
}
/* Exercise the actual transport admission predicate, not a GC send double.
 * A retained same-context SUBMIT must not trap its own MAP/bell producer. */
static void late_producer_scenario(unsigned maps){
 atomic_store(&clock_bias,0);pause_control=false;
 struct ring q={0};struct opgpu_softc s={.vq=&q,.epoch=7,.timeout_ms=2000,.submit_timeout_ms=60000};
 assert(!pthread_mutex_init(&s.mtx,NULL));assert(!pthread_rwlock_init(&s.run,NULL));
 unsigned char buffers[OPGPU_MAP_BATCH][OPGPU_FRAME_MAX]={0},frames[3][OPGPU_MAP_BATCH*52]={{0}};
 struct sglist sg[OPGPU_MAP_BATCH];struct caller c[3];pthread_t threads[3];
 const uint16_t types[]={0x30,0x20,0x33};
 const size_t sizes[]={64,52,28};
 for(unsigned i=0;i<OPGPU_MAP_BATCH;i++)
  s.command[i]=(struct opgpu_live_slot){.cookie_kind=2,.buffer=buffers[i],.sg=&sg[i]};
 for(unsigned i=0;i<3;i++){
  struct opgpu_header h={.type=types[i]};uint32_t ctx=8;
  memcpy(frames[i],&h,16);memcpy(frames[i]+16,&ctx,4);
  c[i]=(struct caller){.s=&s,.x={.frame=frames[i],.size=sizes[i],.ctx=ctx,.epoch=7,
   .submit_id=i==0?91:0,.receive=callback}};
  c[i].x.arg=&c[i];
 }
 /* Both small and maximum batches must progress beside the retained head. */
 for(unsigned i=1;i<maps;i++)memcpy(frames[1]+i*52,frames[1],52);
 c[1].x.count=maps;
 unsigned first=maps<OPGPU_MAP_BATCH?maps:OPGPU_MAP_BATCH-1;
 assert(!pthread_create(&threads[0],NULL,call,&c[0]));
 mtx_lock(&s.mtx);wait_published(&s,1);mtx_unlock(&s.mtx);
 assert(!pthread_create(&threads[1],NULL,call,&c[1]));
 mtx_lock(&s.mtx);wait_published(&s,1+first);
 assert(!c[0].done&&!c[1].done);
 for(unsigned i=1;i<=first;i++){
  assert(((struct opgpu_header *)q.published[i]->buffer)->type==0x20);
  assert(((struct opgpu_header *)q.published[i]->buffer)->seq==1+i);
 }
 mtx_unlock(&s.mtx);assert(!pthread_create(&threads[2],NULL,call,&c[2]));mtx_lock(&s.mtx);
 /* The bell cannot pass an outstanding MAP, even though it can pass SUBMIT. */
 uint64_t until=get_cyclecount()+2000000000;bool admitted=false;
 while(!admitted){
  for(unsigned i=0;i<OPGPU_NLIVE;i++)if(s.outstanding[i].transfer==&c[2].x)admitted=true;
  assert(get_cyclecount()<until);if(!admitted)msleep(&s,&s.mtx,0,"test",1);
 }
 assert(q.published_count==1+first);
 for(unsigned i=1;i<=first;i++)used(&s,i);
 if(first<maps){
  wait_published(&s,1+maps);
  assert(!c[0].done&&!c[1].done&&!c[2].done);
  assert(((struct opgpu_header *)q.published[maps]->buffer)->type==0x20);
  assert(((struct opgpu_header *)q.published[maps]->buffer)->seq==1+maps);
  used(&s,maps);
 }
 wait_done(&c[1]);wait_published(&s,maps+2);
 assert(!c[0].done&&!c[0].x.error&&!c[1].x.error);
 assert(((struct opgpu_header *)q.published[maps+1]->buffer)->type==0x33);
 /* Prefix/compute labels still belong exclusively to the original submit. */
 event(&s,0x50,1,8,0);assert(c[0].labels==1&&!c[1].labels&&!c[2].labels);
 used(&s,maps+1);wait_done(&c[2]);assert(!c[0].done&&!c[2].x.error);
 mtx_unlock(&s.mtx);
 assert(!pthread_join(threads[1],NULL));assert(!pthread_join(threads[2],NULL));
 /* Destructive controls still wait for the real terminal submit completion. */
 ((struct opgpu_header *)frames[1])->type=0x21;
 c[1].done=false;c[1].x.count=0;c[1].x.size=36;
 assert(!pthread_create(&threads[1],NULL,call,&c[1]));mtx_lock(&s.mtx);
 admitted=false;until=get_cyclecount()+2000000000;
 while(!admitted){
  for(unsigned i=0;i<OPGPU_NLIVE;i++)if(s.outstanding[i].transfer==&c[1].x)admitted=true;
  assert(get_cyclecount()<until);if(!admitted)msleep(&s,&s.mtx,0,"test",1);
 }
 assert(q.published_count==maps+2&&!c[0].done);
 event(&s,0x50,2,8,0);event(&s,0x51,3,8,91);used(&s,0);wait_done(&c[0]);
 wait_published(&s,maps+3);used(&s,maps+2);wait_done(&c[1]);
 assert(c[0].labels==2&&!c[0].x.error&&!c[1].x.error&&!s.dead);
 for(unsigned i=0;i<OPGPU_NLIVE;i++)assert(s.outstanding[i].transfer==NULL);
 mtx_unlock(&s.mtx);assert(!pthread_join(threads[0],NULL));assert(!pthread_join(threads[1],NULL));
 assert(!pthread_mutex_destroy(&s.mtx));assert(!pthread_rwlock_destroy(&s.run));
 puts("late same-context MAP batch doorbell retained submit PASS");
}
int main(void){
 late_producer_scenario(2);late_producer_scenario(OPGPU_MAP_BATCH);
 const uint16_t scanout[]={0x40,0x41,0x42};
 for(unsigned i=0;i<sizeof(scanout)/sizeof(scanout[0]);i++)
  for(unsigned stalled=0;stalled<2;stalled++){
   publisher_scenario(0x10,scanout[i],stalled,0);
   publisher_scenario(scanout[i],0x10,stalled,0);
   publisher_scenario(0x31,scanout[i],stalled,50);
  }
 puts("slow scanout invalidation both orders bounded publisher PASS");
 for(unsigned stalled=0;stalled<2;stalled++){
  publisher_scenario(0x31,0x30,stalled,0);
  publisher_scenario(0x31,0x30,stalled,50);
 }
 const uint16_t execution[]={0x11,0x20,0x21,0x22,0x30,0x31};
 for(unsigned i=0;i<sizeof(execution)/sizeof(execution[0]);i++)
  for(unsigned stalled=0;stalled<2;stalled++)publisher_scenario(0x10,execution[i],stalled,0);
 puts("older flip younger execution bounded publisher PASS");
 for(unsigned i=0;i<9;i++)scenario(i);
 for(unsigned i=0;i<4;i++)gc_scenario(i);
 puts("concurrent independent completion timeout reset detach PASS");
 puts("cold submit control progress stalled host PASS");
 puts("GC unpublished rollback FIFO capacity uncertain publication PASS");
}
