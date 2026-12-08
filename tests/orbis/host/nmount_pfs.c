/* Native boundary doubles: production parser, shape and nmount entry below. */
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <limits.h>
#include <errno.h>
#include <stdlib.h>
#include <stdio.h>
#include <string.h>
#include <sys/types.h>
#include <sys/uio.h>
#define MFSNAMELEN 16
#define MAXPATHLEN 1024
#define MNAMELEN 1024
#define MNT_RDONLY 1
#define MNT_NOSUID 8
#define MNT_UNTRUSTED 0x0000000800000000ULL
#define MNT_NOEXEC 4
#define MNT_UPDATE 0x10000
#define MNT_NOCOVER 0x1000000000ULL
#define VV_ROOT 1
#define UIO_SYSSPACE 1
#define LK_EXCLUSIVE 1
#define LK_RETRY 2
#define M_TEMP 0
#define M_WAITOK 0
#define M_ZERO 0
#define LOG_INFO 0
#define nitems(a) (sizeof(a)/sizeof((a)[0]))
#undef __DECONST
#define __DECONST(t, p) ((t)(uintptr_t)(const void *)(p))
static unsigned wiped;
static void host_bzero(void *p,size_t n) { assert(n==65);memset(p,0,n);wiped++; }
#define explicit_bzero(p,n) host_bzero(p,n)
#define malloc(n, pool, flags) calloc(1,n)
#define free(p, pool) (free)(p)
#define log(...) ((void)0)
struct vnode { int v_vflag; } root={VV_ROOT}, pfs_root, dest;
struct prison { struct vnode *pr_root; unsigned pr_devfs_rsnum; } prison={&root,100}, prison0;
struct ucred { struct prison *cr_prison; int cr_uid; } cred={&prison,0};
struct proc { int p_pid; char p_comm[16]; } proc;
struct thread { struct ucred *td_ucred; struct proc *td_proc; } td={&cred,&proc};
struct sce_proc { int lock; bool title; } process;
struct pwd { struct vnode *pwd_rdir, *pwd_jdir, *pwd_adir; } pwd={&root,&root,&root};
struct vfsconf { int unused; } vfs;
struct vfsoptlist { struct iovec opts[6]; } native_options;
struct uio { struct iovec *uio_iov; int uio_iovcnt, uio_segflg; };
struct orbis_nmount_args { struct iovec *iovp; unsigned iovcnt; int flags; };
static int copied, reserved, published, held, calls, native_error, owner_error, copyout_fault;
static int scratch, scratch_writers, scratch_pending;
struct cdev { int unused; } source_dev;
static struct vnode source_node;
static int sce_tempdata_source(const char *p,struct vnode **v,struct cdev **d,int *ref)
{ assert(scratch && !scratch_pending && td.td_ucred==&cred && !strcmp(p,"/dev/da0x8.crypt"));scratch_pending=1;*v=&source_node;*d=&source_dev;*ref=1;return 0; }
static void dev_relthread(struct cdev *d,int ref) { assert(d==&source_dev && ref==1 && scratch_pending);scratch_pending=0; }
static unsigned record_options;
static char record_budget[8];
static uint64_t native_flags;
static struct sce_proc *sce_proc_get(struct proc *p) { assert(p==&proc);return &process; }
static void sx_slock(int *p) { (void)p; }
static void sx_sunlock(int *p) { (void)p; }
static bool jailed(struct ucred *c) { return c->cr_prison!=&prison0; }
static void sce_unsupported(struct thread *t,const char *op,const char *fmt,...)
{ assert(t==&td); (void)op; (void)fmt; }
static int copyin(const void *s, void *d,size_t n)
{ copied++; if(s==(void *)1)return EFAULT;memcpy(d,s,n);return 0; }
static int copyout(const void *s,void *d,size_t n)
{ if(copyout_fault || !d || d==(void *)1)return EFAULT;memcpy(d,s,n);return 0; }
static char *host_strchrnul(const char *p,int c)
{ while(*p && *p!=c)p++;return (char *)p; }
#define strchrnul host_strchrnul
static void prison_lock(struct prison *p) { (void)p; }
static void prison_unlock(struct prison *p) { (void)p; }
static struct pwd *pwd_hold(struct thread *t) { assert(t->td_ucred==&cred);return &pwd; }
static void pwd_drop(struct pwd *p) { assert(p==&pwd); }
static int sce_lvd_mount_acquire(struct thread *t,unsigned unit)
{ assert(t->td_ucred==&cred && unit==12 && !held);if(owner_error)return owner_error;held=1;return 0; }
static void sce_lvd_mount_release(unsigned unit) { assert(unit==12 && held);held=0; }
static int sce_mount_reserve(struct thread *t,unsigned options,const char *budget)
{ assert(t==&td && (scratch?scratch_pending:held) && !reserved);reserved=1;record_options=options;strcpy(record_budget,budget);return 0; }
static void sce_mount_cancel(struct thread *t) { assert(t==&td);if(!published)reserved=0; }
static struct vfsconf *vfs_byname_kld(const char *s,struct thread *t,int *error)
{ assert(!strcmp(s,"ufs") && t->td_ucred==&cred && (scratch?scratch_pending:held));*error=0;return &vfs; }
static void vfs_unref_vfsconf(struct vfsconf *p) { assert(p==&vfs); }
static int sce_mount_directory(const char *s) { (void)s;return 0; }
static int sce_mount_walk(struct vnode *r,const char *s,struct vnode **v)
{ if(scratch){assert(r==&root && !strcmp(s,"app_tmp"));*v=&dest;}
  else if(r==&root){assert(!strcmp(s,"mnt/pfs"));*v=&pfs_root;}
  else {assert(r==&pfs_root && !strcmp(s,"save"));*v=&dest;}return 0; }
static int vn_fullpath_global(struct vnode *v,char **path,char **buf)
{ assert(v==&dest);*path=scratch?"/jails/sony/app_tmp":"/jails/sony/mnt/pfs/save";*buf=NULL;return 0; }
static int vfs_buildopts(struct uio *u,struct vfsoptlist **p)
{ assert(u->uio_iovcnt==6 && u->uio_segflg==UIO_SYSSPACE);memcpy(native_options.opts,u->uio_iov,sizeof(native_options.opts));*p=&native_options;return 0; }
static void vfs_freeopts(struct vfsoptlist *p) { assert(p==&native_options); }
static int sce_mount_beneath(struct vnode *v,struct vnode *r) { assert(v==&dest && r==(scratch?&root:&pfs_root));return 0; }
static void vn_lock(struct vnode *v,int flags) { assert(v==&dest);(void)flags; }
static void vrele(struct vnode *v) { assert(v==&dest || v==&root || v==&pfs_root || v==&source_node); }
static struct ucred *crdup(struct ucred *c) { struct ucred *p=(calloc)(1,sizeof(*p));*p=*c;return p; }
static void crfree(struct ucred *c) { (free)(c); }
static void prison_free(struct prison *p) { (void)p; }
static void prison_hold(struct prison *p) { (void)p; }
static int sce_mount_vnode(struct thread *t,struct vfsconf *v,const char *p,
    struct vnode *d,uint64_t flags,struct vfsoptlist **opts,struct cdev *source)
{
    assert(t->td_ucred->cr_prison==&prison0 && (scratch?scratch_pending:held) && reserved && v==&vfs && d==&dest);
    assert(!strcmp(p,scratch?"/jails/sony/app_tmp":"/jails/sony/mnt/pfs/save") && *opts==&native_options && wiped==!scratch);
    const char *want[]={"fstype","ufs","fspath",p,"from",scratch?"/dev/da0x8.crypt":"/dev/lvd12"};
    for(unsigned i=0;i<6;i++) {
        assert(!strcmp(native_options.opts[i].iov_base,want[i]));
        assert(native_options.opts[i].iov_len==strlen(want[i])+1);
    }
    assert(source==(scratch?&source_dev:NULL));
    calls++;native_flags=flags;
    if(scratch_writers)return EBUSY;
    if(!native_error){published=1;*opts=NULL;}
    return native_error;
}
#define MNT_FORCE 0x80000
#define LOOKUP 0
#define FOLLOW 0
#define LOCKLEAF 0
struct mount { int refs; } mount;
struct nameidata { struct vnode *ni_vp; };
struct orbis_unmount_args { const char *path; int flags; };
static int unmount_owned=1, unmount_pfs=1, unmount_error, unmount_calls;
static const char *lookup_path;
#define NDINIT(nd, op, flags, seg, path) (lookup_path=(path), (nd)->ni_vp=&dest)
#define NDFREE_PNBUF(nd) ((void)(nd))
static int copyinstr(const void *s,void *d,size_t n,void *done)
{ (void)done;if(s==(void *)1)return EFAULT;assert(strlen(s)<n);strcpy(d,s);return 0; }
static int namei(struct nameidata *nd) { assert(!strcmp(lookup_path,"/mnt/pfs/save") && nd->ni_vp==&dest);return 0; }
static void vput(struct vnode *v) { assert(v==&dest); }
static struct mount *sce_mount_unmount_ref(struct vnode *v,struct vnode *r,
    struct prison *p,int flags,int *error)
{
    assert(v==&dest && r==&root && p==&prison && td.td_ucred==&cred);
    *error=unmount_owned ? (flags && !unmount_pfs ? EINVAL : 0) : EPERM;
    if(*error)return NULL;mount.refs++;return &mount;
}
static int dounmount(struct mount *m,int flags,struct thread *t)
{
    assert(m==&mount && m->refs==1 && t->td_ucred->cr_prison==&prison0);
    assert(flags==0 || (flags==MNT_FORCE && unmount_pfs));
    m->refs--;unmount_calls++;if(!unmount_error)unmount_owned=0;return unmount_error;
}
/* OPTIONS */
/* PARSER */
/* SYSCALL */
static char message[255];
static struct iovec input[22];
static const char *values[]={"fstype","pfs","from","/dev/lvd12","fspath","/mnt/pfs/save",
    "sigverify","0","ekpfs","0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    "mkeymode","SD","budgetid","game","playgo","0","disc","0","errmsg",NULL};
static void reset(void)
{
    assert(td.td_ucred==&cred && !held && !scratch_pending);
    scratch=scratch_writers=0;
    copied=reserved=published=calls=native_error=owner_error=copyout_fault=0;
    record_options=0;record_budget[0]=0;native_flags=0;wiped=0;
    for(unsigned i=0;i<20;i++)input[i]=(struct iovec){(void *)values[i],values[i]?strlen(values[i])+1:255};
    input[19].iov_base=message;memset(message,'x',sizeof(message));
}
static int invoke(int flags)
{ struct orbis_nmount_args a={input,20,flags};int e=sys_orbis_nmount(&td,&a);assert(!held && td.td_ucred==&cred);return e; }
static void bad_value(unsigned index,const char *value,int expected)
{
    reset();input[index]=(struct iovec){(void *)value,strlen(value)+1};
    assert(invoke(0)==expected && !calls && !reserved && strstr(message,"error"));
}
int main(void)
{
    for (int ro=0;ro<=1;ro++) {
        for (int failure=0;failure<4;failure++) {
            reset();scratch=1;
            const char *pairs[]={"fstype","ufs","from","/dev/da0x8.crypt","fspath","/app_tmp","budgetid","game"};
            for(unsigned i=0;i<8;i++)input[i]=(struct iovec){(void *)pairs[i],strlen(pairs[i])+1};
            struct orbis_nmount_args temp={input,8,SCE_MNT_VENDOR|(ro?MNT_RDONLY:0)};
            if(failure==1)scratch_writers=1;
            if(failure==2)native_error=EINVAL;
            if(failure==3)pwd.pwd_adir=&dest;
            int expected=failure==1?EBUSY:failure==2?EINVAL:failure==3?EPERM:0;
            assert(sys_orbis_nmount(&td,&temp)==expected && !scratch_pending && !held);
            assert(calls==(failure!=3));
            if(!failure)assert(native_flags==(MNT_NOSUID|MNT_NOCOVER|(ro?MNT_RDONLY:0)));
            pwd.pwd_adir=&root;
        }
    }
    reset();assert(!invoke(0) && calls==1 && published && reserved);
    assert(native_flags==(MNT_NOSUID|MNT_NOCOVER|MNT_UNTRUSTED) && record_options==SCE_PFS_OPTS);
    assert(!strcmp(record_budget,"game") && !message[0]);
    reset();assert(!invoke(1) && native_flags==(MNT_RDONLY|MNT_NOSUID|MNT_NOCOVER|MNT_UNTRUSTED));
    const char *budgets[]={"system","game","miniapp"};
    for(unsigned i=0;i<3;i++){reset();input[13]=(struct iovec){(void *)budgets[i],strlen(budgets[i])+1};assert(!invoke(0));assert(!strcmp(record_budget,budgets[i]));}
    /* Missing pairs and extra options never reach native VFS. */
    for(unsigned i=0;i<10;i++) {
        reset();memmove(input+2*i,input+2*i+2,(18-2*i)*sizeof(*input));
        struct orbis_nmount_args missing={input,18,0};
        assert(sys_orbis_nmount(&td,&missing)==EINVAL && !held && !reserved && !calls);
    }
    reset();input[20]=(struct iovec){"ro",3};input[21]=(struct iovec){NULL,0};
    struct orbis_nmount_args extra={input,22,0};
    assert(sys_orbis_nmount(&td,&extra)==EINVAL && !copied && !calls);
    reset();struct iovec swap[2]={input[0],input[1]};
    input[0]=input[18];input[1]=input[19];input[18]=swap[0];input[19]=swap[1];
    assert(!invoke(0)); /* Pair order is immaterial to nmount. */
    for(unsigned i=0;i<10;i++){reset();input[2*i]=input[2*((i+1)%10)];assert(invoke(0)==EINVAL && !calls && !reserved);}
    for(unsigned i=0;i<20;i++){reset();input[i].iov_len--;assert(invoke(0)==EINVAL && !calls && !reserved);}
    bad_value(7,"1",EINVAL);bad_value(11,"PKG",EINVAL);bad_value(13,"bigapp",EINVAL);
    bad_value(15,"1",EINVAL);bad_value(17,"1",EINVAL);bad_value(2,"target",EINVAL);
    bad_value(9,"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdeF",EINVAL);
    bad_value(9,"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0",EINVAL);
    bad_value(3,"/dev/md12",EINVAL);bad_value(3,"/dev/lvd01",EINVAL);bad_value(3,"/dev/lvd",EINVAL);
    bad_value(3,"/dev/lvd4294967296",EINVAL);bad_value(3,"/dev/lvd12/x",EINVAL);
    const char *outside[]={"/mnt/pfs","/mnt/pfs/","/mnt/pfs-other/save","/mnt/pfs/../save","/mnt/pfs/jails/save","/mnt/pfs/a/b"};
    for(unsigned i=0;i<nitems(outside);i++)bad_value(5,outside[i],EPERM);
    const int flags[]={2,4,8,MNT_UPDATE,SCE_MNT_VENDOR,-1};
    for(unsigned i=0;i<nitems(flags);i++){reset();assert(invoke(flags[i])==EINVAL && !calls && strstr(message,"error"));}
    const int errors[]={EPERM,ENOENT,EBUSY};
    for(unsigned i=0;i<nitems(errors);i++){reset();owner_error=errors[i];assert(invoke(0)==errors[i] && !reserved && !calls && strstr(message,"error"));}
    reset();native_error=EINVAL;assert(invoke(0)==EINVAL && calls==1 && !reserved && !published && strstr(message,"error"));
    reset();copyout_fault=1;assert(invoke(0)==EFAULT && !reserved && !calls);
    reset();input[9].iov_base=(void *)1;assert(invoke(0)==EFAULT && wiped==1 && !calls && strstr(message,"error"));
    reset();process.title=true;struct orbis_nmount_args a={(void *)1,20,0};
    assert(sys_orbis_nmount(&td,&a)==EPERM && !copied);process.title=false;
    cred.cr_uid=1;assert(sys_orbis_nmount(&td,&a)==EPERM && !copied);cred.cr_uid=0;
    cred.cr_prison=&prison0;assert(sys_orbis_nmount(&td,&a)==EPERM && !copied);cred.cr_prison=&prison;
    reset();pwd.pwd_adir=&dest;assert(invoke(0)==EPERM && !reserved && !calls);pwd.pwd_adir=&root;
    struct orbis_unmount_args un={"/mnt/pfs/save",0};
    assert(!sys_orbis_unmount(&td,&un) && !unmount_owned && unmount_calls==1);
    assert(sys_orbis_unmount(&td,&un)==EPERM && unmount_calls==1);
    unmount_owned=1;un.flags=MNT_FORCE;unmount_error=EBUSY;
    assert(sys_orbis_unmount(&td,&un)==EBUSY && unmount_owned);
    unmount_error=0;assert(!sys_orbis_unmount(&td,&un) && !unmount_owned);
    unmount_owned=1;unmount_pfs=0;
    assert(sys_orbis_unmount(&td,&un)==EINVAL && unmount_owned);
    un.flags=0;assert(!sys_orbis_unmount(&td,&un));
    un.flags=0x08000000;un.path=(void *)1;assert(sys_orbis_unmount(&td,&un)==EINVAL);
    un.flags=MNT_FORCE|1;assert(sys_orbis_unmount(&td,&un)==EINVAL);
    un.flags=0;assert(sys_orbis_unmount(&td,&un)==EFAULT);
    process.title=true;assert(sys_orbis_unmount(&td,&un)==EPERM);process.title=false;
    assert(td.td_ucred==&cred && !mount.refs);
    puts("pfs nmount syscall PASS");return 0;
}
