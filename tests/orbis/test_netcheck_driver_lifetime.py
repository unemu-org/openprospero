"""Exercise production ioctl admission and detach with a blocked native caller.

The double models native ifnet references separately from driver entries, so
return tails must drain too. It cannot prove native dispatch or epoch behavior.
"""
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]


class DriverLifetime(unittest.TestCase):
    def test_detach_closes_admission_and_drains_copyout_and_native_return_tail(self):
        source = (ROOT / 'kernel/sys/compat/sce/sce_netif.c').read_text()
        structs = source[source.index('struct net_vnet {'):source.index('VNET_DEFINE_STATIC')]
        gate = source[source.index('static int\nnet_ioctl('):source.index('/* Called with the caller')]
        detach = source[source.index('static void\nnet_vnet_uninit('):source.index('VNET_SYSUNINIT(sce_net')]
        harness = r'''
#define _POSIX_C_SOURCE 200809L
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <errno.h>
#include <pthread.h>
#include <stdatomic.h>
#include <sys/queue.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
typedef unsigned u_int;
typedef unsigned long u_long;
typedef char *caddr_t;
struct sx { int unused; };
struct mtx { pthread_mutex_t p; };
struct cv { pthread_cond_t p; };
struct ifnet { atomic_uint if_refcount; void *softc; };
struct net_callback { TAILQ_ENTRY(net_callback) entry; };
@STRUCTS@
static struct net_vnet V_sce_net;
static struct ifnet iface;
static pthread_mutex_t sync_lock=PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t sync_cv=PTHREAD_COND_INITIALIZER;
static bool entered,release_body,returned,release_tail,waiting_refs,finished,dead;
#define KASSERT(ok,msg) assert(ok)
#define mtx_lock(m) pthread_mutex_lock(&(m)->p)
#define mtx_unlock(m) pthread_mutex_unlock(&(m)->p)
#define mtx_destroy(m) pthread_mutex_destroy(&(m)->p)
#define cv_broadcast(c) pthread_cond_broadcast(&(c)->p)
#define cv_wait(c,m) pthread_cond_wait(&(c)->p,&(m)->p)
#define cv_destroy(c) pthread_cond_destroy(&(c)->p)
#define sx_destroy(s) ((void)(s))
#define refcount_load(p) atomic_load(p)
#define NET_EPOCH_WAIT() ((void)0)
static void *if_getsoftc(struct ifnet *p) {return p->softc;}
static int net_ioctl_body(struct ifnet *p,unsigned long cmd,caddr_t data) {
 (void)p;(void)cmd;(void)data;
 pthread_mutex_lock(&sync_lock);entered=true;pthread_cond_broadcast(&sync_cv);
 while(!release_body)pthread_cond_wait(&sync_cv,&sync_lock);
 pthread_mutex_unlock(&sync_lock);return EFAULT;
}
@GATE@
static void ether_ifdetach(struct ifnet *p) {
 (void)p;pthread_mutex_lock(&sync_lock);dead=true;
 pthread_cond_broadcast(&sync_cv);pthread_mutex_unlock(&sync_lock);
}
static void if_dead(struct ifnet *p) {(void)p;}
static void if_setinitfn(struct ifnet *p,void *fn) {(void)p;assert(!fn);}
static void pause_refs(const char *msg,int ticks) {
 (void)msg;(void)ticks;
 pthread_mutex_lock(&sync_lock);waiting_refs=true;pthread_cond_broadcast(&sync_cv);
 while(!release_tail)pthread_cond_wait(&sync_cv,&sync_lock);
 pthread_mutex_unlock(&sync_lock);
}
#define pause pause_refs
static void if_free(struct ifnet *p) {assert(atomic_load(&p->if_refcount)==1);}
@DETACH@
static void *caller(void *unused) {
 (void)unused;
 assert(net_ioctl(&iface,0,NULL)==EFAULT);
 pthread_mutex_lock(&sync_lock);returned=true;pthread_cond_broadcast(&sync_cv);
 while(!release_tail)pthread_cond_wait(&sync_cv,&sync_lock);
 atomic_fetch_sub(&iface.if_refcount,1);
 pthread_mutex_unlock(&sync_lock);return NULL;
}
static void *unloader(void *unused) {
 (void)unused;net_vnet_uninit(NULL);
 pthread_mutex_lock(&sync_lock);finished=true;pthread_cond_broadcast(&sync_cv);
 pthread_mutex_unlock(&sync_lock);return NULL;
}
int main(void) {
 pthread_t call,unload;
 pthread_mutex_init(&V_sce_net.lock.p,NULL);pthread_cond_init(&V_sce_net.drained.p,NULL);
 TAILQ_INIT(&V_sce_net.callbacks);V_sce_net.ether=&iface;
 iface.softc=&V_sce_net;atomic_store(&iface.if_refcount,2);
 assert(!pthread_create(&call,NULL,caller,NULL));
 pthread_mutex_lock(&sync_lock);
 while(!entered)pthread_cond_wait(&sync_cv,&sync_lock);
 pthread_mutex_unlock(&sync_lock);
 assert(!pthread_create(&unload,NULL,unloader,NULL));
 pthread_mutex_lock(&sync_lock);
 while(!dead)pthread_cond_wait(&sync_cv,&sync_lock);
 assert(!finished);pthread_mutex_unlock(&sync_lock);
 /* A second dispatch after detach cannot enter the sleeping body. */
 assert(net_ioctl(&iface,0,NULL)==ENXIO);
 pthread_mutex_lock(&sync_lock);release_body=true;pthread_cond_broadcast(&sync_cv);
 while(!returned || !waiting_refs)pthread_cond_wait(&sync_cv,&sync_lock);
 assert(!finished);release_tail=true;pthread_cond_broadcast(&sync_cv);
 pthread_mutex_unlock(&sync_lock);
 pthread_join(call,NULL);pthread_join(unload,NULL);
 assert(finished && V_sce_net.ether==NULL);return 0;
}
'''.replace('@STRUCTS@', structs).replace('@GATE@', gate).replace('@DETACH@', detach)
        with tempfile.TemporaryDirectory(prefix='netcheck-driver-') as temp:
            c, exe = Path(temp, 'test.c'), Path(temp, 'test')
            c.write_text(harness)
            result = subprocess.run([shutil.which('clang') or shutil.which('cc'),
                                     '-std=c11', '-Wall', '-Wextra', '-Werror', '-pthread',
                                     str(c), '-o', str(exe)], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            subprocess.run([str(exe)], check=True, timeout=10)
