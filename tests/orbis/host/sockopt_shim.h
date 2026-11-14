/* SPDX-License-Identifier: BSD-2-Clause
 * Host services for unmodified Orbis adapters and FreeBSD sockopt handlers.
 * No host networking: socket allocation/bind/close are lifecycle doubles.
 */
#include <assert.h>
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <string.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <limits.h>
#include <sys/time.h>
#undef ENOPROTOOPT
#define ENOPROTOOPT 42
#undef ENOTSOCK
#define ENOTSOCK 38
#undef ENOTCAPABLE
#define ENOTCAPABLE 93
enum uio_seg { UIO_USERSPACE, UIO_SYSSPACE };
#define CAP_SETSOCKOPT 1
#define CAP_GETSOCKOPT 2
#define DTYPE_SOCKET 2
#define SOPT_SET 1
#define SOPT_GET 0
#undef __DECONST
#define __DECONST(t,p) ((t)(uintptr_t)(const void *)(p))
#define __predict_false(v) (v)
#define AUDIT_ARG_FD(fd) ((void)(fd))
#define CURVNET_SET(v) ((void)0)
#define CURVNET_RESTORE() ((void)0)
#define SBT_MAX INT64_MAX
#define SOLISTENING(s) (((s)->so_options & SO_ACCEPTCONN) != 0)
#define SBL_WAIT 0
#define bcopy(s,d,n) memcpy(d,s,n)
#define min(a,b) ((a)<(b)?(a):(b))
typedef unsigned int socklen_t;
typedef int cap_rights_t;
typedef int64_t sbintime_t;
struct thread { int unused; };
struct filecaps { cap_rights_t fc_rights; };
struct sockopt {
 int sopt_dir, sopt_level, sopt_name;
 void *sopt_val;
 size_t sopt_valsize;
 struct thread *sopt_td;
 cap_rights_t *sopt_rights;
};
struct domain { int dom_family; };
struct socket;
struct protosw {
 int (*pr_ctloutput)(struct socket *,struct sockopt *);
 int (*pr_setsbopt)(struct socket *,struct sockopt *);
 struct domain *pr_domain;
 int pr_protocol;
};
struct sockbuf { sbintime_t sb_timeo; int sb_hiwat,sb_lowat; };
struct socket {
 int so_options,so_linger,so_ts_clock,so_fibnum,so_type,so_error,so_rerror;
 uint32_t so_user_cookie,so_max_pacing_rate;
 sbintime_t sol_sbsnd_timeo,sol_sbrcv_timeo;
 int sol_sbsnd_hiwat,sol_sbrcv_hiwat,sol_sbsnd_lowat,sol_sbrcv_lowat;
 int sol_qlimit,sol_qlen,sol_incqlen;
 long so_splice_sent;
 struct sockbuf so_snd,so_rcv;
 struct protosw *so_proto;
 bool locked,bound;
};
struct linger { int l_onoff,l_linger; };
struct splice { int sp_fd; long sp_max; struct timeval sp_idle; };
struct file { int f_type,refs; struct socket *f_data; };
struct setsockopt_args { int s,level,name; const void *val; socklen_t valsize; };
struct getsockopt_args { int s,level,name; void *val; socklen_t *avalsize; };
struct orbis_setsockopt_args { int s,level,name; const void *val; socklen_t valsize; };
struct orbis_getsockopt_args { int s,level,name; void *val; socklen_t *avalsize; };
static struct thread td;
static struct socket sockets[2];
static struct file files[2];
static int cap_error;
static const cap_rights_t cap_setsockopt_rights=CAP_SETSOCKOPT;
static const cap_rights_t cap_getsockopt_rights=CAP_GETSOCKOPT;
static const cap_rights_t cap_recv_rights=4,cap_send_rights=8;
static const int hz=1000;
static struct { const void *p; size_t n; bool write; } regions[32];
static int nregions;
static void allow(const void *p,size_t n,bool write) {
 assert(nregions<32); regions[nregions].p=p;regions[nregions].n=n;
 regions[nregions++].write=write;
}
static bool accessible(const void *p,size_t n,bool write) {
 uintptr_t a=(uintptr_t)p;
 for(int i=0;i<nregions;i++) {
  uintptr_t b=(uintptr_t)regions[i].p;
  if(a>=b && a-b<=regions[i].n && n<=regions[i].n-(a-b) &&
     (!write || regions[i].write)) return true;
 }
 return false;
}
static void unlocked(void) {
 for(int i=0;i<2;i++) assert(!sockets[i].locked);
}
static int copyin(const void *s,void *d,size_t n) {
 unlocked();if(!accessible(s,n,false))return EFAULT;memcpy(d,s,n);return 0;
}
static int copyout(const void *s,void *d,size_t n) {
 unlocked();if(!accessible(d,n,true))return EFAULT;memcpy(d,s,n);return 0;
}
#define SOCK_LOCK(s) do { assert(!(s)->locked);(s)->locked=true; } while(0)
#define SOCK_UNLOCK(s) do { assert((s)->locked);(s)->locked=false; } while(0)
static cap_rights_t *cap_rights_init(cap_rights_t *r,int c) { *r=c;return r; }
static int getsock(struct thread *t,int fd,const cap_rights_t *r,struct file **fp) {
 assert(t==&td && (*r==CAP_SETSOCKOPT || *r==CAP_GETSOCKOPT || *r==8));
 if(fd<23 || fd>24 || !files[fd-23].refs)return EBADF;
 if(cap_error)return cap_error;
 if(files[fd-23].f_type!=DTYPE_SOCKET)return ENOTSOCK;
 *fp=&files[fd-23];(*fp)->refs++;return 0;
}
static int getsock_cap(struct thread *t,int fd,const cap_rights_t *r,
 struct file **fp,struct filecaps *caps) {
 int e=getsock(t,fd,r,fp);if(!e)caps->fc_rights=*r;return e;
}
static void fdrop(struct file *fp,struct thread *t) {
 assert(t==&td && fp->refs>=2 && !fp->f_data->locked);fp->refs--;
}
static void panic(const char *s) { (void)s;abort(); }
/* Unused native branches fail loudly if a test accidentally reaches them. */
static int unsupported(struct socket *s,struct sockopt *o) { (void)s;(void)o;assert(0);return EINVAL; }
#define accept_filt_setopt unsupported
#define accept_filt_getopt unsupported
static bool cap_rights_contains(const cap_rights_t *a,const cap_rights_t *b) { (void)a;(void)b;assert(0);return false; }
static int splice_init(void) { assert(0);return EINVAL; }
static int so_splice(struct socket *s,struct socket *t,struct splice *p) { (void)s;(void)t;(void)p;assert(0);return EINVAL; }
static int so_unsplice(struct socket *s,bool b) { (void)s;(void)b;assert(0);return EINVAL; }
static sbintime_t tvtosbt(struct timeval t) { (void)t;assert(0);return 0; }
static struct timeval sbttotv(sbintime_t t) { (void)t;assert(0);return (struct timeval){0}; }
static int SOCK_IO_RECV_LOCK(struct socket *s,int f) { (void)s;(void)f;assert(0);return EINVAL; }
static void SOCK_IO_RECV_UNLOCK(struct socket *s) { (void)s;assert(0); }
/* FreeBSD invokes TCP ctloutput after a successful SOL_SOCKET set and ignores
 * its error. Our Orbis flag must never invoke this traffic-facing operation. */
static int ctloutput_calls;
static int ctloutput(struct socket *s,struct sockopt *o) {
 (void)s;assert(o->sopt_level!=SOL_SOCKET || o->sopt_name!=0x04000000);
 ctloutput_calls++;return ENOPROTOOPT;
}
static struct domain inet={2};
static struct protosw tcp={ctloutput,unsupported,&inet,6};
