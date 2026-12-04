#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>
#include <errno.h>
#define __packed __attribute__((packed))
#define MAX(a,b) ((a)>(b)?(a):(b))
#define OPGPU_MAGIC 0x5047504f
#define atomic_thread_fence_acq() ((void)0)
/* WIRE */
struct sglist { int unused; };
struct opgpu_softc {
 int mtx,run,dead,detaching,resetting,timeout_ms,submit_timeout_ms;uint64_t epoch,stale;
 void *vq;unsigned nrx;uint32_t seq;
 struct opgpu_live_slot command[OPGPU_MAP_BATCH];
 struct opgpu_outstanding outstanding[OPGPU_NLIVE];bool event_seen;uint32_t event_seq;
 uint64_t live_commands,live_batches,live_max_batch,next_order,next_published,completion_gen;
};
static unsigned char buffers[OPGPU_MAP_BATCH][OPGPU_FRAME_MAX];
static struct sglist lists[OPGPU_MAP_BATCH];
static unsigned enqueued,notifications,first_publication,retired,fail_at;
static int stall,inject_error;static uint64_t ticks,tsc_freq=1000000;static int hz=100;
static uint64_t finish_at;
static unsigned labels,interrupts,completed_after_labels;
/* RX */
static void label_callback(void *arg,const void *buffer,size_t size){
 struct opgpu_softc *s=arg;uint64_t va;uint32_t sel;
 assert(size==44&&!s->outstanding[15].completed);memcpy(&va,(const char *)buffer+20,8);
 memcpy(&sel,(const char *)buffer+40,4);
 assert(va==0x9000+labels*8&&sel==(labels==5?2u:0u));
 labels++;interrupts+=sel==2;
}
static void gpu_events(struct opgpu_softc *s){
 unsigned char b[44];uint32_t ctx=8,width=8;uint64_t id=91;
 for(unsigned i=0;i<7;i++) {
  memset(b,0,sizeof(b));struct opgpu_header h={OPGPU_MAGIC,1,i==6?0x51:0x50,i==6?12:28,i+1};
  memcpy(b,&h,sizeof(h));memcpy(b+16,&ctx,4);
  if(i<6) {
   uint64_t va=0x9000+i*8,value=1;uint32_t sel=i==5?2:0;
   memcpy(b+20,&va,8);memcpy(b+28,&value,8);memcpy(b+36,&width,4);memcpy(b+40,&sel,4);
  } else memcpy(b+20,&id,8);
  opgpu_receive(s,b,i==6?28:44);
 }
 if(s->outstanding[15].completed)completed_after_labels=labels;
}
static void wakeup(void *p){(void)p;}
static void mtx_lock(int *p){(void)p;}static void mtx_unlock(int *p){(void)p;}
static int sx_slock_sig(int *p){(void)p;return 0;}static void sx_sunlock(int *p){(void)p;}
static unsigned virtqueue_size(void *p){(void)p;return 64;}
static void sglist_reset(struct sglist *p){(void)p;}
static int sglist_append(struct sglist *p,void *b,size_t n){(void)p;(void)b;(void)n;return 0;}
static void opgpu_set_dead(struct opgpu_softc *s,const char *why){(void)why;s->dead=1;}
static int opgpu_live_post(struct opgpu_softc *s){
 for(unsigned i=0;i<OPGPU_MAP_BATCH;i++) {s->command[i].buffer=buffers[i];s->command[i].sg=&lists[i];}
 return 0;
}
static int virtqueue_enqueue(void *vq,struct opgpu_live_slot *slot,struct sglist *sg,int r,int w){
 (void)vq;(void)slot;(void)sg;assert(r==1&&w==0);
 if(enqueued==fail_at)return ENOSPC;
 enqueued++;return 0;
}
static void virtqueue_notify(void *vq){(void)vq;if(!notifications)first_publication=enqueued;notifications++;}
static void *opgpu_reap(struct opgpu_softc *s,void *want){
 (void)want;
 if(!s->outstanding[15].transfer||!notifications||stall)return NULL;
 if(finish_at&&ticks<finish_at)return NULL;
 if(s->outstanding[15].transfer->submit_id)gpu_events(s);
 /* Model an early error and one used head per pass: an error must not
  * release the remaining published descriptors or the caller's ownership. */
 if(inject_error)s->outstanding[15].transfer->error=EFAULT;
 for(unsigned i=0;i<OPGPU_MAP_BATCH;i++)if(s->command[i].busy){
  s->command[i].busy=false;
  if(s->command[i].owner){s->command[i].owner->pending--;s->completion_gen++;s->command[i].owner=NULL;}
  retired++;break;
 }
 return NULL;
}
static uint64_t get_cyclecount(void){return ticks++;}
static int virtqueue_enable_intr(void *vq){(void)vq;return 0;}
static int msleep(void *p,int *lock,int flags,const char *why,int timeout){
 (void)p;(void)lock;(void)flags;(void)why;(void)timeout;
 if(finish_at)ticks+=10000; /* deterministic 10-ms polling, no wall-clock sleep */
 return 0;
}
#define OPGPU_CYCLE_FREQ tsc_freq
/* CALL */
static void reset(struct opgpu_softc *s){
 memset(s,0,sizeof(*s));s->epoch=7;s->timeout_ms=1;s->submit_timeout_ms=OPGPU_SUBMIT_TIMEOUT_DEFAULT_MS;s->nrx=32;
 enqueued=notifications=first_publication=retired=0;fail_at=~0u;stall=inject_error=0;ticks=0;
 finish_at=0;labels=interrupts=completed_after_labels=0;
}
int main(void){
 struct opgpu_softc s;unsigned char frames[16][52]={0};
 for(unsigned i=0;i<16;i++) {
  struct opgpu_header h={.type=0x20};uint32_t ctx=8;
  memcpy(frames[i],&h,sizeof(h));memcpy(frames[i]+16,&ctx,4);
 }
 struct opgpu_transfer x={.frame=frames,.size=52,.count=16,.ctx=8,.epoch=7};
 reset(&s);s.seq=UINT32_MAX-7;opgpu_transport_call(&s,&x);
 assert(x.error==0&&first_publication==16&&retired==16&&s.outstanding[15].transfer==NULL);
 assert(x.published);
 assert(s.live_max_batch==16&&s.live_batches==1&&s.live_commands==16);
 assert(((struct opgpu_header *)buffers[15])->seq==8);
 reset(&s);inject_error=1;opgpu_transport_call(&s,&x);
 assert(x.error==EFAULT&&retired==16&&!s.dead); /* drain all on error */
 reset(&s);((struct opgpu_header *)frames[15])->type=0x30;
 opgpu_transport_call(&s,&x);assert(x.error==EINVAL&&enqueued==0);
 assert(!x.published);
 ((struct opgpu_header *)frames[15])->type=0x20;
 reset(&s);s.epoch++;opgpu_transport_call(&s,&x);assert(x.error==ENXIO&&enqueued==0);
 reset(&s);fail_at=5;opgpu_transport_call(&s,&x);
 assert(x.error==ENOSPC&&s.dead&&s.command[0].busy); /* retain backing */
 assert(x.published);
 reset(&s);fail_at=0;opgpu_transport_call(&s,&x);
 assert(x.error==ENOSPC&&!x.published&&!s.dead&&enqueued==0);
 reset(&s);stall=1;opgpu_transport_call(&s,&x);
 assert(x.error==ETIMEDOUT&&s.dead&&retired==0&&s.command[15].busy);
 assert(x.published);
 reset(&s);x.count=17;opgpu_transport_call(&s,&x);assert(x.error==EINVAL&&enqueued==0);
 /* Bounded records fail before publication without poisoning the ring. */
 reset(&s);x.count=1;
 for(unsigned i=0;i<OPGPU_NLIVE;i++)s.outstanding[i].transfer=&x;
 opgpu_transport_call(&s,&x);assert(x.error==EBUSY&&!s.dead&&enqueued==0);
 assert(!x.published);
 s.dead=1;opgpu_transport_call(&s,&x);assert(x.error==ENXIO&&enqueued==0);


 /* The measured cold draw took 1.733653 s. Production transport/RX must
  * retain the caller, deliver all six labels in order (only the last IRQ),
  * then accept SUBMIT_COMPLETE. A consumed command alone is not completion. */
 unsigned char submit[64]={0};struct opgpu_header h={.type=0x30};
 uint32_t ctx=8,count=1,words=32;uint64_t id=91,ib=0x8000;
 memcpy(submit,&h,sizeof(h));memcpy(submit+16,&ctx,4);memcpy(submit+24,&id,8);
 memcpy(submit+44,&count,4);memcpy(submit+48,&ib,8);memcpy(submit+56,&words,4);
 struct opgpu_transfer draw={.frame=submit,.size=sizeof(submit),.ctx=8,.epoch=7,
  .submit_id=91,.receive=label_callback,.arg=&s};
 reset(&s);s.timeout_ms=OPGPU_CONTROL_TIMEOUT_DEFAULT_MS;finish_at=1733653;
 opgpu_transport_call(&s,&draw);
 assert(ticks>1000000&&draw.error==0&&!s.dead&&retired==1&&s.outstanding[15].transfer==NULL);
 assert(labels==6&&interrupts==1&&completed_after_labels==6);
 /* Reproduce the old budget: the active receiver dies before the same work
  * finishes, and the late labels/interrupt are discarded as stale. */
 reset(&s);s.submit_timeout_ms=OPGPU_CONTROL_TIMEOUT_DEFAULT_MS;finish_at=1733653;
 opgpu_transport_call(&s,&draw);
 assert(draw.error==ETIMEDOUT&&s.dead&&s.outstanding[15].transfer==NULL&&labels==0);
 gpu_events(&s);assert(labels==0&&interrupts==0&&s.stale==7);
 /* Real hangs remain bounded and leave the published command busy. */
 reset(&s);finish_at=61000000;opgpu_transport_call(&s,&draw);
 assert(draw.error==ETIMEDOUT&&s.dead&&labels==0&&s.command[0].busy);
 /* Resident MAPs can drain GPU work and use the execution budget too. */
 reset(&s);s.timeout_ms=OPGPU_CONTROL_TIMEOUT_DEFAULT_MS;finish_at=1733653;
 x.count=16;opgpu_transport_call(&s,&x);
 assert(x.error==0&&!s.dead&&retired==16);
 /* A control with no GPU drain keeps its short deadline. */
 reset(&s);s.timeout_ms=OPGPU_CONTROL_TIMEOUT_DEFAULT_MS;finish_at=1733653;
 ((struct opgpu_header *)submit)->type=0x10;
 struct opgpu_transfer control={.frame=submit,.size=28,.ctx=8,.epoch=7};
 opgpu_transport_call(&s,&control);assert(control.error==ETIMEDOUT&&s.dead&&retired==0);
 puts("MAP batch PASS");return 0;
}
