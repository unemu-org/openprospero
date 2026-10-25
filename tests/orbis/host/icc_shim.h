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
struct proc { void *p_sysent; int p_pid; const char *p_comm; };
struct thread { struct proc *td_proc; };
struct uio { struct thread *uio_td; long uio_resid; long uio_offset; unsigned char *buffer; };
struct mtx { pthread_mutex_t m; };
struct cdev { int si_drv0; };
struct cdevsw {
 int d_version; const char *d_name;
 int (*d_open)(struct cdev *, int, int, struct thread *);
 int (*d_read)(struct cdev *, struct uio *, int);
 int (*d_write)(struct cdev *, struct uio *, int);
 int (*d_ioctl)(struct cdev *, u_long, caddr_t, int, struct thread *);
 int (*d_mmap_single)(struct cdev *, vm_ooffset_t *, vm_size_t, vm_object_t *, int);
};
struct make_dev_args { int mda_unit, mda_flags, mda_uid, mda_gid, mda_mode; struct cdevsw *mda_devsw; };
struct handle { void *data; void (*dtor)(void *); };
static int vector, other_vector;
static void *sce_exec_sysvec = &vector;
static struct proc sony = { &vector, 1, "icc" }, native, prospero = { &other_vector, 2, "native" };
static struct thread td = { &sony }, native_td = { &native }, prospero_td = { &prospero };
static _Thread_local struct thread *curthread;
static _Thread_local struct handle *current_file;
static struct cdev nodes[5];
static int mutexes, destroyed, fail_make, fail_priv, logs;
static int ticks = 1;
static u_int hz = 1000;
static char last_log[300];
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
static void mtx_lock(struct mtx *m) { assert(!pthread_mutex_lock(&m->m)); }
static void mtx_unlock(struct mtx *m) { assert(!pthread_mutex_unlock(&m->m)); }
static void mtx_destroy(struct mtx *m) { assert(!pthread_mutex_destroy(&m->m));mutexes--; }
static u_int atomic_load_acq_int(u_int *p) { return __atomic_load_n(p,__ATOMIC_ACQUIRE); }
static void atomic_add_acq_int(u_int *p,u_int n) { __atomic_fetch_add(p,n,__ATOMIC_ACQUIRE); }
static void atomic_subtract_rel_int(u_int *p,u_int n) { __atomic_fetch_sub(p,n,__ATOMIC_RELEASE); }
static int devfs_set_cdevpriv(void *data,void (*dtor)(void *)) {
 assert(current_file && !current_file->data);
 if (fail_priv) return ENOMEM;
 current_file->data=data;current_file->dtor=dtor;return 0;
}
static void make_dev_args_init(struct make_dev_args *args) { memset(args,0,sizeof(*args)); }
static int make_dev_s(struct make_dev_args *args,struct cdev **dev,const char *fmt,const char *name) {
 static const char *const names[]={"icc_power","icc_configuration","icc_device_power","icc_indicator","iccnvs4"};
 assert(args->mda_unit>=0 && args->mda_unit<5 && !strcmp(fmt,"%s") && !strcmp(name,names[args->mda_unit]));
 assert(args->mda_mode==0600 && !args->mda_uid && !args->mda_gid);
 assert(args->mda_flags==(MAKEDEV_CHECKNAME|MAKEDEV_WAITOK) && args->mda_devsw);
 if (fail_make==args->mda_unit+1) return EEXIST;
 *dev=&nodes[args->mda_unit];(*dev)->si_drv0=args->mda_unit;return 0;
}
static void destroy_dev(struct cdev *dev) { assert(dev>=nodes && dev<nodes+5);destroyed++; }
int sce_icc_load(void);
void sce_icc_unload(void);
bool sce_icc_busy(void);

static int uiomove(void *src, int n, struct uio *uio) {
 if (n > uio->uio_resid) n = (int)uio->uio_resid;
 memcpy(uio->buffer,src,n);uio->buffer+=n;uio->uio_resid-=n;uio->uio_offset+=n;return 0;
}
