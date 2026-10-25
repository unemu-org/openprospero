/* Kernel primitives doubled for production AV handler execution. */
#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define nitems(a) (sizeof(a) / sizeof((a)[0]))
#define M_SCEAV 0
#define M_WAITOK 1
#define M_ZERO 2
#define MTX_DEF 0
#define MA_OWNED 1
#define PWAIT 0x100
#define PCATCH 0x200
#define ERESTART (-1)
#define D_VERSION 1
#define MAKEDEV_CHECKNAME 1
#define MAKEDEV_WAITOK 2
#define UID_ROOT 0
#define GID_WHEEL 0
#define EVFILT_READ (-1)
#define EVFILT_WRITE (-2)
#define EV_ERROR 0x4000
#define IOCPARM_LEN(c) (((c) >> 16) & 0x1fff)
#define FIONBIO 0x8004667eUL
#define FIOASYNC 0x8004667dUL
#define KASSERT(c, m) assert(c)
typedef unsigned int u_int;
typedef unsigned long u_long;
typedef char *caddr_t;
typedef uint64_t vm_ooffset_t;
typedef size_t vm_size_t;
typedef void *vm_object_t;
struct mtx { pthread_mutex_t m; pthread_cond_t cv; int injected; };
struct sce_proc { u_int av_fail_cmd; };
struct proc { void *p_sysent; };
static struct sce_proc test_sp;
static struct sce_proc *sce_proc_get(struct proc *p) { (void)p; return &test_sp; }
struct thread { struct proc *td_proc; };
struct uio { struct thread *uio_td; long uio_resid; unsigned char *buf; };
struct knote;
struct filterops {
 int f_isfd; void (*f_detach)(struct knote *); int (*f_event)(struct knote *, long);
};
struct knote { void *kn_hook; struct filterops *kn_fop; int kn_filter, kn_flags; long kn_data; };
struct knlist { struct mtx *lock; struct knote *kn; };
struct selinfo { struct knlist si_note; int registrations, wakes; };
struct cdev { int si_drv0; };
struct cdevsw {
 int d_version; const char *d_name;
 int (*d_open)(struct cdev *, int, int, struct thread *);
 int (*d_read)(struct cdev *, struct uio *, int);
 int (*d_write)(struct cdev *, struct uio *, int);
 int (*d_ioctl)(struct cdev *, u_long, caddr_t, int, struct thread *);
 int (*d_poll)(struct cdev *, int, struct thread *);
 int (*d_kqfilter)(struct cdev *, struct knote *);
 int (*d_mmap_single)(struct cdev *, vm_ooffset_t *, vm_size_t, vm_object_t *, int);
};
struct make_dev_args { int mda_flags, mda_uid, mda_gid, mda_mode, mda_unit; struct cdevsw *mda_devsw; };
struct handle { void *priv; void (*dtor)(void *); };
static int vector, other_vector;
static void *sce_exec_sysvec = &vector;
static struct proc sony = { &vector }, native, prospero = { &other_vector };
static struct thread td = { &sony }, native_td = { &native }, prospero_td = { &prospero };
static _Thread_local struct thread *curthread;
static _Thread_local struct handle *current_file;
static struct cdev nodes[3];
static int allocated, mutexes, destroyed, made, fail_make, fail_priv, logs;
static char last_log[200];
static pthread_mutex_t observer = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t changed = PTHREAD_COND_INITIALIZER;
static int sleepers, waits;
static uintptr_t regions[2];
static size_t lengths[2];

static void *allocate(size_t n, int type, int flags) {
 (void)type; assert(flags == (M_WAITOK|M_ZERO)); allocated++; return calloc(1,n);
}
static void deallocate(void *p, int type) { (void)type; allocated--; free(p); }
#define malloc(n,t,f) allocate(n,t,f)
#define free(p,t) deallocate(p,t)
static void mtx_init(struct mtx *m, const char *n, void *t, int f) {
 (void)n;(void)t;assert(f==MTX_DEF);assert(!pthread_mutex_init(&m->m,0));
 assert(!pthread_cond_init(&m->cv,0));mutexes++;
}
static void mtx_lock(struct mtx *m) { assert(!pthread_mutex_lock(&m->m)); }
static void mtx_unlock(struct mtx *m) { assert(!pthread_mutex_unlock(&m->m)); }
static void mtx_assert(struct mtx *m, int what) { (void)m;assert(what==MA_OWNED); }
static void mtx_destroy(struct mtx *m) {
 assert(!pthread_mutex_destroy(&m->m));assert(!pthread_cond_destroy(&m->cv));mutexes--;
}
static void knlist_init_mtx(struct knlist *list, struct mtx *m) { list->lock=m; }
static void knlist_destroy(struct knlist *list) { assert(!list->kn); }
static void knlist_add(struct knlist *list, struct knote *kn, int locked) {
 assert(!locked && !list->kn);list->kn=kn;
}
static void knlist_remove(struct knlist *list, struct knote *kn, int locked) {
 assert(!locked && list->kn==kn);list->kn=0;
}
static void notify(struct knlist *list, long hint) {
 if (list->kn) list->kn->kn_fop->f_event(list->kn,hint);
}
#define KNOTE_LOCKED(list,hint) notify(list,hint)
static void selrecord(struct thread *t, struct selinfo *s) { assert(t==&td);s->registrations++; }
static void selwakeup(struct selinfo *s) { s->wakes++; }
static void seldrain(struct selinfo *s) { (void)s; }
static int msleep(void *chan, struct mtx *m, int pri, const char *name, int ticks) {
 assert(chan && pri==(PWAIT|PCATCH) && !strcmp(name,"sce_av") && ticks==0);
 pthread_mutex_lock(&observer);sleepers++;waits++;pthread_cond_broadcast(&changed);pthread_mutex_unlock(&observer);
 assert(!pthread_cond_wait(&m->cv,&m->m));
 pthread_mutex_lock(&observer);sleepers--;pthread_cond_broadcast(&changed);pthread_mutex_unlock(&observer);
 return m->injected;
}
static void wakeup(void *file);
static u_int atomic_load_acq_int(u_int *p) { return __atomic_load_n(p,__ATOMIC_ACQUIRE); }
static void atomic_add_acq_int(u_int *p, u_int n) { __atomic_fetch_add(p,n,__ATOMIC_ACQUIRE); }
static void atomic_subtract_rel_int(u_int *p, u_int n) { __atomic_fetch_sub(p,n,__ATOMIC_RELEASE); }
static int atomic_testandset_int(volatile u_int *p, u_int bit) {
 return (__atomic_fetch_or(p,1u<<bit,__ATOMIC_RELAXED)&(1u<<bit))!=0;
}
static u_int atomic_fetchadd_int(u_int *p, u_int n) { return __atomic_fetch_add(p,n,__ATOMIC_RELAXED); }
static int atomic_cmpset_int(u_int *p, u_int old, u_int value) {
 return __atomic_compare_exchange_n(p,&old,value,0,__ATOMIC_RELAXED,__ATOMIC_RELAXED);
}
static int copyin(const void *from, void *to, size_t n) {
 uintptr_t a=(uintptr_t)from;
 for (int i=0;i<2;i++)
  if (a>=regions[i] && a-regions[i]<=lengths[i] && n<=lengths[i]-(a-regions[i])) {
   memcpy(to,from,n);return 0;
  }
 return EFAULT;
}
static int copyout(const void *from, void *to, size_t n) {
 uintptr_t a=(uintptr_t)to;
 for (int i=0;i<2;i++)
  if (a>=regions[i] && a-regions[i]<=lengths[i] && n<=lengths[i]-(a-regions[i])) {
   memcpy(to,from,n);return 0;
  }
 return EFAULT;
}
static int uiomove(void *from, int n, struct uio *uio) {
 if (!uio->buf) return EFAULT;
 assert(n<=uio->uio_resid);memcpy(uio->buf,from,n);uio->buf+=n;uio->uio_resid-=n;return 0;
}
static int devfs_set_cdevpriv(void *data, void (*dtor)(void *)) {
 assert(current_file && !current_file->priv);
 if (fail_priv) return ENOMEM;
 current_file->priv=data;current_file->dtor=dtor;return 0;
}
static int devfs_get_cdevpriv(void **data) {
 if (!current_file || !current_file->priv) return ENOENT;
 *data=current_file->priv;return 0;
}
static void sce_unsupported(struct thread *t, const char *node, const char *fmt, ...) {
 va_list ap;assert(t==&td && node);logs++;
 va_start(ap,fmt);vsnprintf(last_log,sizeof(last_log),fmt,ap);va_end(ap);
}
static void make_dev_args_init(struct make_dev_args *args) { memset(args,0,sizeof(*args)); }
static int make_dev_s(struct make_dev_args *args, struct cdev **dev, const char *fmt, const char *name) {
 assert(!strcmp(fmt,"%s") && name && args->mda_mode==0600 && !args->mda_uid && !args->mda_gid);
 assert(args->mda_flags==(MAKEDEV_CHECKNAME|MAKEDEV_WAITOK) && args->mda_devsw);
 made++;if (made==fail_make) return EEXIST;
 nodes[args->mda_unit].si_drv0=args->mda_unit;*dev=&nodes[args->mda_unit];return 0;
}
static void destroy_dev(struct cdev *dev) { assert(dev>=nodes && dev<nodes+3);destroyed++; }
int sce_av_load(void);
void sce_av_unload(void);
bool sce_av_busy(void);
