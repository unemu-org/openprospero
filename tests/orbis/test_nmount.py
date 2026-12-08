"""Compile against native kernel headers and verify the runnable contract group."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import unittest

import build
import run
from test_metadbg import KERNEL_WARNINGS
from host_c import run_host_c

REPO = Path(__file__).resolve().parents[2]
FREEBSD = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()


class Nmount(unittest.TestCase):
    def test_production_string_validation_keeps_error_diagnostics_terminated(self):
        production = (REPO / "kernel/sys/compat/sce/sce_mount.c").read_text()
        helpers = production[production.index("#define SCE_MOUNT_IOVS"):production.index("/* Track")] + production[production.index("static int\nsce_mount_string"):production.index(
            "/* LNC creates the mountpoint beforehand")]
        shim = r'''#include <assert.h>
#include <stdbool.h>
#include <errno.h>
#include <stddef.h>
#include <limits.h>
#include <stdint.h>
#include <string.h>
#include <sys/types.h>
#include <sys/uio.h>
#define MFSNAMELEN 16
#define MAXPATHLEN 1024
#define MNT_UPDATE 0x10000
#define MNT_RDONLY 1
#define MNT_NOSUID 8
#define MNT_UNTRUSTED 0x0000000800000000ULL
#define MNT_NOCOVER 0x1000000000ULL
#define explicit_bzero(p,n) memset(p,0,n)
static int copyout(const void *s, void *d, size_t n) { memcpy(d,s,n); return 0; }
#define nitems(a) (sizeof(a)/sizeof((a)[0]))
static int fault;
static int copyin(const void *src, void *dst, size_t n)
{
    if (fault) { memset(dst, 'x', n); return EFAULT; }
    memcpy(dst, src, n); return 0;
}
static char *host_strchrnul(const char *p, int c)
{ while (*p && *p != c) p++; return (char *)p; }
#define strchrnul host_strchrnul
'''
        exercise = r'''
int main(void)
{
    char out[16], input[16];
    memset(input, 'x', sizeof(input));
    struct iovec iov = {input, sizeof(input)};
    assert(sce_mount_string(&iov, out, sizeof(out)) == EINVAL);
    assert(strlen(out) == 0);
    input[15] = 0;
    assert(sce_mount_string(&iov, out, sizeof(out)) == 0 && strlen(out) == 15);
    input[3] = 0;
    assert(sce_mount_string(&iov, out, sizeof(out)) == EINVAL && strlen(out) == 0);
    fault = 1;
    assert(sce_mount_string(&iov, out, sizeof(out)) == EFAULT && strlen(out) == 0);
    fault = 0;
    iov.iov_len = 0;
    assert(sce_mount_string(&iov, out, sizeof(out)) == EINVAL);
    iov.iov_len = sizeof(out) + 1;
    assert(sce_mount_string(&iov, out, sizeof(out)) == EINVAL);
    assert(sce_mount_path("/user/data") && sce_mount_path("/device/data"));
    assert(!sce_mount_path("/../outside") && !sce_mount_path("relative"));
    assert(!sce_mount_path("/") && !sce_mount_path("/dev/fd"));
    assert(!sce_mount_path("/tmp/alias\\057"));
    assert(!sce_mount_path("/tmp/white space") && !sce_mount_path("/tmp/line\nname"));
    assert(!sce_mount_path("/tmp/tab\tname"));
    assert(!sce_mount_path("/jails/sony/data") && !sce_mount_path("/a/./b"));
    struct sce_mount_options opts = {.type="devfs", .path="/mnt/sandbox/NPXS20001_000/dev"};
    assert(sce_mount_shape(&opts, 3, 0) == 0 && !opts.from[0]);
    for (int flags = 1; flags <= 8; flags <<= 1)
        assert(sce_mount_shape(&opts, 3, flags) == EINVAL);
    assert(sce_mount_shape(&opts, 7, 0) == EINVAL);
    assert(sce_mount_shape(&opts, 1, 0) == EINVAL);
    const char *bad[] = {"/dev", "/", "/tmp/dev", "/mnt/sandbox/dev",
        "/mnt/sandbox//dev", "/mnt/sandbox/a/b/dev", "/mnt/sandbox/a/dev/",
        "/mnt/sandbox/../dev", "/mnt/sandbox/jails/dev", "/mnt/sandbox/a/app0"};
    for (unsigned i = 0; i < sizeof(bad)/sizeof(*bad); i++) {
        strcpy(opts.path, bad[i]);
        assert(sce_mount_shape(&opts, 3, 0) == EPERM);
    }
    strcpy(opts.type, "nullfs"); strcpy(opts.path, "/user/data");
    strcpy(opts.from, "/data");
    assert(sce_mount_shape(&opts, 3, 0) == EINVAL);
    assert(sce_mount_shape(&opts, 7, 0) == 0);
    assert(sce_mount_shape(&opts, 15, 0) == 0);
    strcpy(opts.from, "/system/common/cert");
    strcpy(opts.path, "/mnt/sandbox/ANY_name_123/random/deeper/cert");
    assert(sce_mount_shape(&opts, 15, 0) == 0);
    const char *outside[] = {"/tmp/view", "/mnt/sandbox", "/mnt/sandbox/",
        "/mnt/sandbox/a_000", "/mnt/sandbox/a_000/", "/mnt/sandbox/_000/x",
        "/mnt/sandbox/a_00/x", "/mnt/sandbox/a_0000/x", "/mnt/sandbox/a_00a/x",
        "/mnt/sandbox-other/a_000/x", "/mnt/sandbox/a_000/../x",
        "/mnt/sandbox/a_000/jails/x", "/user/data", "/user/data/child"};
    for (unsigned i = 0; i < sizeof(outside)/sizeof(*outside); i++) {
        strcpy(opts.path, outside[i]);
        assert(sce_mount_shape(&opts, 7, 0) == EPERM);
    }
    strcpy(opts.type, "tmpfs");
    assert(sce_mount_shape(&opts, 3, 0) == EINVAL);
    assert(sce_mount_shape(&opts, 7, 0) == EINVAL);
    const char *e[] = {"fstype","exfatfs","fspath","/system","from","/dev/da0x4.crypt",
        "large","yes","timezone","static","async","","ignoreacl","","dirmask","511","mask","511"};
    struct iovec ev[18]; unsigned seen;
    for (unsigned i=0;i<18;i++) ev[i]=(struct iovec){(void *)e[i],strlen(e[i])+1};
    memset(&opts,0,sizeof(opts));
    assert(!sce_mount_parse(ev,18,&opts,&seen));
    assert(!sce_mount_shape(&opts,seen,1) && opts.disk && opts.readonly);
    assert(!(sce_mount_flags(&opts,seen,1) & MNT_UNTRUSTED));
    assert(sce_mount_shape(&opts,seen,SCE_MNT_VENDOR)==EINVAL);
    assert(!sce_mount_parse(ev,14,&opts,&seen) && !sce_mount_shape(&opts,seen,0));
    ev[11]=(struct iovec){NULL,0};
    assert(sce_mount_parse(ev,18,&opts,&seen)==EINVAL); /* NULL != empty */
    ev[11]=(struct iovec){(void *)"",1};
    ev[17]=(struct iovec){(void *)"755",4};
    assert(sce_mount_parse(ev,18,&opts,&seen)==EINVAL);
    ev[17]=(struct iovec){(void *)"511",4};
    ev[16]=ev[14]; assert(sce_mount_parse(ev,18,&opts,&seen)==EINVAL); /* duplicate */
    const char *p[] = {"fstype","ufs","fspath","/user","from","/dev/da0x13.crypt",
        "alloc_policy","zone","nocrypt",NULL,"compressedfile",NULL,
        "inhibit_rebuild",NULL,"dry_run",NULL};
    for (unsigned i=0;i<16;i++) ev[i]=(struct iovec){(void *)p[i],p[i]?strlen(p[i])+1:0};
    memset(&opts,0,sizeof(opts));
    assert(!sce_mount_parse(ev,16,&opts,&seen));
    assert(!sce_mount_shape(&opts,seen,SCE_MNT_VENDOR) && opts.disk && opts.readonly);
    assert(!(sce_mount_flags(&opts,seen,SCE_MNT_VENDOR) & MNT_UNTRUSTED));
    ev[15]=(struct iovec){(void *)"",1};
    assert(sce_mount_parse(ev,16,&opts,&seen)==EINVAL); /* dry_run must be NULL */
    ev[9]=ev[11]=(struct iovec){(void *)"yes",4};
    for (unsigned count=12; count>=6; count-=2) {
        memset(&opts,0,sizeof(opts));
        assert(!sce_mount_parse(ev,count,&opts,&seen));
        assert(!sce_mount_shape(&opts,seen,SCE_MNT_VENDOR) && opts.disk && !opts.readonly);
    }
    strcpy(opts.from,"/dev/vtbd0");
    assert(sce_mount_shape(&opts,7,SCE_MNT_VENDOR)==EPERM);
    strcpy(opts.from,"/dev/da0x9.crypt"); /* wrong retail pair */
    assert(sce_mount_shape(&opts,7,SCE_MNT_VENDOR)==EPERM);
    strcpy(opts.from,"/dev/da0x13.crypt"); strcpy(opts.path,"/user/../system");
    assert(sce_mount_shape(&opts,7,SCE_MNT_VENDOR)==EPERM);
    const char *scratch[] = {"fstype","ufs","fspath","/app_tmp",
        "from","/dev/da0x8.crypt","budgetid","game"};
    for (unsigned i=0;i<8;i++) ev[i]=(struct iovec){(void *)scratch[i],strlen(scratch[i])+1};
    memset(&opts,0,sizeof(opts));
    assert(!sce_mount_parse(ev,8,&opts,&seen));
    assert(!sce_mount_shape(&opts,seen,SCE_MNT_VENDOR) && opts.disk && !opts.readonly);
    assert(sce_mount_flags(&opts,seen,SCE_MNT_VENDOR)==(MNT_NOSUID|MNT_NOCOVER));
    assert(!sce_mount_shape(&opts,seen,SCE_MNT_VENDOR|MNT_RDONLY));
    assert(sce_mount_flags(&opts,seen,SCE_MNT_VENDOR|MNT_RDONLY)&MNT_RDONLY);
    assert(sce_mount_shape(&opts,seen,0)==EINVAL);
    assert(sce_mount_shape(&opts,seen,SCE_MNT_VENDOR|MNT_NOSUID)==EINVAL);
    assert(sce_mount_shape(&opts,seen,SCE_MNT_VENDOR|MNT_UPDATE)==EINVAL);
    assert(sce_mount_shape(&opts,7,SCE_MNT_VENDOR)==EINVAL); /* budget required */
    assert(sce_mount_shape(&opts,seen|0x800,SCE_MNT_VENDOR)==EINVAL);
    strcpy(opts.budgetid,"system"); assert(sce_mount_shape(&opts,seen,SCE_MNT_VENDOR)==EINVAL);
    strcpy(opts.budgetid,"game"); strcpy(opts.type,"exfatfs");
    assert(sce_mount_shape(&opts,seen,SCE_MNT_VENDOR)==EINVAL);
    strcpy(opts.type,"ufs"); strcpy(opts.from,"/dev/da0x9.crypt");
    assert(sce_mount_shape(&opts,seen,SCE_MNT_VENDOR)==EPERM);
    strcpy(opts.from,"/dev/da0x8.crypt"); strcpy(opts.path,"/user");
    assert(sce_mount_shape(&opts,seen,SCE_MNT_VENDOR)==EPERM);
    /* A budget on a different retail provider must remain rejected. */
    strcpy(opts.from,"/dev/da0x13.crypt");
    assert(sce_mount_shape(&opts,seen,SCE_MNT_VENDOR)==EINVAL);
    const char *firmware[][2] = {{"/system", "/dev/da0x4.crypt"},
        {"/system_ex", "/dev/da0x5.crypt"}, {"/preinst", "/dev/da0x0.crypt"},
        {"/preinst2", "/dev/da0x1.crypt"}};
    for (unsigned i=0; i<nitems(firmware); i++) {
        strcpy(opts.type,"ufs"); strcpy(opts.path,firmware[i][0]);
        strcpy(opts.from,firmware[i][1]);
        for (unsigned flags=0; flags<=SCE_MNT_VENDOR; flags+=SCE_MNT_VENDOR) {
            assert(!sce_mount_shape(&opts,7,flags) && opts.readonly);
            assert(!sce_mount_shape(&opts,15,flags) && opts.readonly);
            assert(sce_mount_shape(&opts,7,flags|MNT_UPDATE)==EINVAL);
        }
        /* Protect either identity even if pair admission changes later. */
        strcpy(opts.path,"/user");
        assert(sce_mount_firmware(&opts));
        assert(sce_mount_shape(&opts,7,0)==EPERM);
        strcpy(opts.path,firmware[i][0]); strcpy(opts.from,"/dev/da0x13.crypt");
        assert(sce_mount_firmware(&opts));
        assert(sce_mount_shape(&opts,7,0)==EPERM);
    }
    const char *t[] = {"fstype","tmpfs","fspath","/system_tmp","mode","755",
        "size","262144","inodes","512"};
    for (unsigned i=0;i<10;i++) ev[i]=(struct iovec){(void *)t[i],strlen(t[i])+1};
    memset(&opts,0,sizeof(opts));
    assert(!sce_mount_parse(ev,10,&opts,&seen) && !sce_mount_shape(&opts,seen,0));
    assert(sce_mount_flags(&opts,seen,0) == (MNT_NOSUID | MNT_NOCOVER));
    assert(sce_mount_shape(&opts,seen,SCE_MNT_VENDOR)==EINVAL);
    strcpy(opts.size,"999999999"); assert(sce_mount_shape(&opts,seen,0)==EINVAL);
    return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix="orbis-nmount-strings-") as tmp:
            source = Path(tmp, "test.c")
            source.write_text(shim + helpers + exercise)
            run_host_c(source, tmp, extra=("-Wno-unused-function", "-pthread"))

    def test_kernel_cleanup_uses_owned_mount_identity_with_hostile_paths(self):
        production = (REPO / "kernel/sys/compat/sce/sce_mount.c").read_text()
        helpers = production[production.index("#define SCE_MOUNT_LIMIT"):production.index(
            "static int\nsce_mount_lifecycle")]
        shim = r'''#include <assert.h>
#include <stdbool.h>
#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include <sys/queue.h>
#include <sys/types.h>
#include <pthread.h>
#include <stdatomic.h>
#include <sched.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define fsid_t test_fsid_t
typedef struct { int val[2]; } fsid_t;
static int fsidcmp(const fsid_t *a, const fsid_t *b)
{ return memcmp(a, b, sizeof(*a)); }
struct prison { atomic_int refs; };
static void prison_hold(struct prison *p) { atomic_fetch_add(&p->refs, 1); }
static void prison_free(struct prison *p) { assert(atomic_fetch_sub(&p->refs, 1) > 0); }
struct ucred { struct prison *cr_prison; };
struct thread { struct ucred *td_ucred; };
#define VV_ROOT 1
struct mount;
struct vnode { int v_vflag; struct mount *v_mount; };
struct mtx { pthread_mutex_t lock; };
static struct mtx mountlist_mtx = {PTHREAD_MUTEX_INITIALIZER};
static void mtx_lock(struct mtx *m) { assert(pthread_mutex_lock(&m->lock) == 0); }
static void mtx_unlock(struct mtx *m) { assert(pthread_mutex_unlock(&m->lock) == 0); }
#define MA_OWNED 1
#define mtx_assert(m, mode) ((void)(m))
#define MTX_SYSINIT(name, var, ...) \
    static void __attribute__((constructor)) init_##name(void) \
    { assert(pthread_mutex_init(&(var)->lock, NULL) == 0); }
#define EVENTHANDLER_DEFINE(name, ...) enum { name ## _tag = 0 }
#define EVENTHANDLER_DEREGISTER(...)
#define SYSUNINIT(...)
#define M_TEMP 0
#define M_WAITOK 0
#define M_ZERO 0
#define malloc(n, pool, flags) calloc(1, n)
#define free(p, pool) (free)(p)
struct mount {
    TAILQ_ENTRY(mount) mnt_list;
    struct { char f_mntonname[256], f_fstypename[16]; fsid_t f_fsid; } mnt_stat;
    int refs;
};
static TAILQ_HEAD(, mount) mountlist = TAILQ_HEAD_INITIALIZER(mountlist);
static void vfs_ref(struct mount *mp) { mp->refs++; }
static void vfs_rel(struct mount *mp) { assert(mp->refs > 0); mp->refs--; }
#undef strlcpy
#define strlcpy test_strlcpy
static size_t test_strlcpy(char *d, const char *s, size_t n)
{ size_t len=strlen(s); assert(len<n); memcpy(d,s,len+1); return len; }
static int sce_lvd_release_orphans(struct thread *);
static int dounmount(struct mount *, unsigned long, struct thread *);
'''
        exercise = r'''
static struct mount mounts[10];
static struct prison prison, other_prison;
static struct ucred cred = {&prison}, other_cred = {&other_prison};
static struct thread td = {&cred};
static int removed, busy, lvd_busy, lvd_calls, lvd_released, backing_attempts;
static int sce_lvd_release_orphans(struct thread *thread)
{
    assert(thread == &td);
    /* All unblocked descendants go first; /user may retain md's image. */
    if (!busy)
        for (int i = 3; i < 8; i++) assert(mounts[i].mnt_list.tqe_prev == NULL);
    lvd_calls++;
    if (lvd_busy) return EBUSY;
    lvd_released++;
    return 0;
}
static int dounmount(struct mount *mp, unsigned long flags, struct thread *thread)
{
    assert(!flags && thread == &td && mp->refs == 1);
    assert(mp != &mounts[0]); /* The host sentinel must never be touched. */
    mp->refs--;
    if (busy) return EBUSY;
    if (mp == &mounts[8]) {
        backing_attempts++;
        if (!lvd_released) return EBUSY; /* /user/save.img is held by md. */
    }
    if (mp == &mounts[1] || mp == &mounts[2])
        for (int i = 3; i < 9; i++) assert(mounts[i].mnt_list.tqe_prev == NULL);
    if (mp == &mounts[1]) assert(mounts[2].mnt_list.tqe_prev == NULL && lvd_released);
    TAILQ_REMOVE(&mountlist, mp, mnt_list);
    mp->mnt_list.tqe_prev = NULL;
    sce_mount_unpublished(NULL, mp, thread);
    removed++;
    return 0;
}
static void add(int i, const char *path, const char *type, bool owned)
{
    struct mount *mp = &mounts[i];
    strcpy(mp->mnt_stat.f_mntonname, path);
    strcpy(mp->mnt_stat.f_fstypename, type);
    mp->mnt_stat.f_fsid.val[0] = i + 100;
    TAILQ_INSERT_TAIL(&mountlist, mp, mnt_list);
    if (owned) {
        assert(sce_mount_reserve(&td, 0, NULL) == 0);
        struct sce_mount_record *r = LIST_FIRST(&sce_mounts);
        sce_mount_published(NULL, mp, NULL, &td);
        assert(r->mp == mp && r->pending == NULL);
    }
}
#define WORKERS 32
static atomic_int start;
static struct thread workers[WORKERS];
static int results[WORKERS];
static void *reserve_worker(void *arg)
{
    int i = *(int *)arg;
    while (!atomic_load(&start)) sched_yield();
    results[i] = sce_mount_reserve(&workers[i], 0, NULL);
    return NULL;
}
static void quota(void)
{
    struct thread pending[SCE_MOUNT_LIMIT];
    struct thread other = {&other_cred};
    pthread_t threads[WORKERS];
    int indices[WORKERS], admitted = 0;
    for (int i = 0; i < SCE_MOUNT_LIMIT - 1; i++) {
        pending[i].td_ucred = &cred;
        assert(sce_mount_reserve(&pending[i], 0, NULL) == 0);
    }
    for (int i = 0; i < WORKERS; i++) {
        indices[i] = i; workers[i].td_ucred = &cred;
        assert(pthread_create(&threads[i], NULL, reserve_worker, &indices[i]) == 0);
    }
    atomic_store(&start, 1);
    for (int i = 0; i < WORKERS; i++) {
        assert(pthread_join(threads[i], NULL) == 0);
        assert(results[i] == 0 || results[i] == ENOSPC);
        admitted += results[i] == 0;
    }
    assert(admitted == 1 && atomic_load(&prison.refs) == SCE_MOUNT_LIMIT);
    assert(sce_mount_reserve(&td, 0, NULL) == ENOSPC);
    /* A different jail has its own budget, and cancellation returns a slot. */
    assert(sce_mount_reserve(&other, 0, NULL) == 0);
    sce_mount_cancel(&other);
    assert(atomic_load(&other_prison.refs) == 0);
    sce_mount_cancel(&pending[0]);
    assert(sce_mount_reserve(&td, 0, NULL) == 0);
    sce_mount_cancel(&td); /* Native mount or lookup failure. */
    assert(sce_mount_reserve(&td, 0, NULL) == 0);
    struct mount mp = {0};
    sce_mount_published(NULL, &mp, NULL, &td);
    sce_mount_cancel(&td); /* Publication retains budget. */
    assert(sce_mount_reserve(&td, 0, NULL) == ENOSPC);
    sce_mount_unpublished(NULL, &mp, &td);
    assert(sce_mount_reserve(&td, 0, NULL) == 0);
    sce_mount_cancel(&td);
    for (int i = 1; i < SCE_MOUNT_LIMIT - 1; i++) sce_mount_cancel(&pending[i]);
    for (int i = 0; i < WORKERS; i++) sce_mount_cancel(&workers[i]);
    assert(LIST_EMPTY(&sce_mounts) && atomic_load(&prison.refs) == 0);
}
int main(void)
{
    int ref_error;
    add(0, "/host/sentinel", "nullfs", false);
    add(1, "/jails/sony", "nullfs", false);
    add(2, "/jails/sony/dev", "devfs", false);
    add(3, "/jails/sony/tmp/alias\\057", "nullfs", true);
    add(4, "/jails/sony/tmp/white space", "nullfs", true);
    add(5, "/jails/sony/tmp/tab\tname", "nullfs", true);
    add(6, "/jails/sony/tmp/line\nname", "nullfs", true);
    add(7, "/jails/sony/tmp/alias\\057/child", "devfs", true);
    add(8, "/jails/sony/user", "ufs", true);
    assert(sce_mount_release(false, &td) == EBUSY && removed == 0);
    /* Neither filesystem is owned merely because it lies under the root. */
    const char *types[] = {"nullfs", "devfs"};
    for (int i = 0; i < 2; i++) {
        add(9, "/jails/sony/foreign\nname", types[i], false);
        assert(sce_mount_release(true, &td) == EBUSY && removed == 0);
        TAILQ_REMOVE(&mountlist, &mounts[9], mnt_list);
    }
    struct vnode root = {VV_ROOT, &mounts[1]};
    struct vnode leaf = {VV_ROOT, &mounts[3]};
    assert(sce_mount_unmount_ref(&root, &root, &prison, 0, &ref_error) == NULL);
    assert(sce_mount_unmount_ref(&root, &leaf, &prison, 0, &ref_error) == NULL); /* Foreign root mount. */
    leaf.v_vflag = 0;
    assert(sce_mount_unmount_ref(&leaf, &root, &prison, 0, &ref_error) == NULL);
    leaf.v_vflag = VV_ROOT;
    mounts[3].mnt_stat.f_fsid.val[0]++;
    assert(sce_mount_unmount_ref(&leaf, &root, &prison, 0, &ref_error) == NULL); /* Reused object, new ID. */
    mounts[3].mnt_stat.f_fsid.val[0]--;
    assert(sce_mount_unmount_ref(&leaf, &root, &prison, 0, &ref_error) == &mounts[3]);
    assert(mounts[3].refs == 1);
    mounts[3].refs--; /* Model dropping the selected reference. */
    /* Force belongs to PFS metadata and the owning prison, never a path. */
    assert(sce_mount_unmount_ref(&leaf, &root, &prison, 0x80000, &ref_error) == NULL);
    assert(ref_error == EINVAL);
    assert(sce_mount_unmount_ref(&leaf, &root, &other_prison, 0, &ref_error) == NULL);
    assert(ref_error == EPERM);
    struct sce_mount_record *save = NULL, *it;
    LIST_FOREACH(it, &sce_mounts, link) if (it->mp == &mounts[3]) save = it;
    assert(save); save->pfs_options = 0x1fc0000; strcpy(save->budgetid, "game");
    assert(sce_mount_unmount_ref(&leaf, &root, &prison, 0x80000, &ref_error) == &mounts[3]);
    assert(!ref_error); mounts[3].refs--;
    busy = 1;
    assert(sce_mount_release(true, &td) == EBUSY && removed == 0);
    assert(lvd_calls == 1); /* Bounded fallback even when all mounts stay busy. */
    busy = 0; lvd_busy = 1; lvd_released = 0;
    int calls = lvd_calls;
    assert(sce_mount_release(true, &td) == EBUSY && removed == 5);
    assert(lvd_calls == calls + 1 && !lvd_released && mounts[1].refs == 0);
    assert(backing_attempts == 2 && mounts[8].mnt_list.tqe_prev != NULL);
    assert(mounts[1].mnt_list.tqe_prev != NULL); /* Base remains for retry. */
    lvd_busy = 0;
    assert(sce_mount_release(true, &td) == 0 && removed == 8);
    assert(backing_attempts == 4); /* Retry succeeds after orphan md detach. */
    assert(TAILQ_FIRST(&mountlist) == &mounts[0] && LIST_EMPTY(&sce_mounts));
    assert(sce_mount_release(true, &td) == 0 && removed == 8);
    /* Metadata exists from reservation through publication, dies on cancel
     * or unpublish, and cannot authorize a replacement at the same address. */
    assert(!sce_mount_reserve(&td, 0x1fc0000, "miniapp"));
    struct sce_mount_record *record = LIST_FIRST(&sce_mounts);
    assert(record->pfs_options == 0x1fc0000 && !strcmp(record->budgetid, "miniapp"));
    sce_mount_cancel(&td); assert(LIST_EMPTY(&sce_mounts));
    assert(!sce_mount_reserve(&td, 0x1fc0000, "system"));
    sce_mount_published(NULL, &mounts[3], NULL, &td);
    sce_mount_cancel(&td); record = LIST_FIRST(&sce_mounts);
    assert(record && !strcmp(record->budgetid, "system"));
    sce_mount_unpublished(NULL, &mounts[3], &td); assert(LIST_EMPTY(&sce_mounts));
    assert(sce_mount_unmount_ref(&leaf, &root, &prison, 0x80000, &ref_error) == NULL);
    quota();
    return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix="orbis-nmount-identity-") as tmp:
            source = Path(tmp, "test.c")
            source.write_text(shim + helpers + exercise)
            run_host_c(source, tmp, extra=("-Wno-unused-function", "-pthread"))

    def test_pfs_options_admission_ownership_translation_and_unmount(self):
        production = (REPO / "kernel/sys/compat/sce/sce_mount.c").read_text()
        options = production[production.index("#define SCE_MOUNT_IOVS"):production.index("/* Track")]
        parser = production[production.index("static int\nsce_mount_string"):production.index(
            "/* LNC creates the mountpoint beforehand")]
        syscall = production[production.index("int\nsys_orbis_nmount"):production.index(
            "/* Retail PFS create rule")]
        double = (REPO / "tests/orbis/host/nmount_pfs.c").read_text()
        with tempfile.TemporaryDirectory(prefix="orbis-nmount-pfs-") as tmp:
            source = Path(tmp, "test.c")
            source.write_text(double.replace("/* OPTIONS */", options).replace(
                "/* PARSER */", parser).replace("/* SYSCALL */", syscall))
            run_host_c(source, tmp, extra=("-Wno-unused-function", "-pthread"))

    def test_scratch_resolved_device_and_promotion_races(self):
        production = (REPO / "kernel/sys/compat/sce/sce_mount_vfs.h").read_text()
        helpers = production[production.index("static int\nsce_mount_scratch_verified"):
                             production.index("static int\nsce_mount_vnode")]
        harness = (REPO / "tests/orbis/host/nmount_scratch.c").read_text()
        with tempfile.TemporaryDirectory(prefix="orbis-scratch-mount-") as tmp:
            source = Path(tmp, "test.c")
            source.write_text(harness.replace("/* PRODUCTION */", helpers))
            run_host_c(source, tmp)

    def test_destination_symlinks_and_ancestor_rename(self):
        production = (REPO / "kernel/sys/compat/sce/sce_mount.c").read_text()
        helpers = production[production.index("static int\nsce_mount_walk"):production.index(
            "/* Match orbis-console.sh")]
        double = (REPO / "tests/orbis/host/nmount_destination.c").read_text()
        with tempfile.TemporaryDirectory(prefix="orbis-nmount-destination-") as tmp:
            source = Path(tmp, "test.c")
            source.write_text(double.replace("/* PRODUCTION */", helpers))
            run_host_c(source, tmp, extra=("-Wno-unused-function", "-pthread"))

    def test_probe_install_failures_restore_only_completed_backups(self):
        script = (REPO / "tests/orbis/nmount_guest.sh").read_text()
        script = script[:script.index("# These must come from jail preparation")]
        for absent in (False, True):
            # Two backups, privileged system probe, then two installs.
            for fail_at in range(1, 6 if not absent else 5):
                with self.subTest(absent=absent, fail_at=fail_at), tempfile.TemporaryDirectory() as tmp:
                    base = Path(tmp)
                    initial = {"system/sys/SceSysCore.elf": b"original syscore"}
                    if not absent:
                        initial["system/vsh/SceShellCore.elf"] = b"original shellcore"
                    for name, data in initial.items():
                        dest = base / "root" / name
                        dest.parent.mkdir(parents=True, exist_ok=True)
                        dest.write_bytes(data)
                    probe = base / "probe"
                    probe.write_bytes(b"probe")
                    bindir = base / "bin"
                    bindir.mkdir()
                    (bindir / "cp").write_text('''#!/bin/sh
n=0; [ ! -f "$COUNT" ] || n=$(cat "$COUNT")
n=$((n+1)); echo "$n" > "$COUNT"
if [ "$n" = "$FAIL_AT" ]; then
    # Simulate a failed, partially written destination.
    for dest do :; done
    printf partial > "$dest"
    exit 1
fi
exec /bin/cp "$@"
''')
                    for cmd in ("jail", "mount", "timeout"):
                        (bindir / cmd).write_text("#!/bin/sh\nexit 0\n")
                    for cmd in bindir.iterdir():
                        cmd.chmod(0o755)
                    adjusted = script.replace('"/$name"', '"' + str(base / "root") + '/$name"')
                    adjusted = adjusted.replace("/root/orbis/nmount", str(probe))
                    adjusted = adjusted.replace("/root/orbis/privileged", str(probe))
                    adjusted = adjusted.replace("/tmp/orbis-nmount.", str(base / "work."))
                    adjusted = adjusted.replace("/tmp/orbis-nmount-outside", str(base / "outside"))
                    hook = base / "install.sh"
                    hook.write_text(adjusted)
                    result = subprocess.run(["sh", str(hook)], env=dict(
                        os.environ, PATH=f"{bindir}:{os.environ['PATH']}",
                        COUNT=str(base / "count"), FAIL_AT=str(fail_at)), capture_output=True)
                    self.assertNotEqual(result.returncode, 0)
                    for name in ("system/sys/SceSysCore.elf", "system/vsh/SceShellCore.elf"):
                        dest = base / "root" / name
                        if name in initial:
                            self.assertEqual(dest.read_bytes(), initial[name])
                        else:
                            self.assertFalse(dest.exists())

    def test_real_kernel_headers(self):
        with tempfile.TemporaryDirectory(prefix="orbis-nmount-headers-") as tmp:
            Path(tmp, "machine").symlink_to(FREEBSD / "sys/amd64/include")
            Path(tmp, "x86").symlink_to(FREEBSD / "sys/x86/include")
            subprocess.run(["awk", "-f", str(FREEBSD / "sys/tools/vnode_if.awk"),
                            str(FREEBSD / "sys/kern/vnode_if.src"), "-h", "-p", "-q"],
                           cwd=tmp, check=True)
            result = subprocess.run([
                os.environ.get("CC") or shutil.which("clang"), "-target", "x86_64-unknown-freebsd15",
                "-ffreestanding", "-fsyntax-only", "-std=gnu17", "-nostdinc", *KERNEL_WARNINGS,
                "-I", tmp, "-I", str(FREEBSD / "sys"), "-I", str(FREEBSD / "include"),
                "-I", str(REPO / "kernel/sys"), "-D_KERNEL", "-DKLD_MODULE", "-DWITNESS", "-DINVARIANTS",
                "-D__printf__=__freebsd_kprintf__", str(REPO / "kernel/sys/compat/sce/sce_mount.c")],
                capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_guest_probe_compiles(self):
        cc = os.environ.get("CC") or shutil.which("clang")
        lld = shutil.which("ld.lld") or "/opt/homebrew/opt/lld/bin/ld.lld"
        with tempfile.TemporaryDirectory(prefix="orbis-nmount-image-") as tmp:
            build.build_image(cc, lld, "nmount", [str(Path(build.IMAGES, name)) for name in
                              ("sce_crt.S", "nmount.c")], tmp)

    def test_contract_group_is_runnable(self):
        records = tomllib.loads((REPO / "contracts/orbis/syscalls.toml").read_text())["syscall"]
        record = next(r for r in records if r["nr"] == 378)
        plan = run.make_plan({"self": {"refused": {}}})
        self.assertIn(tuple(record["test"].split("#")), plan.anchors)
        self.assertEqual(run.select_groups(["378"], plan, records), {"setup", "nmount"})
        unmount = next(r for r in records if r["nr"] == 22)
        self.assertIn(tuple(unmount["test"].split("#")), plan.anchors)
        self.assertEqual(run.select_groups(["22"], plan, records), {"setup", "nmount"})
        subprocess.run(["sh", "-n", str(REPO / "tests/orbis/nmount_guest.sh")], check=True)
        subprocess.run(["sh", "-n", str(REPO / "tests/orbis/firmware_mount_guest.sh")], check=True)


if __name__ == "__main__":
    unittest.main()
