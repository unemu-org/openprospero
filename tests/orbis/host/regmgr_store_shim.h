/* Checked vnode doubles for production sce_regmgr_store.c and commit handlers.
 * Fixed in-memory names model namespace changes; every VOP checks reference,
 * lock and mount-write ownership, including ERELOOKUP cleanup. */
#include <compat/sce/sce_regmgr_store.h>
#define ERELOOKUP 991
#define EJUSTRETURN 992
#define KASSERT(c,m) assert(c)
#define nitems(a) (sizeof(a)/sizeof((a)[0]))
#ifndef __DECONST
#define __DECONST(t,p) ((t)(uintptr_t)(const void *)(p))
#endif
#define LK_EXCLUSIVE 1
#define LK_RETRY 2
#define LK_RELEASE 4
#define V_WAIT 1
#define V_PCATCH 2
#define ISLASTCN 1
#define LOCKPARENT 2
#define LOCKLEAF 4
#define NOCACHE 8
#define NOFOLLOW 16
#define UIO_SYSSPACE 0
#define UIO_READ 0
#define UIO_WRITE 1
#define IO_NODELOCKED 1
#define MNT_WAIT 1
#define NOCRED NULL
#define VDIR 1
#define VREG 2
enum nameiop { LOOKUP, CREATE, DELETE, RENAME };
struct mount {
 struct { char f_fstypename[8], f_mntfromname[32]; } mnt_stat;
 int mnt_renamelock, writers;
};
struct vnode {
 struct mount *v_mount;
 int v_type, refs, locked, present, tree, index;
 size_t size;
 unsigned char bytes[sizeof(struct regmgr_record)];
};
struct componentname {
 enum nameiop cn_nameiop;
 int cn_flags, cn_lkflags, cn_namelen;
 struct ucred *cn_cred;
 char *cn_nameptr, *cn_pnbuf;
};
struct vattr { int va_type, va_mode, va_uid, va_nlink; ssize_t va_size; };
#define VATTR_NULL(va) do { memset(va,0,sizeof(*(va)));(va)->va_size=-1; } while(0)
struct nameidata { struct vnode *ni_vp, *start; };
#define NDINIT_ATVP(nd,op,flags,seg,path,root) ((nd)->start=(root))
#define NDFREE_PNBUF(nd) ((void)(nd))
#define curthread (&td)
static struct { struct ucred *p_ucred; } proc0;
/* root, system_data, settings, temporary file, generation 0, generation 1 */
static struct vnode nodes[3][6];
static struct mount mounts[3];
/* Make a saved pre-extension generation for the production VFS read path. */
void backend_previous(int ssid) {
 for(int slot=4;slot<=5;slot++) {
 struct vnode *v=&nodes[0][slot];
 if(!v->present)continue;
 struct regmgr_record *r=(struct regmgr_record *)(void *)v->bytes;
 assert(v->size==sizeof(*r));
 if(!ssid)memmove(r->current+SCE_REGMGR_LEGACY_BYTES,
         r->current+SCE_REGMGR_FIXED_BYTES,SCE_REGMGR_USER_BYTES);
 v->size=ssid?SCE_REGMGR_V1_SSID_SIZE:SCE_REGMGR_V1_BASE_SIZE;
 le32enc(r->header+8,1);
 le32enc(r->header+12,v->size);
 le32enc(r->header+16,regmgr_layout_schema(v->size));
 le32enc(r->header+20,regmgr_crc_size(r,v->size));
 }
}
static int retry_op, retry_left, retry_error, retry_signal, op_calls[8], sig_calls;
static void vref(struct vnode *v) { assert(v);v->refs++; }
static void vrele(struct vnode *v) { assert(v->refs>0);v->refs--; }
static void vn_lock(struct vnode *v,int flags) {
 (void)flags;assert(v->refs && !v->locked);v->locked=1;
}
static void VOP_UNLOCK(struct vnode *v) { assert(v->locked);v->locked=0; }
static void vput(struct vnode *v) { VOP_UNLOCK(v);vrele(v); }
static int vn_start_write(struct vnode *v,struct mount **m,int flags) {
 (void)flags;assert(!v->locked);*m=v->v_mount;assert(!(*m)->writers);(*m)->writers++;return 0;
}
static void vn_finished_write(struct mount *m) { assert(m->writers==1);m->writers--; }
static void lockmgr(int *lock,int flags,void *arg) {
 (void)arg;if(flags==LK_RELEASE){assert(*lock);*lock=0;}else{assert(!*lock);*lock=1;}
}
static int sig_intr(void) {
 for(int i=0;i<3;i++) {
  assert(!mounts[i].mnt_renamelock && !mounts[i].writers);
  for(int j=0;j<6;j++)assert(!nodes[i][j].locked);
 }
 sig_calls++;int error=retry_signal;retry_signal=0;return error;
}
static int inject(int op) {
 op_calls[op]++;
 if(op==retry_op && retry_left){retry_left--;return retry_error;}return 0;
}
void backend_fault(int op,int count,int error,int signal) {
 retry_op=op;retry_left=count;retry_error=error;retry_signal=signal;sig_calls=0;
 memset(op_calls,0,sizeof(op_calls));
}
int backend_calls(int op) { return op_calls[op]; }
int backend_signals(void) { return sig_calls; }
void backend_balanced(void) {
 for(int i=0;i<3;i++) {
  assert(!mounts[i].writers && !mounts[i].mnt_renamelock);
  for(int j=0;j<6;j++)assert(!nodes[i][j].locked && !nodes[i][j].refs);
 }
}
void clear_store(void) {
 backend_balanced();memset(nodes,0,sizeof(nodes));memset(mounts,0,sizeof(mounts));
 for(int i=0;i<3;i++) {
  strcpy(mounts[i].mnt_stat.f_fstypename,"ufs");
  strcpy(mounts[i].mnt_stat.f_mntfromname,"/dev/da0x9.crypt");
  for(int j=0;j<6;j++) {
   nodes[i][j].v_mount=&mounts[i];nodes[i][j].tree=i;nodes[i][j].index=j;
   nodes[i][j].v_type=j<3?VDIR:VREG;nodes[i][j].present=j<2;
  }
 }
 jails[0].pr_root=&nodes[0][0];jails[2].pr_root=&nodes[1][0];
 backend_fault(0,0,0,0);
}
static int namei(struct nameidata *nd) {
 struct vnode *root=nd->start;assert(root->refs);vrele(root);
 nd->ni_vp=&nodes[root->tree][1];vref(nd->ni_vp);vn_lock(nd->ni_vp,LK_EXCLUSIVE);return 0;
}
static int VOP_LOOKUP(struct vnode *d,struct vnode **vp,struct componentname *cn) {
 assert(d->locked);*vp=NULL;int index, op;
 if(d->index==1) { assert(!strcmp(cn->cn_nameptr,"settings"));index=2;op=4; }
 else {
  assert(d->index==2);
  index=!strcmp(cn->cn_nameptr,"openprospero-regmgr.tmp")?3:
   !strcmp(cn->cn_nameptr,"openprospero-regmgr.0")?4:5;
  op=cn->cn_nameiop==CREATE?5:cn->cn_nameiop==DELETE?6:cn->cn_nameiop==RENAME?7:0;
 }
 int error=op?inject(op):0;if(error)return error;
 struct vnode *v=&nodes[d->tree][index];
 if(!v->present)return cn->cn_nameiop==CREATE || cn->cn_nameiop==RENAME?EJUSTRETURN:ENOENT;
 vref(v);vn_lock(v,LK_EXCLUSIVE);*vp=v;return 0;
}
static int create_node(struct vnode *d,struct vnode **vp,struct vattr *va,int op) {
 assert(d->locked && d->v_mount->writers);*vp=NULL;
 int error=inject(op);if(error)return error;
 struct vnode *v=&nodes[d->tree][op==1?2:3];assert(!v->present);
 v->present=1;v->v_type=va->va_type;vref(v);vn_lock(v,LK_EXCLUSIVE);*vp=v;return 0;
}
static int VOP_MKDIR(struct vnode *d,struct vnode **v,struct componentname *cn,struct vattr *va) {
 (void)cn;return create_node(d,v,va,1);
}
static int VOP_CREATE(struct vnode *d,struct vnode **v,struct componentname *cn,struct vattr *va) {
 (void)cn;return create_node(d,v,va,2);
}
static int VOP_GETATTR(struct vnode *v,struct vattr *va,struct ucred *cr) {
 (void)cr;assert(v->locked);va->va_uid=0;va->va_mode=0700;va->va_nlink=1;va->va_size=v->size;return 0;
}
static int VOP_SETATTR(struct vnode *v,struct vattr *va,struct ucred *cr) {
 (void)cr;assert(v->locked && v->v_mount->writers);assert(va->va_size==0);v->size=0;return 0;
}
static int VOP_FSYNC(struct vnode *v,int wait,struct thread *t) {
 (void)wait;(void)t;assert(v->locked);return 0;
}
static int vn_rdwr(int op,struct vnode *v,void *buf,size_t size,int off,int seg,int flags,
 struct ucred *cr,void *nocr,ssize_t *resid,struct thread *t) {
 (void)seg;(void)flags;(void)cr;(void)nocr;(void)t;assert(v->locked && !off && size<=sizeof(v->bytes));
 if(op==UIO_READ){assert(size==v->size);memcpy(buf,v->bytes,size);}
 else{assert(v->v_mount->writers);memcpy(v->bytes,buf,size);v->size=size;}
 *resid=0;return 0;
}
static int VOP_RENAME(struct vnode *fd,struct vnode *src,struct componentname *from,
 struct vnode *dd,struct vnode *dst,struct componentname *to,int flags) {
 (void)from;(void)flags;assert(fd==dd && dd->locked && !src->locked);
 assert(dd->v_mount->mnt_renamelock && dd->v_mount->writers);
 int error=inject(3);
 if(!error) {
  struct vnode *target=&nodes[dd->tree][!strcmp(to->cn_nameptr,"openprospero-regmgr.0")?4:5];
  memcpy(target->bytes,src->bytes,src->size);target->size=src->size;target->present=1;src->present=0;
 }
 /* Native VOP_RENAME consumes all four references on every return. */
 if(dst)vput(dst);vput(dd);vrele(fd);vrele(src);return error;
}
