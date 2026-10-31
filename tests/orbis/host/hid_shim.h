/* Host doubles for executing the production handlers with ASan/UBSan. */
#include <assert.h>
#include <errno.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>
#include <sys/time.h>
#include <sys/queue.h>
#define _KERNEL
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define MTX_DEF 0
#define D_VERSION 1
#define MAKEDEV_CHECKNAME 1
#define MAKEDEV_WAITOK 2
#define UID_ROOT 0
#define GID_WHEEL 0
#define IOCPARM_LEN(c) (((c) >> 16) & 0x1fff)
#define KASSERT(c,m) assert(c)
typedef unsigned int u_int;
typedef unsigned long u_long;
typedef char *caddr_t;
typedef uint64_t vm_ooffset_t;
typedef size_t vm_size_t;
typedef void *vm_object_t;
struct mtx { pthread_mutex_t m; };
struct sx { int unused; };
struct sce_proc { struct sx lock; bool title; };
struct proc;
static struct sce_proc image;
static struct sce_proc *sce_proc_get(struct proc *);
static void sx_slock(struct sx *s) { (void)s; }
static void sx_sunlock(struct sx *s) { (void)s; }
struct prison { void *osd; int refs; struct mtx pr_mtx; int pr_id; };
struct ucred { struct prison *cr_prison; };
struct proc { void *p_sysent; int p_pid; const char *p_comm; struct sce_proc *image; };
static struct sce_proc *sce_proc_get(struct proc *p) { assert(p->image);return p->image; }
struct thread { struct proc *td_proc; struct ucred *td_ucred; long td_retval[2]; };
struct uio { struct thread *uio_td; long uio_resid; unsigned char *buf; };
struct knote;
struct cdev { int unused; };
struct cdevsw {
 int d_version; const char *d_name;
 int (*d_open)(struct cdev *, int, int, struct thread *);
 int (*d_poll)(struct cdev *, int, struct thread *);
 int (*d_read)(struct cdev *, struct uio *, int);
 int (*d_write)(struct cdev *, struct uio *, int);
 int (*d_ioctl)(struct cdev *, u_long, caddr_t, int, struct thread *);
 int (*d_mmap_single)(struct cdev *, vm_ooffset_t *, vm_size_t, vm_object_t *, int);
 int (*d_kqfilter)(struct cdev *, struct knote *);
};
struct make_dev_args { int mda_flags, mda_uid, mda_gid, mda_mode; struct cdevsw *mda_devsw; };
struct handle { void *data; void (*dtor)(void *); struct handle *next; };
static int vector, other_vector;
static void *sce_exec_sysvec = &vector;
static struct proc sony = { &vector, 1, "hid", &image }, native,
 prospero = { &other_vector, 2, "native", NULL };
static struct prison jail_a = { .pr_mtx={PTHREAD_MUTEX_INITIALIZER} },
 jail_b = { .pr_mtx={PTHREAD_MUTEX_INITIALIZER} };
static struct ucred cred = { &jail_a };
static struct thread td = { &sony, &cred }, native_td = { &native, &cred },
 prospero_td = { &prospero, &cred };
static _Thread_local struct thread *curthread;
static _Thread_local struct handle *current_file;
static struct cdev node;
static struct handle *priv_files;
static struct mtx priv_lock = { PTHREAD_MUTEX_INITIALIZER };
static int mutexes, destroyed, fail_make, fail_priv, logs;
static void (*before_priv_registration)(void);
static void (*after_priv_registration)(void);
static void (*before_priv_destruction)(void);
static _Thread_local int held_locks;
static int ticks = 1;
static u_int hz = 1000;
static char last_log[300];
static char last_focus_log[512];
static unsigned focus_logs;
static int focus_printf(const char *fmt, ...) {
 va_list ap;va_start(ap,fmt);
 int n=vsnprintf(last_focus_log,sizeof(last_focus_log),fmt,ap);va_end(ap);
 focus_logs++;return n;
}
#define printf focus_printf
#define MIN(a,b) ((a)<(b)?(a):(b))
#define MAX(a,b) ((a)>(b)?(a):(b))
/* The test supplies time and the log sink; limiter and logger are production. */
#define LOG_WARNING 4
#define ppsratecheck(t,c,m) eventratecheck(t,c,m)
int eventratecheck(struct timeval *, int *, int);
bool sce_unsupported(struct thread *, const char *, const char *, ...);
static void capture_log(int level, const char *fmt, ...) {
 va_list ap; assert(level == LOG_WARNING);
 va_start(ap,fmt);vsnprintf(last_log,sizeof(last_log),fmt,ap);va_end(ap);
 logs++;
}
#define log capture_log
static void mtx_init(struct mtx *m,const char *n,void *t,int f) {
 (void)n;(void)t;assert(f==MTX_DEF);assert(!pthread_mutex_init(&m->m,0));mutexes++;
}
static void mtx_lock(struct mtx *m) { assert(!pthread_mutex_lock(&m->m));held_locks++; }
static void mtx_unlock(struct mtx *m) { held_locks--;assert(!pthread_mutex_unlock(&m->m)); }
static void mtx_destroy(struct mtx *m) { assert(!pthread_mutex_destroy(&m->m));mutexes--; }
static u_int atomic_load_acq_int(u_int *p) { return __atomic_load_n(p,__ATOMIC_ACQUIRE); }
static void atomic_add_acq_int(u_int *p,u_int n) { __atomic_fetch_add(p,n,__ATOMIC_ACQUIRE); }
static void atomic_subtract_rel_int(u_int *p,u_int n) { __atomic_fetch_sub(p,n,__ATOMIC_RELEASE); }
static int devfs_set_cdevpriv(void *data,void (*dtor)(void *)) {
 assert(!held_locks); /* FreeBSD allocates its registration with M_WAITOK. */
 assert(current_file && !current_file->data);
 if (fail_priv) return ENOMEM;
 if (before_priv_registration) before_priv_registration();
 mtx_lock(&priv_lock);
 current_file->data=data;current_file->dtor=dtor;
 current_file->next=priv_files;priv_files=current_file;
 mtx_unlock(&priv_lock);
 if (after_priv_registration) after_priv_registration();
 return 0;
}
static int devfs_foreach_cdevpriv(struct cdev *dev,int (*cb)(void *,void *),void *arg) {
 int error=0;assert(dev==&node);
 mtx_lock(&priv_lock);
 for(struct handle *h=priv_files;h;h=h->next) if((error=cb(h->data,arg))) break;
 mtx_unlock(&priv_lock);return error;
}
static void drop_cdevpriv(struct handle *h) {
 mtx_lock(&priv_lock);
 struct handle **p=&priv_files;
 while(*p && *p!=h) p=&(*p)->next;
 assert(*p==h);*p=h->next;
 mtx_unlock(&priv_lock);
 /* Match devfs_destroy_cdevpriv: unlink before the unlocked destructor. */
 if (before_priv_destruction) before_priv_destruction();
 h->dtor(h->data);memset(h,0,sizeof(*h));
}
static void make_dev_args_init(struct make_dev_args *args) { memset(args,0,sizeof(*args)); }
static int make_dev_s(struct make_dev_args *args,struct cdev **dev,const char *name) {
 assert((!strcmp(name,"hid") || !strcmp(name,"mbus")) && args->mda_mode==0600 && !args->mda_uid && !args->mda_gid);
 assert(args->mda_flags==(MAKEDEV_CHECKNAME|MAKEDEV_WAITOK) && args->mda_devsw);
 if (fail_make) return EEXIST;
 *dev=&node;return 0;
}
static void destroy_dev(struct cdev *dev) { assert(dev==&node && !priv_files);destroyed++; }
int sce_hid_load(void);
void sce_hid_unload(void);
bool sce_hid_busy(void);

#define FIONBIO 0x8004667eUL
#define FIOASYNC 0x8004667dUL
#define O_NONBLOCK 4
#define POLLERR 8
#define PWAIT 0
#define PCATCH 1
#define M_SCEHID 0
#define M_WAITOK 1
#define M_ZERO 2
static void *hid_alloc(size_t n,int type,int flags) {
 (void)type;assert(!held_locks && flags==(M_WAITOK|M_ZERO));return calloc(1,n);
}
static void hid_free(void *p,int type) { (void)type;free(p); }
#define malloc hid_alloc
#define free hid_free
static void prison_hold(struct prison *p) { p->refs++; }
static void prison_free(void *p) { ((struct prison *)p)->refs--; }
static int devfs_get_cdevpriv(void **p) {
 if (!current_file || !current_file->data) return EBADF;
 *p=current_file->data;return 0;
}
static void (*osd_dtor)(void *);
static int osd_jail_register(void (*dtor)(void *),void *methods) {
 assert(!osd_dtor && !methods);osd_dtor=dtor;return 1;
}
static void osd_jail_deregister(int slot) {
 assert(slot==1 && osd_dtor);
 struct prison *jails[]={&jail_a,&jail_b};
 for (unsigned i=0;i<2;i++) if (jails[i]->osd) {
  osd_dtor(jails[i]->osd);jails[i]->osd=NULL;
 }
 osd_dtor=NULL;
}
static void **osd_reserve(int slot) { assert(slot==1);return calloc(1,sizeof(void *)); }
static void osd_free_reserved(void **p) { hid_free(p,0); }
static void *osd_jail_get(struct prison *p,int slot) { assert(slot==1);return p->osd; }
static int osd_jail_set_reserved(struct prison *p,int slot,void **r,void *d) {
 assert(slot==1 && !p->osd);p->osd=d;osd_free_reserved(r);return 0;
}
static int copyin(const void *src,void *dst,size_t n) {
 assert(!held_locks);
 if ((uintptr_t)src<4096) return EFAULT;
 memcpy(dst,src,n);return 0;
}
/* Deterministically pause a production ioctl at a selected copyout. */
static void (*during_copyout)(void *,size_t);
static int copyout(const void *src,void *dst,size_t n) {
 assert(!held_locks);
 if (during_copyout) during_copyout(dst,n);
 if ((uintptr_t)dst<4096) return EFAULT;
 memcpy(dst,src,n);return 0;
}
static uint64_t test_time_us = 1000000;
static void getmicrouptime(struct timeval *tv) {
 tv->tv_sec=test_time_us/1000000;tv->tv_usec=test_time_us%1000000;
}
static int sleeps;
static int msleep(void *chan,struct mtx *m,int flags,const char *name,int t) {
 (void)chan;(void)m;assert(flags==PCATCH && (!strcmp(name,"sce_hid") || !strcmp(name,"sce_mbus")) && !t);
 return ++sleeps==1 ? 0 : EINTR;
}
