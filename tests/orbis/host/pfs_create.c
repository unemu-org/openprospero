/* BSD-2-Clause: production registry/check, modeled native create dispatch. */
#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/queue.h>
#include <sys/stat.h>
#include <sys/types.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define fsid_t test_fsid_t
typedef struct { int val[2]; } fsid_t;
static int fsidcmp(const fsid_t *a, const fsid_t *b) { return memcmp(a,b,sizeof(*a)); }
struct prison { int refs; };
static void prison_hold(struct prison *p) { p->refs++; }
static void prison_free(struct prison *p) { assert(p->refs>0);p->refs--; }
struct ucred { struct prison *cr_prison; };
struct sysentvec { int id; };
struct sce_proc { bool title; };
struct proc { struct sysentvec *p_sysent; void *p_emuldata; };
struct thread { struct ucred *td_ucred; struct proc *td_proc; };
struct mount { struct { fsid_t f_fsid; char f_fstypename[16]; } mnt_stat; };
enum { VREG, VDIR, VLNK, VCHR, VFIFO, VSOCK };
struct vnode { struct mount *v_mount; void *v_data; };
struct null_node { struct vnode *null_lowervp; };
#define VTONULL(vp) ((struct null_node *)(vp)->v_data)
#define NULLVPTOLOWERVP(vp) (VTONULL(vp)->null_lowervp)
struct vattr { int va_type; unsigned va_mode; };
struct label;
struct componentname;
struct mtx { pthread_mutex_t lock; };
static void mtx_lock(struct mtx *m) { assert(!pthread_mutex_lock(&m->lock)); }
static void mtx_unlock(struct mtx *m) { assert(!pthread_mutex_unlock(&m->lock)); }
#define MTX_SYSINIT(name, var, ...) \
    static void __attribute__((constructor)) init_##name(void) \
    { assert(!pthread_mutex_init(&(var)->lock,NULL)); }
#define EVENTHANDLER_DEFINE(name, ...) enum { name ## _tag = 0 }
#define EVENTHANDLER_DEREGISTER(...)
#define SYSUNINIT(...)
#define M_TEMP 0
#define M_WAITOK 0
#define M_ZERO 0
#define malloc(n,pool,flags) calloc(1,n)
#define free(p,pool) (free)(p)
#define strlcpy test_strlcpy
static size_t test_strlcpy(char *d,const char *s,size_t n)
{ size_t len=strlen(s);assert(len<n);memcpy(d,s,len+1);return len; }
/* RECORDS */
static struct sysentvec orbis, native;
static struct sysentvec *sce_exec_sysvec=&orbis;
static struct prison prison, other_prison;
static struct ucred cred={&prison};
static struct sce_proc image={.title=true};
static struct proc proc={.p_sysent=&orbis,.p_emuldata=&image};
static struct thread td={&cred,&proc}, *curthread=&td;
struct mac_policy_ops {
    int (*mpo_vnode_check_create)(struct ucred *,struct vnode *,struct label *,
        struct componentname *,struct vattr *);
};
struct mac_policy_conf {
    const char *mpc_name, *mpc_fullname;
    struct mac_policy_ops *mpc_ops;
    int mpc_loadtime_flags, mpc_runtime_flags;
};
#define MPC_LOADTIME_FLAG_UNLOADOK 2
#define MPC_RUNTIME_FLAG_REGISTERED 1
#define MOD_LOAD 1
#define MOD_UNLOAD 2
#define MODULE_DEPEND(...)
#define panic(...) abort()
static struct mac_policy_ops *registered_policy;
static int registration_error, registrations, unregistrations;
static int mac_policy_modevent(void *mod,int type,void *data)
{
    struct mac_policy_conf *conf=data;
    assert(!mod && !strcmp(conf->mpc_name,"sce_pfs_create"));
    assert(conf->mpc_loadtime_flags==MPC_LOADTIME_FLAG_UNLOADOK);
    if(type==MOD_LOAD) {
        if(registration_error)return registration_error;
        assert(!registered_policy && !conf->mpc_runtime_flags);
        registered_policy=conf->mpc_ops;
        conf->mpc_runtime_flags=MPC_RUNTIME_FLAG_REGISTERED;registrations++;
    } else {
        assert(type==MOD_UNLOAD);
        if(conf->mpc_runtime_flags) {
            assert(registered_policy==conf->mpc_ops);
            registered_policy=NULL;conf->mpc_runtime_flags=0;unregistrations++;
        }
    }
    return 0;
}
/* POLICY */
static struct mount save={.mnt_stat={.f_fsid={{1,2}},.f_fstypename="ufs"}};
static struct mount foreign={.mnt_stat={.f_fsid={{3,4}},.f_fstypename="ufs"}};
static struct vnode parent={.v_mount=&save};
static int callbacks, creates;
static int check_create(unsigned mode,int type)
{
    struct vattr va={type,mode};callbacks++;
    return registered_policy->mpo_vnode_check_create(&cred,&parent,NULL,NULL,&va);
}
/* Model the READ vn_open_cred absent/existing split, not a native VFS test.
 * Host flags are symbolic: Darwin's O_CREAT/O_EXCL numbers differ from Orbis. */
static int open_model(bool exists,unsigned flags,unsigned mode,unsigned mask)
{
    int error;
    if(exists)return flags&O_EXCL?EEXIST:0;
    if(!(flags&O_CREAT))return ENOENT;
    error=check_create(mode&~mask,VREG);
    if(error)return error;
    creates++;
    return 0;
}
static void publish(unsigned options)
{
    assert(!sce_mount_reserve(&td,options,options?"game":NULL));
    sce_mount_published(NULL,&save,NULL,&td);
    sce_mount_cancel(&td);
}
static void matrix(void)
{
    static const unsigned modes[]={0400,0444,0600,0604,0606,0640,0644,
        0660,0664,0666,0700,0755,0777,0000};
    static const int expected[]={EINVAL,0,EINVAL,0,0,EINVAL,0,EINVAL,0,0,EINVAL,0,0,EINVAL};
    static const unsigned flags[]={O_CREAT|O_TRUNC|O_WRONLY,O_CREAT|O_WRONLY,
        O_CREAT|O_TRUNC|O_RDWR,O_CREAT|O_RDWR};
    for(unsigned i=0;i<sizeof(modes)/sizeof(*modes);i++)
        for(unsigned f=0;f<sizeof(flags)/sizeof(*flags);f++) {
            int before=creates;
            assert(open_model(false,flags[f],modes[i],0)==expected[i]);
            assert(creates==before+(expected[i]==0));
            assert(open_model(false,flags[f]|O_EXCL,modes[i],0)==expected[i]);
            int checks=callbacks;
            assert(!open_model(true,flags[f],modes[i],0));
            assert(open_model(true,flags[f]|O_EXCL,modes[i],0)==EEXIST);
            assert(callbacks==checks);
        }
}
static void isolation(void)
{
    assert(check_create(0600,VREG)==EINVAL);
    proc.p_sysent=&native;assert(!check_create(0600,VREG));proc.p_sysent=&orbis;
    sce_exec_sysvec=NULL;assert(!check_create(0600,VREG));sce_exec_sysvec=&orbis;
    /* A different caller prison does not turn off the mounted save's rule. */
    cred.cr_prison=&other_prison;assert(check_create(0600,VREG)==EINVAL);cred.cr_prison=&prison;
    parent.v_mount=&foreign;assert(!check_create(0600,VREG));parent.v_mount=&save;
    for(int type=VDIR;type<=VSOCK;type++)assert(!check_create(0000,type));
    sce_mount_unpublished(NULL,&save,&td);
    /* Neither the native filesystem name nor adapter ownership selects PFS. */
    struct vnode lower={.v_mount=&foreign};
    struct null_node node={.null_lowervp=&lower};
    parent.v_data=&node;
    const char *kinds[]={"ufs","tmpfs","nullfs","devfs","pfs"};
    for(unsigned i=0;i<sizeof(kinds)/sizeof(*kinds);i++) {
        strcpy(save.mnt_stat.f_fstypename,kinds[i]);
        assert(!check_create(0600,VREG)); /* Untracked native mount. */
        publish(0);assert(!check_create(0600,VREG));
        sce_mount_unpublished(NULL,&save,&td);
    }
}
static void process_class(void)
{
    static const unsigned modes[]={0000,0400,0600,0640,0660,0700};
    static const unsigned flags[]={O_CREAT|O_TRUNC|O_WRONLY,O_CREAT|O_WRONLY,
        O_CREAT|O_TRUNC|O_RDWR,O_CREAT|O_RDWR};
    struct mount alias={.mnt_stat={.f_fsid={{5,6}},.f_fstypename="nullfs"}};
    struct vnode lower={.v_mount=&save};
    struct null_node node={.null_lowervp=&lower};
    /* Both classes have the same credentials and Orbis sysvec. Check the
     * system exception directly and through ShellCore's savedata0 alias. */
    for(unsigned view=0;view<2;view++) {
        parent=view?(struct vnode){.v_mount=&alias,.v_data=&node}:lower;
        for(unsigned m=0;m<sizeof(modes)/sizeof(*modes);m++)
            for(unsigned f=0;f<sizeof(flags)/sizeof(*flags);f++) {
                int before=creates;
                image.title=true;
                assert(open_model(false,flags[f],modes[m],0)==EINVAL);
                assert(creates==before);
                image.title=false;
                assert(!open_model(false,flags[f],modes[m],0));
                assert(creates==before+1);
            }
        proc.p_emuldata=NULL;assert(!check_create(0600,VREG));
        proc.p_emuldata=&image;
    }
    image.title=true;parent=lower;
}
static void nullfs_alias(bool pfs,bool stacked)
{
    struct mount alias={.mnt_stat={.f_fsid={{5,6}},.f_fstypename="nullfs"}};
    struct mount upper={.mnt_stat={.f_fsid={{7,8}},.f_fstypename="nullfs"}};
    struct vnode lower={.v_mount=pfs?&save:&foreign};
    struct null_node node={.null_lowervp=&lower};
    struct vnode middle={.v_mount=&alias,.v_data=&node};
    struct null_node upper_node={.null_lowervp=&middle};
    /* LNC's alias is adapter-owned, but only the lower PFS record selects
     * the rule. A second nullfs layer must reach that same record. */
    assert(!sce_mount_reserve(&td,0,NULL));
    sce_mount_published(NULL,&alias,NULL,&td);
    parent=stacked?(struct vnode){.v_mount=&upper,.v_data=&upper_node}:middle;
    if(pfs) {
        matrix();
        save.mnt_stat.f_fsid.val[0]++;
        assert(!check_create(0600,VREG));
        save.mnt_stat.f_fsid.val[0]--;
        assert(check_create(0600,VREG)==EINVAL);
        sce_mount_unpublished(NULL,&save,&td);
        assert(!check_create(0600,VREG));
    } else {
        static const unsigned modes[]={0400,0444,0600,0604,0606,0640,0644,
            0660,0664,0666,0700,0755,0777,0000};
        for(unsigned i=0;i<sizeof(modes)/sizeof(*modes);i++)
            assert(!open_model(false,O_CREAT|O_RDWR,modes[i],0));
        /* A non-nullfs layer terminates the walk even with lower-looking
         * private data: no other filesystem may be unwrapped. */
        lower.v_data=&upper_node;
        upper_node.null_lowervp=&(struct vnode){.v_mount=&save};
        const char *kinds[]={"ufs","tmpfs","devfs","pfs"};
        for(unsigned i=0;i<sizeof(kinds)/sizeof(*kinds);i++) {
            strcpy(foreign.mnt_stat.f_fstypename,kinds[i]);
            assert(!check_create(0600,VREG));
        }
    }
    parent=(struct vnode){.v_mount=&save};
}
static void lifetime(void)
{
    sce_mount_unpublished(NULL,&save,&td);
    assert(!sce_mount_reserve(&td,1,"game"));assert(!check_create(0600,VREG));
    sce_mount_cancel(&td);assert(!check_create(0600,VREG));
    publish(1);assert(check_create(0600,VREG)==EINVAL);
    save.mnt_stat.f_fsid.val[0]++;assert(!check_create(0600,VREG));
    save.mnt_stat.f_fsid.val[0]--;assert(check_create(0600,VREG)==EINVAL);
    foreign.mnt_stat.f_fsid=save.mnt_stat.f_fsid;
    parent.v_mount=&foreign;assert(!check_create(0600,VREG));parent.v_mount=&save;
    sce_mount_unpublished(NULL,&save,&td);assert(!check_create(0600,VREG));
    publish(0);assert(!check_create(0600,VREG));
}
static void existing(void)
{
    int before=callbacks;
    static const unsigned flags[]={0,O_WRONLY,O_RDWR,O_TRUNC|O_WRONLY,
        O_TRUNC|O_RDWR,O_CREAT|O_WRONLY,O_CREAT|O_RDWR,O_CREAT|O_TRUNC|O_RDWR};
    for(unsigned i=0;i<sizeof(flags)/sizeof(*flags);i++) {
        assert(!open_model(true,flags[i],0000,0));
        assert(open_model(true,flags[i]|O_CREAT|O_EXCL,0000,0)==EEXIST);
    }
    assert(callbacks==before && !creates);
    assert(open_model(false,O_CREAT|O_EXCL|O_RDWR,0600,0)==EINVAL);
    assert(!creates);
    assert(!open_model(false,O_CREAT|O_EXCL|O_RDWR,0604,0) && creates==1);
}
static void umask_mode(void)
{
    assert(!open_model(false,O_CREAT|O_RDWR,0666,0022));
    assert(open_model(false,O_CREAT|O_RDWR,0666,0004)==EINVAL);
    assert(open_model(false,O_CREAT|O_RDWR,0777,0007)==EINVAL);
    assert(open_model(false,O_CREAT|O_RDWR,0600,0000)==EINVAL);
    assert(!open_model(false,O_CREAT|O_RDWR,0004,0000));
}
static void registration(void)
{
    sce_pfs_create_unload();assert(!registered_policy && unregistrations==1);
    registration_error=EEXIST;
    assert(sce_pfs_create_load()==EEXIST && !registered_policy && registrations==1);
    sce_pfs_create_unload();assert(!registered_policy && unregistrations==1);
    registration_error=0;
    assert(!sce_pfs_create_load() && registered_policy && registrations==2);
    assert(check_create(0600,VREG)==EINVAL);
}
int main(int argc,char **argv)
{
    assert(argc==2);assert(!sce_pfs_create_load());publish(0x1fc0000);
    if(!strcmp(argv[1],"matrix"))matrix();
    else if(!strcmp(argv[1],"isolation"))isolation();
    else if(!strcmp(argv[1],"process-class"))process_class();
    else if(!strcmp(argv[1],"nullfs-pfs"))nullfs_alias(true,false);
    else if(!strcmp(argv[1],"nullfs-native"))nullfs_alias(false,false);
    else if(!strcmp(argv[1],"double-nullfs"))nullfs_alias(true,true);
    else if(!strcmp(argv[1],"lifetime"))lifetime();
    else if(!strcmp(argv[1],"existing"))existing();
    else if(!strcmp(argv[1],"umask"))umask_mode();
    else if(!strcmp(argv[1],"registration"))registration();
    else abort();
    sce_pfs_create_unload();assert(!registered_policy && registrations==unregistrations);
    sce_mount_uninit(NULL);assert(LIST_EMPTY(&sce_mounts) && !prison.refs && !other_prison.refs);
    puts("PFS create host PASS");return 0;
}
