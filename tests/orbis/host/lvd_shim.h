/* Checked native md/GEOM, vnode, credential and lifecycle doubles. */
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>
#include <sys/queue.h>
#include <sys/types.h>
#define _KERNEL
#include <compat/sce/sce_lvd.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#ifndef OFF_MAX
#define OFF_MAX INT64_MAX
#endif
#define MAXPATHLEN 1024
#define DISK_IDENT_SIZE 256
#define FREAD 1
#define FWRITE 2
#define VREG 1
#define VCHR 2
#define VDIR 3
#define VV_ROOT 1
#define LOCKLEAF 1
#define FOLLOW 2
#define LOOKUP 0
#define UIO_SYSSPACE 0
#define M_TEMP 0
#define M_WAITOK 1
#define M_ZERO 2
#define PWAIT 0
#define G_VERSION 1
#define G_GEOM_WITHER 1
#define G_CF_ORPHAN 4
#define G_SLICE_CONFIG_SET 1
#define MDIOVERSION 0
#define MD_VNODE 1
#define MD_AUTOUNIT 1
#define MD_READONLY 2
#define MDIOCATTACH 0x100UL
#define MDIOCDETACH 0x101UL
#define D_VERSION 1
#define UID_ROOT 0
#define GID_WHEEL 0
#define MAKEDEV_CHECKNAME 1
#define MAKEDEV_WAITOK 2
#define EVENTHANDLER_PRI_ANY 0
#define MOD_LOAD 1
#define MOD_UNLOAD 2
#define SX_SYSINIT(n,l,s)
#define KASSERT(c,m) assert(c)
#define panic(...) abort()
#define IOCPARM_LEN(c) (((c)>>16)&0x1fff)
#define powerof2(x) (((x)&((x)-1))==0)
struct sx { int held; };
static void sx_xlock(struct sx *s) { assert(!s->held); s->held=1; }
static void sx_xunlock(struct sx *s) { assert(s->held); s->held=0; }
#define sx_slock sx_xlock
#define sx_sunlock sx_xunlock
static int topology, hz=2;
static void g_topology_lock(void) { assert(!topology); topology=1; }
static void g_topology_unlock(void) { assert(topology); topology=0; }
static void g_topology_assert(void) { assert(topology); }
struct vnode { int v_type, v_vflag, refs, locked; uint64_t size, ino; };
struct prison { struct vnode *pr_root; int refs; bool dying; };
struct ucred { struct prison *cr_prison; int cr_uid; };
struct pwd { struct vnode *pwd_rdir, *pwd_jdir, *pwd_adir; int refs; };
struct sce_proc { struct sx lock; bool title; };
struct proc { void *p_sysent; struct sce_proc sce; };
struct thread { struct proc *td_proc; struct ucred *td_ucred; };
struct vattr { uint64_t va_size, va_fsid, va_fileid; };
struct nameidata { struct vnode *ni_vp; const char *path; };
struct uio { struct thread *uio_td; };
struct cdev { int unused; };
struct cdevsw {
 int d_version; const char *d_name;
 int (*d_open)(struct cdev *,int,int,struct thread *);
 int (*d_read)(struct cdev *,struct uio *,int);
 int (*d_write)(struct cdev *,struct uio *,int);
 int (*d_ioctl)(struct cdev *,u_long,caddr_t,int,struct thread *);
};
struct make_dev_args { int mda_flags,mda_uid,mda_gid,mda_mode; struct cdevsw *mda_devsw; };
struct md_ioctl {
 unsigned md_version,md_type,md_options,md_unit,md_sectorsize;
 char *md_file, *md_label;
 int64_t md_mediasize;
};
struct g_geom;
struct devstat { uint32_t device_number; };
struct g_provider {
 LIST_ENTRY(g_provider) provider;
 struct g_geom *geom;
 int acr,acw,ace;
 unsigned unit;
 struct devstat *stat;
 char name[32];
 int64_t mediasize;
 char ident[DISK_IDENT_SIZE];
};
struct g_consumer { struct g_geom *geom; struct g_provider *provider;
 int acr,acw,ace,flags; unsigned index,nstart,nend; };
LIST_HEAD(providers,g_provider);
struct consumers { struct g_consumer *lh_first; };
struct g_geom {
 LIST_ENTRY(g_geom) geom;
 struct providers provider;
 struct consumers consumer;
 struct g_provider exported;
 struct g_consumer parent;
 char name[32];
 unsigned flags, unit;
 void *spare0;
 void (*orphan)(struct g_consumer *), (*spoiled)(struct g_consumer *);
};
struct g_class { const char *name; int version; LIST_HEAD(,g_geom) geom; };
static bool class_live;
static int class_error;
static int g_modevent(void *mod,int type,void *data) {
 struct g_class *c=data;
 assert(!mod && c->version==G_VERSION && !strcmp(c->name,"SCE_LVD"));
 if(type==MOD_LOAD) {
  assert(!class_live);
  if(class_error)return class_error;
  LIST_INIT(&c->geom);class_live=true;
 } else {
  assert(type==MOD_UNLOAD && class_live && LIST_EMPTY(&c->geom));class_live=false;
 }
 return 0;
}
static struct vnode root={VDIR,VV_ROOT,1,0,0,0}, image={VREG,0,0,0,65536,42};
static struct vnode other={VREG,0,0,0,65536,43}, ctl={VCHR,0,0,0,0,0}, disk={VCHR,0,0,0,0,0};
static struct vnode view={VREG,0,0,0,65536,42};
static struct prison prison0={&root,0,false}, prison={&root,0,false}, foreign={&root,0,false};
static struct ucred cred={&prison,0}, hostcred={&prison0,0};
static struct pwd dirs={&root,&root,&root,0};
static int vector;
static void *sce_exec_sysvec=&vector;
static struct proc process={&vector,{{0},false}};
static struct thread td={&process,&cred};
static struct thread *curthread=&td;
static struct cdev control, mdcontrol;
static struct g_geom *geoms[128];
static struct g_provider parents[128], replacements[128];
static struct g_provider *native[128];
static bool attached[128], readonly[128];
static int nextunit=7, mdrefs, attaches, detaches, logs, nodes, private_error, fail_at;
static int detach_failure, allprison_locked, read_drops, configs, busy_pauses, drain_pauses;
static unsigned transient_unit, transient_busy;
static unsigned pending_retaste, retaste_waits;
static bool vanish_on_pause, delayed_geom;
static void (*before_claim)(void);
static void (*after_md_attach)(void);
static int registry_locked(void);
static void check_cleanup_queue(void);
enum { FAIL_NONE, FAIL_MD, FAIL_SLICE, FAIL_IDENT, FAIL_CONFIG, FAIL_NODE,
 FAIL_COPYOUT, FAIL_DETACH, FAIL_DRAIN, FAIL_CTL, FAIL_MAKE, FAIL_REVOKED,
 FAIL_ORPHAN_IDENT, FAIL_SPOIL_IDENT, FAIL_MD_GONE, FAIL_MD_ENOENT,
 FAIL_ORPHAN_BEFORE_IDENT, FAIL_SPOIL_BEFORE_IDENT,
 FAIL_ORPHAN_AFTER_IDENT, FAIL_SPOIL_AFTER_IDENT };
static void unlocked(void) { assert(!topology && !registry_locked() && !image.locked && !allprison_locked); }
static struct sce_proc *sce_proc_get(struct proc *p) { return &p->sce; }
static bool jailed(struct ucred *c) { return c->cr_prison!=&prison0; }
static struct pwd *pwd_hold(struct thread *t) { assert(t==&td); dirs.refs++; return &dirs; }
static void pwd_drop(struct pwd *p) { assert(p==&dirs && p->refs); p->refs--; }
static bool prison_isalive(const struct prison *p) { return !p->dying; }
static void prison_hold(struct prison *p) { p->refs++; }
static void prison_free(struct prison *p) { assert(p->refs>0); p->refs--; }
static void vrele(struct vnode *v) { assert(v->refs>0 && !v->locked); v->refs--; }
static void vput(struct vnode *v) { assert(v->locked); v->locked=0; vrele(v); }
#define VOP_UNLOCK(v) ((v)->locked=0)
#define NDINIT(nd,op,flags,seg,p) ((nd)->path=(p))
#define NDFREE_PNBUF(nd) ((void)(nd))
static int namei(struct nameidata *nd) {
 unlocked();
 struct vnode *v=NULL;
 if (!strcmp(nd->path,"/dev/mdctl")) {
  assert(td.td_ucred==&hostcred);
  if (fail_at==FAIL_CTL) return ENOENT;
  v=&ctl;
 } else if (!strncmp(nd->path,"/dev/lvd",8)) {
  unsigned unit=(unsigned)strtoul(nd->path+8,NULL,10);
  if (fail_at==FAIL_NODE || unit>=128 || !geoms[unit] ||
      !geoms[unit]->provider.lh_first || geoms[unit]->flags) return ENOENT;
  v=&disk;
 } else if (!strcmp(nd->path,"/image") || !strcmp(nd->path,"/alias")) v=&image;
 else if (!strcmp(nd->path,"/view")) v=&view;
 else if (!strcmp(nd->path,"/other")) v=&other;
 else return ENOENT;
 assert(!v->locked);v->refs++;v->locked=1;nd->ni_vp=v;return 0;
}
static int getattr(struct vnode *v, struct vattr *va, struct ucred *c) {
 assert(v->locked && c==td.td_ucred); *va=(struct vattr){v->size,9,v->ino}; return 0;
}
#define VOP_GETATTR getattr
static int getlow(struct vnode *v,struct vnode **lower,int flags) {
 assert(!v->locked && flags==FREAD);
 *lower=v==&view?&image:v;(*lower)->refs++;
 if(before_claim)before_claim();
 return 0;
}
#define VOP_GETLOWVNODE getlow
static void *allocate(size_t n,int type,int flags) { (void)type;(void)flags;return calloc(1,n); }
#define malloc(n,t,f) allocate(n,t,f)
static void release(void *p,int type) { (void)type;free(p); }
#define free(p,t) release(p,t)
#define bzero(p,n) memset(p,0,n)
static int copyin(const void *p,void *d,size_t n) {
 unlocked();if ((uintptr_t)p<4096) return EFAULT;memcpy(d,p,n);return 0;
}
static int copyinstr(const void *p,void *d,size_t n,void *done) {
 (void)done;unlocked();if ((uintptr_t)p<4096) return EFAULT;
 size_t len=strnlen(p,n);if(len==n)return ENAMETOOLONG;memcpy(d,p,len+1);return 0;
}
static int copyout(const void *p,void *d,size_t n) {
 unlocked();if(fail_at==FAIL_COPYOUT || (uintptr_t)d<4096)return EFAULT;memcpy(d,p,n);return 0;
}
static int md_ioctl(struct cdev *dev,u_long cmd,caddr_t data,int flags,struct thread *t) {
 unlocked();assert(dev==&mdcontrol && mdrefs==1 && t==&td && flags==(FREAD|FWRITE));
 struct md_ioctl *m=(void *)data;assert(m->md_version==MDIOVERSION && !m->md_label);
 if(cmd==MDIOCATTACH) {
  attaches++;assert(m->md_file==(char *)(m+1) && m->md_type==MD_VNODE);
  assert(m->md_options==MD_AUTOUNIT || m->md_options==(MD_AUTOUNIT|MD_READONLY));
  assert(m->md_mediasize>0 && m->md_sectorsize>=512 && td.td_ucred==&cred);
  if(fail_at==FAIL_MD)return EIO;
  m->md_unit=(unsigned)nextunit++;attached[m->md_unit]=true;
  readonly[m->md_unit]=(m->md_options&MD_READONLY)!=0;
  parents[m->md_unit].stat=NULL;
  parents[m->md_unit].mediasize=m->md_mediasize;
  snprintf(parents[m->md_unit].name,sizeof(parents[m->md_unit].name),"md%u",m->md_unit);
  snprintf(parents[m->md_unit].ident,sizeof(parents[m->md_unit].ident),"MD-DEV9-INO%d",fail_at==FAIL_IDENT?43:42);
  parents[m->md_unit].unit=m->md_unit;native[m->md_unit]=&parents[m->md_unit];
  if(after_md_attach)after_md_attach();
  return 0;
 }
 assert(cmd==MDIOCDETACH && !m->md_options && !m->md_file && !m->md_mediasize);
 check_cleanup_queue();
 detaches++;assert(attached[m->md_unit] && !geoms[m->md_unit]);
 assert(native[m->md_unit]==&parents[m->md_unit]); /* Never detach a reused unit. */
 if(fail_at==FAIL_MD_ENOENT)return ENOENT;
 if(fail_at==FAIL_MD_GONE) { attached[m->md_unit]=false;native[m->md_unit]=NULL;return ENOENT; }
 if(fail_at==FAIL_DETACH || detach_failure)return EBUSY;
 attached[m->md_unit]=false;native[m->md_unit]=NULL;return 0;
}
static struct cdevsw md_switch={.d_ioctl=md_ioctl};
static struct cdevsw *devvn_refthread(struct vnode *v,struct cdev **d,int *ref) {
 unlocked();assert(v==&ctl && v->refs==1);
 if(fail_at==FAIL_REVOKED)return NULL;
 mdrefs++;*d=&mdcontrol;*ref=1;return &md_switch;
}
static void dev_relthread(struct cdev *d,int ref) { assert(d==&mdcontrol && ref==1 && mdrefs==1);mdrefs--; }
static struct g_provider *g_provider_by_name(const char *name) {
 assert(topology);unsigned u=(unsigned)strtoul(name+2,NULL,10);
 return native[u];
}
/* Identity probes hold the provider through synchronous I/O. */
static struct g_geom *g_new_geomf(struct g_class *c,const char *fmt,unsigned u) {
 assert(topology);struct g_geom *g=allocate(sizeof(*g),0,0);
 snprintf(g->name,sizeof(g->name),fmt,u);LIST_INSERT_HEAD(&c->geom,g,geom);return g;
}
static struct g_consumer *g_new_consumer(struct g_geom *g) {
 assert(topology);g->parent.geom=g;g->consumer.lh_first=&g->parent;return &g->parent;
}
static int g_attach(struct g_consumer *cp,struct g_provider *pp) {
 assert(topology && !cp->provider);cp->provider=pp;return 0;
}
static void g_detach(struct g_consumer *cp) { assert(topology);cp->provider=NULL; }
static void g_destroy_consumer(struct g_consumer *cp) {
 assert(topology && !cp->provider);cp->geom->consumer.lh_first=NULL;
}
static void g_destroy_geom(struct g_geom *g) {
 assert(topology && !g->consumer.lh_first);LIST_REMOVE(g,geom);release(g,0);
}
static struct g_geom *g_slice_new(struct g_class *c,unsigned n,struct g_provider *p,
 struct g_consumer **cp,void *extra,int size,void *start) {
 assert(class_live && topology && n==1 && !extra && !size && !start);
 if(fail_at==FAIL_SLICE)return NULL;
 unsigned u=p->unit;
 struct g_geom *g=allocate(sizeof(*g),0,0);g->unit=u;
 snprintf(g->name,sizeof(g->name),"md%u",u);g->parent.geom=g;g->parent.acr=1;g->parent.provider=p;
 g->consumer.lh_first=&g->parent;*cp=&g->parent;geoms[u]=g;
 LIST_INSERT_HEAD(&c->geom,g,geom);return g;
}
static void g_slice_orphan(struct g_consumer *cp) {
 assert(topology);cp->geom->flags|=G_GEOM_WITHER;
}
static void g_slice_spoiled(struct g_consumer *cp) {
 assert(topology);cp->flags|=G_CF_ORPHAN;g_slice_orphan(cp);
}
static int g_io_getattr(const char *name,struct g_consumer *cp,int *len,void *out) {
 unlocked();assert(!strcmp(name,"GEOM::ident") && *len==256);
 if(!strncmp(cp->geom->name,"lvdcheck",8)) {
  assert(cp->acr==1);
  memcpy(out,cp->provider->ident,(size_t)*len);return 0;
 }
 assert(cp->acr==1);
 if(fail_at==FAIL_ORPHAN_BEFORE_IDENT || fail_at==FAIL_SPOIL_BEFORE_IDENT) {
  g_topology_lock();
  if(fail_at==FAIL_ORPHAN_BEFORE_IDENT)cp->geom->orphan(cp);else cp->geom->spoiled(cp);
  assert(cp->acr==1 && cp->index==1);
  g_topology_unlock();
 }
 cp->nstart++;
 if(fail_at==FAIL_ORPHAN_IDENT || fail_at==FAIL_SPOIL_IDENT) {
  g_topology_lock();
  if(fail_at==FAIL_ORPHAN_IDENT)cp->geom->orphan(cp);else cp->geom->spoiled(cp);
  assert(cp->acr==1 && cp->index==1); /* In-flight getattr pins the geom. */
  g_topology_unlock();
 }
 cp->nend++;
 if(fail_at==FAIL_ORPHAN_AFTER_IDENT || fail_at==FAIL_SPOIL_AFTER_IDENT) {
  g_topology_lock();
  if(fail_at==FAIL_ORPHAN_AFTER_IDENT)cp->geom->orphan(cp);else cp->geom->spoiled(cp);
  assert(cp->acr==1 && cp->index==1);
  g_topology_unlock();
 }
 snprintf(out,(size_t)*len,"MD-DEV9-INO%d",fail_at==FAIL_IDENT?43:42);return 0;
}
static int g_slice_config(struct g_geom *g,unsigned idx,int how,off_t off,off_t len,
 unsigned bs,const char *fmt,unsigned unit) {
 assert(topology && idx==0 && how==1 && off==0 && len>0 && bs>=512 &&
  !strcmp(fmt,"lvd%u") && unit==g->unit);
 configs++;assert(!(g->flags&G_GEOM_WITHER));
 if(fail_at==FAIL_CONFIG)return EIO;
 g->exported.geom=g;LIST_INSERT_HEAD(&g->provider,&g->exported,provider);return 0;
}
static int g_access(struct g_consumer *cp,int r,int w,int e) {
 assert(topology && !w && !e);
 if(!strncmp(cp->geom->name,"lvdcheck",8)) {
  assert((r==1 && !cp->acr) || (r==-1 && cp->acr==1));cp->acr+=r;return 0;
 }
 assert(r==-1 && cp->acr>=1);cp->acr--;read_drops++;return 0;
}
static int g_slice_destroy_geom(void *req,struct g_class *c,struct g_geom *g) {
 (void)c;assert(topology && !req && !g->parent.acr && !g->exported.acr &&
  !g->exported.acw && !g->exported.ace);g->flags=G_GEOM_WITHER;return 0;
}
static void g_waitidle(struct thread *t) {
 unlocked();assert(t==&td);
 if(pending_retaste) {
  retaste_waits++;
  if(--pending_retaste==0)geoms[transient_unit]->exported.acr=0;
 }
 for(unsigned i=0;i<128;i++) if(geoms[i] && geoms[i]->flags && !geoms[i]->parent.acr &&
  !geoms[i]->parent.acw && !geoms[i]->parent.ace &&
  !geoms[i]->exported.acr && !geoms[i]->exported.acw && !geoms[i]->exported.ace &&
  geoms[i]->parent.nstart==geoms[i]->parent.nend && fail_at!=FAIL_DRAIN) {
  struct g_geom *g=geoms[i];
  if(delayed_geom && g->consumer.lh_first) {
   g->consumer.lh_first=NULL;continue;
  }
  LIST_REMOVE(g,geom);release(g,0);geoms[i]=NULL;
 }
}
static void test_pause(const char *w,int ticks) {
 unlocked();assert((!strcmp(w,"lvddrain") || !strcmp(w,"lvdnode") || !strcmp(w,"lvdbusy")) && ticks==1);
 if(!strcmp(w,"lvddrain"))drain_pauses++;
 if(!strcmp(w,"lvdbusy")) {
  busy_pauses++;
  if(vanish_on_pause) {
   struct g_geom *g=geoms[transient_unit];
   g_topology_lock();g->spoiled(&g->parent);g_topology_unlock();
   g->exported.acr=0;vanish_on_pause=false;
  }
  if(transient_busy && --transient_busy==0)geoms[transient_unit]->exported.acr=0;
 }
}
#define pause test_pause
static unsigned atomic_load_acq_int(unsigned *p) { return *p; }
static void atomic_add_acq_int(unsigned *p,unsigned n) { *p+=n; }
static void atomic_subtract_rel_int(unsigned *p,unsigned n) { assert(*p>=n);*p-=n; }
static void (*destructor)(void *);
static int devfs_set_cdevpriv(void *p,void (*d)(void *)) {
 assert(p==&control);if(private_error)return private_error;destructor=d;return 0;
}
static void make_dev_args_init(struct make_dev_args *a) { memset(a,0,sizeof(*a)); }
static int make_dev_s(struct make_dev_args *a,struct cdev **d,const char *name) {
 assert(!strcmp(name,"lvdctl") && a->mda_mode==0600 && !a->mda_uid && !a->mda_gid);
 if(fail_at==FAIL_MAKE)return EEXIST;
 *d=&control;nodes++;return 0;
}
static void destroy_dev(struct cdev *d) { assert(d==&control && nodes==1);nodes--; }
static bool sce_unsupported(struct thread *t,const char *what,const char *fmt,...) {
 (void)fmt;assert(t==&td && !strcmp(what,"lvdctl"));logs++;return true;
}
static int kern_ioctl(struct thread *,int,u_long,caddr_t);
typedef void *eventhandler_tag;
static void (*root_handler)(void *);
static void *event_register(void (*cb)(void *)) { root_handler=cb;return &root_handler; }
#define EVENTHANDLER_REGISTER(event,cb,arg,pri) event_register(cb)
#define EVENTHANDLER_DEREGISTER(event,tag) do { assert((tag)==&root_handler);root_handler=NULL; } while(0)

/* Jail removal never performs native cleanup under allprison_lock. Timeout
 * execution is explicit so tests can model asynchronous process exit. */
#define PR_METHOD_REMOVE 5
#define PR_MAXMETHOD 6
typedef int (*osd_method_t)(void *,void *);
static osd_method_t remove_method;
static int osd_jail_register(void (*drop)(void *),const osd_method_t *methods) {
 assert(!drop && !remove_method);remove_method=methods[PR_METHOD_REMOVE];return 1;
}
static void osd_jail_deregister(int slot) { assert(slot==1);remove_method=NULL; }
struct taskqueue { bool created,started; };
static struct taskqueue queue;
static struct taskqueue *running_queue;
static void taskqueue_thread_enqueue(void *context) { (void)context; }
static struct taskqueue *taskqueue_create(const char *name,int flags,
 void (*enqueue)(void *),void *context) {
 assert(!strcmp(name,"sce_lvd") && flags==M_WAITOK && enqueue==taskqueue_thread_enqueue && context);
 assert(!queue.created);queue.created=true;return &queue;
}
static int taskqueue_start_threads(struct taskqueue **q,int count,int pri,const char *name) {
 assert(*q==&queue && queue.created && count==1 && pri==PWAIT && !strcmp(name,"sce lvd"));
 queue.started=true;return 0;
}
static void taskqueue_free(struct taskqueue *q) {
 assert(q==&queue && q->created);q->created=q->started=false;
}
struct timeout_task { void (*func)(void *,int);void *context;bool queued,running,cancelled,drained; };
static void timeout_init(struct taskqueue *q,struct timeout_task *task,int pri,
 void (*func)(void *,int),void *context) {
 assert(q==&queue && q->started && !pri);*task=(struct timeout_task){.func=func,.context=context};
}
#define TIMEOUT_TASK_INIT timeout_init
static int taskqueue_enqueue_timeout(struct taskqueue *q,struct timeout_task *task,int ticks) {
 assert(q==&queue && q->started && (ticks==0 || ticks==hz));task->queued=true;return 0;
}
static int taskqueue_cancel_timeout(struct taskqueue *q,struct timeout_task *task,unsigned *pending) {
 assert(q==&queue && !pending);task->queued=false;task->cancelled=true;return 0;
}
static void taskqueue_drain_timeout(struct taskqueue *q,struct timeout_task *task) {
 unlocked();assert(q==&queue && task->cancelled && !task->queued && !task->running);task->drained=true;
}
static void run_timeout(struct timeout_task *task) {
 assert(task->queued && !task->running && !allprison_locked && queue.started);
 task->queued=false;task->running=true;running_queue=&queue;
 struct ucred *saved=td.td_ucred;td.td_ucred=&hostcred;
 task->func(task->context,1);
 td.td_ucred=saved;task->running=false;running_queue=NULL;
}
static void check_cleanup_queue(void) {
 if(td.td_ucred==&hostcred && running_queue)assert(running_queue==&queue && queue.started);
}
