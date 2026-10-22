/* Host doubles for kernel sleep/devfs, not a second device implementation. */
#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>
#include <strings.h>
#include <unistd.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
typedef unsigned int u_int;
typedef unsigned long u_long;
typedef char *caddr_t;
#define ERESTART (-1)
#define PWAIT 0x100
#define PCATCH 0x200
#define MTX_DEF 0
#define D_VERSION 1
#define MAKEDEV_CHECKNAME 1
#define MAKEDEV_WAITOK 2
#define UID_ROOT 0
#define GID_WHEEL 0
#define IOCPARM_LEN(cmd) (((cmd) >> 16) & 0x1fff)
#define FIONBIO 0x8004667eUL
#define FIOASYNC 0x8004667dUL
struct mtx { pthread_mutex_t m; };
struct proc { void *p_sysent; };
struct thread { struct proc *td_proc; };
struct uio { struct thread *uio_td; long uio_resid; };
struct cdev { int unused; };
struct cdevsw {
 int d_version; const char *d_name;
 int (*d_open)(struct cdev *, int, int, struct thread *);
 int (*d_read)(struct cdev *, struct uio *, int);
 int (*d_ioctl)(struct cdev *, unsigned long, char *, int, struct thread *);
 int (*d_poll)(struct cdev *, int, struct thread *);
 void *d_write, *d_kqfilter, *d_mmap, *d_mmap_single;
};
struct make_dev_args { int mda_flags, mda_uid, mda_gid, mda_mode; struct cdevsw *mda_devsw; };
static int sysvec;
static void *sce_exec_sysvec = &sysvec;
static struct proc sony = { &sysvec }, native;
static struct thread td = { &sony }, native_td = { &native };
static pthread_cond_t sleep_cv = PTHREAD_COND_INITIALIZER;
static pthread_mutex_t observer = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t changed = PTHREAD_COND_INITIALIZER;
static int sleepers, waits, active, injected, logs, made, destroyed, mutexes, make_error;
static char last_log[200];
static void mtx_init(struct mtx *m, const char *n, void *t, int f) {
 (void)n; (void)t; assert(f==MTX_DEF); assert(!pthread_mutex_init(&m->m,0)); mutexes++;
}
static void mtx_lock(struct mtx *m) { assert(!pthread_mutex_lock(&m->m)); }
static void mtx_unlock(struct mtx *m) { assert(!pthread_mutex_unlock(&m->m)); }
static void mtx_destroy(struct mtx *m) { assert(!pthread_mutex_destroy(&m->m)); mutexes--; }
static int msleep(void *chan, struct mtx *m, int pri, const char *name, int ticks) {
 assert(chan && pri==(PWAIT|PCATCH) && !strcmp(name,"metadbg") && ticks==0);
 pthread_mutex_lock(&observer); sleepers++; waits++; pthread_cond_broadcast(&changed); pthread_mutex_unlock(&observer);
 assert(!pthread_cond_wait(&sleep_cv,&m->m));
 pthread_mutex_lock(&observer); sleepers--; pthread_cond_broadcast(&changed); pthread_mutex_unlock(&observer);
 return injected;
}
static void wakeup(void *chan) { assert(chan); assert(!pthread_cond_broadcast(&sleep_cv)); }
static int atomic_testandset_int(volatile unsigned *p, unsigned bit) {
 return (__atomic_fetch_or(p,1u<<bit,__ATOMIC_RELAXED) & (1u<<bit)) != 0;
}
static void sce_unsupported(struct thread *t, const char *what, const char *fmt, ...) {
 assert(t==&td && !strcmp(what,"metadbg")); logs++;
 va_list ap; va_start(ap,fmt); vsnprintf(last_log,sizeof(last_log),fmt,ap); va_end(ap);
}
static void make_dev_args_init(struct make_dev_args *a) { memset(a,0,sizeof(*a)); }
static struct cdev node;
static int make_dev_s(struct make_dev_args *a, struct cdev **dev, const char *name) {
 assert(!strcmp(name,"metadbg") && a->mda_mode==0600 && a->mda_uid==0 && a->mda_gid==0);
 assert(a->mda_flags==(MAKEDEV_CHECKNAME|MAKEDEV_WAITOK) && a->mda_devsw);
 assert(!a->mda_devsw->d_write && !a->mda_devsw->d_kqfilter && !a->mda_devsw->d_mmap
        && !a->mda_devsw->d_mmap_single);
 if (make_error) return make_error;
 made++; *dev=&node; return 0;
}
static void destroy_dev(struct cdev *dev);
int sce_metadbg_load(void);
void sce_metadbg_unload(void);
