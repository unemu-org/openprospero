/* Host vnode doubles: execute production traversal, inject a rename at lookup. */
#include <assert.h>
#include <errno.h>
#include <stdlib.h>
#include <string.h>
#define MAXPATHLEN 1024
#define M_TEMP 0
#define VDIR 1
#define VLNK 2
#define VREG 3
#define VV_ROOT 1
#define LOOKUP 0
#define NOFOLLOW 0
#define FOLLOW 1
#define LOCKLEAF 2
#define UIO_SYSSPACE 0
struct mount;
struct vnode {
    int v_type, v_vflag, refs, locked;
    const char *name;
    struct vnode *parent;
    struct mount *v_mount, *v_mountedhere;
};
struct mount { struct vnode *mnt_vnodecovered; };
struct nameidata { struct vnode *start, *ni_vp; const char *component; int flags; };
static struct vnode nodes[12];
static int rename_hook;
static void vref(struct vnode *vp) { assert(vp->refs > 0); vp->refs++; }
static void vrele(struct vnode *vp) { assert(vp->refs > 1); vp->refs--; }
static void unlock(struct vnode *vp) { assert(vp->locked); vp->locked = 0; }
static void vput(struct vnode *vp) { unlock(vp); vrele(vp); }
#define VOP_UNLOCK(vp) unlock(vp)
#define LK_SHARED 1
#define LK_RETRY 2
#define VN_IS_DOOMED(vp) 0
static void vn_lock(struct vnode *vp, int flags)
{ (void)flags; assert(!vp->locked); vp->locked = 1; }
#define VI_LOCK(vp) ((void)(vp))
#define VI_UNLOCK(vp) ((void)(vp))
#define NDINIT_ATVP(nd, op, f, seg, c, vp) \
    (*(nd) = (struct nameidata){ .start = (vp), .component = (c), .flags = (f) })
#define NDFREE_PNBUF(nd) ((void)(nd))
static int namei(struct nameidata *nd)
{
    struct vnode *found = NULL;
    assert(!strchr(nd->component, '/')); /* NOFOLLOW must apply to each component. */
    assert(nd->flags == (NOFOLLOW | LOCKLEAF));
    for (unsigned i = 1; i < sizeof(nodes)/sizeof(*nodes); i++)
        if (nodes[i].parent == nd->start && !strcmp(nodes[i].name, nd->component))
            found = &nodes[i];
    vrele(nd->start); /* namei consumes NDINIT_ATVP's start reference. */
    if (!found) return ENOENT;
    if (rename_hook && found == &nodes[4]) {
        /* Move launch directory out of sandbox after resolving its descendant. */
        nodes[2].parent = &nodes[5];
        rename_hook = 0;
    }
    vref(found); assert(!found->locked); found->locked = 1;
    nd->ni_vp = found;
    return 0;
}
static int vn_vptocnp(struct vnode **vp, char *buf, size_t *len)
{
    (void)buf; (void)len;
    struct vnode *parent = (*vp)->parent;
    vrele(*vp);
    if (!parent) return ENOENT;
    vref(parent); *vp = parent;
    return 0;
}
#define strdup(s, pool) (strdup)(s)
#define free(p, pool) (free)(p)
/* PRODUCTION */
static void balanced(void)
{
    for (unsigned i = 0; i < sizeof(nodes)/sizeof(*nodes); i++)
        assert(nodes[i].refs == 1 && !nodes[i].locked);
}
int main(void)
{
    const char *names[] = {"/", "sandbox", "a_000", "nested", "view", "other",
                          "symlink", "file", "mounted", "child", "unused", "unused2"};
    for (unsigned i = 0; i < sizeof(nodes)/sizeof(*nodes); i++)
        nodes[i] = (struct vnode){ .v_type=VDIR, .refs=1, .name=names[i] };
    nodes[0].v_vflag = VV_ROOT;
    struct mount jailmount = {NULL}, childmount = {&nodes[3]};
    nodes[0].v_mount = &jailmount;
    nodes[1].parent = &nodes[0];
    nodes[2].parent = &nodes[1];
    nodes[3].parent = &nodes[2];
    nodes[4].parent = &nodes[3];
    nodes[5].parent = &nodes[0];
    nodes[6].parent = &nodes[2]; nodes[6].v_type = VLNK;
    nodes[7].parent = &nodes[2]; nodes[7].v_type = VREG;
    struct vnode *vp;
    assert(sce_mount_walk(&nodes[1], "a_000/nested/view", &vp) == 0);
    assert(vp == &nodes[4] && sce_mount_beneath(vp, &nodes[1]) == 0);
    vrele(vp); balanced();
    assert(sce_mount_walk(&nodes[1], "a_000/symlink", &vp) == ELOOP && !vp);
    assert(sce_mount_walk(&nodes[1], "a_000/symlink/view", &vp) == ELOOP && !vp);
    assert(sce_mount_walk(&nodes[1], "a_000/file", &vp) == ENOTDIR && !vp);
    assert(sce_mount_walk(&nodes[1], "a_000/missing", &vp) == ENOENT && !vp);
    balanced();
    rename_hook = 1;
    assert(sce_mount_walk(&nodes[1], "a_000/nested/view", &vp) == 0);
    assert(sce_mount_beneath(vp, &nodes[1]) == EPERM);
    vrele(vp); balanced();
    nodes[2].parent = &nodes[1];
    /* A mount-root crossing must use mnt_vnodecovered, not a textual prefix. */
    nodes[8].v_vflag = VV_ROOT; nodes[8].v_mount = &childmount;
    nodes[9].parent = &nodes[8]; nodes[3].v_mountedhere = &childmount;
    assert(sce_mount_beneath(&nodes[9], &nodes[1]) == 0);
    nodes[2].parent = &nodes[5];
    assert(sce_mount_beneath(&nodes[9], &nodes[1]) == EPERM);
    balanced();
    return 0;
}
