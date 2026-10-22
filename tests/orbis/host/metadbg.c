/* Compile after the production driver. Threads really wait on a condvar;
 * signals are injected return codes, not a claim about kernel signal ABI.
 * Direct teardown with live readers tests defensive code: the real module's
 * sce_inuse() guard refuses unload while an Orbis process is alive. */
#include <time.h>
static void destroy_dev(struct cdev *dev) {
 assert(dev==&node && sce_metadbg_dying);
 assert(!pthread_mutex_trylock(&sce_metadbg_lock.m));
 pthread_mutex_unlock(&sce_metadbg_lock.m);
 pthread_mutex_lock(&observer);
 while (active) pthread_cond_wait(&changed,&observer);
 pthread_mutex_unlock(&observer); destroyed++;
}
struct reader { pthread_t thread; int error; long resid; };
static void *read_thread(void *arg) {
 struct reader *r=arg; struct uio u={&td,32};
 pthread_mutex_lock(&observer); active++; pthread_mutex_unlock(&observer);
 r->error=sce_metadbg_read(&node,&u,0); r->resid=u.uio_resid;
 pthread_mutex_lock(&observer); active--; pthread_cond_broadcast(&changed); pthread_mutex_unlock(&observer);
 return 0;
}
static void start(struct reader *r) { assert(!pthread_create(&r->thread,0,read_thread,r)); }
static void await_sleepers(int n) {
 struct timespec limit; clock_gettime(CLOCK_REALTIME,&limit); limit.tv_sec+=3;
 pthread_mutex_lock(&observer);
 while (sleepers!=n) assert(!pthread_cond_timedwait(&changed,&observer,&limit));
 pthread_mutex_unlock(&observer);
}
static void await_requeue(int count) {
 struct timespec limit; clock_gettime(CLOCK_REALTIME,&limit); limit.tv_sec+=3;
 pthread_mutex_lock(&observer);
 while (sleepers!=1 || waits<count) assert(!pthread_cond_timedwait(&changed,&observer,&limit));
 pthread_mutex_unlock(&observer);
}
static void interrupt_readers(int code) {
 mtx_lock(&sce_metadbg_lock); injected=code; wakeup(&sce_metadbg_dying); mtx_unlock(&sce_metadbg_lock);
}
static void join(struct reader *r,int error) {
 assert(!pthread_join(r->thread,0)); assert(r->error==error && r->resid==32);
}
int main(void) {
 make_error=EEXIST; assert(sce_metadbg_load()==EEXIST && !mutexes && !sce_metadbg_dev);
 sce_metadbg_unload(); make_error=0;
 assert(!sce_metadbg_load());
 assert(!sce_metadbg_open(&node,0,0,&td));
 assert(!sce_metadbg_open(&node,O_RDWR,0,&td));
 assert(sce_metadbg_open(&node,0,0,&native_td)==EPERM);
 struct uio u={&native_td,32}; assert(sce_metadbg_read(&node,&u,0)==EPERM);
 assert(sce_metadbg_ioctl(&node,0x4004ff01,0,0,&native_td)==EPERM && !logs);
 assert(sce_metadbg_ioctl(&node,FIONBIO,0,0,&native_td)==EPERM && !logs);
 assert(sce_metadbg_ioctl(&node,FIOASYNC,0,0,&native_td)==EPERM && !logs);
 for (int on=0;on<=1;on++) {
  assert(!sce_metadbg_ioctl(&node,FIONBIO,(char *)&on,0,&td));
  assert(!sce_metadbg_ioctl(&node,FIOASYNC,(char *)&on,0,&td));
 }
 assert(!logs);
 u.uio_td=&td;
 assert(sce_metadbg_read(&node,&u,O_NONBLOCK)==EAGAIN && u.uio_resid==32);
 u.uio_resid=0; assert(!sce_metadbg_read(&node,&u,0));
 for (int i=0;i<3;i++) assert(sce_metadbg_ioctl(&node,0x4004ff01,0,0,&td)==ENOTTY);
 assert(logs==1 && strstr(last_log,"0x4004ff01 size 4"));
 assert(sce_metadbg_ioctl(&node,0x8008ff01,0,0,&td)==ENOTTY && logs==1);
 assert(sce_metadbg_ioctl(&node,0x4004fe01,0,0,&td)==ENOTTY && logs==2);
 assert(sce_metadbg_poll(&node,POLLIN|POLLOUT,&td)==0);
 struct reader a,b;
 start(&a); await_sleepers(1);
 /* A spurious wake must actually re-enter sleep, not report success/EOF. */
 mtx_lock(&sce_metadbg_lock); injected=0; wakeup(&sce_metadbg_dying); mtx_unlock(&sce_metadbg_lock);
 await_requeue(2);
 interrupt_readers(EINTR); join(&a,EINTR);
 injected=0; start(&a); await_sleepers(1); interrupt_readers(ERESTART); join(&a,ERESTART);
 injected=0; start(&a); start(&b); await_sleepers(2);
 sce_metadbg_unload(); join(&a,ENXIO); join(&b,ENXIO);
 assert(!mutexes && !sce_metadbg_dev && destroyed==1);
 sce_metadbg_unload(); assert(destroyed==1);
 assert(!sce_metadbg_load()); assert(!sce_metadbg_open(&node,0,0,&td));
 assert(sce_metadbg_ioctl(&node,0x4004ff01,0,0,&td)==ENOTTY && logs==3);
 sce_metadbg_unload(); assert(made==2 && destroyed==2 && !mutexes);
 puts("metadbg host: waits signals shutdown errors isolation PASS");
 return 0;
}
