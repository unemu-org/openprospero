"""Execute production dmem/477/73 code with checked VM/phys-pager doubles.
The doubles enforce lock order, reference ownership and revoke-before-remove;
real faults, cache modes and VM integration still require the guest fixtures.
"""
import ctypes as C
import errno
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import sys
import tomllib
import unittest

import test_mmap_bits as vm

REPO = vm.REPO
PREFIX = r'''
#include <stdarg.h>
#include <assert.h>
#include <limits.h>
#define KASSERT(c,m) assert(c)
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define powerof2(x) (((x)&((x)-1))==0)
#define FREAD 1
#define FWRITE 2
#define EPERM 1
#define OBJT_PHYS 4
#define VM_PROT_ALL 7
#define FALSE 0
#define MAP_32BIT_MAX_ADDR (1UL<<32)
#define PAGE_SHIFT 12
#define round_page(x) (((unsigned long)(x)+0xfffUL)&~0xfffUL)
#define RLIMIT_DATA 2
/* amd64 MAXDSIZ; Sony images leave vm_taddr/vm_daddr at 0 (s07-16k-boundaries). */
#define lim_max(t,which) ((void)(t),(which)==RLIMIT_DATA ? (32UL<<30) : 0UL)
#define VM_MEMATTR_WRITE_COMBINING 1
#define VM_MEMATTR_WRITE_BACK 0
#define OFF_TO_IDX(x) ((x)>>12)
#define SX_SYSINIT(n,l,s)
#define panic(...) abort()
#define sx_slock(s) sx_xlock(s)
#define sx_sunlock(s) sx_xunlock(s)
static struct sx proctree_lock;
struct prison { int unused; };
struct ucred { struct prison *cr_prison; };
static struct prison host_prison;
static struct ucred host_cred={&host_prison};
static void prison_hold(struct prison *p) { (void)p; }
static void prison_free(struct prison *p) { (void)p; }
#define PROC_UNLOCK(p) ((void)(p))
#define P_WEXIT 1
#define sx_xlocked(s) ((s)->locked)
typedef uint64_t vm_ooffset_t;
typedef size_t vm_size_t;
struct vm_object { union { int refs; int ref_count; }; int attr, locked, colored; unsigned short pg_color; uint64_t size; };
struct cdev { int unit; };
struct vnode { int v_type; int unit; };
#define DTYPE_VNODE 1
#define VCHR 2
static struct cdevsw *devvn_refthread(struct vnode *, struct cdev **, int *);
static void dev_relthread(struct cdev *, int);
#define dev2unit(d) ((d)->unit)
struct make_dev_args { int mda_flags, mda_unit, mda_uid, mda_gid, mda_mode; void *mda_devsw; };
struct thread;
struct cdevsw {
 int d_version; const char *d_name;
 int (*d_open)(struct cdev *, int, int, struct thread *);
 int (*d_ioctl)(struct cdev *, unsigned long, char *, int, struct thread *);
 int (*d_mmap_single)(struct cdev *, vm_ooffset_t *, vm_size_t, struct vm_object **, int);
};
#define D_VERSION 1
#define MAKEDEV_CHECKNAME 1
#define MAKEDEV_WAITOK 2
#define UID_ROOT 0
#define GID_WHEEL 0
static int nodes, fail_node=-1;
static void make_dev_args_init(struct make_dev_args *a) { memset(a,0,sizeof(*a)); }
static int make_dev_s(struct make_dev_args *a, struct cdev **d, const char *fmt, int i) {
 (void)fmt; if(i==fail_node) return ENOMEM;
 *d=malloc(sizeof(**d),0,M_WAITOK); (*d)->unit=a->mda_unit; nodes++; return 0;
}
static void destroy_dev(struct cdev *d) { nodes--; free(d,0); }
struct orbis_batch_map_args { int fd,flags;void *entries;int count;int *done; };
struct orbis_dmem_container_args { int container; };
struct orbis_enable_dmem_aliasing_args { int mode; };
struct orbis_blockpool_map_args { void *addr; size_t len; int type, prot, flags; };
struct orbis_blockpool_unmap_args { void *addr; size_t len; int flags; };
#define SCE_PROT_CPU (PROT_READ | PROT_WRITE | PROT_EXEC)
struct orbis_ioctl_args { int fd; unsigned long com; char *data; };
struct ioctl_args { int fd; unsigned long com; char *data; };
static int copyin(const void *, void *, size_t);
static int copyout(const void *, void *, size_t);
static int kern_ioctl(struct thread *, int, unsigned long, char *);
static int sys_ioctl(struct thread *, struct ioctl_args *);
#define sce_audio_ioctl_result(td, cmd, error) ((void)0)
/* The dispatcher also routes the independent net-init transport. Its real
 * handler is exercised by test_net_init; it must not fall into dmem here. */
#define SCE_NET_P2P_INIT 0x802450c9U
#define SCE_FILE_ALLOCATE 0xc02066a1U
#define SCE_LVD_ATTACH 0xc0286d00UL
static int sce_lvd_user_ioctl(struct thread *td, int fd, void *data) {
 (void)td; (void)fd; (void)data; return EOPNOTSUPP;
}
static int sce_file_allocate(struct thread *td, int fd, void *data) {
 (void)td; (void)fd; (void)data; return EOPNOTSUPP;
}
#define SCE_LOCAL_PEER_ENABLE 0x80049301UL
#define SCE_LOCAL_PEER_PID 0x40049303UL
static int sce_net_local_ioctl(struct thread *td, int fd, unsigned long c, void *data) {
 (void)td;(void)fd;(void)c;(void)data;return EOPNOTSUPP;
}
static int sce_net_ioctl(struct thread *td, int fd, const void *data) {
 (void)td; (void)fd; (void)data; return EOPNOTSUPP;
}
'''

EXTRA = r'''
static struct thread *curthread=&td;
static struct proc *host_target;
static struct proc *pfind(int pid) { return host_target && host_target->p_pid==pid ? host_target : NULL; }
static int p_cansee(struct thread *t, struct proc *p) { (void)t;(void)p;return 0; }
static struct sce_proc *sce_proc_hold(struct proc *p) { return p->sp; }
static void sce_proc_release(struct sce_proc *p) { (void)p; }
static void *sce_exec_sysvec=(void *)42;
static int objects, removes, fail_pager, fail_attr;
static int domain_holds;
static void sce_aspace_hold(struct sce_aspace *sa) { assert(sa==state.aspace); domain_holds++; }
static void sce_aspace_release(struct sce_aspace *sa) { assert(sa==state.aspace && domain_holds>0); domain_holds--; }
static struct sce_dmem_registration *registrations[4];
static vm_object_t pending_object;
static uint64_t pending_offset;
static int fail_copyin, fail_copyout, fail_ioctl, copyouts, ioctl_calls, native_calls;
static int allocation_transport;
static int copyin(const void *src, void *dst, size_t n) {
 if(fail_copyin || !src) return EFAULT;
 memcpy(dst,src,n); return 0;
}
static int copyout(const void *src, void *dst, size_t n) {
 if(vm_locks_held || (allocation_transport && !state.aspace->lock.locked)) abort();
 copyouts++;
 if(fail_copyout || !dst) {
  if(fail_copyout==2 && dst) memcpy(dst,src,8); /* partial delivery */
  return EFAULT;
 }
 memcpy(dst,src,n); return 0;
}
static int sce_dmem_mmap_single(struct cdev *, vm_ooffset_t *, vm_size_t, vm_object_t *, int);
int sce_mmap_revoke(struct thread *, struct sce_proc *, vm_object_t, uint64_t, uint64_t);
static void obj_lock(vm_object_t o) {
 if(space.vm_map.locked || o->locked || !state.aspace->lock.locked) abort(); o->locked=1; vm_locks_held++;
}
static void obj_unlock(vm_object_t o) { if(!o->locked) abort(); o->locked=0; vm_locks_held--; }
#define VM_OBJECT_WLOCK(o) obj_lock(o)
#define VM_OBJECT_WUNLOCK(o) obj_unlock(o)
static vm_object_t vm_pager_allocate(int type, void *handle, uint64_t size, int prot,
 uint64_t off, void *cred) {
 (void)prot; (void)cred;
 if(type!=OBJT_PHYS || handle || off || space.vm_map.locked || !state.aspace->lock.locked) abort();
 if(fail_pager) return NULL;
 vm_object_t o=malloc(sizeof(*o),0,M_ZERO); o->refs=1; o->size=size; objects++; return o;
}
static void vm_object_reference(vm_object_t o) { if(o->refs<=0) abort(); o->refs++; }
static void vm_object_deallocate(vm_object_t o) {
 if(!o) return;
 if(o->refs<=0 || o->locked) abort();
 if(--o->refs==0) { objects--; free(o,0); }
}
static int vm_object_set_memattr(vm_object_t o, int attr) {
 if(!o->locked) abort(); o->attr=attr; return fail_attr ? EINVAL : 0;
}
static void vm_object_color(vm_object_t o, unsigned short color) {
 if(!o->locked) abort();
 if(!o->colored) { o->pg_color=color; o->colored=1; }
}
static void vm_object_page_remove(vm_object_t o, uint64_t lo, uint64_t hi, int opts) {
 if(!o->locked || opts || lo>=hi || space.vm_map.locked || gate_repinned) abort();
 for(vm_map_entry_t e=space.vm_map.header.next; e!=&space.vm_map.header; e=e->next)
  if(e->object.vm_object==o && e->offset<(hi<<12) &&
     (lo<<12)<e->offset+e->end-e->start) abort();
 removes++;
}
'''

API = r'''
static struct cdev devices[3]={{0},{1},{2}};
static int dev_refs;
static struct cdevsw *devvn_refthread(struct vnode *vn, struct cdev **out, int *ref) {
 static struct cdevsw other;
 if(vn->unit==-2) return NULL; /* revoked device */
 *ref=1; dev_refs++;
 *out=&devices[vn->unit>=0 && vn->unit<3 ? vn->unit : 0];
 return vn->unit>=0 && vn->unit<3 ? &sce_dmem_cdevsw : &other;
}
static void dev_relthread(struct cdev *dev, int ref) { (void)dev; assert(ref==1 && dev_refs==1); dev_refs--; }
int check_file(int type, int vnode_type, int unit, int null_vnode) {
 struct vnode vn={vnode_type,unit};
 struct file fp={type,null_vnode ? NULL : &vn};
 int error=sce_dmem_mmap_check(&fp,0,7,1);
 assert(dev_refs==0); return error;
}
static int kern_ioctl(struct thread *t, int fd, unsigned long cmd, char *data) {
 ioctl_calls++;
 if(fail_ioctl) return fail_ioctl; /* fd/capability rejection before dispatch */
 if(fd==13) { /* another device using the same public INOUT command */
  if(cmd!=SCE_DMEM_ALLOCATE && cmd!=SCE_DMEM_ALLOCATE_MINIAPP && cmd!=SCE_DMEM_ALLOCATE_MAIN) abort();
  ((struct sce_dmem_alloc_args *)data)->start=0x1234; return 0;
 }
 if(fd<0 || fd>=3) return EBADF;
 allocation_transport=cmd==SCE_DMEM_ALLOCATE || cmd==SCE_DMEM_ALLOCATE_MINIAPP || cmd==SCE_DMEM_ALLOCATE_MAIN;
 int error=sce_dmem_ioctl(&devices[fd],cmd,data,3,t);
 allocation_transport=0;
 return error;
}
static int sys_ioctl(struct thread *t, struct ioctl_args *a) {
 uint32_t cmd=a->com;
 size_t n=(cmd>>16)&0x1fff;
 unsigned char data[128]={0};
 int error;
 native_calls++;
 if(n>sizeof(data)) abort();
 if(cmd&0x80000000U) { error=copyin(a->data,data,n); if(error) return error; }
 error=kern_ioctl(t,a->fd,cmd,n ? (char *)data : (char *)&a->data);
 if(!error && (cmd&0x40000000U)) error=copyout(data,a->data,n);
 return error;
}
void dreset(void) {
 result=0; pending_object=NULL; pending_offset=0;
 state.aspace->bpool.total=0;state.aspace->flex_charged=0;
 for (int i=0;i<4;i++) { sce_dmem_unregister(registrations[i]); registrations[i]=NULL; }
 assert(domain_holds==0);
 reset();
 sce_dmem_destroy(state.aspace); memset(state.aspace->dmem,0,sizeof(state.aspace->dmem)); sce_dmem_init(state.aspace);
 process.p_sysent=sce_exec_sysvec;
 td.td_ucred=&host_cred;
 state.title=true; state.ptype=2; state.dmem_identity=sce_dmem_identity();
 state.dmem_live=false; sce_dmem_attach(&state);
 host_target=NULL;
 fail_pager=fail_attr=removes=0;
 fail_copyin=fail_copyout=fail_ioctl=copyouts=ioctl_calls=native_calls=0;
}
long expand_selected(void) {
 struct sce_bpool_expand_args a={.len=0x10000,.end=state.aspace->mem->capacity[state.aspace->mem->unit]};
 sx_xlock(&state.aspace->lock);int e=sce_bpool_expand(&state,&a);sx_xunlock(&state.aspace->lock);
 assert(!TAILQ_EMPTY(&state.aspace->dmem[state.aspace->mem->unit].allocations));
 return e ? -e : (long)a.start;
}
void select_profile(int title) {
 sx_xlock(&state.aspace->lock);sce_dmem_profile(state.aspace,title);sx_xunlock(&state.aspace->lock);
}
int profile_unit(void) { return state.aspace->mem->unit; }
int profile_charge(void) { return state.aspace->mem->flex_charge; }
uint64_t profile_total(void) { return state.aspace->mem->flex_total; }
void set_charged(uint64_t value) { state.aspace->flex_charged=value; }
uint64_t charged(void) { return state.aspace->flex_charged; }
long map_direct2(uintptr_t addr,size_t len,int type,int prot,int flags,long pos,int error) {
 struct orbis_mmap_dmem_args a={(void *)addr,len,type,prot,flags,pos};
 struct cdev *saved[3];
 for(int i=0;i<3;i++) { saved[i]=sce_dmem_devs[i];sce_dmem_devs[i]=&devices[i]; }
 placed=addr;result=error;int e=sys_orbis_mmap_dmem(&td,&a);
 for(int i=0;i<3;i++) sce_dmem_devs[i]=saved[i];
 return e;
}
int dio(int unit, unsigned long cmd, void *arg) {
 struct orbis_ioctl_args a={unit,cmd,arg};
 return sys_orbis_ioctl(&td,&a);
}
int native_dio(int unit, unsigned long cmd, void *arg) {
 struct ioctl_args a={unit,cmd,arg}; return sys_ioctl(&td,&a);
}
void copy_faults(int in, int out) { fail_copyin=in; fail_copyout=out; }
void ioctl_fault(int error) { fail_ioctl=error; }
int copyout_count(void) { return copyouts; }
int ioctl_count(void) { return ioctl_calls; }
int native_ioctl_count(void) { return native_calls; }
int dopen(int unit, int flags) { return sce_dmem_open(&devices[unit],flags,0,&td); }
void native(int yes) { process.p_sysent=yes ? NULL : sce_exec_sysvec; }
int pool_select(int value) {
 struct orbis_dmem_container_args a={value}; return sys_orbis_dmem_container(&td,&a);
}
int raw_callback(void) {
 vm_ooffset_t off=0; vm_object_t o=NULL;
 return sce_dmem_mmap_single(&devices[0],&off,0x4000,&o,3);
}
int object_refs(int type) { vm_object_t o=state.aspace->dmem[0].objects[type]; return o ? o->refs : 0; }
int object_attr(int type) { vm_object_t o=state.aspace->dmem[0].objects[type]; return o ? o->attr : -1; }
int object_colored(int type) {
 vm_object_t o=state.aspace->dmem[0].objects[type];
 return o && o->colored && o->pg_color==0;
}
int live_objects(void) { return objects; }
int removal_count(void) { return removes; }
int allocation_count(void) {
 int n=0; struct sce_dmem_allocation *a;
 TAILQ_FOREACH(a,&state.aspace->dmem[0].allocations,link) n++;
 return n;
}
int attr_kind(uintptr_t addr) {
 struct sce_mmap_attr *a;
 TAILQ_FOREACH(a,&state.aspace->mmap_attrs,link) if(a->start<=addr && addr<a->end) return a->kind;
 return -1;
}
void fail_object(int pager, int attr) { fail_pager=pager; fail_attr=attr; }
int pin(int slot, uintptr_t base, uint64_t len, uint64_t token, int type, int unit) {
 assert(!registrations[slot]);
 return sce_dmem_register(&td,unit,token,len,base,type,&registrations[slot]);
}
void unpin(int slot) { sce_dmem_unregister(registrations[slot]); registrations[slot]=NULL; }
int domain_refs(void) { return domain_holds; }
long local_offset(uint64_t token) {
 uint64_t start,end;
 return sce_dmem_range(&state.aspace->dmem[0],token,SCE_PAGE_SIZE,&start,&end) ? -1 : (long)start;
}
int device_prot(uint64_t at) {
 struct sce_dmem_allocation *a;
 TAILQ_FOREACH(a,&state.aspace->dmem[0].allocations,link)
  if(a->start<=at && at<a->end) return a->device_prot;
 return -1;
}
void drop_domain(void) { sce_dmem_destroy(state.aspace); memset(state.aspace->dmem,0,sizeof(state.aspace->dmem)); sce_dmem_init(state.aspace); state.dmem_live=false; sce_dmem_attach(&state); }
int registration(int fail) { fail_node=fail; return sce_dmem_load(); }
/* The blockpool's expand (sce_blockpool.c) carves pooled direct memory under sp->aspace->lock. */
long pool_carve(uint64_t len, uint64_t align) {
 uint64_t out; int e;
 sx_xlock(&state.aspace->lock);
 e=sce_dmem_carve(&state.aspace->dmem[0],0,0x30000000,align,len,0,true,&out);
 sx_xunlock(&state.aspace->lock);
 return e ? -e : (long)out;
}
int pool_change(uintptr_t addr, size_t len, int commit) {
 calls=0;
 if(commit) {
  struct orbis_blockpool_map_args a={(void *)addr,len,3,0x33,0};
  return sys_orbis_blockpool_map(&td,&a);
 }
 struct orbis_blockpool_unmap_args a={(void *)addr,len,0};
 return sys_orbis_blockpool_unmap(&td,&a);
}
int node_count(void) { return nodes; }
void unregister(void) { sce_dmem_unload(); }
'''


def program():
    header = (REPO/'kernel/sys/compat/sce/sce_dmem.h').read_text()
    header = re.sub(r'^#include .*\n', '', header, flags=re.M)
    attr = (REPO/'kernel/sys/compat/sce/sce_dynlib.h').read_text().split('struct sce_mmap_attr {')[1]
    attr = 'struct sce_mmap_attr {' + attr.split('/*\n * Sony state lifetime')[0]
    after = vm.AFTER_ATTR.replace('struct sce_bpool { uint64_t total, committed; };\n', '')
    after = after.replace('struct sce_mem_profile { uint64_t flex_total; bool flex_charge; };\n', '')
    after = after.replace('static const struct sce_mem_profile service_mem={768ULL<<20,false}, title_mem={448ULL<<20,true};\n', '')
    after = after.replace('uint64_t flex_charged; struct sx lock;',
                          'uint64_t flex_charged, gpu_revoke_drops; struct sce_dmem_pool dmem[3]; struct sx lock;')
    after = after.replace('struct vmspace *p_vmspace;', 'struct vmspace *p_vmspace; void *p_sysent; int p_flag; struct proc *p_pptr; struct ucred *p_ucred;')
    after = after.replace('struct sce_proc { struct sce_aspace *aspace; unsigned int flex_logged; };', 'struct sce_proc { struct sce_aspace *aspace; unsigned int flex_logged; struct sx lock; bool title, dmem_live; int ptype; uint64_t dmem_identity; };')
    after = after.replace('long td_retval[2];','long td_retval[2]; struct ucred *td_ucred;')
    after = after.replace('static struct thread td = { &process, {0,0} };',
                          'static struct thread td = { .td_proc=&process };')
    # Give VM operations full object/offset/ref semantics instead of a VA-only map.
    pos = after.index('static void vm_delete(')
    after = after[:pos] + EXTRA + after[pos:]
    after = after.replace('e->next=vm_entry(end,e->end,e->next); e->end=start;', '''
   vm_map_entry_t n=vm_entry(end,e->end,e->next);
   n->object=e->object; n->offset=e->offset+end-e->start;
   if(n->object.vm_object) vm_object_reference(n->object.vm_object);
   e->next=n; e->end=start;''')
    after = after.replace('e->start=end; break;', 'e->offset+=end-e->start; e->start=end; break;')
    after = after.replace('*link=e->next; free(e,0);',
                          '*link=e->next; vm_object_deallocate(e->object.vm_object); free(e,0);')
    after = after.replace('*link=vm_entry(start,end,*link);', '''*link=vm_entry(start,end,*link);
 (*link)->object.vm_object=pending_object; (*link)->offset=pending_offset;''')
    # Native range validation is arithmetic and needs no map lock.
    after=after.replace('if(!m->locked) abort();\n return start>=', '(void)m;\n return start>=')
    a=after.index('static void sce_unsupported(')
    b=after.index('static int kern_mmap(',a)
    after=after[:a]+'''static void sce_unsupported(struct thread *t, const char *name, const char *fmt, ...) {
 (void)t; (void)name; (void)fmt; logs++;
}
'''+after[b:]
    after=after.replace('if(result && !delete_on_failure) return result;', '''if(result && !delete_on_failure) return result;
 pending_object=NULL; pending_offset=mr->mr_pos;
 if(mr->mr_fd>=10 && mr->mr_fd<=12) {
  struct cdev dev={mr->mr_fd-10};
  int err=sce_dmem_mmap_single(&dev,&pending_offset,mr->mr_len,&pending_object,mr->mr_prot);
  if(err) return err;
 }''')
    after=after.replace('struct file fp={0};', '''
  struct vnode vn={VCHR,mr->mr_fd-10};
  struct file fp={DTYPE_VNODE,&vn};''')
    after=after.replace('if(result) { t->td_retval[0]',
                        'if(result) { vm_object_deallocate(pending_object); t->td_retval[0]')
    after += r"""
static int vm_mmap_object(vm_map_t map, vm_offset_t *addr, vm_size_t size,
 int prot, int maxprot, int flags, vm_object_t object, vm_ooffset_t offset,
 int writecounted, struct thread *t) {
 assert(map==&space.vm_map && maxprot==7 && !writecounted);
 assert(state.aspace->lock.locked);
 seen=(struct mmap_req){.mr_hint=*addr,.mr_len=size,.mr_prot=prot,.mr_flags=flags,.mr_pos=offset};calls++;
 if((flags&(MAP_FIXED|MAP_EXCL))==MAP_FIXED) vm_delete(*addr,*addr+size);
 if(result) return result;
 pending_object=object;pending_offset=offset;
 *addr=placed;vm_delete(*addr,*addr+size);vm_insert(*addr,*addr+size);
 t->td_retval[0]=*addr;return 0;
}
"""
    api=vm.API.replace('&title_mem', '&sce_mem_title').replace('state.aspace->mem=&service_mem;', 'sce_dmem_init(state.aspace);').replace('free(e,0); e=next;',
                       'vm_object_deallocate(e->object.vm_object); free(e,0); e=next;')
    src = ''
    for name in ('sce_vm.c', 'sce_dmem.c'):
        src += re.sub(r'^#include .*\n', '', (REPO/'kernel/sys/compat/sce'/name).read_text(), flags=re.M)
    blockpool=(REPO/'kernel/sys/compat/sce/sce_blockpool.c').read_text()
    src += '#define SCE_BPOOL_MASK (SCE_BPOOL_BLOCK-1)\n' + blockpool[
        blockpool.index('static int\nsce_bpool_expand('):blockpool.index('static int\nsce_bpool_ioctl(')]
    src += blockpool[blockpool.index('static int\nsce_bpool_range('):]
    layout = (REPO/'kernel/sys/compat/sce/sce_dmem_layout.h').read_text()
    return vm.SHIM + PREFIX + '#define _KERNEL\n#ifndef __offsetof\n#define __offsetof(s,f) offsetof(s,f)\n#endif\n' + header + layout + attr + after + src + api + API


class Allocate(C.Structure):
    _fields_=[('start',C.c_uint64),('end',C.c_uint64),('length',C.c_uint64),
              ('align',C.c_uint64),('type',C.c_uint32),('pad',C.c_uint32)]


class Release(C.Structure):
    _fields_=[('start',C.c_uint64),('length',C.c_uint64)]


class Available(C.Structure):
    _fields_=[('start',C.c_uint64),('end',C.c_uint64),('align',C.c_uint64),('size',C.c_uint64)]


class Protect(C.Structure):
    _fields_=[('start',C.c_uint64),('length',C.c_uint64),('pid',C.c_int32),('prot',C.c_uint32)]


class GetType(C.Structure):
    _fields_=[('token',C.c_uint64),('start',C.c_uint64),('end',C.c_uint64),
              ('type',C.c_uint32),('pad',C.c_uint32)]


class Info(C.Structure):
    _fields_=[('start',C.c_uint64),('end',C.c_uint64),('type',C.c_int32),('pad',C.c_int32)]


class Query(C.Structure):
    _fields_=[('container',C.c_uint32),('flags',C.c_uint32),('zero',C.c_uint32),
              ('pad',C.c_uint32),('token',C.c_uint64),('info',C.c_uint64),('size',C.c_uint64)]


class DirectMemory(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp=tempfile.TemporaryDirectory(prefix='orbis-dmem-')
        cls.addClassCleanup(cls.tmp.cleanup)
        cfile,lib=Path(cls.tmp.name)/'dmem.c',Path(cls.tmp.name)/'dmem.so'
        cfile.write_text(program())
        cc=os.environ.get('CC') or shutil.which('clang')
        p=subprocess.run([cc,'-shared','-fPIC','-Wall','-Wextra','-Werror',str(cfile),'-o',str(lib)],
                         capture_output=True,text=True)
        if p.returncode: raise RuntimeError(p.stderr)
        cls.lib=C.CDLL(str(lib))
        cls.lib.profile_total.restype=C.c_uint64
        cls.lib.charged.restype=C.c_uint64
        cls.lib.map_direct2.argtypes=[C.c_ulong,C.c_ulong,C.c_int,C.c_int,C.c_int,C.c_long,C.c_int]
        cls.lib.pin.argtypes=[C.c_int,C.c_ulong,C.c_uint64,C.c_uint64,C.c_int,C.c_int]
        cls.lib.device_prot.argtypes=[C.c_uint64]
        cls.lib.local_offset.argtypes=[C.c_uint64]; cls.lib.local_offset.restype=C.c_long
        cls.lib.dio.argtypes=[C.c_int,C.c_ulong,C.c_void_p]
        cls.lib.native_dio.argtypes=[C.c_int,C.c_ulong,C.c_void_p]
        cls.lib.probe.argtypes=[C.c_ulong,C.c_ulong,C.c_int,C.c_int,C.c_int,C.c_long,C.c_ulong,C.c_int]
        cls.lib.unmap_probe.argtypes=[C.c_ulong,C.c_ulong,C.c_int]
        cls.lib.name_probe.argtypes=[C.c_ulong,C.c_ulong,C.c_char_p]
        cls.lib.stored_name.argtypes=[C.c_ulong]; cls.lib.stored_name.restype=C.c_char_p
        cls.lib.attr_kind.argtypes=[C.c_ulong]
        cls.lib.mtype_of.argtypes=[C.c_ulong]
        cls.lib.mapped.argtypes=[C.c_ulong]
        cls.lib.attrs.argtypes=[C.c_ulong]
        cls.lib.request.restype=C.POINTER(vm.Request)
        cls.lib.pool_carve.argtypes=[C.c_uint64,C.c_uint64]; cls.lib.pool_carve.restype=C.c_long
        cls.lib.fork_during_revoke.argtypes=[C.c_ulong,C.c_int]
        cls.lib.pool_record.argtypes=[C.c_ulong,C.c_ulong,C.c_int]
        cls.lib.pool_change.argtypes=[C.c_ulong,C.c_ulong,C.c_int]
        cls.lib.pool_committed.restype=cls.lib.child_pool.restype=C.c_uint64

    def setUp(self): self.lib.dreset()
    def tearDown(self): self.lib.dreset()
    def io(self,cmd,arg,unit=0): return self.lib.dio(unit,cmd,C.byref(arg))
    def alloc(self,start=0,end=0x30000000,length=0x4000,align=0,type=0,unit=0):
        a=Allocate(start,end,length,align,type,0xffffffff)
        return self.io(0xc0288001,a,unit),a
    def available(self,start=0,end=0x30000000,align=0,unit=0):
        a=Available(start,end,align,0xffffffffffffffff)
        return self.io(0xc0208016,a,unit),a
    def release(self,start=0,length=0x4000): return self.io(0x80108002,Release(start,length))
    def mmap(self,base=0x880000000,length=0x4000,pos=0,flags=1,unit=0,error=0):
        return self.lib.probe(base,length,0x33,flags,10+unit,pos,base,error)

    def test_service_default_and_title_profile_closed_unit_canaries(self):
        self.assertEqual((self.lib.profile_unit(),self.lib.profile_total(),self.lib.profile_charge()),
                         (0,768<<20,0))
        for title in (1,0,1):
            self.lib.select_profile(title)
            self.assertEqual(self.lib.profile_unit(),title)
            self.assertEqual(self.lib.profile_charge(),title)
            self.assertEqual(self.lib.profile_total(),(448 if title else 768)<<20)
            self.assertEqual(self.lib.pool_select(-1),0)
            self.assertEqual(self.lib.returned(),title)
            for unit,capacity in enumerate((0,0x120000000,0) if title else (0x30000000,0,0)):
                size=C.c_uint64(0xa5a5a5a5a5a5a5a5)
                self.assertEqual(self.io(0x4008800a,size,unit),errno.EPERM if title and unit==0 else 0)
                self.assertEqual(size.value,0xa5a5a5a5a5a5a5a5 if title and unit==0 else capacity)
                self.assertEqual(self.lib.dopen(unit,3),0)
            if title:
                for command in (0xc0288001,0xc0208016,0xc018800f,0x80108002,0xdead):
                    canary=C.create_string_buffer(bytes([0xa5])*48)
                    self.assertEqual(self.lib.dio(0,command,canary),errno.EPERM)
                    self.assertEqual(canary.raw[:48],bytes([0xa5])*48)
                self.assertEqual(self.mmap(),errno.EPERM)
        # MEASURED: TITLE charges the rounded flexible length at map time.
        self.assertEqual(self.lib.probe(0x800000,1<<20,3,0x1002,-1,0,0x800000,0),0)
        self.assertEqual(self.lib.charged(),1<<20)

    def test_profile_rejects_allocations_mapping_records_and_flexible_charge(self):
        for busy in ('l.pool_carve(0x10000,0x10000)',
                     'l.probe(0x800000,0x4000,0x33,0x1002,-1,0,0x800000,0)',
                     'l.set_charged(0x4000)'):
            code=(f'import ctypes; l=ctypes.CDLL({str(Path(self.tmp.name)/"dmem.so")!r}); '
                  f'l.dreset(); {busy}; l.select_profile(1)')
            result=subprocess.run([sys.executable,'-c',code],capture_output=True,text=True)
            self.assertLess(result.returncode,0,result.stdout+result.stderr)
            self.assertIn('assert',result.stderr.lower())

    def test_blockpool_expand_uses_selected_unit(self):
        for title in (0,1):
            self.lib.dreset();self.lib.select_profile(title)
            self.assertEqual(self.lib.expand_selected(),0)

    def test_628_selected_unit_direct_record_type_alias_and_errors(self):
        for title in (0,1):
            self.lib.dreset();self.lib.select_profile(title)
            error,a=self.alloc(type=3,unit=title)
            self.assertEqual(error,0)
            base=0x880000000
            self.assertEqual(self.lib.map_direct2(base,0x4000,2,0x33,21<<24,a.start,0),0)
            self.assertEqual(self.lib.attr_kind(base),1) # DIRECT, not flexible
            self.assertEqual(self.lib.mtype_of(base),2)
            self.assertEqual(self.lib.request().contents.flags&0xff000000,21<<24)
            self.assertEqual(self.mmap(base=base+0x100000,unit=title,pos=a.start),0)
            self.assertEqual(self.lib.live_objects(),1) # same per-type backing
            self.assertEqual(self.lib.map_direct2(base,0x4000,-1,3,0,a.start,0),0)
            self.assertEqual(self.lib.mtype_of(base),-1)
            # Same ASSUMED private Sony bit as 477, without publishing a descriptor.
            self.assertEqual(self.lib.map_direct2(base,0x4000,-1,0x30,0x15800011,a.start,0),0)
            self.assertEqual(self.lib.attrs(base),0x30)
            for length,typ,prot,flags,token,expected in (
                    (0,-1,3,0,a.start,errno.EINVAL),
                    (0x4000,-2,3,0,a.start,errno.EINVAL),
                    (0x4000,11,3,0,a.start,errno.EINVAL),
                    (0x4000,-1,0x80,0,a.start,errno.EINVAL),
                    (0x4000,-1,3,2,a.start,errno.EINVAL),
                    (0x4000,-1,3,0,a.start+1,errno.EINVAL),
                    (0x4000,-1,3,0,0x10000000,errno.EACCES)):
                self.assertEqual(self.lib.map_direct2(base,length,typ,prot,flags,token,0),expected)
            self.assertEqual(self.lib.map_direct2(base,0x4000,-1,3,0,a.start,errno.ENOMEM),errno.ENOMEM)
            self.assertEqual(self.lib.charged(),0)
            # kern_mmap parity with 477: a missing hint or one inside the
            # potential heap [0, 32 GiB) moves past it; a higher hint stays.
            for hint,want in ((0,0x800000000),(0x100000000,0x800000000),(0x900000000,0x900000000)):
                self.assertEqual(self.lib.map_direct2(hint,0x4000,-1,3,0,a.start,0),0)
                self.assertEqual(self.lib.request().contents.hint,want,hex(hint))
            # kern_mmap's alignment rule applies to MAP_FIXED too.
            for exponent,expected in ((5,errno.EINVAL),(11,errno.EINVAL),(1,0),(14,0)):
                self.assertEqual(self.lib.map_direct2(base,0x4000,-1,3,0x10|exponent<<24,a.start,0),
                                 expected,exponent)

    def test_title_direct_fixed_replacement_only_refunds_flexible(self):
        self.lib.select_profile(1)
        error,a=self.alloc(unit=1)
        self.assertEqual(error,0)
        base=0x880000000
        for direct2 in (False,True):
            self.assertEqual(self.lib.probe(base,0x8000,3,0x1002,-1,0,base,0),0)
            self.assertEqual(self.lib.charged(),0x8000)
            if direct2:
                self.assertEqual(self.lib.map_direct2(base,0x4000,-1,3,0x10,a.start,0),0)
            else:
                self.assertEqual(self.mmap(base=base,flags=0x11,unit=1,pos=a.start),0)
            self.assertEqual(self.lib.attr_kind(base),1)
            self.assertEqual(self.lib.charged(),0x4000)
            self.assertEqual(self.lib.unmap_probe(base,0x8000,0),0)
            self.assertEqual(self.lib.charged(),0)

    def test_interrupted_gate_does_not_carve_direct_memory(self):
        self.lib.gate_fault(85)
        error, _ = self.alloc()
        self.assertEqual(error, 85)
        self.assertEqual(self.lib.live_objects(), 0)
        self.lib.gate_fault(0)
        self.assertEqual(self.available()[1].size, 0x30000000)

    def test_release_rechecks_fork_gate_after_object_revoke(self):
        base, page = 0x880000000, 0x4000
        for error in (0, errno.EINTR, 85):
            for command in (0x80108002, 0x80108015):
                with self.subTest(error=error, command=command):
                    self.lib.dreset()
                    self.assertEqual(self.alloc(type=3)[0], 0)
                    self.assertEqual(self.mmap(), 0)
                    self.lib.fork_during_revoke(base, error)
                    self.assertEqual(self.io(command, Release(0, page)), error)
                    self.assertEqual(self.lib.fork_waits(), 1)
                    self.assertEqual(self.lib.aspace_locked(), 0)
                    if error:
                        self.assertEqual(self.lib.mapped(base), 1)
                        self.assertEqual(self.lib.allocation_count(), 1)
                        self.assertEqual(self.lib.attrs(base), 0x30)
                    else:
                        self.assertEqual(self.lib.fork_revoke_order(), 121)
                        self.assertEqual(self.lib.gpu_repinned(), 0)
                        self.assertEqual((self.lib.child_mapped(), self.lib.child_attrs()), (1, 0x30))
                        self.assertEqual(self.lib.mapped(base), 0)
                        self.assertEqual(self.lib.allocation_count(), 0)

    def test_release_repeats_all_object_revokes_after_gate_wait(self):
        base, page = 0x880000000, 0x4000
        self.assertEqual(self.alloc(type=0)[0], 0)
        self.assertEqual(self.alloc(start=page, type=3)[0], 0)
        self.assertEqual(self.mmap(), 0)
        self.assertEqual(self.mmap(base=base+page, pos=page), 0)
        self.lib.fork_during_revoke(base, 0)
        self.assertEqual(self.release(0, 2*page), 0)
        # Both objects are revoked, gate sleep admits a repin, both again.
        self.assertEqual(self.lib.fork_revoke_order(), 11211)
        self.assertEqual(self.lib.gpu_repinned(), 0)
        self.assertEqual(self.lib.allocation_count(), 0)
        self.assertEqual(self.lib.mapped(base), 0)
        self.assertEqual(self.lib.mapped(base+page), 0)

    def test_blockpool_changes_recheck_fork_gate_after_revoke(self):
        base, block = 0x880000000, 0x10000
        for commit in (0, 1):
            for error in (0, errno.EINTR, 85):
                with self.subTest(commit=commit, error=error):
                    self.lib.dreset()
                    self.assertEqual(self.lib.expand_selected(), 0)
                    self.lib.pool_record(base, block, not commit)
                    self.lib.fork_during_revoke(base, error)
                    self.assertEqual(self.lib.pool_change(base, block, commit), error)
                    self.assertEqual(self.lib.fork_waits(), 1)
                    self.assertEqual(self.lib.aspace_locked(), 0)
                    old = 0 if commit else block
                    if error:
                        self.assertEqual(self.lib.count_calls(), 0)
                        self.assertEqual(self.lib.pool_committed(), old)
                    else:
                        self.assertEqual(self.lib.fork_revoke_order(), 121)
                        self.assertEqual(self.lib.gpu_repinned(), 0)
                        self.assertEqual(self.lib.child_pool(), old)
                        self.assertEqual(self.lib.pool_committed(), block if commit else 0)

    def test_device_contract_layout_commands_and_runner_anchor(self):
        sys.path.insert(0,str(REPO/'tools/contracts'))
        import contracts
        record=next(d for d in tomllib.loads((REPO/'contracts/orbis/devices.toml').read_text())['device']
                    if d['name']=='dmem')
        contracts.check_test('dmem',record['test'],str(REPO))
        layouts=tomllib.loads((REPO/'contracts/orbis/types.toml').read_text())['struct']
        sizes={s['name']:s['size'] for s in layouts}
        sizes['uint64_t']=8
        header=(REPO/'kernel/sys/compat/sce/sce_dmem.h').read_text()
        self.assertEqual(len(record['ioctl']),11)
        for command in record['ioctl']:
            self.assertEqual(command['size'],sizes[command['payload']])
            self.assertEqual((command['command']>>16)&0x1fff,command['size'])
            self.assertEqual(command['command']>>29,{'out':2,'in':4,'inout':6}[command['direction']])
            contracts.parse_fact(command['fact'])
            self.assertRegex(header,rf"SCE_DMEM_{command['name'].upper()}\s+0x{command['command']:x}UL")

    def test_blockpool_contract_commands_match_header(self):
        sys.path.insert(0,str(REPO/'tools/contracts'))
        import contracts
        record=next(d for d in tomllib.loads((REPO/'contracts/orbis/devices.toml').read_text())['device']
                    if d['name']=='blockpool')
        contracts.check_test('blockpool',record['test'],str(REPO))
        sizes={s['name']:s['size'] for s in
               tomllib.loads((REPO/'contracts/orbis/types.toml').read_text())['struct']}
        header=(REPO/'kernel/sys/compat/sce/sce_dmem.h').read_text()
        for command in record['ioctl']:
            self.assertEqual(command['size'],sizes[command['payload']])
            self.assertEqual((command['command']>>16)&0x1fff,command['size'])
            self.assertEqual(command['command']>>29,{'out':2,'in':4,'inout':6}[command['direction']])
            contracts.parse_fact(command['fact'])
            self.assertRegex(header,rf"SCE_BPOOL_{command['name'].upper()}\s+0x{command['command']:x}UL")

    def test_lp64_layout_and_zero_padding(self):
        self.assertEqual((C.sizeof(Allocate),C.alignment(Allocate)),(40,8))
        self.assertEqual([getattr(Allocate,n).offset for n,_ in Allocate._fields_],[0,8,16,24,32,36])
        self.assertEqual((C.sizeof(Release),Release.length.offset),(16,8))
        self.assertEqual([getattr(Available,n).offset for n,_ in Available._fields_],[0,8,16,24])
        self.assertEqual(C.sizeof(Available),32)
        for ty in (0,3,10,11):
            error,a=self.alloc(type=ty)
            self.assertEqual(a.pad,0xffffffff if ty==11 else 0)
            self.assertEqual(error,errno.EINVAL if ty==11 else 0)

    def test_ioctl_delivery_failure_rolls_back_only_tentative_allocation(self):
        self.assertEqual(self.alloc()[0],0)
        for partial in (1,2):
            for _ in range(3):
                a=Allocate(0,0x30000000,0x30000000-0x4000,0,0,0xffffffff)
                self.lib.copy_faults(0,partial)
                self.assertEqual(self.io(0xc0288001,a),errno.EFAULT)
                self.assertEqual(self.lib.allocation_count(),1)
                self.lib.copy_faults(0,0)
                error,av=self.available()
                self.assertEqual((error,av.start,av.size),(0,0x4000,0x30000000-0x4000))
        # Copyin succeeds but delivery fails even for a sign-extended command.
        self.lib.copy_faults(0,1)
        self.assertEqual(self.io(0xffffffffc0288001,Allocate(0,0x30000000,0x4000,0,0,0)),errno.EFAULT)
        self.lib.copy_faults(0,0)
        before=self.lib.copyout_count()
        error,a=self.alloc(length=0x30000000-0x4000)
        self.assertEqual((error,self.lib.local_offset(a.start),a.pad),(0,0x4000,0))
        self.assertEqual(a.start,0x4000)  # failed delivery returns the token range too
        self.assertEqual(self.lib.copyout_count(),before+1)  # no trailing sys_ioctl copyout
        error, av = self.available()
        self.assertEqual((error, av.size), (errno.ENOMEM, 0xffffffffffffffff))

    def test_av_capture_main_allocation_protect_map_release(self):
        # READ NPXS21003 +5c70..5d52, libkernel_sys +18200/+19440.
        # Its mandatory 24 MiB main allocation formerly returned ENOTTY.
        base, length = 0x880000000, 0x1800000
        for _ in range(3):
            a = Allocate(0, 0, length, 0x4000, 0, 0xffffffff)
            before = self.lib.copyout_count()
            self.assertEqual(self.io(0xc0288011, a), 0)
            self.assertEqual((a.start, a.end, a.pad), (0, 0, 0))
            self.assertEqual(self.lib.copyout_count(), before + 1)
            self.assertEqual(self.io(0xc018800f, Protect(a.start, 0x4000, 0, 0x11)), 0)
            self.assertEqual(self.lib.device_prot(a.start), 0x11)
            self.assertEqual(self.lib.probe(base, length, 3, 1, 10, a.start, base, 0), 0)
            self.assertEqual(self.lib.name_probe(base, length, b'av-capture-regression'), 0)
            self.assertEqual(self.lib.unmap_probe(base, length, 0), 0)
            self.assertEqual(self.release(a.start, length), 0)
            self.assertEqual(self.lib.allocation_count(), 0)
        # Main and ranged allocations share capacity and cannot overlap.
        self.assertEqual(self.alloc(length=0x4000)[0], 0)
        a = Allocate(0, 0, 0x30000000 - 0x4000, 0x4000, 0, 0)
        self.assertEqual(self.io(0xc0288011, a), 0)
        self.assertEqual(a.start, 0x4000)
        self.assertEqual(self.io(0xc0288011, Allocate(0, 0, length, 0x4000, 0, 0)), errno.EAGAIN)
        error, av = self.available()
        self.assertEqual((error, av.size), (errno.ENOMEM, 0xffffffffffffffff))

    def test_miniapp_allocation_bounds_delivery_and_release(self):
        for command in (0xc0288010, 0xffffffffc0288010):
            a = Allocate(0x8000, 0x10000, 0x8000, 0x4000, 3, 0xffffffff)
            self.lib.copy_faults(0, 2)
            self.assertEqual(self.io(command, a), errno.EFAULT)
            self.lib.copy_faults(0, 0)
            self.assertEqual(self.lib.allocation_count(), 0)
            self.assertEqual(self.io(command, a), 0)
            self.assertEqual((a.start, a.pad), (0x8000, 0))
            self.assertEqual(self.mmap(pos=a.start, length=a.length), 0)
            self.assertEqual(self.io(0x80108015, Release(a.start, a.length)), 0)
        self.assertEqual(self.io(0xc0288010, Allocate(0, 0x8000, 0xc000, 0, 0, 0)), errno.EAGAIN)
        self.lib.native(1)
        self.assertEqual(self.io(0xc0288010, Allocate()), errno.EPERM)

    def test_main_allocation_delivery_faults_rollback_and_keep_existing_range(self):
        self.assertEqual(self.alloc()[0], 0)
        for command in (0xc0288011, 0xffffffffc0288011):
            for partial in (1, 2):
                a = Allocate(0, 0, 0x30000000 - 0x4000, 0x4000, 0, 0xffffffff)
                self.lib.copy_faults(0, partial)
                self.assertEqual(self.io(command, a), errno.EFAULT)
                self.assertEqual(self.lib.allocation_count(), 1)
                self.lib.copy_faults(0, 0)
                self.assertEqual(self.available()[1].size, 0x30000000 - 0x4000)
        a = Allocate(0, 0, 0x4000, 0x4000, 0, 0)
        self.assertEqual(self.io(0xc0288011, a), 0)
        self.assertEqual(a.start, 0x4000)

    def test_main_allocation_validation_and_transport_errors(self):
        for start, end, length, align, kind in (
            (0x4000, 0, 0x4000, 0x4000, 0), (0, 0x4000, 0x4000, 0x4000, 0),
            (0, 0, 0, 0x4000, 0), (0, 0, 1, 0x4000, 0),
            (0, 0, 0x4000, 0x6000, 0), (0, 0, 0x4000, 0x4000, 11),
        ):
            self.assertEqual(self.io(0xc0288011, Allocate(start, end, length, align, kind, 0)), errno.EINVAL)
        self.lib.copy_faults(1, 0)
        self.assertEqual(self.io(0xc0288011, Allocate()), errno.EFAULT)
        self.lib.copy_faults(0, 0)
        for error in (errno.EBADF, errno.EPERM):
            self.lib.ioctl_fault(error)
            self.assertEqual(self.io(0xc0288011, Allocate(0, 0, 0x4000, 0, 0, 0)), error)
        self.lib.ioctl_fault(0)
        self.assertEqual(self.io(0xc0288011, Allocate(0, 0, 0x4000, 0, 0, 0), 1), errno.EAGAIN)
        self.lib.native(1)
        self.assertEqual(self.io(0xc0288011, Allocate(0, 0, 0x4000, 0, 0, 0)), errno.EPERM)
        self.lib.native(0)
        self.assertEqual(self.lib.allocation_count(), 0)
        # Preserve native INOUT delivery for a different device with this number.
        a = Allocate()
        before = self.lib.copyout_count()
        self.assertEqual(self.io(0xc0288011, a, 13), 0)
        self.assertEqual((a.start, self.lib.copyout_count()), (0x1234, before + 1))

    def test_ioctl_copyin_and_descriptor_failures_do_not_allocate(self):
        self.lib.copy_faults(1,0)
        self.assertEqual(self.alloc()[0],errno.EFAULT)
        self.assertEqual(self.lib.ioctl_count(),0)
        self.lib.copy_faults(0,0)
        for error in (errno.EBADF,errno.EPERM):
            self.lib.ioctl_fault(error)
            self.assertEqual(self.alloc()[0],error)
        self.assertEqual(self.lib.allocation_count(),0)
        self.assertEqual(self.lib.copyout_count(),0)

    def test_ioctl_delegates_other_commands_and_devices(self):
        self.assertEqual(self.available()[0],0)
        self.assertEqual(self.lib.native_ioctl_count(),1)
        self.assertEqual(self.io(0x2000807f,C.c_uint64()),errno.ENOTTY)
        before=self.lib.copyout_count()
        error,a=self.alloc(unit=13)
        self.assertEqual((error,a.start),(0,0x1234))
        self.assertEqual(self.lib.copyout_count(),before+1)
        self.assertEqual(self.lib.allocation_count(),0)

    def test_direct_range_protection_and_scanin_registration_lifetime(self):
        base,length=0x880000000,0x600000
        error,a=self.alloc(length=length,align=0x200000,type=3)
        self.assertEqual(error,0)
        self.assertEqual(self.lib.probe(base,length,1,1|(21<<24),10,a.start,base,0),0)
        self.assertEqual(self.lib.name_probe(base,length,b'scanin-test'),0)
        self.assertEqual(self.lib.pin(0,base,length,a.start,3,0),errno.EACCES)
        arg=Protect(a.start,length,0,0x10)
        self.assertEqual(C.sizeof(arg),24)
        before=bytes(arg)
        self.assertEqual(self.io(0xc018800f,arg),0)
        self.assertEqual(bytes(arg),before)
        self.assertEqual(self.lib.attrs(base),0)  # distinct from GPU VA metadata
        self.assertEqual(self.lib.stored_name(base),b'scanin-test')
        self.assertEqual(self.lib.pin(0,base,length,a.start,3,0),0)
        self.assertEqual((self.lib.domain_refs(),self.lib.object_refs(3)),(1,3))
        self.assertEqual(self.release(a.start,length),errno.EBUSY)
        self.assertEqual(self.io(0xc018800f,Protect(a.start,length,0,0)),errno.EBUSY)
        self.assertEqual(self.io(0xc018800f,arg),0)  # same grant remains valid
        self.assertEqual(self.lib.unmap_probe(base,length,0),0)
        self.assertEqual(self.lib.object_refs(3),2)  # allocation still registered
        self.assertEqual(self.release(a.start,length),errno.EBUSY)
        self.lib.unpin(0)
        self.assertEqual((self.lib.domain_refs(),self.lib.object_refs(3)),(0,1))
        self.assertEqual(self.release(a.start,length),0)
        self.assertEqual(self.lib.allocation_count(),0)

    def test_protection_validation_partial_ranges_and_owner_policy(self):
        self.assertEqual(self.alloc(length=0x10000,type=3)[0],0)
        for arg,code in [(Protect(1,0x4000,0,0x10),errno.EINVAL),
                         (Protect(0,0,0,0x10),errno.EINVAL),
                         (Protect(0,0x1000,0,0x10),errno.EINVAL),
                         (Protect(2**64-0x4000,0x8000,0,0x10),errno.EINVAL),
                         (Protect(0,0x14000,0,0x10),errno.EACCES),
                         (Protect(0,0x4000,1234,0x10),errno.ESRCH),
                         (Protect(0,0x4000,-1,0x10),errno.EINVAL),
                         (Protect(0,0x4000,0,0x40),errno.EOPNOTSUPP)]:
            self.assertEqual(self.io(0xc018800f,arg),code)
            self.assertEqual(self.lib.device_prot(0),0)
            self.assertEqual(self.lib.allocation_count(),1)
        self.assertEqual(self.io(0xc018800f,Protect(0x4000,0x8000,0,0x10)),0)
        self.assertEqual([self.lib.device_prot(i) for i in (0,0x4000,0xc000)], [0,0x10,0])
        self.assertEqual(self.io(0xc018800f,Protect(0x8000,0x4000,0,0)),0)
        self.assertEqual([self.lib.device_prot(i) for i in (0x4000,0x8000,0xc000)],[0x10,0,0])
        self.assertEqual(self.release(0,0x10000),0)
        self.assertEqual(self.alloc(length=0x10000)[0],0)
        self.assertEqual(self.lib.device_prot(0),0)  # no permissions on reuse

    def test_registration_validates_backing_offsets_coverage_and_type(self):
        base,alias=0x880000000,0x990000000
        self.assertEqual(self.alloc(length=0x10000,type=3)[0],0)
        self.assertEqual(self.io(0xc018800f,Protect(0,0x10000,0,0x10)),0)
        self.assertEqual(self.mmap(base,length=0x10000),0)
        for args,code in [((0,base,0x10000,0,0,0),errno.EACCES),
                          ((0,base,0x10000,0,3,1),errno.EINVAL),
                          ((0,base,0x10000,0,3,3),errno.EINVAL),
                          ((0,base+1,0x4000,0,3,0),errno.EINVAL),
                          ((0,base,0x14000,0,3,0),errno.EACCES),
                          ((0,alias,0x10000,0,3,0),errno.EFAULT),
                          ((0,base,0x4000,0x4000,3,0),errno.EFAULT)]:
            self.assertEqual(self.lib.pin(*args),code)
            self.assertEqual(self.lib.domain_refs(),0)
            self.assertEqual(self.lib.object_refs(3),2)
        self.assertEqual(self.lib.pin(0,base+0x4000,0x8000,0x4000,3,0),0)
        self.assertEqual(self.lib.pin(1,base+0x8000,0x4000,0x8000,3,0),0)
        self.assertEqual(self.release(0,0x4000),0)
        self.assertEqual(self.release(0xc000,0x4000),0)
        self.lib.unpin(0)
        self.assertEqual(self.release(0x4000,0x4000),0)
        self.assertEqual(self.release(0x8000,0x4000),errno.EBUSY)
        self.lib.unpin(1)
        self.assertEqual(self.release(0x8000,0x4000),0)
        self.assertEqual(self.lib.domain_refs(),0)

    def test_init_units_open_mode_and_pool_policy(self):
        for unit in range(3):
            self.assertEqual(self.lib.dopen(unit,3),0)
            self.assertEqual(self.lib.dopen(unit,1),errno.EACCES)
            self.assertEqual(self.lib.dopen(unit,2),errno.EACCES)
            size=C.c_uint64(~0)
            self.assertEqual(self.io(0x4008800a,size,unit),0)
            self.assertEqual(size.value,0x30000000 if unit==0 else 0)
        for unit in (1,2):
            self.assertEqual(self.alloc(unit=unit)[0],errno.EAGAIN)
            error,av=self.available(unit=unit)
            self.assertEqual((error,av.size),(errno.ENOMEM,0xffffffffffffffff))
        self.assertEqual(self.lib.pool_select(-1),0)
        for value in (-2,0,1,2,3,2**31-1): self.assertEqual(self.lib.pool_select(value),errno.EPERM)
        self.assertEqual(self.io(0x80108015,Release(0,0x4000)),errno.ENOENT)

    def test_empty_available_preserves_entire_output_and_guards(self):
        class Guarded(C.Structure):
            _fields_ = [('pre', C.c_uint64), ('arg', Available), ('post', C.c_uint64)]
        for start, end, align, fill in ((0, 0x4000, 0x4000, True),
                                       (0x4000, 0x8000, 0x10000, False),
                                       (0x8000, 0x4000, 0, False)):
            with self.subTest(start=start, end=end, align=align):
                self.lib.dreset()
                if fill:
                    self.assertEqual(self.alloc(length=0x4000)[0], 0)
                buf = Guarded(17, Available(start, end, align, 0xa5a5a5a5a5a5a5a5), 19)
                before, copies = bytes(buf), self.lib.copyout_count()
                self.assertEqual(self.io(0xc0208016, buf.arg), errno.ENOMEM)
                self.assertEqual(bytes(buf), before)
                self.assertEqual(self.lib.copyout_count(), copies)

    def test_ordinary_holes_do_not_mutate_live_backing_or_partial_coverage(self):
        base, page = 0x880000000, 0x4000
        self.assertEqual(self.alloc(start=page, length=2*page, type=3)[0], 0)
        self.assertEqual(self.mmap(pos=page, length=2*page), 0)
        copies, removes = self.lib.copyout_count(), self.lib.removal_count()
        # A leading hole with live overlap retains the existing atomic refusal.
        for start, length in ((0, 2*page), (2*page, 2*page)):
            self.assertEqual(self.release(start, length), errno.EACCES)
        # A true hole succeeds without GPU waits, VM changes or diagnostics.
        self.lib.fork_during_revoke(base, 0)
        for start in (0, 3*page):
            self.assertEqual(self.release(start, page), 0)
        self.assertEqual(self.lib.fork_revoke_order(), 0)
        self.assertEqual(self.lib.fork_waits(), 0)
        self.assertEqual(self.lib.removal_count(), removes)
        self.assertEqual(self.lib.copyout_count(), copies)
        self.assertEqual(self.lib.allocation_count(), 1)
        self.assertEqual(self.lib.mapped(base), 1)
        self.assertEqual(self.lib.attrs(base), 0x30)

    def test_checked_release_hole_partial_atomicity_and_covered_alias_revocation(self):
        # MEASURED s02_dmem D5 hole; ASSUMED partial-range atomicity.
        self.assertEqual(self.io(0x80108015,Release(0,0x4000)),errno.ENOENT)
        error,a=self.alloc(length=0x8000,type=3)
        self.assertEqual(error,0)
        self.assertEqual(self.mmap(length=0x8000,pos=a.start),0)
        self.assertEqual(self.mmap(base=0x990000000,length=0x8000,pos=a.start),0)
        removes=self.lib.removal_count()
        self.assertEqual(self.io(0x80108015,Release(a.start,0xc000)),errno.ENOENT)
        self.assertEqual(self.lib.removal_count(),removes)
        self.assertEqual(self.lib.mapped(0x880000000),1)
        self.assertEqual(self.lib.mapped(0x990000000),1)
        self.assertEqual(self.io(0xc0208004,GetType(a.start)),0)
        # Covered-range revoke errors keep ordinary Release's errno.
        self.lib.probe(0,0x4000,3,0x1000,-1,0,0x880100000,errno.EACCES)
        self.assertEqual(self.io(0x80108015,Release(a.start,0x8000)),errno.EACCES)
        self.assertEqual(self.lib.mapped(0x880000000),1)
        self.lib.probe(0,0x4000,3,0x1000,-1,0,0x880100000,errno.EBUSY)
        self.assertEqual(self.io(0x80108015,Release(a.start,0x8000)),errno.EBUSY)
        self.lib.probe(0,0x4000,3,0x1000,-1,0,0x880100000,0)
        self.assertEqual(self.io(0x80108015,Release(a.start,0x8000)),0)
        self.assertEqual(self.lib.mapped(0x880000000),0)
        self.assertEqual(self.lib.mapped(0x990000000),0)
        self.assertGreater(self.lib.removal_count(),removes)
        self.assertEqual(self.io(0xc0208004,GetType(a.start)),errno.ENOENT)
        self.assertEqual(self.release(a.start,0x8000),0)
        for start,length in ((1,0x4000),(0,0),(0,0x1000)):
            self.assertEqual(self.io(0x80108015,Release(start,length)),errno.EINVAL)

    def test_direct_query_containing_next_none_flags_size_and_nested_fault(self):
        error,a=self.alloc(start=0x10000,length=0x10000,type=3)
        self.assertEqual(error,0)
        info=Info()
        q=Query(0,1,0,0,a.start+0x4000,C.addressof(info),24)
        # MEASURED s02_dmem D5: flag one includes the containing allocation.
        self.assertEqual(self.io(0x80288012,q),0)
        self.assertEqual((info.start,info.end,info.type,info.pad),
                         (a.start,a.start+0x10000,3,0))
        q.token=0
        self.assertEqual(self.io(0x80288012,q),0) # ASSUMED next above
        self.assertEqual(info.start,a.start)
        q.flags=0
        self.assertEqual(self.io(0x80288012,q),errno.EACCES)
        q.flags=1; q.token=a.start+0x10000
        self.assertEqual(self.io(0x80288012,q),errno.EACCES)
        q.token=a.start
        for flags in (2,3,0xffffffff):
            q.flags=flags
            self.assertEqual(self.io(0x80288012,q),errno.EINVAL)
        q.flags=0
        for size in (0,23,25,72,2**64-1):
            q.size=size
            self.assertEqual(self.io(0x80288012,q),errno.EINVAL)
        q.size=24; q.info=0
        self.assertEqual(self.io(0x80288012,q),errno.EFAULT)
        q.info=C.addressof(info)
        self.lib.copy_faults(0,1)
        self.assertEqual(self.io(0x80288012,q),errno.EFAULT)
        self.lib.copy_faults(0,0)
        self.assertEqual(self.io(0x80288012,q),0)

    def test_gap_first_fit_largest_ties_and_unaligned_search_start(self):
        self.assertEqual(self.lib.local_offset(self.alloc(start=0x1000)[1].start),0x4000)
        self.assertEqual(self.lib.local_offset(self.alloc(start=0x10000)[1].start),0x10000)
        error,av=self.available(end=0x20000)
        self.assertEqual((error,av.start,av.size),(0,0x14000,0xc000))
        middle=self.alloc(end=0x20000,length=0x8000)[1].start
        self.assertEqual(self.lib.local_offset(middle),0x8000)
        # [0,0x4000) and [0x14000,0x18000) tie; select the lowest.
        error,av=self.available(end=0x18000)
        self.assertEqual((error,av.start,av.size),(0,0,0x4000))
        self.assertEqual(self.release(start=middle,length=0x8000),0)
        self.assertEqual(self.lib.local_offset(self.alloc(start=1,align=0x10000)[1].start),0x20000)

    def test_arithmetic_and_rejections_do_not_mutate_allocations(self):
        for args in (dict(length=0),dict(length=0x1000),dict(align=0x1000),dict(align=0xc000),
                     dict(align=1<<63),dict(start=1<<63),dict(end=2**64-1),dict(type=11)):
            self.assertEqual(self.alloc(**args)[0],errno.EINVAL)
        for args in (dict(length=8<<30),dict(start=(1<<63)-1),dict(start=0x30000000),
                     dict(align=1<<62,start=1),dict(start=0x8000,end=0x4000)):
            self.assertEqual(self.alloc(**args)[0],errno.EAGAIN)
        self.assertEqual(self.lib.allocation_count(),0)
        for start,length in ((0,0),(1,0x4000),(0,0x1000),(2**64-0x4000,0x8000),
                             (0x30000000,0x4000),(0,2**64-0x4000)):
            self.assertEqual(self.release(start,length),errno.EACCES if (start,length)==(0x30000000,0x4000) else errno.EINVAL)
        self.assertEqual(self.release(),0) # MEASURED ordinary holes are no-ops

    def test_mapping_coverage_original_alignment_and_types(self):
        self.assertEqual(self.mmap(),errno.EACCES)
        self.assertEqual(self.alloc(length=0x8000)[0],0)
        self.assertEqual(self.alloc(start=0x8000,length=0x4000,type=3)[0],0)
        for params in (dict(length=1),dict(pos=1),dict(pos=-0x4000),dict(flags=0),
                       dict(flags=2),dict(flags=3),dict(length=0x10000),dict(length=0xc000),
                       dict(unit=1)):
            self.assertEqual(self.mmap(**params),errno.EACCES if params in (dict(pos=-0x4000),dict(length=0x10000),dict(length=0xc000),dict(unit=1)) else errno.EINVAL)
        self.assertEqual(self.mmap(length=0x8000,flags=1|(21<<24)),0)
        self.assertEqual(self.lib.attr_kind(0x880000000),1)
        self.assertEqual(self.lib.raw_callback(),errno.EPERM) # no transaction admission
        self.assertEqual(self.lib.object_refs(0),2)
        self.assertEqual(self.lib.object_attr(0),0)
        self.assertEqual(self.lib.object_colored(0),1)
        self.assertEqual(self.mmap(base=0x990000000,pos=0x8000),0)
        self.assertEqual(self.lib.object_attr(3),1)
        self.assertEqual(self.lib.object_colored(3),1)

    def test_private_gpu_only_mapping_and_allocation_lifetime(self):
        base,length,flags=0xffc000000,0x1000000,0x15800011
        error,a=self.alloc(end=0x500000000,length=length,align=0x200000,type=10)
        self.assertEqual((error,a.start),(0,0))
        self.assertEqual(self.lib.probe(base,length,0x30,flags,10,a.start,base,0),0)
        request=self.lib.request().contents
        self.assertEqual((request.hint,request.length,request.prot,request.flags,request.pos),
                         (base,length,0,0x15000011,a.start))
        self.assertEqual((self.lib.attr_kind(base),self.lib.attrs(base)),(1,0x30))
        self.assertEqual((self.lib.allocation_count(),self.lib.object_refs(10)),(1,2))
        self.assertEqual(self.lib.unmap_probe(base,length,0),0)
        self.assertEqual((self.lib.attr_kind(base),self.lib.object_refs(10)),(-1,1))
        self.assertEqual(self.available()[1].size,0x30000000-length)
        # Release with a live GPU-only alias must revoke it and its metadata.
        self.assertEqual(self.lib.probe(base,length,0x30,flags,10,a.start,base,0),0)
        self.assertEqual(self.release(a.start,length),0)
        self.assertEqual((self.lib.mapped(base),self.lib.attr_kind(base)),(0,-1))
        self.assertEqual(self.available()[1].size,0x30000000)

    def test_private_mode_file_admission_and_failed_fixed_replacement(self):
        base,length=0xffc000000,0x1000000
        self.assertEqual(self.alloc(length=length,type=10)[0],0)
        self.assertEqual(self.lib.probe(base,length,0x33,0x11,10,0,base,0),0)
        for fd,flags in ((-1,0x15801012),(7,0x15800011),(-1,0x15800111),
                         (-1,0x15800400),(10,0x15801011)):
            self.assertEqual(self.lib.probe(base,length,0x30,flags,fd,0,base,0),errno.EINVAL)
            self.assertEqual((self.lib.mapped(base),self.lib.attrs(base),self.lib.object_refs(10)),
                             (1,0x30,2))
        # kern_mmap's held file check: regular files, other devices, revoked
        # devices, non-vnodes and absent vnodes all fail closed without refs.
        for args in ((1,1,0,0),(1,2,-1,0),(1,2,-2,0),(0,2,0,0),(1,2,0,1)):
            self.assertEqual(self.lib.check_file(*args),errno.EINVAL)
        for unit in range(3):
            self.assertEqual(self.lib.check_file(1,2,unit,0),0)
        # Valid dmem still has its normal allocation, class and offset checks.
        for flags,pos in ((0x15800012,0),(0x15800011,1),(0x15800011,length)):
            self.assertEqual(self.lib.probe(base,length,0x30,flags,10,pos,base,0),errno.EACCES if pos==length else errno.EINVAL)
            self.assertEqual(self.lib.object_refs(10),2)
        self.assertEqual(self.lib.probe(base,length,0x10,0x15800011,10,0,base,0),0)
        self.assertEqual((self.lib.attrs(base),self.lib.object_refs(10)),(0x10,2))
        self.assertEqual(self.lib.probe(base,length,3,0x1012,-1,0,base,0),0)
        self.assertEqual((self.lib.attr_kind(base),self.lib.object_refs(10)),(-1,1))
        self.assertEqual(self.release(0,length),0)
        self.assertEqual(self.lib.mapped(base),1)  # replaced anonymous range survives release

    def test_private_mode_alignment_field_is_forwarded_unsigned(self):
        self.assertEqual(self.alloc()[0],0)
        for exponent in (21,64,128,255):
            flags=(exponent<<24)|0x800001
            self.assertEqual(self.lib.probe(0,0x4000,0x30,C.c_int(flags).value,10,0,
                                           0x880000000,errno.EINVAL if exponent>=64 else 0),
                             errno.EINVAL if exponent>=64 else 0)
            self.assertEqual(C.c_uint(self.lib.request().contents.flags).value,
                             (exponent<<24)|1)

    def test_alias_refcounts_unmap_and_final_domain_drop(self):
        self.alloc(length=0xc000)
        for base in (0x880000000,0x990000000): self.assertEqual(self.mmap(base,length=0xc000),0)
        self.assertEqual(self.lib.object_refs(0),3)
        self.assertEqual(self.lib.unmap_probe(0x880004000,0x4000,0),0)
        self.assertEqual(self.lib.object_refs(0),4) # map split references same object
        self.assertEqual(self.lib.allocation_count(),1)
        self.lib.drop_domain()
        self.assertEqual(self.lib.live_objects(),1) # VM still owns three refs
        self.assertEqual(self.available()[1].size,0x30000000)
        # The same unit fd resolves the new domain, not the retained VM object.
        self.assertEqual(self.mmap(base=0xaa0000000),errno.EACCES)
        self.assertEqual(self.lib.unmap_probe(0x880000000,0xc000,0),0)
        self.assertEqual(self.lib.unmap_probe(0x990000000,0xc000,0),0)
        self.assertEqual(self.lib.live_objects(),0)

    def test_release_partial_all_aliases_then_pages_and_metadata(self):
        base,alias=0x880000000,0x990000000
        self.alloc(length=0x10000)
        self.assertEqual(self.mmap(base,length=0x10000),0)
        self.assertEqual(self.mmap(alias,length=0x8000,pos=0x4000),0)
        self.assertEqual(self.lib.name_probe(base,0x10000,b'direct'),0)
        self.assertEqual(self.release(0x4000,0x8000),0)
        for va in (base+0x4000,base+0x8000,alias,alias+0x4000):
            self.assertEqual(self.lib.mapped(va),0)
            self.assertEqual(self.lib.stored_name(va),b'')
        for va in (base,base+0xc000):
            self.assertEqual(self.lib.mapped(va),1)
            self.assertEqual(self.lib.stored_name(va),b'direct')
            self.assertEqual(self.lib.attrs(va),0x30)
        self.assertEqual(self.lib.allocation_count(),2)
        self.assertEqual(self.lib.removal_count(),1)
        self.assertEqual(self.lib.local_offset(self.alloc(length=0x8000)[1].start),0x4000)

    def test_mmap_rollback_and_revoke_failure_never_reuses_live_allocations(self):
        base=0x880000000
        self.alloc(length=0xc000)
        for fail in ((1,0),(0,1)):
            self.lib.fail_object(*fail)
            self.assertEqual(self.mmap(),errno.ENOMEM if fail[0] else errno.EINVAL)
            self.assertEqual(self.lib.live_objects(),0)
            self.assertEqual(self.lib.attr_kind(base),-1)
        self.lib.fail_object(0,0)
        self.lib.fail_after_delete()
        self.assertEqual(self.mmap(error=errno.ENOMEM),errno.ENOMEM)
        self.assertEqual(self.lib.object_refs(0),1) # callback reference rolled back
        self.assertEqual(self.lib.attr_kind(base),-1)
        self.assertEqual(self.mmap(length=0xc000),0)
        self.lib.probe(0,0x4000,3,0x1000,-1,0,base+0x100000,errno.EBUSY)
        self.assertEqual(self.release(0,0xc000),errno.EBUSY)
        self.assertEqual(self.lib.allocation_count(),1)
        self.assertEqual(self.lib.removal_count(),0)
        self.assertEqual(self.lib.mapped(base),1)
        self.assertEqual(self.available()[1].start,0xc000)

    def test_fixed_replacement_keeps_only_surviving_direct_aliases(self):
        base,alias=0x880000000,0x990000000
        self.alloc(length=0xc000)
        self.assertEqual(self.mmap(base,length=0xc000),0)
        self.assertEqual(self.mmap(alias,length=0xc000),0)
        self.assertEqual(self.lib.name_probe(base,0xc000,b'old'),0)
        self.assertEqual(self.lib.probe(base+0x4000,0x4000,3,0x1010,-1,0,base+0x4000,0),0)
        self.lib.fail_after_delete()
        self.assertEqual(self.lib.probe(base+0x8000,0x4000,3,0x1010,-1,0,base+0x8000,errno.ENOMEM),errno.ENOMEM)
        self.assertEqual(self.lib.attr_kind(base),1)
        self.assertEqual(self.lib.stored_name(base),b'old')
        self.assertEqual(self.lib.attr_kind(base+0x8000),-1)
        self.lib.probe(0,0x4000,3,0x1000,-1,0,base+0x100000,0)
        self.assertEqual(self.release(0,0xc000),0)
        self.assertEqual(self.lib.mapped(base),0)
        self.assertEqual(self.lib.mapped(alias),0)
        self.assertEqual(self.lib.mapped(base+0x4000),1)  # unrelated replacement survives
        self.assertEqual(self.lib.allocation_count(),0)

    def test_adjacent_same_type_allocations_share_one_lazy_object(self):
        self.assertEqual(self.alloc(length=0x4000,type=10)[0],0)
        self.assertEqual(self.alloc(length=0x4000,type=10)[0],0)
        self.assertEqual(self.lib.live_objects(),0)
        self.assertEqual(self.mmap(length=0x8000),0)
        self.assertEqual(self.mmap(base=0x990000000,pos=0x4000),0)
        self.assertEqual(self.lib.live_objects(),1)
        self.assertEqual(self.lib.object_refs(10),3)
        self.assertEqual(self.lib.object_attr(10),0)
        # An alias whose VA/offset differ modulo 2 MiB keeps colour zero.
        self.assertEqual(self.lib.object_colored(10),1)

    def test_pool_memory_is_neither_mappable_nor_releasable(self):
        self.assertEqual(self.alloc(length=0x4000)[0],0)
        self.assertEqual(self.lib.pool_carve(0x10000,0x10000),0x10000)
        self.assertEqual(self.lib.pool_carve(0x4000,0x4000+1),-errno.EINVAL)
        self.assertEqual(self.mmap(pos=0x10000,length=0x10000),errno.EINVAL)
        self.assertEqual(self.mmap(pos=0,length=0x14000),errno.EACCES)
        self.assertEqual(self.release(0x10000,0x4000),errno.EINVAL)
        self.assertEqual(self.release(0,0x14000),errno.EACCES)
        self.assertEqual(self.lib.allocation_count(),2)
        err,av=self.available(start=0x10000)
        self.assertEqual((err,av.start),(0,0x20000))
        self.assertEqual(self.release(0,0x4000),0)
        self.assertEqual(self.lib.allocation_count(),1)

    def test_released_tokens_stay_bounded_across_images_and_pool_expansion(self):
        for _ in range(4):
            error,a=self.alloc(length=0x30000000)
            self.assertEqual((error,a.start),(0,0))
            self.assertEqual(self.release(a.start,a.length),0)
            self.lib.drop_domain()
        error,a=self.alloc(length=0x100000,align=0x100000)
        self.assertEqual((error,a.start),(0,0))
        self.assertEqual(self.lib.pool_carve(0x100000,0x100000),0x100000)
        self.assertEqual(self.mmap(pos=0x100000,length=0x10000),errno.EINVAL)
        self.assertEqual(self.release(0x100000,0x10000),errno.EINVAL)

    def test_native_entry_rejection_with_inherited_fd(self):
        self.alloc(); self.mmap()
        self.lib.native(1)
        for flags in (1,2,3): self.assertEqual(self.lib.dopen(0,flags),errno.EPERM)
        self.assertEqual(self.io(0x4008800a,C.c_uint64()),errno.EPERM)
        self.assertEqual(self.io(0x2000807f,C.c_uint64()),errno.EPERM)
        for cmd,arg in ((0x4008800a,C.c_uint64()), (0xc0288001,Allocate()),
                        (0xc0288011,Allocate(0,0,0x4000,0x4000,0,0))):
            self.assertEqual(self.lib.native_dio(0,cmd,C.byref(arg)),errno.EPERM)
        self.assertEqual(self.mmap(base=0x990000000),errno.EPERM)
        self.assertEqual(self.lib.raw_callback(),errno.EPERM)
        self.assertEqual(self.lib.object_refs(0),2)

    def test_registration_failure_rolls_back_all_nodes(self):
        for fail in (0,1,2):
            self.assertEqual(self.lib.registration(fail),errno.ENOMEM)
            self.assertEqual(self.lib.node_count(),0)
        self.assertEqual(self.lib.registration(-1),0)
        self.assertEqual(self.lib.node_count(),3)
        self.lib.unregister()
        self.assertEqual(self.lib.node_count(),0)


if __name__=='__main__': unittest.main()
