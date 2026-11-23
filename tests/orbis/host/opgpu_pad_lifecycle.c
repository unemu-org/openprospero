/* SPDX-License-Identifier: BSD-2-Clause
 * Authored FreeBSD thread/allocator doubles; production code is inserted below.
 */
#include <assert.h>
#include <errno.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define MAX(a,b) ((a)>(b)?(a):(b))
#define PAGE_SIZE 4096
#define M_OPGPU 0
#define M_WAITOK 1
#define M_ZERO 2
#define OPGPU_PAD_SIZE 40
typedef uint64_t vm_paddr_t;
struct thread { pthread_t host; };
struct opgpu_softc {
 pthread_mutex_t mtx;
 int pad_run,run;
 bool pad_ready,pad_stop,attached,detaching;
 struct thread *pad_thread;
 void *pad_vq,*pad_buffer,*pad_sg;
 uint64_t epoch,pad_epoch,pad_deadline;
};
typedef struct opgpu_softc *device_t;
static int hz=1000;
#define OPGPU_CYCLE_FREQ tsc_freq
static uint64_t tsc_freq=1000000;
static uint64_t get_cyclecount(void){return 10;}
static struct opgpu_softc *current;
static pthread_cond_t timer=PTHREAD_COND_INITIALIZER, exited_cv=PTHREAD_COND_INITIALIZER;
static pthread_mutex_t gate=PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t gate_cv=PTHREAD_COND_INITIALIZER;
static bool at_exit,allow_exit,exited;
static atomic_bool stop_returned;
static unsigned stops, joins, appends, allocs, frees;
static bool fail_alloc;
static bool immediate_start,driver_ok;
static unsigned timer_sleeps,steps;
static struct thread immediate_thread;
static void *worker(void *);
static void mtx_lock(pthread_mutex_t *p){assert(pthread_mutex_lock(p)==0);}
static void mtx_unlock(pthread_mutex_t *p){assert(pthread_mutex_unlock(p)==0);}
static void sx_xlock(int *p){assert(!*p);*p=1;}
static void sx_xunlock(int *p){assert(*p);*p=0;}
static int msleep(void *channel,pthread_mutex_t *mtx,int flags,const char *why,int timeout){
 (void)flags;(void)why;
 if(channel==&current->pad_stop){
  assert(timeout==hz/125);
  if(immediate_start){
   assert(pthread_mutex_lock(&gate)==0);
   timer_sleeps++;
   assert(pthread_cond_broadcast(&gate_cv)==0);
   assert(pthread_mutex_unlock(&gate)==0);
   /* Run a whole producer tick inside kthread_add, before attach returns. */
   if(timer_sleeps==1)return 0;
  }
  assert(pthread_cond_wait(&timer,mtx)==0);
 }else{
  assert(channel==current->pad_thread&&timeout==0&&current->pad_stop);
  joins++;
  while(!exited)assert(pthread_cond_wait(&exited_cv,mtx)==0);
 }
 return 0;
}
static void wakeup(void *channel){
 assert(channel==&current->pad_stop||channel==current);
 if(channel==&current->pad_stop)assert(pthread_cond_signal(&timer)==0);
}
static void opgpu_pad_step(struct opgpu_softc *sc){
 assert(sc->pad_ready&&driver_ok);
 assert(pthread_mutex_lock(&gate)==0);steps++;
 assert(pthread_cond_broadcast(&gate_cv)==0);
 assert(pthread_mutex_unlock(&gate)==0);
}
static void opgpu_pad_release(struct opgpu_softc *sc){
 assert(sc->run); /* shutdown drains reset before the final prison release */
 sc->attached=false;
}
static void kthread_exit(void){
 /* Pause before the kernel's own thread-address wakeup. Teardown must
  * still be blocked here, although all module work is already complete. */
 assert(pthread_mutex_lock(&gate)==0);at_exit=true;
 assert(pthread_cond_broadcast(&gate_cv)==0);
 while(!allow_exit)assert(pthread_cond_wait(&gate_cv,&gate)==0);
 assert(pthread_mutex_unlock(&gate)==0);
 mtx_lock(&current->mtx);exited=true;
 assert(pthread_cond_broadcast(&exited_cv)==0);mtx_unlock(&current->mtx);
 pthread_exit(NULL);
}
static struct opgpu_softc *device_get_softc(device_t dev){return dev;}
static void virtio_stop(device_t dev){assert(!dev->attached&&!dev->pad_thread);stops++;}
/* WORKER */
/* LIFECYCLE */

static void *contigmalloc(size_t size,int type,int flags,vm_paddr_t low,
 vm_paddr_t high,size_t align,size_t boundary){
 (void)type;(void)flags;(void)low;(void)high;(void)align;(void)boundary;
 allocs++;return fail_alloc?NULL:calloc(1,size);
}
static void *sglist_alloc(int n,int flags){(void)flags;assert(n==2);return malloc(1);}
static int sglist_append(void *sg,void *buffer,size_t size){
 assert(sg&&buffer&&size==OPGPU_PAD_SIZE);appends++;return 0;
}
static int kthread_add(void (*fn)(void *),void *arg,void *proc,struct thread **td,
 int flags,int pages,const char *name){
 (void)proc;(void)pages;(void)name;
 assert(fn==opgpu_pad_worker&&arg==current&&flags==0&&td==&current->pad_thread);
 if(!immediate_start)return EAGAIN;
 *td=&immediate_thread;
 assert(pthread_create(&(*td)->host,NULL,worker,arg)==0);
 assert(pthread_mutex_lock(&gate)==0);
 while(timer_sleeps<2)assert(pthread_cond_wait(&gate_cv,&gate)==0);
 assert(!steps&&!current->pad_ready&&!driver_ok);
 assert(pthread_mutex_unlock(&gate)==0);
 return 0;
}
#define device_printf(...) ((void)0)
static int attach_input(struct opgpu_softc *sc){
 int error;
 /* ALLOCATION */
 return 0;
fail:
 /* The existing attach fail path stops virtio before freeing this storage. */
 virtio_stop(sc);
 if(sc->pad_sg){free(sc->pad_sg);sc->pad_sg=NULL;}
 if(sc->pad_buffer){free(sc->pad_buffer);sc->pad_buffer=NULL;frees++;}
 return error;
}
static int reset_after_shutdown(struct opgpu_softc *sc){
 /* RESET_GUARD */
 sx_xunlock(&sc->pad_run);
 return 0;
}
static void *worker(void *arg){opgpu_pad_worker(arg);abort();}
static void *shutdown_worker(void *arg){
 assert(opgpu_shutdown(arg)==0);atomic_store(&stop_returned,true);return NULL;
}
int main(void){
 struct opgpu_softc sc={.mtx=PTHREAD_MUTEX_INITIALIZER,.attached=true,.pad_ready=true};
 struct thread td;
 current=&sc;sc.pad_thread=&td;driver_ok=true;
 assert(opgpu_suspend(&sc)==EBUSY&&!sc.pad_stop&&sc.attached&&sc.pad_thread==&td);
 assert(pthread_create(&td.host,NULL,worker,&sc)==0);
 pthread_t teardown;assert(pthread_create(&teardown,NULL,shutdown_worker,&sc)==0);
 assert(pthread_mutex_lock(&gate)==0);
 while(!at_exit)assert(pthread_cond_wait(&gate_cv,&gate)==0);
 assert(!atomic_load(&stop_returned)&&!sc.attached&&stops==0);
 allow_exit=true;assert(pthread_cond_broadcast(&gate_cv)==0);
 assert(pthread_mutex_unlock(&gate)==0);
 assert(pthread_join(teardown,NULL)==0);assert(pthread_join(td.host,NULL)==0);
 assert(atomic_load(&stop_returned)&&!sc.pad_thread&&joins==1&&stops==1);
 opgpu_pad_stop(&sc);assert(joins==1);
 assert(opgpu_shutdown(&sc)==0&&joins==1&&stops==2);
 assert(reset_after_shutdown(&sc)==ENXIO&&!sc.pad_run);
 /* NULL from M_WAITOK contigmalloc must take the ENOMEM unwind before
  * any sglist access or thread creation. Also retain thread-add unwind. */
 sc.pad_vq=&sc;fail_alloc=true;
 assert(attach_input(&sc)==ENOMEM&&allocs==1&&appends==0&&!sc.pad_buffer);
 fail_alloc=false;
 assert(attach_input(&sc)==EAGAIN&&allocs==2&&appends==2&&frees==1);
 assert(!sc.pad_thread&&!sc.pad_buffer&&!sc.pad_sg);
 /* The scheduler double executes an early timer tick before kthread_add
  * returns. Only the bus's post-DRIVER_OK callback admits queue work. */
 sc.pad_stop=sc.detaching=sc.pad_ready=driver_ok=false;immediate_start=true;
 at_exit=exited=false;timer_sleeps=steps=0;
 assert(attach_input(&sc)==0&&!steps&&!sc.pad_ready);
 driver_ok=true;
 assert(opgpu_attach_completed(&sc)==0&&sc.pad_ready);
 assert(pthread_mutex_lock(&gate)==0);
 while(!steps)assert(pthread_cond_wait(&gate_cv,&gate)==0);
 assert(pthread_mutex_unlock(&gate)==0);
 assert(opgpu_shutdown(&sc)==0);
 assert(pthread_join(immediate_thread.host,NULL)==0);
 free(sc.pad_sg);free(sc.pad_buffer);sc.pad_vq=NULL;sc.pad_ready=false;
 assert(opgpu_attach_completed(&sc)==0&&!sc.pad_ready); /* feature-disabled peer */
 pthread_mutex_destroy(&sc.mtx);
 puts("opgpu pad lifecycle and allocation PASS");return 0;
}
