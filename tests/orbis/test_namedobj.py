"""Host execution of production 557/558 and sce_proc lifetime code; no guest.

Only kernel primitives are doubled. POSIX mutexes exercise real serialization;
allocation accounting checks exec/exit detachment and the final reference.
Run: python3 -m unittest discover -s tests/orbis -p test_namedobj.py -v
"""
from concurrent.futures import ThreadPoolExecutor
import ctypes as C
import errno
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import threading
import unittest


REPO = Path(__file__).resolve().parents[2]
SCE = REPO / "kernel/sys/compat/sce"
SHIM = r"""
#define orbis_gc_detach(sp) ((void)(sp)) /* transport absent in lifetime harness */
#define MAXPATHLEN 1024
#include <assert.h>
#include <errno.h>
#include <limits.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdatomic.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#include <sys/queue.h>
#include "compat/sce/sce_sysctl.h"
#include "compat/sce/sce_xi.h"
#define _KERNEL
#include "compat/sce/sce_namedobj.h"
#ifndef __offsetof
#define __offsetof(s,f) offsetof(s,f)
#endif
#include "compat/sce/sce_dmem.h"
#include "compat/sce/sce_authinfo.h"
#define M_SCE_DYNLIB 2
#define M_WAITOK 1
#define M_ZERO 2
#define MALLOC_DEFINE(var, shortname, desc) int var = 1
#define CTASSERT(expr) _Static_assert(expr, #expr)
static _Atomic int live[3];
static _Thread_local int sce_locked;
static void (*namedobj_allocated)(void);
static void (*proc_allocated)(void);
static void *host_malloc(size_t n, int kind, int flags) {
 assert(!(flags & M_WAITOK) || !sce_locked);
 void *p = flags & M_ZERO ? calloc(1,n) : malloc(n);
 assert(p); live[kind]++;
 if(kind == 1 && namedobj_allocated) namedobj_allocated();
 if(kind == 2 && proc_allocated) proc_allocated();
 return p;
}
static void host_free(void *p, int kind) {
 if(p) { live[kind]--; free(p); }
}
#define malloc(n, kind, flags) host_malloc(n, kind, flags)
#define mallocarray(n, s, kind, flags) host_malloc((n)*(s), kind, flags)
#define free(p, kind) host_free(p, kind)
struct sce_evf_owner { int unused; };
static int evf_detaches;
static void sce_evf_detach(struct sce_evf_owner *o) {
 assert(!sce_locked);
 if(o) { evf_detaches++;free(o,0); }
}
struct sce_sema_owner { int unused; };
static int sema_detaches;
static void sce_sema_detach(struct sce_sema_owner *o) {
 assert(!sce_locked);
 if(o) { sema_detaches++;free(o,0); }
}
struct sce_ipmi_owner { int unused; };
static int ipmi_detaches;
static void sce_ipmi_detach(struct sce_ipmi_owner *ipmi) {
 assert(!sce_locked);
 if(ipmi) { ipmi_detaches++;free(ipmi,0); }
}
struct sce_proc;
static void sce_scanin_detach(struct sce_proc *sp) { (void)sp; assert(!sce_locked); }
static void sce_hid_detach(struct sce_proc *sp) { (void)sp; assert(!sce_locked); }
/* Kernel budget primitives doubled in the general lifetime harness. */
struct sce_budget { unsigned int refs; };
static void __attribute__((unused)) sce_budget_hold(struct sce_budget *b) { if(b) b->refs++; }
static void sce_budget_drop(struct sce_budget *b) { if(b && --b->refs==0) free(b,0); }
struct vm_object { int refs; };
static void vm_object_deallocate(struct vm_object *o) {
 if(o && --o->refs == 0) free(o,0);
}
struct sx { pthread_mutex_t mutex; };
static void sx_init(struct sx *s, const char *name) {
 (void)name; assert(!pthread_mutex_init(&s->mutex,NULL));
}
static void sx_destroy(struct sx *s) { assert(!pthread_mutex_destroy(&s->mutex)); }
static void sx_xlock(struct sx *s) { assert(!pthread_mutex_lock(&s->mutex)); sce_locked++; }
static void sx_xunlock(struct sx *s) { sce_locked--; assert(!pthread_mutex_unlock(&s->mutex)); }
#define sx_slock sx_xlock
#define sx_sunlock sx_xunlock
#define KASSERT(c, m) assert(c)
/* The Sony sysvec; a process with another p_sysent owns no Sony state. */
static void *sce_exec_sysvec = (void *)1;
static void *sce_prospero_sysvec = (void *)2;
static bool sce_is_sony_sysvec(const void *sv) {
 return sv && (sv==sce_exec_sysvec || sv==sce_prospero_sysvec);
}
struct proc { pthread_mutex_t mutex; void *p_emuldata; void *p_sysent; };
#define MA_OWNED 1
#define PROC_LOCK(p) assert(!pthread_mutex_lock(&(p)->mutex))
#define PROC_UNLOCK(p) assert(!pthread_mutex_unlock(&(p)->mutex))
#define PROC_LOCK_ASSERT(p, mode) ((void)(p), (void)(mode))
struct thread { struct proc *td_proc; long td_retval[2]; };
struct knlist { int unused; };
static void knlist_init_mtx(struct knlist *k, void *m) { (void)k; (void)m; }
static void knlist_destroy(struct knlist *k) { (void)k; }
static void knlist_clear(struct knlist *k, int v) { (void)k; (void)v; }
static void refcount_init(unsigned int *r, int n) { *r=n; }
static void refcount_acquire(unsigned int *r) { assert(__atomic_fetch_add(r,1,__ATOMIC_RELAXED)>0); }
static bool refcount_release(unsigned int *r) {
 unsigned n=__atomic_fetch_sub(r,1,__ATOMIC_ACQ_REL); assert(n>0); return n==1;
}
struct sce_proc;
struct sce_proc *sce_proc_hold(struct proc *);
void sce_proc_release(struct sce_proc *);
void sce_proc_free(struct proc *);
static void sce_mdbg_detach(struct proc *p,struct sce_proc *sp) { (void)p;(void)sp; }
struct sce_obj { TAILQ_ENTRY(sce_obj) link; char *dynlib; void *plt_rela, *plt_cont, *plt_compact, *lazy_miss_logged; };
static int copyinstr(const void *src, void *dst, size_t n, size_t *done) {
 assert(!sce_locked);
 if((uintptr_t)src < 4096) return EFAULT;
 for(size_t i=0;i<n;i++) {
  ((char *)dst)[i]=((const char *)src)[i];
  if(!((char *)dst)[i]) { if(done) *done=i+1; return 0; }
 }
 return ENAMETOOLONG;
}
struct orbis_namedobj_create_args { const char *name; uintptr_t object; int type; };
struct orbis_namedobj_delete_args { int id, type; };
"""
API = r"""
static struct proc processes[2] = {
 { PTHREAD_MUTEX_INITIALIZER, NULL, (void *)1 }, { PTHREAD_MUTEX_INITIALIZER, NULL, (void *)1 }
};
static struct sce_proc *held[2];
long create(int p, const char *name, uintptr_t object, int type) {
 struct thread td={.td_proc=&processes[p]};
 struct orbis_namedobj_create_args ap={name,object,type};
 int e=sys_orbis_namedobj_create(&td,&ap);
 return e ? -e : td.td_retval[0];
}
long destroy(int p, int id, int type) {
 struct thread td={.td_proc=&processes[p],.td_retval={123,456}};
 struct orbis_namedobj_delete_args ap={id,type};
 int e=sys_orbis_namedobj_delete(&td,&ap);
 return e ? -e : td.td_retval[0];
}
int stored(int p, int id, uintptr_t value, int type, const char *name) {
 struct sce_proc *sp=sce_proc_get(&processes[p]); struct sce_namedobj *obj;
 int match=0;
 sx_xlock(&sp->lock);
 TAILQ_FOREACH(obj,&sp->namedobjs.objects,link) {
  if(obj->id==id) match=obj->object==value && obj->type==type && !strcmp(obj->name,name);
 }
 sx_xunlock(&sp->lock); return match;
}
void attach_mmap_attr(int p) {
 struct sce_proc *sp=sce_proc_get(&processes[p]);
 struct sce_mmap_attr *a=malloc(sizeof(*a),M_SCE_DYNLIB,M_WAITOK|M_ZERO);
 strcpy(a->name,"old heap");
 sx_xlock(&sp->aspace->lock); TAILQ_INSERT_TAIL(&sp->aspace->mmap_attrs,a,link); sx_xunlock(&sp->aspace->lock);
}
int mmap_name_present(int p, int old) {
 struct sce_proc *sp=old ? held[p] : sce_proc_get(&processes[p]);
 struct sce_mmap_attr *a=TAILQ_FIRST(&sp->aspace->mmap_attrs);
 return a && !strcmp(a->name,"old heap");
}
void attach_ipmi(int p) {
 struct sce_proc *sp=sce_proc_get(&processes[p]);
 sp->ipmi=malloc(sizeof(*sp->ipmi),0,M_WAITOK|M_ZERO);
}
void attach_evf(int p) {
 struct sce_proc *sp=sce_proc_get(&processes[p]);
 sp->evf=malloc(sizeof(*sp->evf),0,M_WAITOK|M_ZERO);
}
int detached_evf(void) { return evf_detaches; }
void attach_sema(int p) {
 struct sce_proc *sp=sce_proc_get(&processes[p]);
 sp->sema=malloc(sizeof(*sp->sema),0,M_WAITOK|M_ZERO);
}
int detached_sema(void) { return sema_detaches; }
int held_sema_gone(int p) { return held[p]->sema == NULL; }
int held_evf_gone(int p) { return held[p]->evf == NULL; }
int detached_ipmi(void) { return ipmi_detaches; }
int held_ipmi_gone(int p) { return held[p]->ipmi == NULL; }
void detach(int p) { sce_proc_free(&processes[p]); }
void hold(int p) {
 PROC_LOCK(&processes[p]); held[p]=sce_proc_hold(&processes[p]); PROC_UNLOCK(&processes[p]);
}
void release(int p) { sce_proc_release(held[p]); held[p]=NULL; }
static struct vm_object *mapped_objects[2];
int dmem_fresh(int p, int old) {
 struct sce_proc *sp=old ? held[p] : sce_proc_get(&processes[p]);
 return sp->aspace->dmem[0].capacity == SCE_DMEM_CAPACITY &&
  sp->aspace->dmem[1].capacity == 0 && sp->aspace->dmem[2].capacity == 0 &&
  TAILQ_EMPTY(&sp->aspace->dmem[0].allocations) && sp->aspace->dmem[0].objects[0] == NULL;
}
void attach_dmem(int p) {
 struct sce_proc *sp=sce_proc_get(&processes[p]);
 struct sce_dmem_allocation *a=malloc(sizeof(*a),M_SCE_DYNLIB,M_WAITOK|M_ZERO);
 struct vm_object *o=malloc(sizeof(*o),0,M_WAITOK|M_ZERO);
 a->end=0x4000; o->refs=2; /* pool + one surviving VM mapping */
 sx_xlock(&sp->aspace->lock);
 TAILQ_INSERT_TAIL(&sp->aspace->dmem[0].allocations,a,link);
 sp->aspace->dmem[0].objects[0]=o;
 mapped_objects[p]=o;
 sx_xunlock(&sp->aspace->lock);
}
static struct sce_aspace *aspaces[2];
void hold_aspace(int p, int slot) {
 struct sce_proc *sp;
 PROC_LOCK(&processes[p]); sp=sce_proc_hold(&processes[p]); PROC_UNLOCK(&processes[p]);
 assert(sp && !aspaces[slot]);
 aspaces[slot]=sp->aspace;
 sce_aspace_hold(aspaces[slot]);
 sce_proc_release(sp);
}
void release_aspace(int slot) {
 sce_aspace_release(aspaces[slot]); aspaces[slot]=NULL;
}
unsigned aspace_refs(int slot) { return __atomic_load_n(&aspaces[slot]->refs,__ATOMIC_RELAXED); }
int aspace_name_present(int slot) {
 struct sce_aspace *sa=aspaces[slot]; int present;
 sx_xlock(&sa->lock);
 struct sce_mmap_attr *a=TAILQ_FIRST(&sa->mmap_attrs);
 present=a && !strcmp(a->name,"old heap");
 sx_xunlock(&sa->lock); return present;
}
int aspace_fresh(int p) {
 struct sce_aspace *sa=sce_proc_get(&processes[p])->aspace;
 return sa->refs==1 && sa->next_handle==1 && sa->next_tls_index==1 &&
  sa->static_tls_size==0 && sa->static_tls_align==16 &&
  !sa->startup_done && !sa->startup_error && TAILQ_EMPTY(&sa->objs) &&
  TAILQ_EMPTY(&sa->mmap_attrs) && !sa->bpool.total && !sa->bpool.committed &&
  !sa->dmem_mapper && !sa->dmem_map_len && !sa->dmem_map_offset &&
  !sa->dmem_map_flags && !sa->dmem_map_direct && !sa->dmem_map_pool;
}
void churn_aspace(int slot) {
 struct sce_aspace *sa=aspaces[slot];
 for(int i=0;i<10000;i++) { sce_aspace_hold(sa); sce_aspace_release(sa); }
}
void attach_dynlib(int p) {
 struct sce_aspace *sa=sce_proc_get(&processes[p])->aspace;
 struct sce_obj *obj=malloc(sizeof(*obj),M_SCE_DYNLIB,M_WAITOK|M_ZERO);
 obj->dynlib=malloc(32,M_SCE_DYNLIB,M_WAITOK|M_ZERO);
 sx_xlock(&sa->lock); TAILQ_INSERT_TAIL(&sa->objs,obj,link); sx_xunlock(&sa->lock);
}
int mapped_refs(int p) { return mapped_objects[p]->refs; }
void drop_mapping(int p) { vm_object_deallocate(mapped_objects[p]); mapped_objects[p]=NULL; }
void proc_allocation_hook(void (*hook)(void)) { proc_allocated=hook; }
void allocation_hook(void (*hook)(void)) { namedobj_allocated=hook; }
int allocations(int kind) { return live[kind]; }
int capacity(void) { return SCE_NAMEDOBJ_MAX; }
int id_max(void) { return SCE_NAMEDOBJ_ID_MAX; }
int name_max(void) { return SCE_NAMEDOBJ_NAME_MAX; }
int entry_size(void) { return sizeof(struct sce_namedobj); }
int reserved(int p) { return sce_proc_get(&processes[p])->namedobjs.pending; }
"""


DMEM_REGISTRY = r"""
#define SA_XLOCKED 1
#define sx_assert(s, mode) do { (void)(s); (void)(mode); assert(sce_locked); } while (0)
static pthread_mutex_t registry_mutex=PTHREAD_MUTEX_INITIALIZER;
static struct sx sce_dmem_lock;
static TAILQ_HEAD(, sce_dmem_pool) sce_dmem_pools = TAILQ_HEAD_INITIALIZER(sce_dmem_pools);
static uint64_t sce_dmem_next_image;
static void prison_free(struct prison *p) { (void)p; }
#define registry_xlock(s) ((s)==&sce_dmem_lock ? (void)pthread_mutex_lock(&registry_mutex) : sx_xlock(s))
#define registry_xunlock(s) ((s)==&sce_dmem_lock ? (void)pthread_mutex_unlock(&registry_mutex) : sx_xunlock(s))
"""


def dmem_lifetime(dmem):
    pool = dmem[dmem.index("/* MEASURED payload D1/B1/B2;"):dmem.index("/* No fd owns a domain:")]
    return DMEM_REGISTRY + pool.replace("sx_xlock(","registry_xlock(").replace("sx_xunlock(","registry_xunlock(")


class NamedObjects(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-namedobj-")
        cls.addClassCleanup(cls.tmp.cleanup)
        cc = os.environ.get("CC") or shutil.which("clang")
        if not cc:
            raise RuntimeError("host clang required (CC)")
        header = (SCE / "sce_dynlib.h").read_text()
        state = header[header.index("struct sce_mmap_attr {"):header.index("struct sce_proc\t*")]
        dynlib = (SCE / "sce_dynlib.c").read_text()
        lifecycle = dynlib[dynlib.index("void\nsce_dynlib_obj_free("):
                           dynlib.index("struct sce_obj *\nsce_dynlib_find_handle(")]
        handlers = re.sub(r"^#include[^\n]*\n", "",
                          (SCE / "sce_namedobj.c").read_text(), flags=re.M)
        cfile = Path(cls.tmp.name) / "namedobj.c"
        library = Path(cls.tmp.name) / "namedobj.so"
        dmem = (SCE / "sce_dmem.c").read_text()
        pool_lifetime = dmem_lifetime(dmem)
        cls.source = SHIM + state + pool_lifetime + lifecycle + handlers + API
        cls.cc = cc
        cfile.write_text(cls.source)
        subprocess.run([cc, "-shared", "-fPIC", "-pthread", "-O2", "-Wall", "-Wextra",
                        "-Werror", "-I", str(REPO / "kernel/sys"), str(cfile),
                        "-o", str(library)], check=True)
        cls.lib = C.CDLL(str(library))
        cls.lib.create.argtypes = [C.c_int, C.c_void_p, C.c_size_t, C.c_int]
        cls.lib.create.restype = cls.lib.destroy.restype = C.c_long
        cls.lib.destroy.argtypes = [C.c_int, C.c_int, C.c_int]
        cls.lib.stored.argtypes = [C.c_int, C.c_int, C.c_size_t, C.c_int, C.c_char_p]
        cls.hook_type = C.CFUNCTYPE(None)
        cls.lib.allocation_hook.argtypes = [cls.hook_type]
        cls.lib.proc_allocation_hook.argtypes = [cls.hook_type]

    def tearDown(self):
        self.lib.detach(0)
        self.lib.detach(1)
        self.assertEqual(self.lib.allocations(0), 0, "dmem object leak")
        self.assertEqual(self.lib.allocations(1), 0, "named object leak")
        self.assertEqual(self.lib.allocations(2), 0, "sce_proc leak")

    def test_aspace_create_hold_release_frees_only_the_last_reference(self):
        self.assertTrue(self.lib.aspace_fresh(0))
        self.lib.attach_mmap_attr(0)
        self.lib.attach_dynlib(0)
        self.lib.attach_dmem(0)
        self.lib.hold_aspace(0, 0)
        self.lib.hold_aspace(0, 1)
        self.assertEqual(self.lib.aspace_refs(0), 3)
        self.lib.detach(0)
        self.assertEqual(self.lib.aspace_refs(0), 2)
        self.assertEqual(self.lib.allocations(2), 5)  # aspace, attr, obj+data, dmem record
        self.assertTrue(self.lib.aspace_name_present(0))
        self.lib.release_aspace(0)
        self.assertEqual(self.lib.aspace_refs(1), 1)
        self.assertTrue(self.lib.aspace_name_present(1))
        self.assertEqual(self.lib.mapped_refs(0), 2)
        self.lib.release_aspace(1)
        self.assertEqual(self.lib.allocations(2), 0)
        self.assertEqual(self.lib.mapped_refs(0), 1)
        self.lib.drop_mapping(0)

    def test_aspace_hold_outlives_exec_and_process_reader(self):
        self.lib.attach_mmap_attr(0)
        self.lib.hold(0)
        self.lib.hold_aspace(0, 0)
        self.lib.detach(0)
        self.assertTrue(self.lib.aspace_fresh(0))
        self.lib.release(0)
        self.assertEqual(self.lib.aspace_refs(0), 1)
        self.assertTrue(self.lib.aspace_name_present(0))
        self.assertFalse(self.lib.mmap_name_present(0, 0))
        self.lib.release_aspace(0)
        self.assertEqual(self.lib.allocations(2), 2)  # new process and aspace

    def test_aspace_concurrent_reference_churn_after_process_detach(self):
        self.lib.attach_mmap_attr(0)
        self.lib.hold_aspace(0, 0)
        self.lib.detach(0)
        with ThreadPoolExecutor(max_workers=4) as pool:
            list(pool.map(lambda _: self.lib.churn_aspace(0), range(4)))
        self.assertEqual(self.lib.aspace_refs(0), 1)
        self.assertTrue(self.lib.aspace_name_present(0))
        self.lib.release_aspace(0)
        self.assertEqual(self.lib.allocations(2), 0)

    def test_aspace_lifetime_under_address_and_undefined_sanitizers(self):
        directory = Path(self.tmp.name)
        source = directory / "aspace_lifetime.c"
        source.write_text(self.source + (REPO / "tests/orbis/host/aspace_lifetime.c").read_text())
        exe = directory / "aspace_lifetime"
        subprocess.run([self.cc, "-pthread", "-O1", "-g", "-Wall", "-Wextra", "-Werror",
                        "-fsanitize=address,undefined", "-fno-omit-frame-pointer",
                        "-I", str(REPO / "kernel/sys"), str(source), "-o", str(exe)],
                       check=True, capture_output=True)
        subprocess.run([str(exe)], check=True, capture_output=True)

    def test_evf_detaches_before_final_process_reference_release(self):
        before = self.lib.detached_evf()
        self.lib.attach_evf(0)
        self.lib.hold(0)
        self.lib.detach(0)
        self.assertEqual(self.lib.detached_evf(), before + 1)
        self.assertTrue(self.lib.held_evf_gone(0))
        self.lib.release(0)

    def test_sema_detaches_before_final_process_reference_release(self):
        before = self.lib.detached_sema()
        self.lib.attach_sema(0)
        self.lib.hold(0)
        self.lib.detach(0)
        self.assertEqual(self.lib.detached_sema(), before + 1)
        self.assertTrue(self.lib.held_sema_gone(0))
        self.lib.release(0)

    def test_ipmi_detaches_before_final_process_reference_release(self):
        self.lib.attach_ipmi(0)
        self.lib.hold(0)
        before=self.lib.detached_ipmi()
        self.lib.detach(0)
        self.assertEqual(self.lib.detached_ipmi(), before+1)
        self.assertEqual(self.lib.held_ipmi_gone(0), 1)
        self.assertGreater(self.lib.allocations(2), 0)
        self.lib.release(0)

    def test_round_trip_copies_name_and_keeps_full_opaque_value(self):
        name = C.create_string_buffer(b"mutex")
        value = 0xfedcba9876543210
        obj = self.lib.create(0, name, value, 0x101)
        self.assertGreater(obj, 0)
        name.value = b"other"
        self.assertEqual(self.lib.stored(0, obj, value, 0x101, b"mutex"), 1)
        self.assertEqual(self.lib.destroy(0, obj, 0x107), -errno.EINVAL)
        self.assertEqual(self.lib.destroy(0, obj, 0x101), 0)
        self.assertEqual(self.lib.destroy(0, obj, 0x101), -errno.ESRCH)
        for unknown in (0, -1, 0x7fffffff):
            self.assertEqual(self.lib.destroy(0, unknown, 0x101), -errno.ESRCH)

    def test_bad_names_do_not_allocate_or_consume_ids(self):
        self.assertEqual(self.lib.name_max(), 32)  # 31 bytes plus NUL, MEASURED
        for name, error in ((None, errno.EFAULT), (1, errno.EFAULT),
                            (b"n" * 32, errno.ENAMETOOLONG)):
            self.assertEqual(self.lib.create(0, name, 0, 0x101), -error)
        self.assertEqual(self.lib.allocations(1), 0)
        self.assertEqual(self.lib.allocations(2), 0)
        self.assertEqual(self.lib.create(0, b"n" * 31, 0, 0x101), 1)

    def test_process_isolation_and_duplicate_names(self):
        first = self.lib.create(0, b"same", 1, 0x101)
        self.assertEqual(self.lib.destroy(1, first, 0x101), -errno.ESRCH)
        duplicate = self.lib.create(0, b"same", 2, 0x101)
        self.assertNotEqual(first, duplicate)
        child = self.lib.create(1, b"same", 3, 0x101)
        self.assertEqual(self.lib.destroy(1, child, 0x101), 0)
        self.assertEqual(self.lib.stored(0, first, 1, 0x101, b"same"), 1)
        self.assertEqual(self.lib.stored(0, duplicate, 2, 0x101, b"same"), 1)

    def test_capacity_recovers_reusing_lowest_free_ids(self):
        self.assertEqual(self.lib.capacity(), 4096)
        self.assertEqual(self.lib.id_max(), 0xffff)
        self.assertLessEqual(self.lib.capacity(), self.lib.id_max())
        self.assertEqual(self.lib.entry_size(), 64)
        ids = [self.lib.create(0, b"many", i, 0x101 + (i & 1))
               for i in range(self.lib.capacity())]
        self.assertEqual(ids, list(range(1, self.lib.capacity() + 1)))
        self.assertTrue(all(obj <= 0xffff for obj in ids))
        self.assertEqual(len(set(ids)), self.lib.capacity())
        self.assertEqual(self.lib.create(0, b"full", 0, 0x101), -errno.EAGAIN)
        self.assertEqual(self.lib.allocations(1), self.lib.capacity())
        self.assertEqual(self.lib.create(0, b"n" * 32, 0, 0x101), -errno.ENAMETOOLONG)
        self.assertEqual(self.lib.create(0, b"n" * 31, 0, 0x102), -errno.EAGAIN)
        self.assertEqual(self.lib.allocations(1), self.lib.capacity())
        for obj in (ids[0], ids[len(ids) // 2], ids[-1]):
            self.assertEqual(self.lib.destroy(0, obj, 0x107), -errno.EINVAL)
        self.assertEqual(self.lib.create(0, b"still full", 0, 0x101), -errno.EAGAIN)
        holes = [ids[0], ids[len(ids) // 2], ids[-1]]
        for obj in reversed(holes):
            kind = 0x101 + ((obj - 1) & 1)
            self.assertEqual(self.lib.destroy(0, obj, kind), 0)
            self.assertEqual(self.lib.destroy(0, obj, kind), -errno.ESRCH)
        for obj in holes:
            fresh = self.lib.create(0, b"fresh", obj, 0x101)
            self.assertEqual(fresh, obj)
            self.assertEqual(self.lib.stored(0, fresh, obj, 0x101, b"fresh"), 1)

    def test_mutex_ids_survive_churn_past_16_bit_boundary(self):
        # Keep an older same-type object live so truncated IDs cannot delete it.
        guard = self.lib.create(0, b"guard", 0xfeed, 0x101)
        for i in range(0x10001):
            obj = self.lib.create(0, b"churn", i, 0x101)
            self.assertTrue(1 <= obj <= 0xffff)
            self.assertNotEqual(obj, guard)
            packed = obj | 0x1010000  # READ: libkernel 11.00 @0x13af4
            self.assertEqual(packed >> 16, 0x101)
            self.assertEqual(self.lib.stored(0, packed & 0xffff, i, 0x101, b"churn"), 1)
            self.assertEqual(self.lib.destroy(0, packed & 0xffff, packed >> 16), 0)
        obj = self.lib.create(0, b"after churn", 0xbeef, 0x101)
        packed = obj | 0x1010000
        self.assertEqual(self.lib.destroy(0, packed & 0xffff, packed >> 16), 0)
        self.assertEqual(self.lib.destroy(0, obj, 0x101), -errno.ESRCH)
        self.assertEqual(self.lib.stored(0, guard, 0xfeed, 0x101, b"guard"), 1)
        self.assertEqual(self.lib.destroy(0, guard, 0x101), 0)

    def test_pending_allocation_reserves_last_slot_without_blocking_deletes(self):
        for i in range(self.lib.capacity() - 1):
            self.assertGreater(self.lib.create(0, b"many", i, 0x101), 0)
        allocated, resume = threading.Event(), threading.Event()
        def pause():
            allocated.set()
            resume.wait(timeout=10)
        hook = self.hook_type(pause)
        self.lib.allocation_hook(hook)
        try:
            with ThreadPoolExecutor(max_workers=2) as pool:
                winner = pool.submit(self.lib.create, 0, b"race", 0, 0x101)
                try:
                    self.assertTrue(allocated.wait(timeout=5))
                    self.assertEqual(self.lib.reserved(0), 1)
                    for _ in range(8):
                        self.assertEqual(self.lib.create(0, b"full", 0, 0x102), -errno.EAGAIN)
                    self.assertEqual(self.lib.allocations(1), self.lib.capacity())
                    self.assertEqual(self.lib.destroy(0, 1, 0x101), 0)
                finally:
                    resume.set()
                self.assertEqual(winner.result(timeout=5), 1)
            self.assertEqual(self.lib.reserved(0), 0)
            self.assertEqual(self.lib.create(0, b"last", 1, 0x102), self.lib.capacity())
            self.assertEqual(self.lib.allocations(1), self.lib.capacity())
        finally:
            self.lib.allocation_hook(self.hook_type())

    def test_exec_exit_free_entries_at_the_last_reference(self):
        self.lib.create(0, b"old image", 0, 0x101)
        self.lib.hold(0)
        try:
            self.lib.detach(0)
            self.assertEqual(self.lib.allocations(1), 1)
            self.assertEqual(self.lib.create(0, b"new image", 0, 0x101), 1)
            self.assertEqual(self.lib.allocations(1), 2)
        finally:
            self.lib.release(0)
        self.assertEqual(self.lib.allocations(1), 1)
        self.lib.detach(0)
        self.assertEqual(self.lib.allocations(1), 0)

    def test_mmap_attributes_survive_detach_until_final_reference(self):
        self.lib.attach_mmap_attr(0)
        self.assertEqual(self.lib.allocations(2), 3)  # process, aspace and attribute
        self.lib.hold(0)
        try:
            self.lib.detach(0)
            self.assertEqual(self.lib.allocations(2), 3)
            self.assertEqual(self.lib.mmap_name_present(0, 1), 1)
            self.assertEqual(self.lib.mmap_name_present(0, 0), 0)  # fresh exec
            self.assertEqual(self.lib.allocations(2), 5)  # new process/aspace, empty names
            self.lib.attach_mmap_attr(0)  # a new exec's independent process state
            self.assertEqual(self.lib.allocations(2), 6)
        finally:
            self.lib.release(0)
        self.assertEqual(self.lib.allocations(2), 3)
        self.lib.detach(0)
        self.assertEqual(self.lib.allocations(2), 0)

    def test_direct_domain_detaches_and_mapping_outlives_final_proc_reference(self):
        self.assertEqual(self.lib.dmem_fresh(0, 0), 1)
        self.lib.attach_dmem(0)
        self.lib.hold(0)
        try:
            self.lib.detach(0)
            self.assertEqual(self.lib.mapped_refs(0), 2)
            self.assertEqual(self.lib.dmem_fresh(0, 1), 0)  # held old domain
            self.assertEqual(self.lib.dmem_fresh(0, 0), 1)  # exec's new domain
            self.assertEqual(self.lib.dmem_fresh(1, 0), 1)  # independent process
        finally:
            self.lib.release(0)
        self.assertEqual(self.lib.mapped_refs(0), 1)
        self.assertEqual(self.lib.allocations(0), 1)
        self.lib.drop_mapping(0)
        self.assertEqual(self.lib.allocations(0), 0)

    def test_losing_lazy_process_init_frees_its_empty_domain(self):
        gate = threading.Barrier(2)
        hook = self.hook_type(lambda: gate.wait(timeout=5))
        self.lib.proc_allocation_hook(hook)
        try:
            with ThreadPoolExecutor(max_workers=2) as pool:
                results = list(pool.map(lambda _: self.lib.dmem_fresh(0, 0), range(2)))
            self.assertEqual(results, [1, 1])
            self.assertEqual(self.lib.allocations(2), 2)
        finally:
            self.lib.proc_allocation_hook(self.hook_type())

    def test_concurrent_creates_and_deletes(self):
        # Initialize the process before racing calls, as imgact_sce does.
        first = self.lib.create(0, b"first", 0, 0x101)
        self.assertEqual(self.lib.destroy(0, first, 0x101), 0)
        with ThreadPoolExecutor(max_workers=8) as pool:
            ids = list(pool.map(lambda i: self.lib.create(0, b"race", i, 0x101),
                                range(self.lib.capacity() + 8)))
            positive = [obj for obj in ids if obj > 0]
            self.assertEqual(len(set(positive)), self.lib.capacity())
            self.assertEqual(ids.count(-errno.EAGAIN), 8)
            results = list(pool.map(lambda _: self.lib.destroy(0, positive[0], 0x101), range(8)))
            self.assertEqual(results.count(0), 1)
            self.assertEqual(results.count(-errno.ESRCH), 7)
            results = list(pool.map(lambda obj: self.lib.destroy(0, obj, 0x101), positive[1:]))
            self.assertEqual(set(results), {0})
        self.assertEqual(self.lib.allocations(1), 0)

    def test_empty_names_and_unknown_types_are_opaque(self):
        for kind in (0, -1, 0x101, 0x102, 0x103, 0x104, 0x107):
            obj = self.lib.create(0, b"", 0, kind)
            self.assertGreater(obj, 0)
            self.assertEqual(self.lib.destroy(0, obj, kind), 0)


if __name__ == "__main__":
    unittest.main()
