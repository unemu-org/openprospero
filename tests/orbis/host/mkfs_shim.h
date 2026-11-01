/* Host vnode shim. The filesystem structures/macros are the pinned FreeBSD
 * headers, inserted by test_mkfs.py; no second on-disk layout is maintained. */
#include <sys/types.h>
#include <sys/param.h>
#include <sys/stat.h>
#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#ifndef howmany
#define howmany(x,y) (((x)+((y)-1))/(y))
#endif
#ifndef roundup
#define roundup(x,y) (howmany(x,y)*(y))
#endif
#ifndef NBBY
#define NBBY 8
#endif
#ifndef DEV_BSIZE
#define DEV_BSIZE 512
#endif
#ifndef setbit
#define setbit(a,i) ((a)[(i)/8] |= (1U<<((i)%8)))
#endif
#ifndef isset
#define isset(a,i) ((a)[(i)/8] & (1U<<((i)%8)))
#endif
#define roundup2(x,y) (((x)+(y)-1)&~((y)-1))
#define bzero(p,n) memset(p,0,n)
#ifndef OFF_MAX
#define OFF_MAX INT64_MAX
#endif
#define UIO_WRITE 1
#define UIO_SYSSPACE 1
#define IO_NODELOCKED 2
#define NOCRED NULL
#define MNT_WAIT 1
#define M_TEMP 0
#define M_WAITOK 0
#define M_ZERO 1
#define VREG 1
#define VDIR 2
#define VV_MD 1
#ifndef FREAD
#define FREAD 1
#endif
#ifndef FWRITE
#define FWRITE 2
#endif
#define FOLLOW 1
#define LOOKUP 1
#define V_WAIT 1
#define V_PCATCH 2
#define LK_EXCLUSIVE 1
#define LK_RETRY 2
#ifndef MAXPATHLEN
#define MAXPATHLEN 1024
#endif
#define ASSERT_VOP_ELOCKED(v,s) assert((v)->locked)
struct vnode { int fd, v_type, v_vflag, locked; };
struct vattr { off_t va_size; };
struct ucred { int marker; };
struct proc { void *p_sysent; };
struct thread { struct proc *td_proc; struct ucred *td_ucred; };
struct mount { int unused; };
struct nameidata { const char *path; struct vnode *ni_vp; };
static int vector, other_vector;
static void *sce_exec_sysvec = &vector;
static struct proc sony={&vector}, native={NULL}, prospero={&other_vector};
static struct ucred creds={7};
static struct thread td={&sony,&creds}, native_td={&native,&creds}, prospero_td={&prospero,&creds};
static struct vnode backing;
static struct mount mountpoint;
static int calls, fail_at, short_at, flushes, fail_flush, fail_open, fail_start, fail_close;
static int opens, closes, holds, copied, attr_error;
static off_t io_limit;
static const time_t time_second=1700000000;
static void *kmalloc(size_t size,int type __unused,int flags) {
 void *p=flags&M_ZERO?calloc(1,size):malloc(size);assert(p);return p;
}
static void kfree(void *p,int type __unused) { free(p); }
#define malloc kmalloc
#define free kfree
static int VOP_GETATTR(struct vnode *v,struct vattr *a,struct ucred *c) {
 assert(c==&creds && v->locked);if(attr_error)return attr_error;
 struct stat st;assert(!fstat(v->fd,&st));a->va_size=st.st_size;return 0;
}
static int vn_rdwr(int rw,struct vnode *v,void *buf,int size,off_t off,int seg,
 int flags,struct ucred *c,void *nocred,ssize_t *resid,struct thread *t) {
 assert(rw==UIO_WRITE && seg==UIO_SYSSPACE && flags==IO_NODELOCKED);
 assert(v->locked && c==&creds && t==&td && nocred==NULL);
 assert(size>0 && off>=0 && off+size<=io_limit);calls++;
 if(calls==fail_at)return EIO;
 if(calls==short_at){*resid=1;return 0;}
 ssize_t n=pwrite(v->fd,buf,size,off);if(n<0)return errno;
 *resid=size-n;return 0;
}
static int VOP_FSYNC(struct vnode *v,int wait,struct thread *t) {
 assert(v->locked && wait==MNT_WAIT && t==&td);flushes++;
 return fail_flush?EIO:fsync(v->fd);
}
static int copyinstr(const void *src,void *dst,size_t len,size_t *done) {
 copied++;if(!src)return EFAULT;
 size_t n=strnlen(src,len);if(n==len)return ENAMETOOLONG;
 memcpy(dst,src,n+1);if(done)*done=n+1;return 0;
}
#define NDINIT(nd,op,fl,seg,p) ((nd)->path=(p))
#define NDFREE_PNBUF(nd) ((void)(nd))
static int vn_open(struct nameidata *nd,int *mode,int cmode,void *fp) {
 assert(*mode==FWRITE && !cmode && !fp);opens++;
 if(fail_open)return fail_open;
 assert(!strcmp(nd->path,"/jailed/image"));
 nd->ni_vp=&backing;backing.locked=1;return 0;
}
static void VOP_UNLOCK(struct vnode *v) { assert(v->locked);v->locked=0; }
static void vn_lock(struct vnode *v,int flags) {
 assert(!v->locked && flags==(LK_EXCLUSIVE|LK_RETRY));v->locked=1;
}
static int vn_start_write(struct vnode *v,struct mount **mp,int flags) {
 assert(!v->locked && flags==(V_WAIT|V_PCATCH));
 if(fail_start)return EINTR;
 *mp=&mountpoint;holds++;return 0;
}
static void vn_finished_write(struct mount *mp) { assert(mp==&mountpoint && holds==1);holds--; }
#define VOP_IS_TEXT(v) false
static int vn_close(struct vnode *v,int flags,struct ucred *c,struct thread *t) {
 assert(!v->locked && flags==FWRITE && c==&creds && t==&td);closes++;return fail_close;
}
#define D_VERSION 1
#define MAKEDEV_CHECKNAME 1
#define MAKEDEV_WAITOK 2
#define UID_ROOT 0
#define GID_WHEEL 0
#define KASSERT(c,m) assert(c)
#define IOCPARM_LEN(cmd) (((cmd)>>16)&0x1fff)
struct uio { struct thread *uio_td; long uio_resid; };
struct cdev { int unused; };
struct cdevsw {
 int d_version; const char *d_name;
 int (*d_open)(struct cdev *,int,int,struct thread *);
 int (*d_read)(struct cdev *,struct uio *,int);
 int (*d_write)(struct cdev *,struct uio *,int);
 int (*d_ioctl)(struct cdev *,u_long,caddr_t,int,struct thread *);
};
struct make_dev_args { int mda_flags,mda_uid,mda_gid,mda_mode;struct cdevsw *mda_devsw; };
static struct cdev node;
static int destroyed,fail_make,fail_priv,logs;
static char diagnostic[256];
static void (*file_dtor)(void *);
static void *file_data;
static unsigned atomic_load_acq_int(unsigned *p) { return *p; }
static void atomic_add_acq_int(unsigned *p,unsigned n) { *p+=n; }
static void atomic_subtract_rel_int(unsigned *p,unsigned n) { *p-=n; }
static int devfs_set_cdevpriv(void *data,void (*dtor)(void *)) {
 if(fail_priv)return ENOMEM;
 assert(!file_dtor);file_dtor=dtor;file_data=data;return 0;
}
static void make_dev_args_init(struct make_dev_args *a) { memset(a,0,sizeof(*a)); }
static int make_dev_s(struct make_dev_args *a,struct cdev **d,const char *name) {
 assert(!strcmp(name,"pfsctldev") && a->mda_mode==0444 && !a->mda_uid && !a->mda_gid);
 assert(a->mda_flags==(MAKEDEV_CHECKNAME|MAKEDEV_WAITOK) && a->mda_devsw);
 if(fail_make)return EEXIST;
 *d=&node;return 0;
}
static void destroy_dev(struct cdev *d) { assert(d==&node);destroyed++; }
static bool sce_unsupported(struct thread *t,const char *what,const char *fmt,...) {
 assert(t==&td && !strcmp(what,"pfsctldev"));
 va_list ap;va_start(ap,fmt);vsnprintf(diagnostic,sizeof(diagnostic),fmt,ap);va_end(ap);logs++;return true;
}
int sce_pfsctl_load(void);
void sce_pfsctl_unload(void);
bool sce_pfsctl_busy(void);
/* PINNED UFS HEADERS */
/* PRODUCTION */
