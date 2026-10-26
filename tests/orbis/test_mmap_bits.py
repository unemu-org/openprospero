"""Host execution of production 477/73/74/588 with FreeBSD VM/copy calls doubled.
These tests establish translation, delegation and metadata. An interval-map double
models FIXED deletion before insertion failure; it does not simulate VM placement.
"""
import ctypes as C
import errno
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
SHIM = r"""
#include <errno.h>
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#include <sys/queue.h>
#ifndef TAILQ_FOREACH_SAFE
#define TAILQ_FOREACH_SAFE(v,h,f,n) \
 for ((v)=TAILQ_FIRST(h); (v) && ((n)=TAILQ_NEXT(v,f),1); (v)=(n))
#endif
#define nitems(x) (sizeof(x)/sizeof((x)[0]))
#define MAX(x,y) ((x)>(y)?(x):(y))
#define MIN(x,y) ((x)<(y)?(x):(y))
#define VM_PROT_NONE 0
#define roundup2(x,y) (((x)+((y)-1))&(~((y)-1)))
#define rounddown2(x,y) ((x)&(~((y)-1)))
#define SCE_PAGE_SHIFT 14
#define SCE_PAGE_SIZE (1UL<<14)
#define SCE_PAGE_MASK (SCE_PAGE_SIZE-1)
#define NBPDR (1UL<<21)
#define PDRSHIFT 21
#define PROT_NONE 0
#define PROT_READ 1
#define PROT_WRITE 2
#define PROT_EXEC 4
#define PROT_MAX(p) ((p) << 16)
/* FreeBSD stable/15 values, not the host platform's sys/mman.h. */
#define MAP_SHARED 1
#define MAP_PRIVATE 2
#define MAP_FIXED 0x10
#define MAP_HASSEMAPHORE 0x200
#define MAP_STACK 0x400
#define MAP_NOSYNC 0x800
#define MAP_ANON 0x1000
#define MAP_GUARD 0x2000
#define MAP_EXCL 0x4000
#define MAP_NOCORE 0x20000
#define MAP_PREFAULT_READ 0x40000
#define MAP_32BIT 0x80000
#define MAP_ALIGNMENT_SHIFT 24
#define MAP_ALIGNED(x) ((x)<<24)
#define MAP_ALIGNMENT_MASK 0xff000000U
#define MAP_ALIGNED_SUPER MAP_ALIGNED(1)
#define M_WAITOK 1
#define M_ZERO 2
#define M_SCE_DYNLIB 0
#define MALLOC_DECLARE(x)
static int vm_locks_held;
static void *kmalloc(size_t n, int type, int flags) {
 if((flags & M_WAITOK) && vm_locks_held) abort();
 (void)type; return flags & M_ZERO ? calloc(1,n) : malloc(n);
}
static void kfree(void *p, int type) { (void)type; free(p); }
#define malloc(n,t,f) kmalloc(n,t,f)
#define free(p,t) kfree(p,t)
typedef uintptr_t vm_offset_t;
struct sx { int locked; };
static void sx_xlock(struct sx *s) { if(s->locked) abort(); s->locked=1; }
#define SA_XLOCKED 1
#define sx_assert(s,a) do { (void)(a); if(!(s)->locked) abort(); } while(0)
static void sx_xunlock(struct sx *s) { if(!s->locked) abort(); s->locked=0; }
struct sce_aspace;
static int sce_aspace_xlock(struct sce_aspace *);

static int copyinstr(const char *src, char *dst, size_t cap, size_t *done) {
 if((uintptr_t)src <= 0x1000 || (uintptr_t)src == UINTPTR_MAX) return EFAULT;
 for(size_t i=0; i<cap; i++) {
  dst[i]=src[i];
  if(!src[i]) { if(done) *done=i+1; return 0; }
 }
 return ENAMETOOLONG;
}
"""
AFTER_ATTR = r"""
struct thread;
struct file { int f_type; struct vnode *f_vnode; };
static bool hmd_file;
bool sce_hmd_device(struct file *fp) { (void)fp; return hmd_file; }
bool orbis_graphics_device(struct file *fp) { (void)fp; return false; }
int sce_dmem_mmap_check(struct file *, int, int, int);
#define SCE_MTYPE_NONE (-1)
#define SCE_DMEM_TYPES 11
struct sce_bpool { uint64_t total, committed; };
struct sce_aspace { struct sx lock; TAILQ_HEAD(, sce_mmap_attr) mmap_attrs;
 struct thread *dmem_mapper;
 uint64_t dmem_map_len, dmem_map_offset;
 int dmem_map_flags, dmem_map_prot, dmem_map_type;
 struct vm_object *dmem_map_object; uint64_t dmem_map_delta;
 bool dmem_map_direct, dmem_map_pool;
 struct sce_bpool bpool;
};
struct sce_proc { struct sce_aspace *aspace; };
void sce_mmap_metadata_cover(struct sce_proc *, uintptr_t, uintptr_t);
typedef struct vm_object *vm_object_t;
#define MAP_ENTRY_IS_SUB_MAP 1
struct vm_map_entry { uintptr_t start, end; struct vm_map_entry *next;
 unsigned eflags; struct { vm_object_t vm_object; } object; uint64_t offset;
};
typedef struct vm_map_entry *vm_map_entry_t;
struct vm_map { struct vm_map_entry header; int locked; };
typedef struct vm_map *vm_map_t;
struct vmspace { struct vm_map vm_map; };
struct proc { struct sce_proc *sp; struct vmspace *p_vmspace; };
struct thread { struct proc *td_proc; long td_retval[2]; };
static int cap_mmap_rights, mmap_file_refs;
static struct file mmap_file;
static int fget(struct thread *t, int fd, const int *rights, struct file **fp) {
 (void)t; (void)fd; (void)rights; mmap_file_refs++; *fp=&mmap_file; return 0;
}
static void fdrop(struct file *fp, struct thread *t) {
 (void)fp; (void)t; if(mmap_file_refs!=1) abort(); mmap_file_refs--;
}
struct orbis_mmap_args { void *addr; size_t len; int prot, flags, fd; off_t pos; };
struct orbis_munmap_args { void *addr; size_t len; };
struct orbis_mprotect_args { void *addr; size_t len; int prot; };
struct orbis_mname_args { void *addr; size_t len; const char *name; };
struct orbis_mtypeprotect_args { void *addr; size_t len; int type, prot; };
struct mmap_req { uintptr_t mr_hint; size_t mr_len; int mr_prot, mr_flags, mr_fd; off_t mr_pos;
 int (*mr_check_fp_fn)(struct file *, int, int, int);
};
static struct sce_aspace aspace;
static int gate_error;
static int sce_aspace_xlock(struct sce_aspace *sa) { if(gate_error) return gate_error; sx_xlock(&sa->lock); return 0; }
/* These VM-only harnesses model an unattached GPU. The real pinned-export
 * lifetime and dropped-lock waits run in the focused custom-QEMU fixture. */
static int sce_gpu_revoke(struct sce_aspace *sa, uint64_t start, uint64_t end) {
 sx_assert(&sa->lock,SA_XLOCKED); (void)start;(void)end;return 0;
}
static int __attribute__((unused)) sce_gpu_revoke_object(struct sce_aspace *sa, struct vm_object *obj,
 uint64_t start, uint64_t end) { (void)obj;return sce_gpu_revoke(sa,start,end); }

static struct sce_proc state = { .aspace=&aspace };
static struct vmspace space;
static struct proc process = { &state, &space };
static struct thread td = { &process, {0,0} };
static struct mmap_req seen;
static uintptr_t placed;
static int calls, result, logs, logged_prot, logged_flags;
static int delete_on_failure;
static struct sce_proc *sce_proc_get(struct proc *p) { return p->sp; }
static void vm_map_lock_read(vm_map_t m) {
 if(!state.aspace->lock.locked || m->locked) abort();
 m->locked=1; vm_locks_held++;
}
static void vm_map_unlock_read(vm_map_t m) { if(!m->locked) abort(); m->locked=0; vm_locks_held--; }
static vm_map_entry_t vm_map_entry_first(vm_map_t m) { return m->header.next; }
static vm_map_entry_t vm_map_entry_succ(vm_map_entry_t e) { return e->next; }
static bool vm_map_lookup_entry(vm_map_t m, uintptr_t addr, vm_map_entry_t *out) {
 if(!m->locked) abort();
 *out=&m->header;
 for(vm_map_entry_t e=m->header.next; e!=&m->header; e=e->next) {
  if(addr<e->start) break;
  *out=e;
  if(addr<e->end) return true;
 }
 return false;
}
static bool vm_map_range_valid(vm_map_t m, uintptr_t start, uintptr_t end) {
 if(!m->locked) abort();
 return start>=0x4000 && end>=start && end<=0x800000000000UL;
}
static bool vm_map_check_protection(vm_map_t m, uintptr_t start, uintptr_t end, int prot) {
 vm_map_entry_t e;
 if(prot || !vm_map_lookup_entry(m,start,&e)) return false;
 for(; start<end; e=vm_map_entry_succ(e)) {
  if(e==&m->header || start<e->start) return false;
  start=e->end;
 }
 return true;
}
static vm_map_entry_t vm_entry(uintptr_t start, uintptr_t end, vm_map_entry_t next) {
 vm_map_entry_t e=malloc(sizeof(*e),0,M_WAITOK);
 *e=(struct vm_map_entry){.start=start,.end=end,.next=next}; return e;
}
static void vm_delete(uintptr_t start, uintptr_t end) {
 vm_map_t m=&space.vm_map;
 if(m->locked) abort();
 vm_map_entry_t *link=&m->header.next;
 while(*link!=&m->header) {
  vm_map_entry_t e=*link;
  if(e->end<=start || e->start>=end) { link=&e->next; continue; }
  if(e->start<start && e->end>end) {
   e->next=vm_entry(end,e->end,e->next); e->end=start; break;
  }
  if(e->start<start) { e->end=start; link=&e->next; }
  else if(e->end>end) { e->start=end; break; }
  else { *link=e->next; free(e,0); }
 }
}
static void vm_insert(uintptr_t start, uintptr_t end) {
 vm_map_t m=&space.vm_map;
 vm_map_entry_t *link=&m->header.next;
 while(*link!=&m->header && (*link)->start<start) link=&(*link)->next;
 *link=vm_entry(start,end,*link);
}
static void sce_unsupported(struct thread *t, const char *name, const char *fmt, int p, int f) {
 (void)t; (void)name; (void)fmt; logs++; logged_prot=p; logged_flags=f;
}
static int kern_mmap(struct thread *t, const struct mmap_req *mr) {
 if(!state.aspace->lock.locked) abort();
 calls++; seen=*mr;
 if(mr->mr_check_fp_fn) {
  struct file fp={0};
  int ceiling=(mr->mr_prot >> 16) & 7;
  int error=mr->mr_check_fp_fn(&fp,mr->mr_prot & 7,ceiling ? ceiling : 7,mr->mr_flags);
  if(error) return error;
 }
 /* Early errors preserve the map. vm_map_fixed otherwise deletes first,
  * unless EXCL was requested, then vm_map_insert can fail (e.g. swap_reserve).
  * Failure must not use td_retval as the affected address. */
 if(result && !delete_on_failure) return result;
 if((mr->mr_flags & (MAP_FIXED|MAP_EXCL))==MAP_FIXED)
  vm_delete(mr->mr_hint,mr->mr_hint+mr->mr_len);
 if(result) { t->td_retval[0]=0xdead00000UL; return result; }
 vm_delete(placed,placed+mr->mr_len);
 vm_insert(placed,placed+mr->mr_len);
 t->td_retval[0]=placed; return 0;
}
static int kern_munmap(struct thread *t, uintptr_t addr, size_t len) {
 (void)t; if(!state.aspace->lock.locked) abort();
 calls++; seen.mr_hint=addr; seen.mr_len=len;
 if(!result) vm_delete(addr,addr+len);
 return result;
}
static int kern_mprotect(struct thread *t, uintptr_t addr, size_t len, int prot, int flags) {
 (void)t; (void)flags; calls++; seen.mr_hint=addr; seen.mr_len=len; seen.mr_prot=prot;
 return result;
}
"""
API = r"""
void set_hmd_file(int value) { hmd_file = value; }
void gate_fault(int error) { gate_error=error; }
void reset(void) {
 gate_error=0; hmd_file=false;
 struct sce_mmap_attr *a;
 while((a=TAILQ_FIRST(&state.aspace->mmap_attrs)) != NULL) {
  TAILQ_REMOVE(&state.aspace->mmap_attrs,a,link); free(a,M_SCE_DYNLIB);
 }
 TAILQ_INIT(&state.aspace->mmap_attrs); state.aspace->lock.locked=0; state.aspace->bpool.committed=0;
 vm_map_entry_t e=space.vm_map.header.next;
 while(e && e!=&space.vm_map.header) {
  vm_map_entry_t next=e->next; free(e,0); e=next;
 }
 space.vm_map=(struct vm_map){0}; space.vm_map.header.next=&space.vm_map.header;
 delete_on_failure=0;
 calls=logs=0; memset(&seen,0,sizeof(seen)); td.td_retval[0]=0;
}
int probe(uintptr_t addr, size_t len, int prot, int flags, int fd, long pos,
          uintptr_t output, int error) {
 struct orbis_mmap_args a={(void *)addr,len,prot,flags,fd,pos};
 calls=logs=0; placed=output; result=error;
 return sys_orbis_mmap(&td,&a);
}
int unmap_probe(uintptr_t addr, size_t len, int error) {
 struct orbis_munmap_args a={(void *)addr,len};
 calls=logs=0; result=error; return sys_orbis_munmap(&td,&a);
}
struct mmap_req *request(void) { return &seen; }
int count_calls(void) { return calls; }
void fail_after_delete(void) { delete_on_failure=1; }
int mapped(uintptr_t addr) {
 vm_map_t m=&space.vm_map;
 for(vm_map_entry_t e=m->header.next; e!=&m->header; e=e->next)
  if(e->start<=addr && addr<e->end) return 1;
 return 0;
}
int count_logs(void) { return logs; }
int last_prot(void) { return logged_prot; }
int last_flags(void) { return logged_flags; }
uintptr_t returned(void) { return td.td_retval[0]; }
int attrs(uintptr_t addr) {
 struct sce_mmap_attr *a;
 TAILQ_FOREACH(a,&state.aspace->mmap_attrs,link)
  if(a->start<=addr && addr<a->end) return a->gpu_prot | (a->system ? 0x2000 : 0);
 return 0;
}
int attr_count(void) {
 struct sce_mmap_attr *a; int n=0;
 TAILQ_FOREACH(a,&state.aspace->mmap_attrs,link) n++;
 return n;
}
int protect_probe(uintptr_t addr, size_t len, int prot, int error) {
 struct orbis_mprotect_args a={(void *)addr,len,prot};
 calls=0; result=error; return sys_orbis_mprotect(&td,&a);
}
int mtype_probe(uintptr_t addr, size_t len, int type, int prot, int error) {
 struct orbis_mtypeprotect_args a={(void *)addr,len,type,prot};
 calls=0; result=error; return sys_orbis_mtypeprotect(&td,&a);
}
int mtype_of(uintptr_t addr) {
 struct sce_mmap_attr *a;
 TAILQ_FOREACH(a,&state.aspace->mmap_attrs,link)
  if(a->start<=addr && addr<a->end) return a->mtype;
 return -2;
}
/* A committed pool record over [addr, addr+len), as 654 leaves it. */
void pool_record(uintptr_t addr, size_t len, int committed) {
 struct sce_mmap_attr *a=calloc(1,sizeof(*a));
 a->start=addr; a->end=addr+len; a->kind=SCE_MMAP_POOL; a->committed=committed;
 a->mtype=SCE_MTYPE_NONE;
 TAILQ_INSERT_TAIL(&state.aspace->mmap_attrs,a,link);
 vm_insert(addr,addr+len);
 if(committed) state.aspace->bpool.committed+=len;
}
uint64_t pool_committed(void) { return state.aspace->bpool.committed; }
int name_probe(uintptr_t addr, size_t len, const char *name) {
 struct orbis_mname_args a={(void *)addr,len,name};
 td.td_retval[0]=99; return sys_orbis_mname(&td,&a);
}
const char *stored_name(uintptr_t addr) {
 struct sce_mmap_attr *a;
 TAILQ_FOREACH(a,&state.aspace->mmap_attrs,link)
  if(a->start<=addr && addr<a->end) return a->name;
 return "";
}
int ordered(void) {
 struct sce_mmap_attr *a; uintptr_t end=0;
 TAILQ_FOREACH(a,&state.aspace->mmap_attrs,link) {
  if(a->start<end || a->start>=a->end) return 0;
  end=a->end;
 }
 return 1;
}
"""


class Request(C.Structure):
    _fields_ = [("hint", C.c_ulong), ("length", C.c_ulong), ("prot", C.c_int),
                ("flags", C.c_int), ("fd", C.c_int), ("pos", C.c_long)]


class MmapAdapter(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-mmap-")
        cls.addClassCleanup(cls.tmp.cleanup)
        src = (REPO / "kernel/sys/compat/sce/sce_vm.c").read_text()
        src = re.sub(r"^#include .*\n", "", src, flags=re.M)
        header = (REPO / "kernel/sys/compat/sce/sce_dynlib.h").read_text()
        attr = header[header.index("struct sce_mmap_attr {"):header.index("/*\n * Sony state lifetime")]
        cfile, lib = Path(cls.tmp.name) / "vm.c", Path(cls.tmp.name) / "vm.so"
        check_stub = '''int sce_dmem_mmap_check(struct file *fp, int p, int m, int f) {
 (void)fp; (void)p; (void)m; (void)f; return EINVAL;
}\n'''
        cfile.write_text(SHIM + attr + AFTER_ATTR + src + API + check_stub)
        cc = os.environ.get("CC") or shutil.which("clang")
        if not cc:
            raise RuntimeError("host clang required")
        p = subprocess.run([cc, "-shared", "-fPIC", "-Wall", "-Wextra", "-Werror",
                            str(cfile), "-o", str(lib)], capture_output=True, text=True)
        if p.returncode:
            raise RuntimeError(p.stderr)
        cls.lib = C.CDLL(str(lib))
        cls.lib.probe.argtypes = [C.c_ulong, C.c_ulong, C.c_int, C.c_int, C.c_int,
                                 C.c_long, C.c_ulong, C.c_int]
        cls.lib.unmap_probe.argtypes = [C.c_ulong, C.c_ulong, C.c_int]
        cls.lib.request.restype = C.POINTER(Request)
        cls.lib.returned.restype = C.c_ulong
        cls.lib.attrs.argtypes = [C.c_ulong]
        cls.lib.mapped.argtypes = [C.c_ulong]
        cls.lib.name_probe.argtypes = [C.c_ulong, C.c_ulong, C.c_void_p]
        cls.lib.stored_name.argtypes = [C.c_ulong]
        cls.lib.stored_name.restype = C.c_char_p
        cls.lib.protect_probe.argtypes = [C.c_ulong, C.c_ulong, C.c_int, C.c_int]
        cls.lib.mtype_probe.argtypes = [C.c_ulong, C.c_ulong, C.c_int, C.c_int, C.c_int]
        cls.lib.mtype_of.argtypes = [C.c_ulong]
        cls.lib.pool_record.argtypes = [C.c_ulong, C.c_ulong, C.c_int]
        cls.lib.pool_committed.restype = C.c_ulong

    def setUp(self):
        self.lib.reset()

    def mmap(self, flags=0x1000, prot=3, addr=0, length=0x4000, fd=-1, pos=0,
             output=0x880000000, error=0):
        return self.lib.probe(addr, length, prot, flags, fd, pos, output, error)

    @property
    def req(self):
        return self.lib.request().contents

    def test_hmd_maps_have_read_only_ceiling_and_refuse_write_execute(self):
        self.lib.set_hmd_file(1)
        self.assertEqual(self.mmap(prot=1, flags=1, fd=3), 0)
        self.assertEqual(self.req.prot, 1 | (1 << 16))
        for prot in (2, 3, 4, 5, 7):
            self.assertEqual(self.mmap(prot=prot, flags=1, fd=3), errno.EACCES)

    def test_interrupted_gate_never_changes_vm_or_metadata(self):
        self.assertEqual(self.mmap(prot=0x33), 0)
        base = 0x880000000
        count = self.lib.attr_count()
        self.lib.gate_fault(85)  # FreeBSD ERESTART
        self.assertEqual(self.mmap(addr=base, prot=0x13, flags=0x1012), 85)
        self.assertEqual(self.lib.unmap_probe(base, 0x4000, 0), 85)
        self.assertEqual(self.lib.protect_probe(base, 0x4000, 1, 0), 85)
        self.assertEqual(self.lib.mtype_probe(base, 0x4000, 3, 0x10, 0), 85)
        self.assertEqual(self.lib.name_probe(base, 0x4000, b'interrupted'), 85)
        self.assertEqual(self.lib.count_calls(), 0)
        self.assertEqual(self.lib.attr_count(), count)
        self.assertEqual(self.lib.attrs(base), 0x30)
        self.lib.gate_fault(0)

    def test_libc_system_heap(self):
        self.assertEqual(self.mmap(0x3000, addr=0x880000000, length=0x1000000), 0)
        self.assertEqual((self.req.flags, self.req.prot, self.req.hint, self.req.length),
                         (0x0e001002, 3, 0x880000000, 0x1000000))
        self.assertEqual(self.lib.attrs(0x880000000), 0x2000)
        self.assertEqual(self.lib.returned(), 0x880000000)

    def test_mname_heap_and_partial_rename_preserve_other_attributes(self):
        base = 0x880000000
        self.assertEqual(self.mmap(0x3000, prot=0x33, length=0x1000000), 0)
        self.assertEqual(self.lib.name_probe(base, 0x1000000, b"libc heap"), 0)
        self.assertEqual(self.lib.returned(), 0)
        self.assertEqual(self.lib.name_probe(base+0x4001, 1, b"part"), 0)
        for off, name in ((0, b"libc heap"), (0x3fff, b"libc heap"),
                          (0x4000, b"part"), (0x7fff, b"part"), (0x8000, b"libc heap")):
            self.assertEqual(self.lib.stored_name(base+off), name)
            self.assertEqual(self.lib.attrs(base+off), 0x2030)
        self.assertEqual(self.lib.attr_count(), 3)
        self.assertEqual(self.lib.ordered(), 1)

    def test_mname_fills_gaps_between_unsorted_mmap_calls(self):
        base = 0x880000000
        # All VM pages are adjacent, but only some carry attributes. Insert out of order.
        for page, prot, flags in ((3, 3, 0x1000), (2, 0x13, 0x3000),
                                   (0, 3, 0x1000), (1, 0x23, 0x1000), (4, 3, 0x3000)):
            self.assertEqual(self.mmap(flags, prot=prot, output=base+page*0x4000), 0)
        self.assertEqual(self.lib.name_probe(base, 0x14000, b"all"), 0)
        for page, attrs in enumerate((0, 0x20, 0x2010, 0, 0x2000)):
            self.assertEqual(self.lib.stored_name(base+page*0x4000), b"all")
            self.assertEqual(self.lib.attrs(base+page*0x4000), attrs)
        self.assertEqual(self.lib.ordered(), 1)

    def test_mname_errors_are_atomic_and_names_are_bounded(self):
        base = 0x880000000
        self.assertEqual(self.mmap(length=0xc000), 0)
        self.assertEqual(self.lib.name_probe(base, 0xc000, b"original"), 0)
        for addr, length, name, error in (
                (base, 0, b"x", errno.EINVAL),
                (base+1, 2**64-1, b"x", errno.EINVAL),
                (2**64-0x4000, 0x4000, b"x", errno.EINVAL),
                (base-0x4000, 0x8000, b"x", errno.EINVAL),
                (base+0x8000, 0x8000, b"x", errno.EINVAL),
                (base, 0x4000, b"x"*32, errno.ENAMETOOLONG),
                (base, 0x4000, b"x"*100, errno.ENAMETOOLONG),
                (base, 0x4000, None, errno.EFAULT),
                (base, 0x4000, 1, errno.EFAULT)):
            self.assertEqual(self.lib.name_probe(addr, length, name), error)
            self.assertEqual(self.lib.stored_name(base), b"original")
            self.assertEqual(self.lib.attr_count(), 1)
        self.assertEqual(self.lib.name_probe(base, 0xc000, b"x"*31), 0)
        self.assertEqual(self.lib.stored_name(base), b"x"*31)
        self.assertEqual(self.lib.name_probe(base, 0xc000, b""), 0)
        self.assertEqual(self.lib.stored_name(base), b"")

    def test_mname_hole_rejection_and_unmap_replacement_cleanup(self):
        base = 0x880000000
        self.assertEqual(self.mmap(0x3000, length=0xc000), 0)
        self.assertEqual(self.lib.name_probe(base, 0xc000, b"old"), 0)
        self.assertEqual(self.lib.unmap_probe(base+0x4000, 0x4000, 0), 0)
        self.assertEqual(self.lib.name_probe(base, 0xc000, b"new"), errno.EINVAL)
        self.assertEqual(self.lib.name_probe(base+0x4000, 1, b"new"), errno.EINVAL)
        self.assertEqual(self.lib.stored_name(base), b"old")
        self.assertEqual(self.lib.stored_name(base+0x8000), b"old")
        self.assertEqual(self.mmap(0x1010, addr=base+0x4000, output=base+0x4000), 0)
        self.assertEqual(self.lib.stored_name(base+0x4000), b"")
        self.lib.fail_after_delete()
        self.assertEqual(self.mmap(0x1010, addr=base+0x8000, error=errno.ENOMEM), errno.ENOMEM)
        self.assertEqual(self.lib.stored_name(base+0x8000), b"")
        self.assertEqual(self.lib.stored_name(base), b"old")

    def test_mname_guard_and_plain_mapping_do_not_need_attribute_records(self):
        base = 0x880000000
        for flags, prot in ((0x100, 0), (0x1000, 0), (0x1000, 3)):
            self.lib.reset()
            self.assertEqual(self.mmap(flags, prot=prot), 0)
            self.assertEqual(self.lib.attr_count(), 0)
            self.assertEqual(self.lib.name_probe(base+0x3fff, 2, b"edge"), errno.EINVAL)
            self.assertEqual(self.lib.name_probe(base+0x3fff, 1, b"edge"), 0)
            self.assertEqual(self.lib.stored_name(base), b"edge")
            self.assertEqual(self.lib.attrs(base), 0)

    def test_mname_fixed_replacement_and_failed_excl_preserve_only_survivors(self):
        base = 0x880000000
        self.assertEqual(self.mmap(0x3000, prot=0x33, length=0xc000), 0)
        self.assertEqual(self.lib.name_probe(base, 0xc000, b"old"), 0)
        for flags in (0x1010, 0x1090):  # early failure and NO_OVERWRITE
            self.assertEqual(self.mmap(flags, addr=base+0x4000, error=errno.ENOMEM), errno.ENOMEM)
            self.assertEqual(self.lib.stored_name(base+0x4000), b"old")
        self.assertEqual(self.mmap(0x3010, prot=0x13, addr=base+0x4000, output=base+0x4000), 0)
        for off, name, attrs in ((0, b"old", 0x2030), (0x4000, b"", 0x2010),
                                  (0x8000, b"old", 0x2030)):
            self.assertEqual(self.lib.stored_name(base+off), name)
            self.assertEqual(self.lib.attrs(base+off), attrs)
        self.assertEqual(self.lib.name_probe(base+0x4000, 0x4000, b"new"), 0)
        self.assertEqual(self.lib.unmap_probe(base+0x4000, 0x4000, errno.EINVAL), errno.EINVAL)
        self.assertEqual(self.lib.stored_name(base+0x4000), b"new")
        self.assertEqual(self.lib.unmap_probe(base, 0xc000, 0), 0)
        self.assertEqual(self.lib.attr_count(), 0)

    def test_every_flag_translation(self):
        for sony, native in ((1, 1), (2, 2), (0x80, 2), (0x200, 0x202),
                             (0x800, 0x802), (0x2000, 2), (0x20000, 0x20002),
                             (0x40000, 0x40002), (0x80000, 0x80002),
                             (0x200000, 2), (0x400000, 2)):
            with self.subTest(sony=hex(sony)):
                self.assertEqual(self.mmap(0x1000 | sony), 0)
                self.assertEqual(self.req.flags, 0x0e001000 | native)
        self.assertEqual(self.mmap(0x400), 0)
        self.assertEqual(self.req.flags, 0x0e001002)  # one plain stack mapping

    def test_no_overwrite_is_conditional_and_errors_propagate(self):
        for bits in (0x80, 0x4000):
            self.assertEqual(self.mmap(0x1010 | bits, addr=0x880000000, error=errno.ENOMEM),
                             errno.ENOMEM)
            self.assertEqual(self.req.flags, 0x5012)
        self.assertEqual(self.mmap(0x1010, addr=0x880000000), 0)
        self.assertEqual(self.req.flags, 0x1012)

    def test_reservation_strips_mapping_class_and_validates_original_parameters(self):
        for flags in (0x100, 0x101, 0x102, 0x1100, 0x3101):
            with self.subTest(flags=hex(flags)):
                self.assertEqual(self.mmap(flags, prot=0), 0)
                self.assertEqual(self.req.flags, 0x0e002000)
                self.assertEqual(self.req.prot, 0)
        self.assertEqual(self.mmap(0x190, prot=0, addr=0x880000000), 0)
        self.assertEqual(self.req.flags, 0x6010)  # GUARD | EXCL | FIXED
        for pos in (1, 0x1000, 0x3fff, 0x4000, -1, -0x4000):
            for addr, flags in ((0, 0x100), (0x880000000 + (pos & 0x3fff), 0x110)):
                with self.subTest(pos=pos, flags=flags):
                    self.assertEqual(self.mmap(flags, prot=0, pos=pos, addr=addr,
                                               length=1), errno.EINVAL)
                    self.assertEqual(self.lib.count_calls(), 0)
        for params in (dict(prot=3), dict(fd=3), dict(flags=0x500, prot=3),
                       dict(flags=0x300), dict(flags=0x900), dict(flags=0x20100),
                       dict(flags=0x40100), dict(addr=0x880000001, flags=0x110)):
            with self.subTest(params=params):
                args = dict(flags=0x100, prot=0)
                args.update(params)
                self.assertEqual(self.mmap(**args), errno.EINVAL)
                self.assertEqual(self.lib.count_calls(), 0)

    def test_unknown_bits_fail_before_vm_and_keep_original_diagnostic(self):
        for bits in (4, 8, 0x20, 0x40, 0x8000, 0x10000, 0x100000, 0x800000):
            with self.subTest(bit=hex(bits)):
                self.assertEqual(self.mmap(0x3000 | bits, prot=0x33), errno.EINVAL)
                self.assertEqual(self.lib.count_calls(), 0)
                self.assertEqual(self.lib.count_logs(), 1)
                self.assertEqual(self.lib.last_flags(), 0x3000 | bits)
                self.assertEqual(self.lib.last_prot(), 0x33)
        self.assertEqual(self.mmap(prot=0x43), errno.EINVAL)
        self.assertEqual(self.lib.count_calls(), 0)

    def test_gpu_bits_are_metadata_only(self):
        for prot in (0x10, 0x20, 0x30, 0x31, 0x33, 0x37):
            with self.subTest(prot=hex(prot)):
                self.assertEqual(self.mmap(prot=prot), 0)
                self.assertEqual(self.req.prot, prot & 7)
                self.assertEqual(self.lib.attrs(0x880000000), prot & 0x30)
        self.assertEqual(self.mmap(prot=3), 0)
        self.assertEqual(self.lib.attr_count(), 0)

    def test_mprotect_gpu_bits_apply_cpu_part_and_record_gpu(self):
        base = 0x880000000
        self.assertEqual(self.mmap(0x1000, prot=3, length=0x10000), 0)
        # libSceGnmDriver 0x350: 0x10 alone leaves the CPU no access.
        self.assertEqual(self.lib.protect_probe(base, 0x4000, 0x10, 0), 0)
        self.assertEqual((self.req.hint, self.req.length, self.req.prot), (base, 0x4000, 0))
        self.assertEqual(self.lib.attrs(base), 0x10)
        self.assertEqual(self.lib.attrs(base + 0x4000), 0)
        self.assertEqual(self.lib.protect_probe(base + 1, 0x4000, 0x33, 0), 0)
        self.assertEqual((self.req.hint, self.req.length, self.req.prot), (base, 0x8000, 3))
        self.assertEqual((self.lib.attrs(base), self.lib.attrs(base + 0x4000)), (0x30, 0x30))
        # CPU-only keeps recorded GPU bits; a failed call records nothing.
        self.assertEqual(self.lib.protect_probe(base, 0x4000, 1, 0), 0)
        self.assertEqual(self.lib.attrs(base), 0x30)
        self.assertEqual(self.lib.protect_probe(base + 0x8000, 0x4000, 0x20, errno.EACCES),
                         errno.EACCES)
        self.assertEqual(self.lib.attrs(base + 0x8000), 0)
        self.assertTrue(self.lib.ordered())

    def test_mprotect_gpu_bits_do_not_record_holes(self):
        base = 0x880000000
        self.assertEqual(self.mmap(0x1000, prot=3, length=0x4000), 0)
        self.assertEqual(self.lib.protect_probe(base, 0xc000, 0x13, 0), 0)
        self.assertEqual(self.lib.attrs(base), 0x10)
        self.assertEqual(self.lib.attr_count(), 1)

    def test_mtypeprotect_validates_and_records_type_and_gpu(self):
        base = 0x880000000
        self.assertEqual(self.mmap(0x1000, prot=0x33, length=0x8000), 0)
        for t, prot in ((11, 3), (-1, 3), (0, 0x43), (0, 0x80)):
            with self.subTest(type=t, prot=hex(prot)):
                self.assertEqual(self.lib.mtype_probe(base, 0x4000, t, prot, 0), errno.EINVAL)
                self.assertEqual(self.lib.count_calls(), 0)
        self.assertEqual(self.lib.mtype_probe(base, 0x4000, 3, 0x3, 0), 0)
        self.assertEqual(self.req.prot, 3)
        # 379 sets the GPU bits it is given, including none.
        self.assertEqual((self.lib.attrs(base), self.lib.mtype_of(base)), (0, 3))
        self.assertEqual((self.lib.attrs(base + 0x4000), self.lib.mtype_of(base + 0x4000)),
                         (0x30, -1))
        self.assertEqual(self.lib.mtype_probe(base, 0x4000, 10, 0x31, errno.ENOMEM), errno.ENOMEM)
        self.assertEqual(self.lib.mtype_of(base), 3)

    def test_protect_refuses_uncommitted_pool_blocks(self):
        base = 0x880000000
        self.lib.pool_record(base, 0x10000, 1)
        self.lib.pool_record(base + 0x10000, 0x10000, 0)
        for probe in (lambda a, n: self.lib.protect_probe(a, n, 3, 0),
                      lambda a, n: self.lib.mtype_probe(a, n, 0, 0x33, 0)):
            for addr, length in ((base + 0x10000, 0x4000), (base, 0x14000), (base + 0x1c000, 1)):
                with self.subTest(addr=hex(addr), length=hex(length)):
                    self.assertEqual(probe(addr, length), errno.EACCES)
                    self.assertEqual(self.lib.count_calls(), 0)
        self.assertEqual(self.lib.mtype_of(base + 0x10000), -1)
        self.assertEqual(self.lib.protect_probe(base, 0x10000, 0x13, 0), 0)
        self.assertEqual(self.lib.attrs(base), 0x10)
        self.assertEqual(self.lib.pool_committed(), 0x10000)

    def test_unmap_returns_committed_pool_blocks(self):
        base = 0x880000000
        self.lib.pool_record(base, 0x20000, 1)
        self.lib.pool_record(base + 0x20000, 0x20000, 0)
        self.assertEqual(self.lib.pool_committed(), 0x20000)
        self.assertEqual(self.lib.unmap_probe(base + 0x10000, 0x20000, 0), 0)
        self.assertEqual(self.lib.pool_committed(), 0x10000)
        self.assertEqual(self.lib.unmap_probe(base, 0x40000, errno.EINVAL), errno.EINVAL)
        self.assertEqual(self.lib.pool_committed(), 0x10000)
        self.assertEqual(self.lib.unmap_probe(base, 0x40000, 0), 0)
        self.assertEqual((self.lib.pool_committed(), self.lib.attr_count()), (0, 0))

    def test_metadata_split_trim_replace_and_failures(self):
        base = 0x880000000
        self.assertEqual(self.mmap(0x3000, prot=0x33, length=0x10000), 0)
        self.assertEqual(self.mmap(prot=3, length=0x4000, output=base+0x4000,
                                   error=errno.ENOMEM), errno.ENOMEM)
        self.assertEqual(self.lib.attrs(base+0x4000), 0x2030)
        self.assertEqual(self.lib.unmap_probe(base+0x4000, 0x4000, errno.EINVAL), errno.EINVAL)
        self.assertEqual(self.lib.attr_count(), 1)
        self.assertEqual(self.lib.unmap_probe(base+0x4000, 0x4000, 0), 0)
        self.assertEqual(self.lib.attr_count(), 2)
        for offset, attrs in ((0, 0x2030), (0x4000, 0), (0x8000, 0x2030), (0xc000, 0x2030)):
            self.assertEqual(self.lib.attrs(base+offset), attrs)
        self.assertEqual(self.mmap(0x1010, addr=base, output=base, length=0x4000), 0)
        self.assertEqual(self.lib.attrs(base), 0)
        self.assertEqual(self.lib.unmap_probe(base+0xc001, 1, 0), 0)  # widened 16 KiB
        self.assertEqual(self.lib.attrs(base+0xc000), 0)
        self.assertEqual(self.lib.attrs(base+0x8000), 0x2030)
        self.assertEqual(self.lib.unmap_probe(base, 0x10000, 0), 0)
        self.assertEqual(self.lib.attr_count(), 0)

    def test_failed_fixed_insert_reconciles_deleted_vm_range(self):
        base = 0x880000000
        for error in (errno.EINVAL, errno.ENOMEM, errno.EACCES):
            with self.subTest(error=error):
                self.lib.reset()
                self.assertEqual(self.mmap(0x3000, prot=0x33, length=0x10000), 0)
                # A poisoned td_retval on failure must not select the cleanup range.
                self.assertEqual(self.mmap(0x3000, prot=0x10, output=0xdead00000), 0)
                self.lib.fail_after_delete()
                # File offset and FIXED address normalize to the middle 16 KiB.
                self.assertEqual(self.mmap(0x2012, prot=0x13, fd=3, pos=0x1001,
                                           addr=base+0x5001, length=1, error=error), error)
                self.assertEqual((self.req.hint, self.req.length), (base+0x4000, 0x4000))
                self.assertEqual(self.lib.attr_count(), 3)
                for offset, attrs, mapped in ((0, 0x2030, 1), (0x3fff, 0x2030, 1),
                                              (0x4000, 0, 0), (0x7fff, 0, 0),
                                              (0x8000, 0x2030, 1), (0xffff, 0x2030, 1)):
                    self.assertEqual(self.lib.mapped(base+offset), mapped)
                    self.assertEqual(self.lib.attrs(base+offset), attrs)
                self.assertEqual(self.lib.attrs(0xdead00000), 0x2010)

    def test_failed_fixed_insert_removes_whole_range_or_trims_ends(self):
        base = 0x880000000
        for offset, length in ((0, 0x10000), (0, 0x4000), (0xc000, 0x8000)):
            with self.subTest(offset=offset, length=length):
                self.lib.reset()
                self.assertEqual(self.mmap(0x3000, prot=0x33, length=0x10000), 0)
                self.lib.fail_after_delete()
                self.assertEqual(self.mmap(0x3010, prot=0x13, addr=base+offset,
                                           length=length, error=errno.EINVAL), errno.EINVAL)
                for page in range(0, 0x10000, 0x4000):
                    survives = not offset <= page < offset+length
                    self.assertEqual(self.lib.mapped(base+page), int(survives))
                    self.assertEqual(self.lib.attrs(base+page), 0x2030 if survives else 0)

    def test_fixed_errors_before_deletion_preserve_surviving_attributes(self):
        base = 0x880000000
        # A GUARD is a live VM entry even though it has no CPU protection.
        for original_flags, prot in ((0x3000, 0x33), (0x2100, 0)):
            with self.subTest(original_flags=original_flags):
                self.lib.reset()
                self.assertEqual(self.mmap(original_flags, prot=prot, length=0xc000), 0)
                attrs = 0x2000 | (prot & 0x30)
                for bits in (0, 0x80, 0x4000):
                    if bits:
                        self.lib.fail_after_delete()  # EXCL insertion failure still cannot delete
                    self.assertEqual(self.mmap(0x3010 | bits, prot=0x13, addr=base+0x4000,
                                               error=errno.ENOMEM), errno.ENOMEM)
                    self.assertEqual(self.lib.mapped(base+0x4000), 1)
                    self.assertEqual(self.lib.attrs(base+0x4000), attrs)
                self.assertEqual(self.lib.attr_count(), 1)

    def test_fixed_failure_reconciles_across_live_entries_and_holes(self):
        base = 0x880000000
        for offset, prot in ((0, 0x13), (0x8000, 0x23)):
            self.assertEqual(self.mmap(0x3000, prot=prot, output=base+offset), 0)
        # An early failure scans from before the first entry to beyond the last.
        self.assertEqual(self.mmap(0x1010, addr=base-0x4000, length=0x14000,
                                   error=errno.ENOMEM), errno.ENOMEM)
        self.assertEqual(self.lib.attrs(base), 0x2010)
        self.assertEqual(self.lib.attrs(base+0x8000), 0x2020)
        self.assertEqual(self.lib.attr_count(), 2)
        self.lib.fail_after_delete()
        self.assertEqual(self.mmap(0x3010, prot=0x33, addr=base-0x4000, length=0x14000,
                                   error=errno.EINVAL), errno.EINVAL)
        self.assertEqual(self.lib.attr_count(), 0)
        self.assertEqual(self.lib.mapped(base), 0)
        self.assertEqual(self.lib.mapped(base+0x8000), 0)

    def test_page_offsets_alignment_and_stack_validation_preserved(self):
        self.assertEqual(self.mmap(addr=0x880000001, length=1), 0)
        self.assertEqual((self.req.hint, self.req.length), (0x880004000, 0x4000))
        self.assertEqual(self.mmap(2, fd=3, pos=0x1001, length=0x4000), 0)
        self.assertEqual((self.req.pos, self.req.length), (0, 0x8000))
        self.assertEqual(self.lib.returned(), 0x880001001)
        self.assertEqual(self.mmap(0x1010, addr=0x880001000), errno.EINVAL)
        self.assertEqual(self.lib.count_calls(), 0)
        self.assertEqual(self.mmap(0x1400, pos=0x4000), errno.EINVAL)
        self.assertEqual(self.mmap(0x400, prot=1), errno.EINVAL)
        self.assertEqual(self.mmap(0x1000, fd=3), errno.EINVAL)
        self.assertEqual(self.mmap(length=0), errno.EINVAL)
        self.assertEqual(self.mmap(length=(1 << 64)-1), errno.ENOMEM)
        for exponent, length, expected in ((20, 0x4000, 20), (1, 0x4000, 14),
                                            (1, 0x200000, 21), (255, 0x4000, 255)):
            self.assertEqual(self.mmap(0x1000 | exponent << 24, length=length), 0)
            self.assertEqual(C.c_uint(self.req.flags).value >> 24, expected)

    def test_actual_vm_return_and_errno_are_preserved(self):
        self.assertEqual(self.mmap(0x3000, addr=0x880000000, output=0x990004000), 0)
        self.assertEqual(self.lib.returned(), 0x990004000)
        self.assertEqual(self.lib.attrs(0x990004000), 0x2000)
        self.assertEqual(self.lib.attrs(0x880000000), 0)
        for error in (errno.ENOMEM, errno.EINVAL, errno.EACCES):
            self.assertEqual(self.mmap(0x3000, error=error), error)
            self.assertEqual(self.lib.count_calls(), 1)


class KinfoOracle(unittest.TestCase):
    """Run the guest's production kinfo parser against malformed/wrong mappings."""
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-mmap-kinfo-")
        cls.addClassCleanup(cls.tmp.cleanup)
        src = (REPO / "tests/orbis/images/mmap_probe.h").read_text().replace('#include "sce_test.h"', '')
        shim = r"""
#include <string.h>
typedef unsigned long u64;
typedef long i64;
#define NR_MMAP 477
#define NR_MUNMAP 73
static char data[128*1400];
static unsigned long data_len;
static int sysctl_error;
static void out(const char *s) { (void)s; }
static i64 sc6(i64 nr, i64 a, i64 b, i64 c, i64 d, i64 e, i64 g, int *f) {
 (void)a; (void)b; (void)e; (void)g; *f=0;
 if(nr==20) return 123;
 if(nr==202) {
  *f=sysctl_error;
  if(!*f) { memcpy((void *)c,data,data_len); *(u64 *)d=data_len; }
 }
 return 0;
}
"""
        api = r"""
int probe(const void *p, unsigned long n, int error, int prot, int guard, int flags) {
 memcpy(data,p,n); data_len=n; sysctl_error=error;
 return mapping(0x880000000UL,0x4000,prot,guard,flags) && fails == 0;
}
"""
        cfile, lib = Path(cls.tmp.name)/"kinfo.c", Path(cls.tmp.name)/"kinfo.so"
        cfile.write_text(shim + src + api)
        cc = os.environ.get("CC") or shutil.which("clang")
        p = subprocess.run([cc, "-shared", "-fPIC", "-Wall", "-Wextra", "-Werror",
                            "-Wno-unused-function", str(cfile), "-o", str(lib)],
                           capture_output=True, text=True)
        if p.returncode:
            raise RuntimeError(p.stderr)
        cls.lib = C.CDLL(str(lib))
        cls.lib.probe.argtypes = [C.c_void_p, C.c_ulong, C.c_int, C.c_int, C.c_int, C.c_int]

    def test_kinfo_cpu_flags_type_coverage_and_bad_snapshots(self):
        import struct
        def entry(prot=3, flags=0, kind=3, start=0x880000000, end=0x880004000):
            buf = bytearray(64)
            struct.pack_into("<iiQQ", buf, 0, 64, kind, start, end)
            struct.pack_into("<i", buf, 44, flags)
            struct.pack_into("<i", buf, 56, prot)
            return buf
        def probe(buf, prot=3, guard=0, flags=0, error=0):
            data = C.create_string_buffer(bytes(buf))
            return self.lib.probe(data, len(buf), error, prot, guard, flags)
        self.assertEqual(probe(entry()), 1)
        self.assertEqual(probe(entry(prot=0x3b)), 1)  # native max-protection bits ignored
        self.assertEqual(probe(entry(prot=0, flags=3, kind=9), prot=0, guard=1, flags=3), 1)
        self.assertEqual(probe(entry(flags=4), flags=4), 1)
        for buf in (entry(prot=1), entry(kind=9), entry(flags=4),
                    entry(end=0x880003000), entry(start=0x880004000),
                    entry()+entry(), entry()[:63], b"", bytes(64), entry()+b"x"):
            with self.subTest(buf=bytes(buf).hex()):
                self.assertEqual(probe(buf), 0)
        self.assertEqual(probe(entry(), error=1), 0)
        for stride in (0, -1, 65, 128):
            buf = entry()
            struct.pack_into("<i", buf, 0, stride)
            self.assertEqual(probe(buf), 0)


if __name__ == "__main__":
    unittest.main()
