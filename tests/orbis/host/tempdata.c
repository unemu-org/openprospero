/* BSD-2-Clause: execute the production open adapter at native VFS boundaries. */
#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/queue.h>
#ifndef FREAD
#define FREAD 1
#define FWRITE 2
#endif
#define FMASK (FREAD | FWRITE)
#define VV_ROOT 1
#define VCHR 1
#define VREG 2
#define LOOKUP 0
#define FOLLOW 1
#define LOCKLEAF 2
#define UIO_SYSSPACE 0
#define KASSERT(x, msg) assert(x)
#ifndef __unused
#define __unused __attribute__((unused))
#endif
typedef unsigned int u_int;
typedef void *module_t;
#define MOD_LOAD 1
#define MOD_UNLOAD 2
#define M_TEMP 0
#define M_WAITOK 0
#define M_ZERO 0
#define malloc(n, pool, flags) calloc(1,n)
static void host_free(void *);
#define free(p, pool) host_free(p)
#define LK_EXCLUSIVE 1
#define LK_RETRY 2
struct g_provider;
struct g_consumer;
struct g_geom;
typedef int g_access_t(struct g_provider *, int, int, int);
struct g_class {
    const char *name; int version;
    void (*orphan)(struct g_consumer *);
    void (*init)(struct g_class *), (*fini)(struct g_class *);
    LIST_HEAD(,g_geom) geom;
    bool registered;
};
struct g_geom {
    struct g_class *class;
    LIST_ENTRY(g_geom) geom;
    LIST_HEAD(,g_consumer) consumer;
    LIST_HEAD(,g_provider) provider;
    unsigned flags;
    g_access_t *access;
    void (*orphan)(struct g_consumer *);
};
struct g_provider {
    const char *name; struct g_geom *geom; unsigned flags;
    int error, acr, acw, ace;
    LIST_ENTRY(g_provider) provider;
};
struct g_consumer {
    struct g_geom *geom; struct g_provider *provider; void *private;
    int acr, acw, ace, nstart, nend;
    LIST_ENTRY(g_consumer) consumer;
};
#define G_VERSION 1
#define G_GEOM_IN_ACCESS 4
#define G_GEOM_ACCESS_WAIT 8
#define G_GEOM_WITHER 1
#define G_PF_ORPHAN 4
#define G_PF_WITHER 2
static pthread_mutex_t topology=PTHREAD_MUTEX_INITIALIZER;
static pthread_key_t topology_key, current_key, released_key;
static void __attribute__((constructor)) host_keys(void)
{ assert(!pthread_key_create(&topology_key,NULL));assert(!pthread_key_create(&current_key,NULL));assert(!pthread_key_create(&released_key,NULL)); }
#define topology_locked ((uintptr_t)pthread_getspecific(topology_key))
static void g_topology_assert(void) { assert(topology_locked); }
static void g_topology_assert_not(void) { assert(!topology_locked); }
static void g_topology_lock(void) { assert(!topology_locked);assert(!pthread_mutex_lock(&topology));assert(!pthread_setspecific(topology_key,(void *)1)); }
static void g_topology_unlock(void) { g_topology_assert();assert(!pthread_setspecific(topology_key,NULL));assert(!pthread_mutex_unlock(&topology)); }
static int slept;
static void (*during_sleep)(void);
static void g_topology_sleep(struct g_geom *gp,int flags)
{
    g_topology_assert();assert(!flags && (gp->flags&G_GEOM_ACCESS_WAIT));
    g_topology_unlock();if(during_sleep)during_sleep();g_topology_lock();
    gp->flags=0;slept++;
}
static struct g_class disk_class={.name="DISK"}, label_class={.name="LABEL"};
static int disk_access(struct g_provider *pp,int r,int w,int e)
{ (void)pp;(void)r;(void)w;(void)e;g_topology_assert();return 0; }
static struct g_geom disk_geom={.class=&disk_class,.access=disk_access};
static struct g_geom label_geom={.class=&label_class};
static struct g_provider backing={.name="vtbd8",.geom=&disk_geom};
static struct g_provider label={.name="label/da0x8",.geom=&label_geom};
static struct g_consumer upstream={.provider=&backing,.geom=&label_geom};
static int attach_error, pins;
static struct g_class *pending_class;
static int unload_error;
static bool cold, try_acquire_on_unload;
static void check_unload_admission(void);
static void register_class(struct g_class *c)
{
    g_topology_assert();assert(!c->registered);LIST_INIT(&c->geom);
    c->registered=true;if(c->init)c->init(c);
}
static int g_modevent(module_t mod,int type,void *data)
{
    (void)mod;struct g_class *c=data;g_topology_assert_not();
    assert(c->version==G_VERSION);
    if(type==MOD_LOAD && cold){assert(!pending_class);pending_class=c;return 0;}
    if(type==MOD_UNLOAD && try_acquire_on_unload)check_unload_admission();
    g_topology_lock();
    if(type==MOD_LOAD){register_class(c);}
    else {
        assert(type==MOD_UNLOAD && c->registered);
        if(unload_error){g_topology_unlock();return unload_error;}
        /* Native unload refuses a nonempty class with no destroy method. */
        if(!LIST_EMPTY(&c->geom)){g_topology_unlock();return EOPNOTSUPP;}
        if(c->fini)c->fini(c);c->registered=false;
    }
    g_topology_unlock();return 0;
}
static void valid_geom(struct g_geom *g)
{
    struct g_geom *p;g_topology_assert();assert(g->class->registered);
    LIST_FOREACH(p,&g->class->geom,geom)if(p==g)return;
    assert(!"G_VALID_GEOM");
}
static void valid_consumer(struct g_consumer *c)
{
    struct g_consumer *p;valid_geom(c->geom);
    LIST_FOREACH(p,&c->geom->consumer,consumer)if(p==c)return;
    assert(!"G_VALID_CONSUMER");
}
static struct g_geom *g_new_geomf(struct g_class *c,const char *name)
{
    (void)name;g_topology_assert();assert(c->registered); /* G_VALID_CLASS */
    struct g_geom *g=calloc(1,sizeof(*g));g->class=c;g->orphan=c->orphan;
    LIST_INSERT_HEAD(&c->geom,g,geom);return g;
}
static struct g_consumer *g_new_consumer(struct g_geom *g)
{
    valid_geom(g);assert(!(g->flags&G_GEOM_WITHER) && g->orphan);
    struct g_consumer *c=calloc(1,sizeof(*c));c->geom=g;LIST_INSERT_HEAD(&g->consumer,c,consumer);return c;
}
static int g_attach(struct g_consumer *c,struct g_provider *p)
{
    valid_consumer(c);assert(!c->provider && p==&backing);
    assert(p->geom==&disk_geom && LIST_FIRST(&disk_geom.provider)==p); /* G_VALID_PROVIDER */
    if(attach_error)return attach_error;
    if(p->flags&(G_PF_ORPHAN|G_PF_WITHER))return ENXIO;
    c->provider=p;pins++;return 0;
}
static void g_detach(struct g_consumer *c)
{
    valid_consumer(c);assert(c->provider && pins && !c->acr && !c->acw && !c->ace && c->nstart==c->nend);
    pins--;c->provider=NULL;
}
static void g_destroy_consumer(struct g_consumer *c)
{ valid_consumer(c);assert(!c->provider && !c->acr && !c->acw && !c->ace);assert(!pthread_setspecific(released_key,c->private));LIST_REMOVE(c,consumer);(free)(c); }
static void g_destroy_geom(struct g_geom *g)
{ valid_geom(g);assert(LIST_EMPTY(&g->consumer) && LIST_EMPTY(&g->provider));LIST_REMOVE(g,geom);(free)(g); }
/* Native access requests propagate to the same disk even through a distinct
 * cdev/provider. These helpers never call an adapter reservation function. */
static int native_access(int r,int w,int e)
{
    g_topology_lock();
    int error=backing.error ? backing.error : backing.geom->access(&backing,r,w,e);
    if(!error){backing.acr+=r;backing.acw+=w;backing.ace+=e;}
    g_topology_unlock();return error;
}
struct prison { int refs; struct vnode *pr_root; };
struct ucred { struct prison *cr_prison; int cr_uid; };
struct cdev_priv { unsigned cdp_fdpriv_dtrc; };
struct cdev { const char *name; uintptr_t si_mountpt; int refs; struct cdev_priv *priv; };
#define cdev2priv(d) ((d)->priv)
struct mtx { pthread_mutex_t lock; };
static struct mtx cdevpriv_mtx={PTHREAD_MUTEX_INITIALIZER};
static pthread_cond_t devfs_cv=PTHREAD_COND_INITIALIZER;
static atomic_int drain_waiting, unload_done;
static void mtx_lock(struct mtx *m) { assert(!pthread_mutex_lock(&m->lock)); }
static void mtx_unlock(struct mtx *m) { assert(!pthread_mutex_unlock(&m->lock)); }
static int msleep(void *ident,struct mtx *m,int priority,const char *name,int timeout)
{
    (void)ident;assert(m==&cdevpriv_mtx && !priority && !timeout && !strcmp(name,"scetmpdr"));
    g_topology_assert_not();atomic_store(&drain_waiting,1);
    assert(!pthread_cond_wait(&devfs_cv,&m->lock));return 0;
}
static void dev_ref(struct cdev *d) { g_topology_assert();d->refs++; }
static void dev_rel(struct cdev *d) { g_topology_assert_not();assert(d->refs>0);d->refs--; }
void sce_tempdata_devfs_drain(struct cdev *);
struct vnode { int v_type, v_vflag; struct cdev *v_rdev; int refs, locked; };
struct pwd { struct vnode *pwd_rdir, *pwd_jdir, *pwd_adir; };
struct sx { int locked; };
struct sce_proc { bool title; struct sx lock; };
struct proc { void *p_sysent; };
struct thread { struct ucred *td_ucred; struct proc *td_proc; long td_retval[2]; struct file *td_fpop; };
struct open_args { const char *path; int flags, mode; };
struct nameidata { const char *path; struct vnode *ni_vp; };
struct file { int f_flag, refs; void *f_ops, *f_data; struct vnode *f_vnode; struct ucred *cred;
    void (*dtor)(void *); void *priv; };
static int badfileops, devfsops, sysvec, othervec;
static void *sce_exec_sysvec = &sysvec;
static struct cdev_priv dev_private, replacement_private;
static struct cdev dev = {.name="label/da0x8",.priv=&dev_private};
static struct cdev replacement = {.name="label/da0x8",.priv=&replacement_private};
static struct cdev raw = {.name="vtbd8"};
static struct vnode root = {.v_vflag=VV_ROOT};
static struct vnode disk = {.v_type=VCHR,.v_rdev=&dev};
static struct vnode foreign = {.v_type=VCHR,.v_rdev=&dev};
static struct prison prison0, jail = {.refs=1,.pr_root=&root};
static struct ucred cred = {&jail,0}, borrowed;
static struct proc proc = {&sysvec};
static struct thread td = {.td_ucred=&cred,.td_proc=&proc};
static struct thread *current_thread(void)
{ struct thread *t=pthread_getspecific(current_key);return t?t:&td; }
#define curthread current_thread()
static struct g_provider *g_dev_getprovider(struct cdev *d) { g_topology_assert();assert(d==&dev || d==&replacement || d==&raw);return d==&raw?&backing:&label; }
static struct pwd pwd = {&root,&root,&root};
static struct sce_proc sp;
static struct file file;
static struct vnode *target = &disk;
static int capability, native_calls, lookups, opens, installs, closes, holds;
static int lookup_error, alloc_error, open_error, install_error, private_error, race;
static int (*during_open)(void);
static int device_threads, destroyed, destroy_pending, destroy_after_open, ref_error;
static void native_dtor_returned(void);
static void native_dtor_done(void);
/* Model devfs_destroy_cdevpriv: the completion decrement and wakeup are
 * in kernel-owned code, strictly after returning from the module callback. */
static void devfs_run_dtor(struct file *fp)
{
    struct cdev_priv *cdp=cdev2priv((struct cdev *)fp->f_data);
    mtx_lock(&cdevpriv_mtx);
    void (*dtor)(void *)=fp->dtor;assert(dtor);fp->dtor=NULL;
    cdp->cdp_fdpriv_dtrc++;mtx_unlock(&cdevpriv_mtx);
    dtor(fp->priv);
    native_dtor_returned();
    mtx_lock(&cdevpriv_mtx);assert(cdp->cdp_fdpriv_dtrc);
    cdp->cdp_fdpriv_dtrc--;
    assert(!pthread_cond_broadcast(&devfs_cv));mtx_unlock(&cdevpriv_mtx);
    native_dtor_done();
}
static void *devvn_refthread(struct vnode *v,struct cdev **d,int *ref)
{ assert(v->locked);if(ref_error || destroyed || !v->v_rdev)return NULL;device_threads++;*ref=1;*d=v->v_rdev;return &devfsops; }
static void dev_relthread(struct cdev *d,int ref)
{
    assert(d==&dev && ref==1 && device_threads>0);device_threads--;
    if(!device_threads && destroy_pending){
        destroyed=1;
        if(file.dtor)devfs_run_dtor(&file);
    }
}

static char userpath[64];
static int copyinstr(const char *s, char *d, size_t n, size_t *done)
{
    assert(!done);
    if ((uintptr_t)s <= 1) return EFAULT;
    if (strlen(s) >= n) return ENAMETOOLONG;
    strcpy(d,s);
    if (race) strcpy(userpath,"/dev/da0x9.crypt");
    return 0;
}
static int sys_open(struct thread *t, struct open_args *a)
{
    assert(t==&td && t->td_ucred==&cred);
    native_calls++;
    return (uintptr_t)a->path <= 1 ? EFAULT : ENOSYS;
}
#define jailed(c) ((c)->cr_prison != &prison0)
#define IN_CAPABILITY_MODE(t) (capability)
static struct sce_proc *sce_proc_get(struct proc *p) { assert(p==&proc); return &sp; }
static void sx_slock(struct sx *s) { assert(!s->locked); s->locked=1; }
static void sx_sunlock(struct sx *s) { assert(s->locked); s->locked=0; }
static struct pwd *pwd_hold(struct thread *t) { assert(t==&td); holds++; return &pwd; }
static void pwd_drop(struct pwd *p) { assert(p==&pwd && holds==1); holds--; }
#define NDINIT(nd,op,flags,seg,p) do { \
    assert((op)==LOOKUP && (flags)==(FOLLOW|LOCKLEAF) && (seg)==UIO_SYSSPACE); \
    (nd)->path=(p); \
} while (0)
static int namei(struct nameidata *nd)
{
    assert(td.td_ucred==&cred && !strcmp(nd->path,"/dev/da0x8.crypt"));
    lookups++;
    if (lookup_error) return lookup_error;
    nd->ni_vp=target;
    assert(!target->refs && !target->locked);
    target->refs=target->locked=1;
    if (race) target=&foreign; /* Replace the alias after the lookup. */
    return 0;
}
#define NDFREE_PNBUF(nd) ((void)(nd))
static const char *devtoname(struct cdev *d) { return d->name; }
static void vrele(struct vnode *v) { assert(v->refs==1 && !v->locked);v->refs=0; }
static void vn_lock(struct vnode *v,int flags) { assert(v->refs && !v->locked && flags==(LK_EXCLUSIVE|LK_RETRY));v->locked=1; }
static void vput(struct vnode *v) { assert(v->refs==1 && v->locked); v->refs=v->locked=0; }
static int falloc_noinstall(struct thread *t, struct file **fp)
{
    assert(t==&td && t->td_ucred==&cred && !file.refs);
    if (alloc_error) return alloc_error;
    file=(struct file){.refs=1,.f_ops=&badfileops,.cred=&cred}; *fp=&file;
    return 0;
}
static void prison_hold(struct prison *p) { p->refs++; }
static void prison_free(struct prison *p) { assert(p->refs>0); p->refs--; }
static struct ucred *crdup(struct ucred *c)
{
    assert(c==&cred); borrowed=*c; prison_hold(c->cr_prison); return &borrowed;
}
static void crfree(struct ucred *c) { assert(c==&borrowed); prison_free(c->cr_prison); }
static int vn_open_vnode(struct vnode *v, int flags, struct ucred *access,
    struct thread *t, struct file *fp)
{
    assert(v==&disk && v->locked && v->refs==1 && t==&td);
    assert(t->td_ucred==&borrowed && borrowed.cr_prison==&prison0);
    assert(access==&cred && fp==&file && fp->cred==&cred);
    assert((flags&~O_CLOEXEC)==(FREAD|FWRITE) && fp->f_flag==(FREAD|FWRITE));
    opens++;
    if (during_open) assert(during_open()==EBUSY);
    if (open_error) return open_error;
    assert(device_threads && !destroyed);
    assert(!native_access(1,1,1));
    fp->f_vnode=v; fp->f_ops=&devfsops; fp->f_data=v->v_rdev;
    return 0;
}
static void vnode_unlock(struct vnode *v)
{ assert(v->locked);v->locked=0;if(opens && destroy_after_open)destroy_pending=1; }
#define VOP_UNLOCK(v) vnode_unlock(v)
static int finstall(struct thread *t, struct file *fp, int *fd, int flags, void *caps)
{
    assert(t==&td && t->td_ucred==&cred && fp==&file && !disk.locked && !caps);
    assert((flags&~O_CLOEXEC)==(FREAD|FWRITE)); installs++;
    if (install_error) return install_error;
    fp->refs++; *fd=7; return 0;
}
static void fdrop(struct file *fp, struct thread *t)
{
    assert(t==&td && t->td_ucred==&cred && fp==&file && fp->refs>0);
    if (--fp->refs==0 && fp->f_ops==&devfsops) {
        assert(!disk.locked && disk.refs==1); disk.refs=0; closes++;
        assert(!native_access(-1,-1,-1));
        if (fp->dtor) devfs_run_dtor(fp);
    }
}
static int devfs_set_cdevpriv(void *priv, void (*dtor)(void *))
{
    assert(td.td_fpop==&file && file.refs==1 && file.f_ops==&devfsops && !file.dtor);
    assert(device_threads>0 && !destroyed);
    if (private_error) return private_error;
    file.dtor=dtor; file.priv=priv; return 0;
}

/* PRODUCTION */

/* DEVFS PRODUCTION */

static bool check_release;
static int release_checks, drain_checks;
static bool drain_thread_active;
static pthread_t drain_thread;
static void *unload_during_release(void *arg)
{
    (void)arg;assert(!sce_tempdata_unload(NULL));atomic_store(&unload_done,1);return NULL;
}
static void host_free(void *p)
{
    bool guard=p && p==pthread_getspecific(released_key);
    if(guard)assert(!pthread_setspecific(released_key,NULL));
    (free)(p);
    if(guard && check_release){
        /* Preempt after the final free, before the callback epilogue/return.
         * Busy can now be false: unload must block in the native drain. */
        g_topology_assert_not();
        assert(!sce_tempdata_guard && LIST_EMPTY(&sce_tempdata_class.geom));
        assert(!sce_tempdata_busy() && dev.refs==1);
        if(dev_private.cdp_fdpriv_dtrc){
            atomic_store(&drain_waiting,0);atomic_store(&unload_done,0);
            drain_thread_active=true;
            assert(!pthread_create(&drain_thread,NULL,unload_during_release,NULL));
            while(!atomic_load(&drain_waiting))sched_yield();
            assert(!atomic_load(&unload_done) && !sce_tempdata_ready);
        } else {
            /* Unregistered failure cleanup is synchronous Sony syscall code;
             * sce_inuse's process check prevents entry to module unload. */
            assert(proc.p_sysent==sce_exec_sysvec && sce_tempdata_ready);
        }
        assert(sce_tempdata_class.registered);
        check_release=false;release_checks++;
    }
}
static void native_dtor_returned(void)
{
    if(drain_thread_active){
        /* Even after returning to devfs, unloading must wait for devfs's
         * decrement. No new formatter can register another destructor. */
        assert(dev_private.cdp_fdpriv_dtrc==1 && !atomic_load(&unload_done));
        assert(!sce_tempdata_ready && sce_tempdata_class.registered);
        struct sce_tempdata_guard *guard=NULL;
        assert(sce_tempdata_write_acquire(&dev,&td,&guard)==ENXIO && !guard);
    }
}
static void native_dtor_done(void)
{
    if(drain_thread_active){
        assert(!pthread_join(drain_thread,NULL));drain_thread_active=false;drain_checks++;
        assert(atomic_load(&unload_done) && !sce_tempdata_class.registered);
        assert(LIST_EMPTY(&sce_tempdata_devices) && !dev.refs);
        assert(!sce_tempdata_load(NULL)); /* Continue exercising later exits. */
    }
}
static void check_unload_admission(void)
{
    struct sce_tempdata_guard *guard=NULL;
    assert(sce_tempdata_write_acquire(&dev,&td,&guard)==ENXIO && !guard);
}
static void check_sleeping_pin(void)
{
    assert(!sce_tempdata_guard && sce_tempdata_busy());
    assert(sce_tempdata_unload(NULL)==EBUSY && sce_tempdata_class.registered);
}
static void balanced(void)
{
    assert(td.td_ucred==&cred && !file.refs && !disk.refs && !foreign.refs);
    assert(!disk.locked && !foreign.locked && !sp.lock.locked && !holds);
    assert(jail.refs==1 && prison0.refs==0);
    assert(!sce_tempdata_guard && !td.td_fpop && !device_threads && !pins);
    assert(!backing.acr && !backing.acw && !backing.ace && disk_geom.access==disk_access);
    assert(!sce_tempdata_busy() && !dev_private.cdp_fdpriv_dtrc && !check_release);
}
static void reset(void)
{
    balanced();
    capability=native_calls=lookups=opens=installs=closes=race=0;
    lookup_error=alloc_error=open_error=install_error=private_error=0;
    during_open=NULL;during_sleep=NULL;dev.si_mountpt=0;
    destroyed=destroy_pending=destroy_after_open=ref_error=attach_error=slept=0;
    backing.error=backing.flags=disk_geom.flags=0;
    LIST_INIT(&label_geom.consumer);LIST_INSERT_HEAD(&label_geom.consumer,&upstream,consumer);
    LIST_INIT(&disk_geom.provider);LIST_INSERT_HEAD(&disk_geom.provider,&backing,provider);
    target=&disk; sp.title=false; proc.p_sysent=&sysvec; sce_exec_sysvec=&sysvec;
    pwd=(struct pwd){&root,&root,&root}; root.v_vflag=VV_ROOT;
    disk.v_type=VCHR; disk.v_rdev=&dev; dev.name="label/da0x8";
    cred.cr_prison=&jail; cred.cr_uid=0;
    strcpy(userpath,"/dev/da0x8.crypt");
}
static int attempt(const char *path, int flags)
{
    struct open_args a={path,flags,0}; return sce_tempdata_open(&td,&a);
}
static int native_mount_device(struct cdev *d,int delta)
{
    /* Native g_vfs_open resolves the cdev's provider; LABEL propagates
     * read access and its extra exclusive bit to the backing disk. */
    g_topology_lock();struct g_provider *p=g_dev_getprovider(d);g_topology_unlock();
    return native_access(delta,0,p==&label?delta:0);
}
static int native_readonly_mount(void) { return native_mount_device(&dev,1); }
static int native_raw_mount(void) { return native_mount_device(&raw,1); }
static int native_mount_other_thread(void)
{
    struct thread worker={0};
    assert(!pthread_setspecific(current_key,&worker));
    int error=native_readonly_mount();
    assert(error==EBUSY && native_raw_mount()==EBUSY);
    assert(!pthread_setspecific(current_key,NULL));
    return error;
}
static atomic_int arrivals;
static int contenders[2];
static void *contend(void *arg)
{
    bool mount=(uintptr_t)arg!=0;
    struct thread worker={0};
    struct sce_tempdata_guard *guard=NULL;
    assert(!pthread_setspecific(current_key,&worker));
    contenders[mount]=mount ? native_readonly_mount() : sce_tempdata_write_acquire(&dev,curthread,&guard);
    atomic_fetch_add(&arrivals,1);
    while(atomic_load(&arrivals)!=2)sched_yield();
    if(!contenders[mount]){
        if(mount)assert(!native_mount_device(&dev,-1));
        else sce_tempdata_write_release(guard);
    }
    return NULL;
}
int main(void)
{
    /* A cold MOD_LOAD queues native registration; no formatter may enter
     * g_new_geomf until the native class init callback runs. */
    cold=true;assert(!sce_tempdata_load(NULL));reset();
    assert(attempt(userpath,O_RDWR)==ENXIO && !opens);balanced();
    assert(sce_tempdata_unload(NULL)==EBUSY);
    g_topology_lock();register_class(pending_class);pending_class=NULL;g_topology_unlock();cold=false;
    reset();disk_geom.flags=G_GEOM_IN_ACCESS;during_sleep=check_sleeping_pin;
    assert(!attempt(userpath,O_RDWR));during_sleep=NULL;
    assert(sce_tempdata_unload(NULL)==EBUSY);fdrop(&file,&td);balanced();
    assert(dev.refs==1); /* Repeated opens retain only one cdev reference. */
    unload_error=EBUSY;assert(sce_tempdata_unload(NULL)==EBUSY);unload_error=0;
    assert(!dev.refs && LIST_EMPTY(&sce_tempdata_devices));
    assert(!attempt(userpath,O_RDWR));fdrop(&file,&td);balanced();
    try_acquire_on_unload=true;assert(!sce_tempdata_unload(NULL));try_acquire_on_unload=false;
    assert(!sce_tempdata_class.registered);
    assert(attempt(userpath,O_RDWR)==ENXIO);balanced();
    assert(!sce_tempdata_load(NULL)); /* Also models a later module unload veto. */
    reset();
    assert(!native_raw_mount()); /* Native read-only mount via raw cdev. */
    assert(attempt(userpath,O_RDWR)==EBUSY && !opens && !installs);
    assert(!native_access(-1,0,0));balanced();
    /* A mount via the label's other cdev propagates exactly the same access. */
    assert(!native_readonly_mount());dev.si_mountpt=0;
    assert(attempt(userpath,O_RDWR)==EBUSY && !opens);
    assert(!native_mount_device(&dev,-1));balanced();
    /* A native mount racing after guard installation never acquires access. */
    during_open=native_mount_other_thread;
    assert(!attempt(userpath,O_RDWR));
    assert(sce_tempdata_busy() && native_readonly_mount()==EBUSY);
    file.refs++;fdrop(&file,&td);
    assert(sce_tempdata_busy() && native_readonly_mount()==EBUSY);
    check_release=true;
    fdrop(&file,&td);balanced();
    assert(!native_readonly_mount());assert(!native_mount_device(&dev,-1));
    for(int i=0;i<200;i++){
        pthread_t threads[2];atomic_store(&arrivals,0);
        assert(!pthread_create(&threads[0],NULL,contend,(void *)0));
        assert(!pthread_create(&threads[1],NULL,contend,(void *)1));
        for(int j=0;j<2;j++)assert(!pthread_join(threads[j],NULL));
        assert((!contenders[0] && contenders[1]==EBUSY) ||
               (!contenders[1] && contenders[0]==EBUSY));balanced();
    }
    reset();disk_geom.flags=G_GEOM_IN_ACCESS;
    assert(!attempt(userpath,O_RDWR) && slept==1);fdrop(&file,&td);balanced();
    reset();attach_error=ENXIO;
    assert(attempt(userpath,O_RDWR)==ENXIO);balanced();
    reset();ref_error=1;
    assert(attempt(userpath,O_RDWR)==ENXIO && !opens);balanced();
    reset();destroy_after_open=1;check_release=true;
    assert(!attempt(userpath,O_RDWR) && destroyed && !file.dtor && !sce_tempdata_busy());
    fdrop(&file,&td);balanced(); /* Registration ran before destruction. */
    reset();assert(!attempt(userpath,O_RDWR));
    g_topology_lock();sce_tempdata_orphan(sce_tempdata_guard->pin);g_topology_unlock();
    assert(native_readonly_mount()==EBUSY);fdrop(&file,&td);balanced();
    reset();disk_class.name="PART";
    assert(attempt(userpath,O_RDWR)==EPERM && !opens);balanced();disk_class.name="DISK";
    reset();backing.flags=G_PF_WITHER;
    assert(attempt(userpath,O_RDWR)==ENXIO && !opens);balanced();
    reset();backing.error=ENXIO;
    assert(attempt(userpath,O_RDWR)==EBUSY && !opens);balanced();
    reset();assert(!attempt(userpath,O_RDWR));
    disk_geom.flags=G_GEOM_IN_ACCESS;
    fdrop(&file,&td);assert(slept==1);balanced(); /* Restore waits too. */
    reset();private_error=EBUSY;check_release=true;
    assert(attempt(userpath,O_RDWR)==EBUSY && closes==1 && !installs);balanced();
    for (int cloexec=0;cloexec<=1;cloexec++) {
        reset(); race=1;
        assert(!attempt(userpath,O_RDWR|(cloexec?O_CLOEXEC:0)));
        assert(td.td_retval[0]==7 && lookups==1 && opens==1 && installs==1);
        assert(!native_calls && file.refs==1 && disk.refs==1 && !disk.locked);
        assert(!strcmp(userpath,"/dev/da0x9.crypt") && target==&foreign);
        fdrop(&file,&td); assert(closes==1); balanced();
    }
    for (int stage=0;stage<4;stage++) {
        reset();
        int errors[]={ENOENT,ENFILE,EBUSY,EMFILE};
        int *stages[]={&lookup_error,&alloc_error,&open_error,&install_error};
        *stages[stage]=errors[stage];
        check_release=stage!=0; /* Every failure after guard admission. */
        assert(attempt(userpath,O_RDWR)==errors[stage]);
        assert(opens==(stage>=2) && installs==(stage==3) && closes==(stage==3));
        balanced();
    }
    for (int policy=0;policy<9;policy++) {
        reset();
        switch(policy) {
        case 0: sp.title=true; break;
        case 1: cred.cr_uid=1; break;
        case 2: cred.cr_prison=&prison0; break;
        case 3: proc.p_sysent=&othervec; break;
        case 4: sce_exec_sysvec=NULL; break;
        case 5: capability=1; break;
        case 6: pwd.pwd_adir=&foreign; break;
        case 7: pwd.pwd_jdir=&foreign; break;
        case 8: root.v_vflag=0; break;
        }
        assert(attempt(userpath,O_RDWR)==EPERM && !opens && !lookups);
        balanced();
    }
    for (int node=0;node<4;node++) {
        reset();
        if(node==0)disk.v_type=VREG;
        if(node==1)disk.v_rdev=NULL;
        if(node==2)dev.name="label/da0x9.crypt";
        if(node==3)dev.name="vtbd0";
        assert(attempt(userpath,O_RDWR)==(node==1?ENXIO:EPERM) && lookups==1 && !opens);
        balanced();
    }
    const char *paths[]={"/dev/da0x8", "/dev/label/da0x8", "/dev/da0x9.crypt",
        "/dev/da0x8.crypt/extra", "/tmp/file", "/dev/da0x8.crypt"};
    for(unsigned i=0;i<sizeof(paths)/sizeof(*paths);i++) {
        reset();
        assert(attempt(paths[i],i==5?O_RDONLY:O_RDWR)==ENOSYS);
        assert(native_calls==1 && !lookups); balanced();
    }
    const int flags[]={O_WRONLY,O_RDWR|O_CREAT,O_RDWR|O_TRUNC,O_RDWR|O_EXCL};
    for(unsigned i=0;i<sizeof(flags)/sizeof(*flags);i++) {
        reset(); assert(attempt(userpath,flags[i])==ENOSYS);
        assert(native_calls==1 && !lookups); balanced();
    }
    reset(); assert(attempt(NULL,O_RDWR)==EFAULT && native_calls==1); balanced();
    assert(release_checks==6);
    assert(drain_checks==3); /* Final close, device destruction, failed install. */
    /* A removed/recreated label has a different cdev. Both generations must
     * remain referenced until their native callbacks have been drained. */
    struct sce_tempdata_guard *guard=NULL;
    assert(!sce_tempdata_write_acquire(&replacement,&td,&guard));
    sce_tempdata_write_release(guard);
    assert(dev.refs==1 && replacement.refs==1);
    assert(!sce_tempdata_unload(NULL));
    assert(LIST_EMPTY(&sce_tempdata_devices) && !dev.refs && !replacement.refs);
    puts("tempdata open: authority, alias race, lifetime and errors PASS");
    puts("tempdata arbitration: native read-only mounts, raw cdev, dup and concurrent open/mount PASS");
    puts("tempdata GEOM: registered class, candidate pin and unload admission PASS");
    puts("tempdata unload: final-close, destruction and failed-open cleanup PASS");
    puts("tempdata unload: native devfs drain waits through callback return PASS");
}
