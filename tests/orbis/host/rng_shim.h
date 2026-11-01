/* Kernel I/O/lifecycle doubles; random bytes come from host arc4random_buf. */
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define D_VERSION 1
#define MAKEDEV_CHECKNAME 1
#define MAKEDEV_WAITOK 2
#define UID_ROOT 0
#define GID_WHEEL 0
#define KASSERT(c,m) assert(c)
typedef unsigned int u_int;
typedef unsigned long u_long;
typedef char *caddr_t;
struct proc { void *p_sysent; };
struct thread { struct proc *td_proc; };
struct uio { struct thread *uio_td; long uio_resid; };
struct cdev { int unused; };
struct cdevsw {
 int d_version; const char *d_name;
 int (*d_open)(struct cdev *, int, int, struct thread *);
 int (*d_read)(struct cdev *, struct uio *, int);
 int (*d_write)(struct cdev *, struct uio *, int);
 int (*d_ioctl)(struct cdev *, u_long, caddr_t, int, struct thread *);
};
struct make_dev_args { int mda_flags, mda_uid, mda_gid, mda_mode; struct cdevsw *mda_devsw; };
static int vector, other_vector;
static void *sce_exec_sysvec = &vector;
static struct proc sony = { &vector }, native, prospero = { &other_vector };
static struct thread td = { &sony }, native_td = { &native }, prospero_td = { &prospero };
static struct cdev node;
static int destroyed, fail_make, fail_priv, logs;
static size_t draws;
static void (*file_dtor)(void *);
static void *file_data;
static u_int atomic_load_acq_int(u_int *p) { return __atomic_load_n(p,__ATOMIC_ACQUIRE); }
static void atomic_add_acq_int(u_int *p,u_int n) { __atomic_fetch_add(p,n,__ATOMIC_ACQUIRE); }
static void atomic_subtract_rel_int(u_int *p,u_int n) { __atomic_fetch_sub(p,n,__ATOMIC_RELEASE); }
static int devfs_set_cdevpriv(void *data,void (*dtor)(void *)) {
 if (fail_priv) return ENOMEM;
 assert(!file_dtor);file_dtor=dtor;file_data=data;return 0;
}
static void make_dev_args_init(struct make_dev_args *args) { memset(args,0,sizeof(*args)); }
static int make_dev_s(struct make_dev_args *args,struct cdev **dev,const char *name) {
 assert(!strcmp(name,"rng") && args->mda_mode==0444 && !args->mda_uid && !args->mda_gid);
 assert(args->mda_flags==(MAKEDEV_CHECKNAME|MAKEDEV_WAITOK) && args->mda_devsw);
 if (fail_make) return EEXIST;
 *dev=&node;return 0;
}
static void destroy_dev(struct cdev *dev) { assert(dev==&node);destroyed++; }
static bool sce_unsupported(struct thread *t,const char *what,const char *fmt,...) {
 (void)t;(void)fmt;assert(!strcmp(what,"rng"));logs++;return true;
}
static void draw(void *buf,size_t n) { assert(n==64);draws++;arc4random_buf(buf,n); }
#define arc4random_buf draw
int sce_rng_load(void);
void sce_rng_unload(void);
bool sce_rng_busy(void);
