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
/* WIRE */
struct sglist { int unused; };
struct opgpu_live_slot {void *buffer;struct sglist *sg;bool busy;};
struct opgpu_softc {
 int mtx,run,dead,detaching,timeout_ms;uint64_t epoch;
 void *vq;unsigned nrx;uint32_t seq,active_seq;
 struct opgpu_live_slot command[OPGPU_MAP_BATCH];
 struct opgpu_transfer *active;bool completed;
 uint64_t live_commands,live_batches,live_max_batch;
};
static unsigned char buffers[OPGPU_MAP_BATCH][OPGPU_FRAME_MAX];
static struct sglist lists[OPGPU_MAP_BATCH];
static unsigned enqueued,notifications,first_publication,retired,fail_at;
static int stall,inject_error;static uint64_t ticks,tsc_freq=1000000;static int hz=100;
static void mtx_lock(int *p){(void)p;}static void mtx_unlock(int *p){(void)p;}
static int sx_xlock_sig(int *p){(void)p;return 0;}static void sx_xunlock(int *p){(void)p;}
static unsigned virtqueue_size(void *p){(void)p;return 64;}
static void sglist_reset(struct sglist *p){(void)p;}
static int sglist_append(struct sglist *p,void *b,size_t n){(void)p;(void)b;(void)n;return 0;}
static void opgpu_set_dead(struct opgpu_softc *s,const char *why){(void)why;s->dead=1;}
static int opgpu_live_prepare(struct opgpu_softc *s){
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
 if(!s->active||!notifications||stall)return NULL;
 /* Model an early error and one used head per pass: an error must not
  * release the remaining published descriptors or the caller's ownership. */
 if(inject_error)s->active->error=EFAULT;
 for(unsigned i=0;i<OPGPU_MAP_BATCH;i++)if(s->command[i].busy){
  s->command[i].busy=false;retired++;break;
 }
 return NULL;
}
static uint64_t rdtsc(void){return ticks++;}
static int virtqueue_enable_intr(void *vq){(void)vq;return 0;}
static int msleep(void *p,int *lock,int flags,const char *why,int timeout){
 (void)p;(void)lock;(void)flags;(void)why;(void)timeout;return 0;
}
/* CALL */
static void reset(struct opgpu_softc *s){
 memset(s,0,sizeof(*s));s->epoch=7;s->timeout_ms=1;s->nrx=32;
 enqueued=notifications=first_publication=retired=0;fail_at=~0u;stall=inject_error=0;ticks=0;
}
int main(void){
 struct opgpu_softc s;unsigned char frames[16][52]={0};
 for(unsigned i=0;i<16;i++) {
  struct opgpu_header h={.type=0x20};uint32_t ctx=8;
  memcpy(frames[i],&h,sizeof(h));memcpy(frames[i]+16,&ctx,4);
 }
 struct opgpu_transfer x={.frame=frames,.size=52,.count=16,.ctx=8,.epoch=7};
 reset(&s);s.seq=UINT32_MAX-7;opgpu_transport_call(&s,&x);
 assert(x.error==0&&first_publication==16&&retired==16&&s.active==NULL);
 assert(s.live_max_batch==16&&s.live_batches==1&&s.live_commands==16);
 assert(((struct opgpu_header *)buffers[15])->seq==8);
 reset(&s);inject_error=1;opgpu_transport_call(&s,&x);
 assert(x.error==EFAULT&&retired==16&&!s.dead); /* drain all on error */
 reset(&s);((struct opgpu_header *)frames[15])->type=0x30;
 opgpu_transport_call(&s,&x);assert(x.error==EINVAL&&enqueued==0);
 ((struct opgpu_header *)frames[15])->type=0x20;
 reset(&s);s.epoch++;opgpu_transport_call(&s,&x);assert(x.error==ENXIO&&enqueued==0);
 reset(&s);fail_at=5;opgpu_transport_call(&s,&x);
 assert(x.error==ENOSPC&&s.dead&&s.command[0].busy); /* retain backing */
 reset(&s);stall=1;opgpu_transport_call(&s,&x);
 assert(x.error==ETIMEDOUT&&s.dead&&retired==0&&s.command[15].busy);
 reset(&s);x.count=17;opgpu_transport_call(&s,&x);assert(x.error==EINVAL&&enqueued==0);
 puts("MAP batch PASS");return 0;
}
