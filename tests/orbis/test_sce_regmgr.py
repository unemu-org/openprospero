"""Execute production registry handlers with bounded user-memory doubles, no VM needed."""
import ctypes as C
import concurrent.futures
import errno
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "tools/contracts"))
sys.dont_write_bytecode = True
import regmgr as R

SHIM = r'''
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <errno.h>
#include <string.h>
#include <assert.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <stdio.h>
#include <unistd.h>
#include <fcntl.h>
#include <sys/stat.h>
static uint32_t le32dec(const void *p) {
 const unsigned char *s=p;return (uint32_t)s[0]|(uint32_t)s[1]<<8|(uint32_t)s[2]<<16|(uint32_t)s[3]<<24;
}
static uint64_t le64dec(const void *p) {
 return le32dec(p)|(uint64_t)le32dec((const char *)p+4)<<32;
}
static void le32enc(void *p,uint32_t v) {
 unsigned char *s=p;for(int i=0;i<4;i++)s[i]=v>>(8*i);
}
static void le64enc(void *p,uint64_t v) {
 le32enc(p,(uint32_t)v);le32enc((char *)p+4,(uint32_t)(v>>32));
}
#ifndef EFTYPE
#define EFTYPE 79
#endif
typedef unsigned int u_int;
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define MTX_DEF 0
#define M_WAITOK 1
#define M_ZERO 2
#define MALLOC_DEFINE(a,b,c) int a __unused
#define SYSINIT(a,b,c,f,v) static void *a##_init_ref __unused = (void *)f
#define SYSUNINIT(a,b,c,f,v) static void *a##_uninit_ref __unused = (void *)f
#ifndef __offsetof
#define __offsetof offsetof
#endif
static _Thread_local int locks;
static _Atomic int allocations;
static void *kmalloc(size_t n, int flags) {
 assert(!locks); void *p = flags & M_ZERO ? calloc(1,n) : malloc(n);
 assert(p); allocations++; return p;
}
static void kfree(void *p) { assert(!locks); if(p) { allocations--; free(p); } }
#define malloc(n,t,f) kmalloc(n,f)
#define free(p,t) kfree(p)
struct mtx { pthread_mutex_t mutex; };
static _Thread_local void **consumed;
static void mtx_init(struct mtx *m,const char *n,void *p,int f) {
 (void)n;(void)p;(void)f;assert(!pthread_mutex_init(&m->mutex,0));
}
static void mtx_destroy(struct mtx *m) { assert(!locks);assert(!pthread_mutex_destroy(&m->mutex)); }
static void mtx_lock(struct mtx *m) { assert(!pthread_mutex_lock(&m->mutex));locks++; }
static void mtx_unlock(struct mtx *m) {
 locks--;assert(!pthread_mutex_unlock(&m->mutex));
 if(!locks && consumed) { void **p=consumed;consumed=0;kfree(p); }
}
struct sx { pthread_mutex_t mutex; };
static _Thread_local int sleep_locks;
static void sx_init(struct sx *s,const char *n) { (void)n;assert(!pthread_mutex_init(&s->mutex,0)); }
static void sx_destroy(struct sx *s) { assert(!pthread_mutex_destroy(&s->mutex)); }
static void sx_xlock(struct sx *s) { assert(!locks);assert(!pthread_mutex_lock(&s->mutex));sleep_locks++; }
static void sx_xunlock(struct sx *s) { sleep_locks--;assert(!pthread_mutex_unlock(&s->mutex)); }
#define sx_slock sx_xlock
#define sx_sunlock sx_xunlock
#include <compat/sce/sce_authinfo.h>
struct sce_proc { struct sx lock; bool title; int ptype; struct sce_authinfo authinfo; };
static _Thread_local struct sce_proc identity = { .lock = { PTHREAD_MUTEX_INITIALIZER } };
struct proc { int unused; };
static _Thread_local struct proc process;
static struct sce_proc *sce_proc_get(struct proc *p) { assert(p==&process);return &identity; }
struct task { void (*fn)(void *,int); void *arg; };
static void *taskqueue_thread;
static _Thread_local int osd_nonsleep;
static pthread_mutex_t destroy_lock=PTHREAD_MUTEX_INITIALIZER;
static struct task *destroy_queue[64];
static int destroy_count;
#define TASK_INIT(t,p,f,a) do { (t)->fn=f;(t)->arg=a; } while(0)
static void taskqueue_enqueue(void *q,struct task *t) {
 (void)q;pthread_mutex_lock(&destroy_lock);assert(destroy_count<64);
 destroy_queue[destroy_count++]=t;pthread_mutex_unlock(&destroy_lock);
}
static void taskqueue_drain_all(void *q) {
 (void)q;assert(!locks && !sleep_locks && !osd_nonsleep);
 for(;;) {
  pthread_mutex_lock(&destroy_lock);
  struct task *t=destroy_count?destroy_queue[--destroy_count]:0;
  pthread_mutex_unlock(&destroy_lock);if(!t)break;t->fn(t->arg,1);
 }
}
struct prison { struct prison *pr_parent; struct mtx pr_mtx; void *osd; struct vnode *pr_root; };
static struct prison prison0, jails[4];
struct ucred { struct prison *cr_prison; };
static _Thread_local struct ucred cred;
struct thread { struct ucred *td_ucred; long td_retval[2]; struct proc *td_proc; };
static void (*destructor)(void *);
static int osd_jail_register(void (*f)(void *),void *m) { (void)m;destructor=f;return 1; }
static void remove_domain(struct prison *pr) {
 mtx_lock(&pr->pr_mtx);void *p=pr->osd;pr->osd=0;mtx_unlock(&pr->pr_mtx);
 if(p) { osd_nonsleep++;destructor(p);osd_nonsleep--; }
}
void clear_domains(void) {
 remove_domain(&prison0);for(int i=0;i<4;i++)remove_domain(&jails[i]);
 taskqueue_drain_all(taskqueue_thread);
}
static void osd_jail_deregister(int s) { (void)s;clear_domains(); }
static void **osd_reserve(int s) { (void)s;return kmalloc(sizeof(void *),M_ZERO); }
static void osd_free_reserved(void **p) { kfree(p); }
static void *osd_jail_get(struct prison *pr,int s) { (void)s;return pr->osd; }
static int osd_jail_set_reserved(struct prison *pr,int s,void **p,void *v) {
 (void)s;assert(locks);pr->osd=v;consumed=p;return 0;
}
static void refcount_init(unsigned *p,unsigned n) { __atomic_store_n(p,n,__ATOMIC_SEQ_CST); }
static void refcount_acquire(unsigned *p) { __atomic_add_fetch(p,1,__ATOMIC_SEQ_CST); }
static bool refcount_release(unsigned *p) { return __atomic_sub_fetch(p,1,__ATOMIC_SEQ_CST)==0; }
static _Atomic uintptr_t gate_address;
static _Atomic int gated, released;
static pthread_mutex_t gate_lock=PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t gate_cv=PTHREAD_COND_INITIALIZER;
static void gate(const void *p) {
 if((uintptr_t)p!=atomic_load(&gate_address))return;
 pthread_mutex_lock(&gate_lock);gated=1;
 while(!released)pthread_cond_wait(&gate_cv,&gate_lock);
 pthread_mutex_unlock(&gate_lock);
}
struct orbis_regmgr_call_args { int op, id; int *result; void *value; size_t len; };
#include <compat/sce/sce_regmgr.h>
#include <compat/sce/sce_regmgr_policy.h>
static _Thread_local struct { uintptr_t p; size_t n; int write; } regions[8];
static _Thread_local int count, logs;
static _Thread_local uintptr_t fault_in, fault_out;
static _Thread_local size_t fault_prefix;
static _Thread_local struct thread td;
void select_jail(int n) { cred.cr_prison=n<0?&prison0:&jails[n];td.td_ucred=&cred; }
void set_caps(uint64_t caps) { identity.authinfo.caps[0]=caps; }
void set_identity(int title,int ptype) {
 identity.title=title;identity.ptype=ptype;
 set_caps(title?0x2000000000000000ULL:0x40001c0000000000ULL);
}
void reset(void) { count = 0; logs = 0; fault_in=fault_out=0;
 td.td_retval[0] = 123;td.td_proc=&process;set_identity(0,2);select_jail(0); }
void fault_at(int write, uintptr_t p, size_t prefix) {
 if(write)fault_out=p;else fault_in=p;fault_prefix=prefix;
}
void allow(void *p, size_t n, int write) {
 assert(count<8);
 regions[count].p = (uintptr_t)p; regions[count].n = n; regions[count++].write = write;
}
static int accessible(const void *ptr, size_t n, int write) {
 uintptr_t p = (uintptr_t)ptr;
 for (int i = 0; i < count; i++)
  if (p >= regions[i].p && p - regions[i].p <= regions[i].n &&
      n <= regions[i].n - (p - regions[i].p) && (!write || regions[i].write)) return 1;
 return 0;
}
static int copyin(const void *s, void *d, size_t n) {
 assert(!locks && !sleep_locks);
 if (!accessible(s, n, 0)) return EFAULT;
 if ((uintptr_t)s == fault_in) {
  memcpy(d,s,fault_prefix<n?fault_prefix:n);return EFAULT;
 }
 memcpy(d, s, n); return 0;
}
static int copyout(const void *s, void *d, size_t n) {
 assert(!locks && !sleep_locks);gate(d);
 if (!accessible(d, n, 1)) return EFAULT;
 if ((uintptr_t)d == fault_out) {
  memcpy(d,s,fault_prefix<n?fault_prefix:n);return EFAULT;
 }
 memcpy(d, s, n); return 0;
}
static int atomic_testandset_int(volatile unsigned int *p, unsigned int b) {
 unsigned int mask = 1U << b;return (__atomic_fetch_or(p,mask,__ATOMIC_SEQ_CST)&mask)!=0;
}
static void test_log(int priority, const char *fmt, ...) {
 (void)priority; (void)fmt; logs++;
}
#define log test_log
#define LOG_WARNING 4
#define LOG_ERR 3
'''
API = r'''
/* POSIX filesystem double for the VFS boundary only. Production codec,
 * generation choice, locks, lifecycle and commit handlers execute unchanged. */
struct vnode { char path[2048]; };
static struct vnode disk_dirs[3];
static int mounted=1, io_fault;
void set_store_root(const char *p) {
 for(int i=0;i<3;i++) { snprintf(disk_dirs[i].path,sizeof(disk_dirs[i].path),"%s/%d",p,i);assert(!mkdir(disk_dirs[i].path,0700)); }
}
static void disk_path(char *p,struct vnode *dir,int slot) {
 snprintf(p,4096,"%s/openprospero-regmgr.%s",dir->path,slot==2?"tmp":slot==1?"1":"0");
}
void clear_store(void) {
 for(int d=0;d<3;d++)for(int s=0;s<3;s++) { char p[4096];disk_path(p,&disk_dirs[d],s);unlink(p); }
 mounted=1;io_fault=0;
}
void storage_fault(int stage) { io_fault=stage; }
void storage_mounted(int yes) { mounted=yes; }
int sce_regmgr_store_open(struct thread *t,struct vnode **vp) {
 assert(sleep_locks && !locks);
 if(!mounted)return EAGAIN;
 struct prison *p=t->td_ucred->cr_prison;
 while(p!=&prison0 && p->pr_parent!=&prison0)p=p->pr_parent;
 *vp=&disk_dirs[p==&jails[0]?0:p==&jails[2]?1:2];return 0;
}
void sce_regmgr_store_close(struct vnode *vp) { (void)vp;assert(!locks && !osd_nonsleep); }
int sce_regmgr_store_read(struct vnode *vp,unsigned int slot,struct regmgr_record *r) {
 assert(sleep_locks && !locks);if(io_fault==1)return EIO;
 char p[4096];disk_path(p,vp,slot);int fd=open(p,O_RDONLY);
 if(fd<0)return errno;
 struct stat st;assert(!fstat(fd,&st));
 if(!regmgr_record_size(st.st_size)) { close(fd);return EFTYPE; }
 memset(r,0,sizeof(*r));
 ssize_t n=read(fd,r,st.st_size);int error=n==st.st_size?0:EIO;
 if(!error && le32dec(r->header+12)!=st.st_size)error=EFTYPE;
 assert(!close(fd));return error;
}
int sce_regmgr_store_write(struct vnode *vp,unsigned int slot,
 const struct regmgr_record *r,bool *renamed) {
 assert(sleep_locks && !locks);*renamed=false;
 char p[4096],dest[4096];disk_path(p,vp,2);disk_path(dest,vp,slot);
 int fd=open(p,O_WRONLY|O_CREAT|O_TRUNC,0600);if(fd<0)return errno;
 if(io_fault==2) { close(fd);return ENOSPC; }
 assert(write(fd,r,sizeof(*r))==sizeof(*r));
 if(io_fault==3) { close(fd);return EIO; }
 assert(!fsync(fd));assert(!close(fd));
 if(io_fault==4)return EIO; /* crash before rename leaves temp ignored */
 *renamed=true;if(io_fault==6)return EIO;
 if(rename(p,dest))return errno;
 if(io_fault==5)return EIO;
 fd=open(vp->path,O_RDONLY);assert(fd>=0);assert(!fsync(fd));assert(!close(fd));return 0;
}
unsigned record_size(void) { return sizeof(struct regmgr_record); }
unsigned schema_id(void) { return regmgr_schema_id; }
unsigned domain_size(void) { return sizeof(struct regmgr_domain); }

int call(int op, uint32_t id, void *result, void *value, size_t len) {
 struct orbis_regmgr_call_args a = {op, (int)id, result, value, len};
 return sys_orbis_regmgr_call(&td, &a);
}
/* Model original G+0x280 (GetInt, op 2), G+0x470 (GetIntInitVal, op 7) and
 * G+0x14a0 (NonSys integer) wrapper control flow. Execute the production
 * handler, not firmware: native errno and result word are distinct. The
 * numeric wrappers pass the caller's pointer to 532 without a NULL check;
 * only the NonSys wrapper checks NULL and copies packet +12 after both
 * channels succeed. */
static _Thread_local int wrapper_errno;
int get_wrapper_errno(void) { return wrapper_errno; }
int wrap_numeric(int initial,uint32_t id,int *out) {
 unsigned status=0;int saved=count;
 allow(&status,4,1);wrapper_errno=0;
 int error=call(initial?7:2,id,&status,out,4);count=saved;
 if(error) { wrapper_errno=error;return (int)(0x80020000U+(unsigned)error); }
 return (int)status;
}
int wrap_nonsys(uint64_t token,uint32_t selector,int *out) {
 if(!out)return (int)SCE_REGMGR_PARAM;
 struct sce_regmgr_int_packet p={token,selector,0};
 unsigned status=0;int saved=count;
 allow(&status,4,1);allow(&p,sizeof(p),1);wrapper_errno=0;
 int error=call(0x19,0,&status,&p,sizeof(p));count=saved;
 if(error) { wrapper_errno=error;return (int)(0x80020000U+(unsigned)error); }
 if(!status)*out=(int)p.value;
 return (int)status;
}
long retval(void) { return td.td_retval[0]; }
int log_count(void) { return logs; }
void clear_logs(void) { memset((void *)regmgr_logged, 0, sizeof(regmgr_logged)); }
void setup(void) {
 mtx_init(&prison0.pr_mtx,"root",0,0);
 for(int i=0;i<4;i++)mtx_init(&jails[i].pr_mtx,"jail",0,0);
 jails[0].pr_parent=&prison0;jails[1].pr_parent=&jails[0];
 jails[2].pr_parent=&prison0;jails[3].pr_parent=&jails[2];regmgr_init(0);
}
void shutdown_test(void) {
 regmgr_uninit(0);mtx_destroy(&prison0.pr_mtx);
 for(int i=0;i<4;i++)mtx_destroy(&jails[i].pr_mtx);assert(!allocations);
}
int allocated(void) { taskqueue_drain_all(taskqueue_thread);return allocations; }
void destroy_jail(int n) { remove_domain(&jails[n]);taskqueue_drain_all(taskqueue_thread); }
void gate_at(uintptr_t p) { gate_address=p;gated=0;released=0; }
int gate_waiting(void) { return gated; }
void release_gate(void) {
 pthread_mutex_lock(&gate_lock);released=1;gate_address=0;
 pthread_cond_broadcast(&gate_cv);pthread_mutex_unlock(&gate_lock);
}
#include "regmgr_user_fixture.h"
#include "regmgr_persist_fixture.h"
static unsigned fixture_call(void *ctx, unsigned op, unsigned id, void *value,
                              unsigned long size) {
 (void)ctx;reset();unsigned status=0x5a5a5a5a;
 allow(&status,4,1);
 if((uintptr_t)value>=4096)allow(value,size,op!=1 && op!=3 && op!=5);
 int error=call((int)op,id,&status,value,size);
 return error?0xffffffffU:status;
}
int run_persist_fixture(int seed) { return regpersist_fixture(fixture_call,0,seed); }
int run_user_fixture(void) {
 struct reguser_snapshot saved;
 return reguser_save(fixture_call,0,&saved) && reguser_exercise(fixture_call,0,&saved);
}
'''


class Handler(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.tmp.cleanup)
        root = Path(cls.tmp.name)
        cls.k = cls.compile_handler(root)
        cls.addClassCleanup(cls.k.shutdown_test)

    @classmethod
    def compile_handler(cls, root, policy=None):
        src, lib = root / "test.c", root / "test.so"
        text = (REPO / "kernel/sys/compat/sce/sce_regmgr.c").read_text()
        src.write_text(SHIM + text[text.index("/* Start of handlers"):] + API)
        cc = os.environ.get("CC") or shutil.which("clang")
        includes = []
        if policy is not None:
            header = root / "include/compat/sce/sce_regmgr_policy.h"
            header.parent.mkdir(parents=True)
            header.write_text(R.gen(policy))
            includes = ["-I", str(root / "include")]
        result = subprocess.run([cc, "-shared", "-fPIC", "-pthread", "-Wall", "-Wextra", "-Werror",
                        *includes,
                        "-I", str(REPO / "kernel/sys"),
                        "-I", str(REPO / "tests/orbis/images"), str(src), "-o", str(lib)],
                       capture_output=True, text=True)
        if result.returncode:
            raise RuntimeError(result.stderr)
        k = C.CDLL(str(lib))
        k.allow.argtypes = [C.c_void_p, C.c_size_t, C.c_int]
        k.call.argtypes = [C.c_int, C.c_uint32, C.c_void_p, C.c_void_p, C.c_size_t]
        k.retval.restype = C.c_long
        k.set_caps.argtypes = [C.c_uint64]
        k.gate_at.argtypes = [C.c_size_t]
        k.fault_at.argtypes = [C.c_int, C.c_size_t, C.c_size_t]
        k.set_store_root.argtypes = [C.c_char_p]
        k.wrap_numeric.argtypes = [C.c_int, C.c_uint32, C.c_void_p]
        k.wrap_nonsys.argtypes = [C.c_uint64, C.c_uint32, C.c_void_p]
        k.set_store_root(str(root).encode())
        k.setup()
        return k

    def setUp(self):
        self.k.clear_domains()
        self.k.clear_store()
        self.k.reset()
        self.result = (C.c_uint32 * 3)(0xa5a5a5a5, 0x5a5a5a5a, 0xa5a5a5a5)
        self.statusp = C.byref(self.result, 4)
        self.k.allow(self.statusp, 4, 1)

    def tearDown(self):
        self.k.release_gate()
        self.k.clear_domains()
        self.assertEqual(self.k.allocated(), 0)

    def call(self, op, ident, value, size, status=0):
        self.assertEqual(self.k.call(op, ident, self.statusp, value, size), 0)
        self.assertEqual(self.k.retval(), 0)
        self.assertEqual(list(self.result), [0xa5a5a5a5, status, 0xa5a5a5a5])

    def buffer(self, size, write=1):
        buf = (C.c_ubyte * size)(*([0xa5] * size))
        self.k.allow(buf, size, write)
        return buf

    def ready(self, error=0):
        self.k.reset()
        result = C.c_uint32(0x5a5a5a5a)
        self.k.allow(C.byref(result), 4, 1)
        self.assertEqual(self.k.call(0x11, 0, C.byref(result), None, 0), error)
        self.assertEqual(result.value, 0x5a5a5a5a if error else 0)

    def generations(self):
        return [Path(self.tmp.name, '0', f'openprospero-regmgr.{i}') for i in (0, 1)]

    def test_persist_format_roundtrip_shared_guest_fixture(self):
        self.assertEqual(self.k.run_persist_fixture(1), 1)
        import struct
        import zlib
        for path in self.generations():
            raw = path.read_bytes()
            self.assertEqual(len(raw), self.k.record_size())
            magic, version, size, schema, crc, seq = struct.unpack('<8sIIIIQ', raw[:32])
            self.assertEqual((magic, version, size, schema),
                             (b'OPREG001', 2, len(raw), self.k.schema_id() & 0xffffffff))
            self.assertGreater(seq, 0)
            self.assertEqual(crc, zlib.crc32(raw[:20] + bytes(4) + raw[24:]))
        self.k.clear_domains()  # New boot/domain; files deliberately retained.
        self.ready()
        self.assertEqual(self.k.run_persist_fixture(0), 1)
        self.assertEqual(self.k.allocated(), 1)

    def test_persist_every_admitted_current_survives_reload(self):
        keys = R.from_repo(REPO)['keys']
        expected = []
        for i, key in enumerate(keys):
            data = ((i + 0x42420000).to_bytes(4, 'little') * ((key['size'] + 3) // 4))[:key['size']]
            if key['type'] == 1:
                data = bytes([65 + i % 26]) * (key['size'] - 1) + b'\0'
            self.byte_value(1 + 2 * key['type'], key['id'], key['size'], data)
            expected.append(data)
        self.k.clear_domains()
        for key, data in zip(keys, expected):
            self.assertEqual(self.byte_value(2 + 2 * key['type'], key['id'], key['size']), data)
        self.assertEqual(len(keys), 4132)
        self.assertLessEqual(self.k.domain_size(), 192 * 1024)
        self.assertEqual(self.k.allocated(), 1)

    def test_persist_recovers_either_generation_and_both_corrupt_errors(self):
        self.integer(1, 0x02040000, 7)
        self.integer(1, 0x02040000, 9)
        paths = self.generations()
        saved = [p.read_bytes() for p in paths]
        for bad, expected in ((0, 9), (1, 7)):
            paths[bad].write_bytes(b'corrupt')
            self.k.clear_domains()
            self.assertEqual(self.integer(2, 0x02040000), expected)
            self.assertEqual(self.k.log_count(), 1)
            paths[bad].write_bytes(saved[bad])
        for p in paths:
            p.write_bytes(b'corrupt')
        self.k.clear_domains()
        self.ready(errno.EIO)
        self.integer(2, 0x02040000, native_error=errno.EIO)
        self.integer(1, 0x02040000, 1, native_error=errno.EIO)
        self.assertEqual(self.integer(7, 0x02040000), 0)  # InitVals still available.
        self.assertEqual([p.read_bytes() for p in paths], [b'corrupt'] * 2)

    def test_persist_one_existing_corrupt_is_never_fresh(self):
        self.generations()[0].write_bytes(b'broken')
        self.ready(errno.EIO)

    def test_persist_mount_and_io_errors_never_become_fresh_readiness(self):
        self.k.storage_mounted(0)
        self.ready(errno.EAGAIN)
        self.integer(1, 0x02040000, 7, native_error=errno.EAGAIN)
        self.assertEqual(self.integer(7, 0x02040000), 0)
        self.k.storage_mounted(1)
        self.ready()
        self.integer(1, 0x02040000, 7)
        self.k.clear_domains()
        self.k.storage_fault(1)
        self.ready(errno.EIO)
        self.k.storage_fault(0)
        self.assertEqual(self.integer(2, 0x02040000), 7)

    def test_persist_write_faults_rollback_and_pre_rename_crash_ignores_temp(self):
        self.integer(1, 0x02040000, 7)
        before = self.generations()[0].read_bytes()
        for stage in (2, 3, 4):
            self.k.storage_fault(stage)
            self.integer(1, 0x02040000, 9, native_error=errno.ENOSPC if stage == 2 else errno.EIO)
            self.assertEqual(self.integer(2, 0x02040000), 7)
            self.assertEqual(self.generations()[0].read_bytes(), before)
            self.k.clear_domains()
            self.k.storage_fault(0)
            self.assertEqual(self.integer(2, 0x02040000), 7)
        self.integer(1, 0x02040000, 11)
        self.k.clear_domains()
        self.assertEqual(self.integer(2, 0x02040000), 11)

    def test_persist_post_rename_fault_denies_currents_until_reload(self):
        self.integer(1, 0x02040000, 7)
        self.k.storage_fault(5)
        self.integer(1, 0x02040000, 9, native_error=errno.EIO)
        self.ready(errno.EIO)
        self.integer(2, 0x02040000, native_error=errno.EIO)
        self.integer(1, 0x02040000, 11, native_error=errno.EIO)
        self.k.clear_domains()
        self.k.storage_fault(0)
        self.assertEqual(self.integer(2, 0x02040000), 9)

    def test_persist_rename_error_is_uncertain_until_reload(self):
        self.integer(1, 0x02040000, 7)
        self.k.storage_fault(6)
        self.integer(1, 0x02040000, 9, native_error=errno.EIO)
        self.ready(errno.EIO)
        self.k.clear_domains()
        self.k.storage_fault(0)
        self.assertEqual(self.integer(2, 0x02040000), 7)

    def test_persist_semantic_checks_and_conflicting_equal_generations(self):
        import struct
        import zlib
        self.integer(1, 0x02040000, 7)
        self.byte_value(3, 0x07800200, 4, b'Old\0')
        paths = self.generations()
        saved = [p.read_bytes() for p in paths]
        def reseal(buf):
            struct.pack_into('<I', buf, 20, zlib.crc32(buf[:20] + bytes(4) + buf[24:]))
            return buf
        keys = R.from_repo(REPO)['keys']
        paths[0].unlink()
        # Invalid strings and padding bits must fail even with a matching CRC.
        string_index = next(i for i, k in enumerate(keys) if k['id'] == 0x07800200)
        string_offset = 32 + (len(keys) + 7) // 8 + 7 * 4 + 33 + sum(
            k['size'] for k in keys[:string_index] if k['user'])
        for invalid in (b'A' * 17, b'A\0' + b'Z' * 15):
            raw = bytearray(saved[1])
            raw[string_offset:string_offset + 17] = invalid
            paths[1].write_bytes(reseal(raw))
            self.k.clear_domains()
            self.ready(errno.EIO)
        raw = bytearray(saved[1])
        raw[32 + len(keys) // 8] |= 1 << (len(keys) % 8)
        paths[1].write_bytes(reseal(raw))
        self.k.clear_domains()
        self.ready(errno.EIO)
        # Same sequence with divergent valid records is ambiguous, not fresh.
        first, second = map(bytearray, saved)
        struct.pack_into('<Q', first, 24, 2)
        paths[0].write_bytes(reseal(first))
        paths[1].write_bytes(second)
        self.k.clear_domains()
        self.ready(errno.EIO)

    def test_persist_invalid_lengths_version_schema_crc_and_sequence_bounds(self):
        import struct
        import zlib
        self.integer(1, 0x02040000, 7)
        path = self.generations()[0]
        raw = path.read_bytes()
        mutations = [raw[:-1], raw + b'x', bytes(len(raw)), b'badmagic' + raw[8:]]
        for offset, value in ((8, 1), (8, 3), (12, 0xffffffff), (16, 0), (20, 0)):
            buf = bytearray(raw)
            struct.pack_into('<I', buf, offset, value)
            mutations.append(buf)
        buf = bytearray(raw)
        struct.pack_into('<Q', buf, 24, 0)
        struct.pack_into('<I', buf, 20, zlib.crc32(buf[:20] + bytes(4) + buf[24:]))
        mutations.append(buf)
        # A huge sparse file must be rejected without allocating its advertised size.
        for data in mutations:
            path.write_bytes(data)
            self.k.clear_domains()
            self.ready(errno.EIO)
        with path.open('wb') as f:
            f.truncate(2**32)
        self.k.clear_domains()
        self.ready(errno.EIO)
        buf = bytearray(raw)
        struct.pack_into('<Q', buf, 24, 2**64 - 1)
        struct.pack_into('<I', buf, 20, zlib.crc32(buf[:20] + bytes(4) + buf[24:]))
        path.write_bytes(buf)
        self.k.clear_domains()
        self.ready()
        self.integer(1, 0x02040000, 9, native_error=errno.EOVERFLOW)
        self.assertEqual(self.integer(2, 0x02040000), 7)


    def test_every_policy_current_and_initial(self):
        for key in R.from_repo(REPO)["keys"]:
            for initial in (False, True):
                with self.subTest(id=hex(key["id"]), initial=initial):
                    self.setUp()
                    buf = self.buffer(key["size"] + 16)
                    op = (7 + key["type"]) if initial else (2 + 2 * key["type"])
                    expected = key["initial" if initial else "current"]
                    self.call(op, key["id"], buf, key["size"],
                              0x800d0203 if expected is None else 0)
                    self.assertEqual(bytes(buf), b'\xa5' * len(buf) if expected is None else
                                     expected + b"\xa5" * 16)

    def test_readiness_uses_result_word_and_requires_no_value_buffer(self):
        for _ in range(2):
            self.call(0x11, 0, None, 0)
        self.assertEqual(self.k.log_count(), 0)
        for ident, value, size in ((1, None, 0), (0, C.c_void_p(1), 0),
                                   (0, None, 4)):
            self.call(0x11, ident, value, size, 0x800d0202)
        for ptr in (None, C.c_void_p(1)):
            self.assertEqual(self.k.call(0x11, 0, ptr, None, 0), errno.EFAULT)
        self.k.reset()
        self.k.allow(self.statusp, 4, 0)
        self.assertEqual(self.k.call(0x11, 0, self.statusp, None, 0), errno.EFAULT)
        self.assertEqual(self.result[1], 0x800d0202)

    def test_measured_int_lengths_and_null(self):
        for length in (0, 3, 4, 8, 2**64 - 1):
            self.setUp()
            buf = self.buffer(16)
            self.call(2, 0x7802c801, buf, length)
            self.assertEqual(bytes(buf), bytes(4) + b"\xa5" * 12)
        self.call(2, 0x7802c801, None, 4, 0x800d0202)

    def test_size_failures_preserve_output_and_oversize_preserves_tail(self):
        for op in (4, 8):
            for capacity in (0, 1, 16):
                self.setUp()
                buf = self.buffer(32)
                self.call(op, 0x19800000, buf, capacity, 0x800d0208)
                self.assertEqual(bytes(buf), b"\xa5" * 32)
        self.setUp()
        buf = self.buffer(32)
        self.call(4, 0x19800000, buf, 32)
        self.assertEqual(bytes(buf)[17:], b"\xa5" * 15)

    def test_unknown_id_type_and_measured_all_ones(self):
        buf = self.buffer(16)
        self.call(2, 0xdeadbeef, buf, 4, 0x800d0203)
        self.call(2, 0x19800000, buf, 4, 0x800d0207)
        self.assertEqual(bytes(buf), b"\xa5" * 16)
        self.call(2, 0xffffffff, buf, 4)
        self.assertEqual(bytes(buf)[:4], bytes(4))
        self.call(7, 0xffffffff, buf, 4)
        self.assertEqual(bytes(buf)[:4], b"\x01\0\x10\x01")

    def test_copy_faults_and_result_channel(self):
        self.call(2, 0x02020000, C.c_void_p(1), 4, 0x800d0210)
        buf = self.buffer(4, write=0)
        self.call(2, 0x02020000, buf, 4, 0x800d0210)
        self.assertEqual(bytes(buf), b"\xa5" * 4)
        for ptr in (None, C.c_void_p(1), C.c_void_p(-1)):
            self.assertEqual(self.k.call(2, 0x02020000, ptr, buf, 4), errno.EFAULT)
        self.call(0x1b, 0, C.c_void_p(-1), 41, 0x800d020f)
        # Readable result, unwritable output channel: report native EFAULT.
        self.k.reset()
        self.k.allow(self.statusp, 4, 0)
        self.assertEqual(self.k.call(4, 0x19800000, self.statusp, None, 17), errno.EFAULT)

    def packet(self, token=0x6b976df7f847ea43, selector=0, capacity=17):
        import struct
        buf = self.buffer(64)
        data = struct.pack("<QIIQ", token, selector, 0xfefefefe, capacity)
        C.memmove(buf, data, 24)
        return buf

    def test_nonsys_alias_and_header_guards(self):
        buf = self.packet()
        header = bytes(buf)[:24]
        self.call(0x1b, 0, buf, 41)
        expected = next(k["current"] for k in R.from_repo(REPO)["keys"] if k["id"] == 0x19800000)
        self.assertEqual(bytes(buf), header + expected + b"\xa5" * 23)

    def test_nonsys_malformed_envelopes_tokens_selectors(self):
        cases = [(17, 40, 0, 0x800d0208), (16, 40, 0, 0x800d0208),
                 (17, 23, 0, 0x800d0208), (17, 2073, 0, 0x800d0208),
                 (2**64-1, 41, 0, 0x800d0208), (17, 41, 1, 0x800d0203)]
        for cap, length, selector, status in cases:
            self.setUp()
            buf = self.packet(selector=selector, capacity=cap)
            before = bytes(buf)
            self.call(0x1b, 0, buf, length, status)
            self.assertEqual(bytes(buf), before)
        for token, status in ((0, 0x800d0203), (2**64-1, 0x800d0204)):
            self.setUp()
            buf = self.packet(token=token)
            before = bytes(buf)
            self.call(0x1b, 0, buf, 41, status)
            self.assertEqual(bytes(buf), before)

    def test_other_measured_integer_tokens_keep_errors_outputs_and_log_once(self):
        import struct
        tokens = (0x1ac46343411b3f40, 0x503f69bde385a6ac, 0x2d946f62aef8f878,
                  0x0c82671adf0eeb34, 0x1be26343c3d71f40, 0x32ab6083911038b2,
                  0x1867623ad98d3b92, 0x68436eecf1cfd447, 0x29b56169422aa3dd, 2**64-1)
        for token in tokens:
            self.setUp()
            self.k.clear_logs()  # regmgr_log's op bit persists across reset().
            self.k.set_identity(1, 0)
            buf = self.buffer(48)
            C.memmove(C.byref(buf, 16), struct.pack("<QII", token, 0, 0xa5a5a5a5), 16)
            before = bytes(buf)
            status = 0x800d0204 if token == 2**64-1 else 0x800d0203
            for _ in range(2):
                self.call(0x19, 0, C.byref(buf, 16), 16, status)
                self.assertEqual(bytes(buf), before)
                self.assertEqual(self.k.log_count(), 1)
            output = self.buffer(12)
            self.assertEqual(self.k.wrap_nonsys(token, 0, C.byref(output, 4)) & 0xffffffff, status)
            self.assertEqual(self.k.get_wrapper_errno(), 0)
            self.assertEqual(bytes(output), b'\xa5' * 12)
            self.assertEqual(self.k.log_count(), 1)

    def test_language_packet_and_wrappers_for_every_caller_without_numeric_denial(self):
        import struct
        for title, ptype in ((1, 0), (1, 2), (0, 0), (0, 1), (0, 2), (0, 3)):
            with self.subTest(title=title, ptype=ptype):
                self.setUp()
                self.k.clear_logs()
                self.k.set_identity(title, ptype)
                buf = self.buffer(48)
                C.memmove(C.byref(buf, 16), struct.pack('<QII', 0x12356328ecf5617b, 0, 0xa5a5a5a5), 16)
                before = bytes(buf)
                self.call(0x19, 0, C.byref(buf, 16), 16)
                self.assertEqual(bytes(buf), before[:28] + struct.pack('<I', 18) + before[32:])
                output = self.buffer(12)
                self.assertEqual(self.k.wrap_nonsys(0x12356328ecf5617b, 0, C.byref(output, 4)), 0)
                self.assertEqual(bytes(output), b'\xa5' * 4 + struct.pack('<I', 18) + b'\xa5' * 4)
                self.assertEqual(self.k.get_wrapper_errno(), 0)
                for initial in (0, 1):
                    C.memset(output, 0xa5, 12)
                    self.assertEqual(self.k.wrap_numeric(initial, 0x02020000, C.byref(output, 4)), 0)
                    self.assertEqual(self.k.get_wrapper_errno(), 0)
                    self.assertEqual(bytes(output), b'\xa5' * 4 + struct.pack('<I', 18) + b'\xa5' * 4)
                self.assertEqual(self.k.log_count(), 0)

    def test_parental_integer_packet_only_updates_inline_word(self):
        import struct
        for title, ptype in ((1, 0), (0, 2)):
            for token, value in ((0x17ac623a5b4a4093, 0), (0x6b9c6df7f846f043, 9)):
                self.setUp()
                # regmgr_log logs each op once per module; earlier 0x19 tests set the bit.
                self.k.clear_logs()
                self.k.set_identity(title, ptype)
                buf = self.buffer(48)
                C.memmove(C.byref(buf, 16), struct.pack('<QII', token, 0, 0xa5a5a5a5), 16)
                before = bytes(buf)
                self.call(0x19, 0, C.byref(buf, 16), 16)
                self.assertEqual(bytes(buf), before[:28] + struct.pack('<I', value) + before[32:])
                self.assertEqual(self.k.log_count(), 0, 'supported calls are not unsupported')

    def test_integer_packet_rejects_unknown_selector_id_size_and_faults(self):
        import struct
        for token, selector, ident, size, writable, status in (
            (0x17ac623a5b4a4093, 1, 0, 16, 1, 0x800d0203),
            (0x6b9c6df7f846f043, 0xffffffff, 0, 16, 1, 0x800d0203),
            (0, 0, 0, 16, 1, 0x800d0203),
            (2**64-1, 0, 0, 16, 1, 0x800d0204),
            (0x17ac623a5b4a4093, 0, 1, 16, 1, 0x800d0203),
            (0x17ac623a5b4a4093, 0, 0, 15, 1, 0x800d0208),
            (0x17ac623a5b4a4093, 0, 0, 17, 1, 0x800d0208),
            (0x17ac623a5b4a4093, 0, 0, 16, 0, 0x800d0210),
            (0x12356328ecf5617b, 1, 0, 16, 1, 0x800d0203),
            (0x12356328ecf5617b, 0xffffffff, 0, 16, 1, 0x800d0203),
            (0x12356328ecf5617b, 0, 1, 16, 1, 0x800d0203),
            (0x12356328ecf5617b, 0, 0, 15, 1, 0x800d0208),
            (0x12356328ecf5617b, 0, 0, 17, 1, 0x800d0208),
            (0x12356328ecf5617b, 0, 0, 16, 0, 0x800d0210),
        ):
            self.setUp()
            self.k.set_identity(1, 0)
            buf = self.buffer(16, write=writable)
            C.memmove(buf, struct.pack('<QII', token, selector, 0xa5a5a5a5), 16)
            before = bytes(buf)
            self.call(0x19, ident, buf, size, status)
            self.assertEqual(bytes(buf), before)
        self.setUp()
        self.call(0x19, 0, None, 16, 0x800d0202)
        self.call(0x19, 0, C.c_void_p(1), 16, 0x800d020f)

    def test_parental_numeric_title_denial_leaves_both_channels_untouched(self):
        for title, ptype in ((1, 0), (1, 2), (0, 0), (0, 1), (0, 3)):
            for ident in (0x03800a00, 0x03800100):
                for op in (2, 7):
                    self.setUp()
                    self.k.set_identity(title, ptype)
                    buf = self.buffer(16)
                    before = bytes(buf)
                    self.assertEqual(self.k.call(op, ident, self.statusp, buf, 4), errno.EPERM)
                    self.assertEqual(bytes(buf), before)
                    self.assertEqual(list(self.result), [0xa5a5a5a5, 0x5a5a5a5a, 0xa5a5a5a5])
                    self.assertEqual(self.k.retval(), 123)
        # Keep the restriction specific to the measured integer keys/operations.
        self.setUp()
        self.k.set_identity(1, 0)
        self.call(2, 0x03800200, self.buffer(4), 4)
        self.call(4, 0x03800a00, self.buffer(4), 4, 0x800d0207)

    def test_parental_original_wrapper_semantics_title_and_system(self):
        for title, ptype in ((1, 0), (0, 2)):
            for ident, token, value in ((0x03800a00, 0x17ac623a5b4a4093, 0),
                                        (0x03800100, 0x6b9c6df7f846f043, 9)):
                for initial in (0, 1):
                    self.setUp()
                    self.k.set_identity(title, ptype)
                    buf = self.buffer(12)
                    ptr = C.byref(buf, 4)
                    rc = self.k.wrap_numeric(initial, ident, ptr) & 0xffffffff
                    self.assertEqual(rc, 0x80020001 if title else 0)
                    self.assertEqual(self.k.get_wrapper_errno(), errno.EPERM if title else 0)
                    self.assertEqual(bytes(buf), b'\xa5' * 12 if title else
                                     b'\xa5' * 4 + value.to_bytes(4, 'little') + b'\xa5' * 4)
                self.setUp()
                self.k.set_identity(title, ptype)
                buf = self.buffer(12)
                self.assertEqual(self.k.wrap_nonsys(token, 0, C.byref(buf, 4)), 0)
                self.assertEqual(self.k.get_wrapper_errno(), 0)
                self.assertEqual(bytes(buf), b'\xa5' * 4 + value.to_bytes(4, 'little') + b'\xa5' * 4)
        # The numeric wrappers have no NULL check: a title's NULL output still
        # reaches 532 and gets the measured EPERM, not PARAM.
        for ident in (0x03800a00, 0x03800100):
            for initial in (0, 1):
                self.setUp()
                self.k.set_identity(1, 0)
                self.assertEqual(self.k.wrap_numeric(initial, ident, None) & 0xffffffff, 0x80020001)
                self.assertEqual(self.k.get_wrapper_errno(), errno.EPERM)
        for token, selector in ((0, 0), (0x17ac623a5b4a4093, 1)):
            self.setUp()
            self.k.set_identity(1, 0)
            buf = self.buffer(4)
            self.assertEqual(self.k.wrap_nonsys(token, selector, buf) & 0xffffffff, 0x800d0203)
            self.assertEqual(self.k.get_wrapper_errno(), 0)
            self.assertEqual(bytes(buf), b'\xa5' * 4)

    def test_integer_aliases_use_typed_current_not_literal_or_initval(self):
        # Synthetic policy only in this temporary build: distinguish current
        # from InitVal and the console's 0/9/18. No persistent layout change.
        policy = R.from_repo(REPO)
        changed = {0x03800a00: (0x17ac623a5b4a4093, 1, 0),
                   0x03800100: (0x6b9c6df7f846f043, 6, 9),
                   0x02020000: (0x12356328ecf5617b, 7, 18)}
        for key in policy['keys']:
            if key['id'] in changed:
                key['current'] = changed[key['id']][1].to_bytes(4, 'little')
        with tempfile.TemporaryDirectory() as tmp:
            k = self.compile_handler(Path(tmp), policy)
            try:
                for ident, (token, current, initial) in changed.items():
                    for init, value in ((0, current), (1, initial)):
                        k.reset()
                        out = C.c_int(-1)
                        k.allow(C.byref(out), 4, 1)
                        self.assertEqual(k.wrap_numeric(init, ident, C.byref(out)), 0)
                        self.assertEqual(out.value, value)
                    k.reset()
                    k.set_identity(1, 0)
                    out = C.c_int(-1)
                    self.assertEqual(k.wrap_nonsys(token, 0, C.byref(out)), 0)
                    self.assertEqual(out.value, current)
            finally:
                k.shutdown_test()

    def integer(self, op, ident, value=0, size=4, jail=0, status=0,
                result_writable=True, native_error=0, system=True):
        self.k.reset();self.k.select_jail(jail)
        self.k.set_identity(not system, 2 if system else 0)
        result = C.c_uint32(0x5a5a5a5a)
        buf = (C.c_ubyte * 12)(*([0xa5] * 12))
        if op == 1:
            C.memmove(buf, C.byref(C.c_uint32(value)), 4)
        self.k.allow(C.byref(result), 4, result_writable)
        self.k.allow(buf, 12, op != 1)
        self.assertEqual(self.k.call(op, ident, C.byref(result), buf, size), native_error)
        self.assertEqual(result.value, 0x5a5a5a5a if native_error else status)
        self.assertEqual(bytes(buf)[4:], b'\xa5' * 8)
        return int.from_bytes(bytes(buf)[:4], 'little')

    def test_overlay_all_seven_typed_keys_initials_and_bounded_rewrites(self):
        keys = {k['id']: k for k in R.from_repo(REPO)['keys']}
        ids = (0x02040000, 0x23010000, 0x23020000, 0x23030000,
               0x230a0000, 0x230b0000, 0x230c0000)
        for n in range(256):
            ident = ids[n % len(ids)];key = keys[ident]
            self.assertEqual((key['type'], key['size']), (0, 4))
            value = (0x12345678 + n * 65537) & 0xffffffff
            self.integer(1, ident, value, system=False)
            self.assertEqual(self.integer(2, ident, size=(0, 3, 8)[n % 3]), value)
            self.assertEqual(self.integer(7, ident), int.from_bytes(key['initial'], 'little'))
            self.assertEqual(self.k.allocated(), 1, 'rewrites must not grow storage')

    def test_overlay_shared_by_child_jails_isolated_from_other_trees_and_prison0(self):
        ident = 0x02040000
        self.integer(1, ident, 7, jail=0)
        self.assertEqual(self.integer(2, ident, jail=1), 7)
        for jail in (2, 3, -1):
            self.assertEqual(self.integer(2, ident, jail=jail), 0)
        self.integer(1, ident, 9, jail=1)
        self.integer(1, ident, 11, jail=3)
        self.assertEqual(self.integer(2, ident, jail=0), 9)
        self.assertEqual(self.integer(2, ident, jail=2), 11)
        self.k.destroy_jail(0)
        self.assertEqual(self.integer(2, ident, jail=1), 9, 'new domain reloads durable currents')
        self.assertEqual(self.integer(2, ident, jail=3), 11)

    def test_overlay_refuses_unknown_user_fields_other_keys_types_and_lengths(self):
        for slot in range(16):
            ident = 0x07801234 + (slot << 16)
            for op in (1, 2, 7):
                self.integer(op, ident, value=123, status=0x800d0203)
        self.integer(1, 0xffffffff, status=0x800d0203)
        self.integer(1, 0xdeadbeef, status=0x800d0203)
        self.integer(1, 0x02020000, status=0x800d0219, system=False)
        self.integer(1, 0x19800000, status=0x800d0207)
        for length in (0, 3, 8, 2**64-1):
            self.integer(1, 0x02040000, size=length, status=0x800d0208)
        self.k.reset();self.k.allow(self.statusp, 4, 1)
        self.call(1, 0x02040000, None, 4, 0x800d0202)
        self.assertEqual(self.k.allocated(), 0, 'failed admission must not create state')

    def test_overlay_copy_faults_result_alias_and_input_snapshot(self):
        ident = 0x02040000
        self.assertEqual(self.k.call(1, ident, C.c_void_p(1), C.c_void_p(1), 4), errno.EFAULT)
        self.assertEqual(self.k.allocated(), 0)
        self.integer(1, ident, 9, result_writable=False, native_error=errno.EFAULT)
        self.assertEqual(self.integer(2, ident), 9)
        self.integer(1, ident, 7)
        # Input faults preserve the value; final result faults follow commit.
        self.k.reset();self.k.allow(self.statusp, 4, 1)
        self.call(1, ident, C.c_void_p(1), 4, 0x800d020f)
        short = self.buffer(2, write=0)
        self.call(1, ident, short, 4, 0x800d020f)
        self.call(2, ident, C.c_void_p(1), 4, 0x800d0210)
        self.integer(1, ident, 9, result_writable=False, native_error=errno.EFAULT)
        self.assertEqual(self.integer(2, ident), 9)
        # The result can alias input: successful status publication writes 0,
        # while current state must retain the snapshot taken before copyout.
        self.k.reset()
        alias = C.c_uint32(0x11223344);self.k.allow(C.byref(alias), 4, 1)
        self.assertEqual(self.k.call(1, ident, C.byref(alias), C.byref(alias), 4), 0)
        self.assertEqual(alias.value, 0)
        self.assertEqual(self.integer(2, ident), 0x11223344)
        self.integer(2, ident, result_writable=False, native_error=errno.EFAULT)
        self.assertEqual(self.integer(2, ident), 0x11223344)

    def test_overlay_concurrent_first_publication_and_atomic_values(self):
        import threading
        barrier = threading.Barrier(8)
        def worker(n):
            barrier.wait()
            for _ in range(32):
                self.integer(1, 0x02040000, 0x11111111 * n, jail=n % 2)
                self.assertIn(self.integer(2, 0x02040000, jail=n % 2),
                              [0x11111111 * i for i in range(1, 9)])
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            list(pool.map(worker, range(1, 9)))
        self.assertEqual(self.k.allocated(), 1, 'losing domain allocations must be freed')

    def test_overlay_reference_survives_teardown_during_result_copy(self):
        # Pin the old domain during final copyout, then detach its OSD owner.
        result = C.c_uint32(0xa5a5a5a5);value = C.c_uint32(7)
        def worker():
            self.k.reset();self.k.allow(C.byref(result), 4, 1)
            self.k.allow(C.byref(value), 4, 0)
            return self.k.call(1, 0x02040000, C.byref(result), C.byref(value), 4)
        self.k.gate_at(C.addressof(result))
        with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
            f = pool.submit(worker)
            try:
                end = time.monotonic() + 2
                while not self.k.gate_waiting() and time.monotonic() < end:
                    time.sleep(.001)
                self.assertTrue(self.k.gate_waiting())
                self.k.destroy_jail(0)
                self.assertEqual(self.k.allocated(), 1, 'active syscall pins detached domain')
                value.value = 99  # input was already snapshotted
            finally:
                self.k.release_gate()
            self.assertEqual(f.result(2), 0)
        self.assertEqual(result.value, 0)
        self.assertEqual(self.k.allocated(), 0)
        self.assertEqual(self.integer(2, 0x02040000), 7, 'new domain reloads the committed snapshot')

    def byte_value(self, op, ident, capacity, data=None, size=None, jail=0, status=0,
                   result_writable=True, native_error=0, accessible=None, system=True):
        self.k.reset(); self.k.select_jail(jail)
        self.k.set_identity(not system, 2 if system else 0)
        result = C.c_uint32(0x5a5a5a5a)
        storage = (C.c_ubyte * (capacity + 32))(*([0xa5] * (capacity + 32)))
        value = C.byref(storage, 16)
        if data is not None:
            self.assertLessEqual(len(data), capacity)
            C.memmove(value, data, len(data))
        self.k.allow(C.byref(result), 4, result_writable)
        self.k.allow(value, capacity if accessible is None else accessible, op not in (1, 3, 5))
        self.assertEqual(self.k.call(op, ident, C.byref(result), value,
                                    capacity if size is None else size), native_error)
        self.assertEqual(result.value, 0x5a5a5a5a if native_error else status)
        self.assertEqual(bytes(storage)[:16], b'\xa5' * 16)
        self.assertEqual(bytes(storage)[16 + capacity:], b'\xa5' * 16)
        return bytes(storage)[16:16 + capacity]

    def test_system_runtime_writes_shared_readback_initials_and_recovery(self):
        keys = {k['id']: k for k in R.from_repo(REPO)['keys']}
        cases = ((0x41820000, b'\x01\0\0\0'), (0x05010000, b'\x78\0\0\0'),
                 (0x02bc0100, bytes(range(8))), (0x142d0200, b'VM AP\0'.ljust(33, b'\0')))
        for ident, data in cases:
            key = keys[ident]
            self.byte_value(1 + 2 * key['type'], ident, len(data), data)
            for system in (False, True):
                self.assertEqual(self.byte_value(2 + 2 * key['type'], ident, len(data),
                                                 system=system, jail=1), data)
                self.assertEqual(self.byte_value(7 + key['type'], ident, len(data),
                                                 system=system), key['initial'])
        # Make both generations contain all four admitted currents.
        self.integer(1, 0x41820000, 1)
        self.integer(1, 0x41820000, 1)
        paths = self.generations()
        saved = [p.read_bytes() for p in paths]
        for bad in (0, 1):
            paths[bad].write_bytes(b'corrupt')
            self.k.clear_domains()
            for ident, data in cases:
                key = keys[ident]
                self.assertEqual(self.byte_value(2 + 2 * key['type'], ident, len(data),
                                                 system=False), data)
            paths[bad].write_bytes(saved[bad])
        self.assertEqual(self.k.allocated(), 1)
        self.assertLessEqual(self.k.domain_size(), 192 * 1024)

    def test_system_write_is_shared_with_title_nonsys_alias(self):
        self.integer(1, 0x02020000, 7)
        self.k.clear_domains()
        self.k.reset()
        self.k.set_identity(1, 0)
        out = C.c_uint32(0xa5a5a5a5)
        self.assertEqual(self.k.wrap_nonsys(0x12356328ecf5617b, 0, C.byref(out)), 0)
        self.assertEqual(out.value, 7)
        self.assertEqual(self.integer(2, 0x02020000, system=False), 7)
        self.assertEqual(self.integer(7, 0x02020000, system=False), 18)

    def test_system_admission_uses_authinfo_bit_not_process_type(self):
        # Deliberately decouple title/ptype bookkeeping from the authinfo word.
        for title, ptype in ((1, 0), (0, 0), (0, 2), (0, 3)):
            for caps, status in ((0, 0x800d0219), (1 << 61, 0x800d0219),
                                 (1 << 60, 0x800d0219), (1 << 62, 0)):
                self.setUp()
                self.k.set_identity(title, ptype)
                self.k.set_caps(caps)
                buf = self.buffer(4, write=0)
                self.call(1, 0x41820000, buf, 4, status)
                self.assertEqual(self.k.allocated(), int(status == 0))
        # Title restrictions and title-admitted SSID remain unchanged.
        self.integer(1, 0x41820000, status=0x800d0219, system=False)
        self.byte_value(5, 0x02bc0100, 8, bytes(8), status=0x800d0219, system=False)
        self.integer(1, 0x05010000, status=0x800d0219, system=False)
        self.byte_value(3, 0x142d0200, 3, b'AP\0', system=False)

    def test_system_unknown_type_size_string_and_copy_faults_refuse(self):
        self.integer(1, 0xdeadbeef, status=0x800d0203)
        self.byte_value(3, 0x41820000, 4, b'bad\0', status=0x800d0207)
        self.integer(1, 0x02bc0100, status=0x800d0207)
        for length in (0, 3, 8, 2**64 - 1):
            self.integer(1, 0x41820000, size=length, status=0x800d0208)
        self.byte_value(5, 0x02bc0100, 7, bytes(7), status=0x800d0208)
        self.byte_value(5, 0x02bc0100, 9, bytes(9), status=0x800d0208)
        self.byte_value(5, 0x02bc0100, 8, bytes(8), accessible=7, status=0x800d020f)
        # Previously unadmitted string takes the same canonical validation path.
        self.byte_value(3, 0x19800000, 4, b'bad!', status=0x800d0202)
        self.byte_value(3, 0x19800000, 18, bytes(18), status=0x800d0208)
        self.assertEqual(self.k.allocated(), 0)

    def test_ap_ssid_setstr_readback_reload_and_isolation(self):
        ident = 0x142d0200
        initial = b'PlayStation4'.ljust(33, b'\0')
        self.assertEqual(self.byte_value(4, ident, 33), initial)
        # r189's op-3 envelope is 17 bytes. Use synthetic test input only.
        value = b'VM AP test value\0'
        self.assertEqual(len(value), 17)
        self.byte_value(3, ident, len(value), value)
        expected = value.ljust(33, b'\0')
        self.assertEqual(self.byte_value(4, ident, 33, jail=1), expected)
        self.assertEqual(self.byte_value(4, ident, 33, jail=2), initial)
        self.k.clear_domains()  # Model process/jail teardown; keep backing files.
        self.assertEqual(self.byte_value(4, ident, 33), expected)
        self.assertEqual(self.byte_value(8, ident, 33), initial)
        # A shorter subsequent write clears the previous suffix and padding.
        self.byte_value(3, ident, 2, b'X\0')
        self.k.clear_domains()
        self.assertEqual(self.byte_value(4, ident, 33), b'X' + bytes(32))

    def test_ap_ssid_rejects_bad_inputs_unadmitted_and_unknown_settings(self):
        ident = 0x142d0200
        self.byte_value(3, ident, 4, b'good', status=0x800d0202)
        self.byte_value(3, ident, 34, bytes(34), status=0x800d0208)
        self.byte_value(3, ident, 0, status=0x800d0208)
        self.byte_value(3, ident, 17, b'VM AP test value\0', accessible=16,
                        status=0x800d020f)
        self.integer(1, ident, status=0x800d0207)
        # A known readable string is not blanket write authorization.
        for other in (0x142d0300, 0x19800000):
            self.byte_value(3, other, 1, b'\0', status=0x800d0219, system=False)
        self.byte_value(3, 0xdeadbeef, 1, b'\0', status=0x800d0203)
        self.assertEqual(self.k.allocated(), 0)
        self.assertEqual(self.byte_value(4, ident, 33), b'PlayStation4'.ljust(33, b'\0'))

    def test_ap_ssid_persistence_failure_never_reports_success(self):
        ident = 0x142d0200
        self.k.storage_mounted(0)
        self.byte_value(3, ident, 4, b'New\0', native_error=errno.EAGAIN)
        self.k.storage_mounted(1)
        self.byte_value(3, ident, 4, b'Old\0')
        self.k.storage_fault(3)  # Failed file fsync, before rename.
        self.byte_value(3, ident, 4, b'New\0', native_error=errno.EIO)
        self.assertEqual(self.byte_value(4, ident, 33), b'Old'.ljust(33, b'\0'))
        self.k.clear_domains()
        self.k.storage_fault(0)
        self.assertEqual(self.byte_value(4, ident, 33), b'Old'.ljust(33, b'\0'))

    def previous_generation(self, raw, ssid=False):
        """Encode the exact pre-change OPREG001 layout, independently in Python."""
        import struct
        import zlib
        keys = R.from_repo(REPO)['keys']
        legacy = (0x02040000, 0x23010000, 0x23020000, 0x23030000,
                  0x230a0000, 0x230b0000, 0x230c0000)
        fields, user_offset = bytearray(), 28 + (33 if ssid else 0)
        for key in keys:
            offset = 0xffffffff
            if key['user']:
                offset = user_offset
                user_offset += key['size']
            elif key['id'] in legacy:
                offset = legacy.index(key['id']) * 4
            elif ssid and key['id'] == 0x142d0200:
                offset = 28
            fields.extend(struct.pack('<4I', key['id'], key['type'], key['size'], offset))
        start = 32 + (len(keys) + 7) // 8 + 28
        old = bytearray(raw[:64130] if ssid else raw[:start] + raw[start + 33:64130])
        struct.pack_into('<I', old, 8, 1)
        struct.pack_into('<II', old, 12, len(old), zlib.crc32(fields))
        struct.pack_into('<I', old, 20, zlib.crc32(old[:20] + bytes(4) + old[24:]))
        return bytes(old)

    def test_migration_preserves_every_current_from_both_v1_layouts(self):
        import struct
        import zlib
        keys = R.from_repo(REPO)['keys']
        legacy = (0x02040000, 0x23010000, 0x23020000, 0x23030000,
                  0x230a0000, 0x230b0000, 0x230c0000)
        prefix = 32 + (len(keys) + 7) // 8
        for ssid in (False, True):
            self.setUp()
            # Independent v1 encoder seeds every old admitted key, including
            # unavailable fresh USER currents. No production codec is used.
            self.integer(1, 0x02040000, 7)
            raw = bytearray(self.previous_generation(self.generations()[0].read_bytes(), ssid))
            user_offset = 28 + (33 if ssid else 0)
            expected = []
            for i, key in enumerate(keys):
                offset = None
                if key['user']:
                    offset = user_offset
                    user_offset += key['size']
                elif key['id'] in legacy:
                    offset = legacy.index(key['id']) * 4
                elif ssid and key['id'] == 0x142d0200:
                    offset = 28
                if offset is None:
                    continue
                # Distinct synthetic values exercise every byte/slot/legacy offset.
                data = bytes([65 + i % 26]) * key['size']
                if key['type'] == 1:
                    data = data[:-1] + b'\0'
                raw[prefix + offset:prefix + offset + key['size']] = data
                raw[32 + i // 8] |= 1 << (i % 8)
                expected.append((key, data))
            struct.pack_into('<I', raw, 20, zlib.crc32(raw[:20] + bytes(4) + raw[24:]))
            paths = self.generations()
            for path in paths:
                path.write_bytes(raw)
            self.k.clear_domains()
            for key, data in expected:
                self.assertEqual(self.byte_value(2 + 2 * key['type'], key['id'], key['size'],
                                                 system=False), data)
            self.assertEqual(len(expected), 216 * 16 + 7 + int(ssid))
            self.assertEqual([p.read_bytes() for p in paths], [raw, raw], 'reads do not rewrite')
            # Commit v2, compare old/v2 equal sequences, then recover the old
            # peer when v2 is corrupt; every old current must remain available.
            self.integer(1, 0x41820000, 7)
            self.k.clear_domains()
            self.ready()
            self.assertEqual(self.integer(2, 0x41820000, system=False), 7)
            newest = next(p for p in paths if p.stat().st_size == self.k.record_size())
            new_raw = bytearray(newest.read_bytes())
            struct.pack_into('<Q', new_raw, 24, 1)
            # Clear the new presence/value so it represents exactly the old peer.
            index = next(i for i, k in enumerate(keys) if k['id'] == 0x41820000)
            new_raw[32 + index // 8] &= ~(1 << (index % 8))
            # The appended field is zero in the normalized old layout.
            extra = [k for k in keys if not k['user'] and k['id'] not in legacy and k['id'] != 0x142d0200]
            offset = prefix + 28 + 33 + 63520 + sum(k['size'] for k in extra if k['id'] < 0x41820000)
            new_raw[offset:offset + 4] = bytes(4)
            struct.pack_into('<I', new_raw, 20, zlib.crc32(new_raw[:20] + bytes(4) + new_raw[24:]))
            newest.write_bytes(new_raw)
            self.k.clear_domains()
            self.ready()  # Equal-sequence mixed-format peers normalize identically.
            newest.write_bytes(b'corrupt')
            self.k.clear_domains()
            for key, data in expected:
                self.assertEqual(self.byte_value(2 + 2 * key['type'], key['id'], key['size']), data)
            self.assertEqual(self.integer(2, 0x41820000), 0xcc)

    def test_ap_ssid_migrates_existing_currents_and_mixed_generations(self):
        self.integer(1, 0x02040000, 7)
        self.byte_value(3, 0x07800200, 9, b'Old user\0')
        paths = self.generations()
        old = self.previous_generation(paths[1].read_bytes())
        self.assertEqual(len(old), 64097)
        # Equal-sequence old and new representations mean the same currents.
        paths[0].write_bytes(old)
        self.k.clear_domains()
        self.ready()
        # Now exercise an all-old store, with no eager rewrite on attach/read.
        paths[1].write_bytes(old)
        self.k.clear_domains()
        self.assertEqual(self.integer(2, 0x02040000), 7)
        self.assertEqual(self.byte_value(4, 0x07800200, 17), b'Old user'.ljust(17, b'\0'))
        self.assertEqual([p.read_bytes() for p in paths], [old, old])
        self.byte_value(3, 0x142d0200, 4, b'New\0')
        self.k.clear_domains()
        self.assertEqual(self.byte_value(4, 0x142d0200, 33), b'New'.ljust(33, b'\0'))
        self.assertEqual(self.integer(2, 0x02040000), 7)
        self.assertEqual(self.byte_value(4, 0x07800200, 17), b'Old user'.ljust(17, b'\0'))
        self.assertEqual(sorted(p.stat().st_size for p in paths), [64097, self.k.record_size()])

    def test_previous_generations_reject_new_presence_bad_schema_and_bad_string(self):
        import struct
        import zlib
        keys = R.from_repo(REPO)['keys']
        self.integer(1, 0x02040000, 7)
        original = self.generations()[0].read_bytes()
        for ssid in (False, True):
            old = self.previous_generation(original, ssid)
            for failure in ('presence', 'schema', 'string', 'version'):
                raw = bytearray(old)
                if failure == 'schema':
                    struct.pack_into('<I', raw, 16, 123)
                elif failure == 'version':
                    struct.pack_into('<I', raw, 8, 2)
                elif failure == 'presence':
                    ident = 0x41820000 if ssid else 0x142d0200
                    index = next(i for i, k in enumerate(keys) if k['id'] == ident)
                    raw[32 + index // 8] |= 1 << (index % 8)
                else:
                    index = next(i for i, k in enumerate(keys) if k['id'] == 0x07800200)
                    offset = 32 + (len(keys) + 7) // 8 + 28 + (33 if ssid else 0) + 4
                    raw[32 + index // 8] |= 1 << (index % 8)
                    raw[offset:offset + 17] = b'A' * 17
                struct.pack_into('<I', raw, 20, zlib.crc32(raw[:20] + bytes(4) + raw[24:]))
                self.generations()[0].write_bytes(raw)
                self.k.clear_domains()
                self.ready(errno.EIO)

    def test_user_create_readback_second_slot_and_immutable_templates(self):
        # This replays registry state transitions, not a fabricated service reply.
        for slot in range(16):
            self.assertEqual(self.integer(2, 0x07800100 + (slot << 16)), 0xffffffff)
        for slot, user, name in ((0, 0x10000001, b'Local One\0'),
                                 (1, 0x10000002, b'Local Two\0')):
            delta = slot << 16
            self.byte_value(3, 0x07800200 + delta, len(name), name, system=False)
            self.byte_value(3, 0x07800300 + delta, 1, b'\0')
            self.byte_value(5, 0x07800500 + delta, 8, bytes([slot + 1]) * 8)
            for field, value in ((0x800, 1), (0xf00, 0), (0x900, slot + 1),
                                 (0xe00, 0x11000000)):
                self.integer(1, 0x07800000 + delta + field, value)
                self.assertEqual(self.integer(2, 0x07800000 + delta + field), value)
            self.integer(1, 0x07800100 + delta, user)  # Original bulk writer publishes ID last.
            self.assertEqual(self.integer(2, 0x07800100 + delta), user)
            self.assertEqual(self.byte_value(4, 0x07800200 + delta, 17), name.ljust(17, b'\0'))
            self.assertEqual(self.byte_value(6, 0x07800500 + delta, 8), bytes([slot + 1]) * 8)
            self.assertEqual(self.integer(7, 0x07800100 + delta), 0xffffffff)
            self.assertEqual(self.integer(7, 0x07800800 + delta), 0)
            self.assertEqual(self.integer(7, 0x07800f00 + delta), 2)
            self.assertEqual(self.byte_value(8, 0x07800200 + delta, 17), bytes(17))
            self.assertEqual(self.byte_value(9, 0x07800500 + delta, 8), bytes(8))
        self.assertEqual(self.integer(2, 0x07800100), 0x10000001)
        self.assertEqual(self.byte_value(4, 0x07800200, 17), b'Local One\0'.ljust(17, b'\0'))
        self.assertEqual(self.integer(2, 0x07820100), 0xffffffff)

    def test_user_marker_currents_remain_unavailable_until_written(self):
        self.integer(2, 0x07800400, status=0x800d0203)
        self.assertEqual(self.integer(7, 0x07800400), 0x01100001)
        self.byte_value(4, 0x07804000, 32, status=0x800d0203)
        self.assertEqual(self.byte_value(8, 0x07804000, 32), b'\1' + bytes(31))
        self.integer(1, 0x07800400, 0)
        self.byte_value(3, 0x07804000, 7, b'remark\0')
        self.assertEqual(self.integer(2, 0x07800400), 0)
        self.assertEqual(self.byte_value(4, 0x07804000, 32), b'remark\0'.ljust(32, b'\0'))
        self.assertEqual(self.integer(7, 0x07800400), 0x01100001)

    def test_user_all_slots_bounded_typed_storage_and_jail_sharing(self):
        for turn in range(3):
            for slot in range(16):
                delta = slot << 16
                self.integer(1, 0x07800100 + delta, 0x10000000 + slot + turn, system=False)
                name = f'User {slot} v{turn}'.encode() + b'\0'
                self.byte_value(3, 0x07800200 + delta, len(name), name, system=False)
                pattern = bytes([slot + turn]) * 16
                self.byte_value(5, 0x07806c03 + delta, 16, pattern, system=False)
                self.assertEqual(self.byte_value(4, 0x07800200 + delta, 17, jail=1),
                                 name.ljust(17, b'\0'))
                self.assertEqual(self.byte_value(6, 0x07806c03 + delta, 16), pattern)
                self.assertEqual(self.k.allocated(), 1, 'writes reuse a single bounded domain')
        self.assertEqual(self.byte_value(4, 0x07800200, 17, jail=2), bytes(17))
        self.assertEqual(self.byte_value(4, 0x07800200, 17, jail=-1), bytes(17))
        self.k.destroy_jail(0)
        self.assertEqual(self.integer(2, 0x07800100, jail=1), 0x10000002)
        self.assertEqual(self.byte_value(4, 0x07800200, 17, jail=1), b'User 0 v2\0'.ljust(17, b'\0'))
        for ident in (0x07800000, 0x07801234, 0x078fffff, 0x07900100):
            for op in (1, 2, 7):
                self.integer(op, ident, status=0x800d0203)

    def test_user_string_and_binary_faults_sizes_and_padding(self):
        ident = 0x07800200
        self.byte_value(3, ident, 5, b'Good\0')
        for length in (0, 18, 2**64 - 1):
            self.byte_value(3, ident, 18, size=length, status=0x800d0208)
        self.byte_value(3, ident, 4, b'Bad!', status=0x800d0202)
        self.byte_value(3, ident, 17, b'Bad\0', accessible=3, status=0x800d020f)
        self.byte_value(3, ident, 4, b'Bad\0', result_writable=False, native_error=errno.EFAULT)
        self.assertEqual(self.byte_value(4, ident, 17), b'Bad\0'.ljust(17, b'\0'))
        self.byte_value(3, ident, 17, b'A\0discarded-tail')
        self.assertEqual(self.byte_value(4, ident, 17), b'A\0'.ljust(17, b'\0'))
        self.byte_value(4, ident, 16, status=0x800d0208)
        self.integer(1, ident, status=0x800d0207)
        self.byte_value(5, ident, 17, bytes(17), status=0x800d0207)
        binary = 0x07806c03
        self.byte_value(5, binary, 16, bytes([7]) * 16)
        self.byte_value(5, binary, 15, bytes(15), status=0x800d0208)
        self.byte_value(5, binary, 16, bytes(16), accessible=15, status=0x800d020f)
        self.byte_value(5, binary, 16, bytes(16), result_writable=False, native_error=errno.EFAULT)
        self.assertEqual(self.byte_value(6, binary, 16), bytes(16))
        # Longest sourced string exercises capacity rather than a name-only special case.
        self.byte_value(3, 0x0780c041, 841, b'x' * 840 + b'\0')
        self.assertEqual(self.byte_value(4, 0x0780c041, 841), b'x' * 840 + b'\0')

    def test_user_partial_copy_faults_and_result_input_alias(self):
        ident = 0x07800200
        self.byte_value(3, ident, 4, b'Old\0')
        for output_fault in (False, True):
            self.k.reset()
            result = C.c_uint32(0xa5a5a5a5)
            value = C.create_string_buffer(b'New\0')
            self.k.allow(C.byref(result), 4, 1)
            self.k.allow(value, len(value), 0)
            target = C.addressof(result) if output_fault else C.addressof(value)
            self.k.fault_at(output_fault, target, 2)
            error = self.k.call(3, ident, C.byref(result), value, 4)
            self.assertEqual(error, errno.EFAULT if output_fault else 0)
            if not output_fault:
                self.assertEqual(result.value, 0x800d020f)
            self.assertEqual(self.byte_value(4, ident, 17), (b'New\0' if output_fault else b'Old\0').ljust(17, b'\0'))
        self.k.reset()
        alias = C.create_string_buffer(b'Alias\0')
        self.k.allow(alias, len(alias), 1)
        self.assertEqual(self.k.call(3, ident, alias, alias, 6), 0)
        self.assertEqual(bytes(alias)[:4], bytes(4))
        self.assertEqual(self.byte_value(4, ident, 17), b'Alias\0'.ljust(17, b'\0'))

    def test_user_pending_string_snapshot_survives_teardown(self):
        self.byte_value(3, 0x07800200, 4, b'Old\0')
        result = C.c_uint32(0xa5a5a5a5)
        value = C.create_string_buffer(b'Captured\0')
        def worker():
            self.k.reset(); self.k.allow(C.byref(result), 4, 1)
            self.k.allow(value, len(value), 0)
            return self.k.call(3, 0x07800200, C.byref(result), value, 9)
        self.k.gate_at(C.addressof(result))
        with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
            future = pool.submit(worker)
            try:
                deadline = time.monotonic() + 2
                while not self.k.gate_waiting() and time.monotonic() < deadline:
                    time.sleep(.001)
                self.assertTrue(self.k.gate_waiting())
                self.assertEqual(self.byte_value(4, 0x07800200, 17), b'Captured\0'.ljust(17, b'\0'))
                value.value = b'Changed'
                self.k.destroy_jail(0)
                self.assertEqual(self.k.allocated(), 1)
            finally:
                self.k.release_gate()
            self.assertEqual(future.result(2), 0)
        self.assertEqual(self.k.allocated(), 0)
        self.assertEqual(self.byte_value(4, 0x07800200, 17), b'Captured\0'.ljust(17, b'\0'))

    def test_user_concurrent_large_string_snapshots_are_whole(self):
        import threading
        patterns = [bytes([65 + n]) * 840 + b'\0' for n in range(4)]
        barrier = threading.Barrier(4)
        def worker(n):
            barrier.wait()
            for _ in range(16):
                self.byte_value(3, 0x0780c041, 841, patterns[n], jail=n % 2)
                self.assertIn(self.byte_value(4, 0x0780c041, 841, jail=n % 2), patterns)
        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            list(pool.map(worker, range(4)))
        self.assertEqual(self.k.allocated(), 1)

    def test_vm_user_fixture_restores_fresh_and_existing_currents(self):
        self.assertEqual(self.k.run_user_fixture(), 1)
        self.assertEqual(self.integer(2, 0x07800100), 0xffffffff)
        self.assertEqual(self.byte_value(4, 0x07800200, 17), bytes(17))
        for slot in (0, 1):
            self.integer(1, 0x07800100 + (slot << 16), 0x10000011 + slot)
            self.byte_value(3, 0x07800200 + (slot << 16), 9, b'Existing\0')
        self.assertEqual(self.k.run_user_fixture(), 1)
        for slot in (0, 1):
            self.assertEqual(self.integer(2, 0x07800100 + (slot << 16)), 0x10000011 + slot)
            self.assertEqual(self.byte_value(4, 0x07800200 + (slot << 16), 17),
                             b'Existing\0'.ljust(17, b'\0'))

    def test_all_other_ops_fail_and_log_once(self):
        self.k.clear_logs()
        legacy = (0, 11, 18, 22, 23, 36)
        for op in range(0x3b):
            if op in (1, 2, 3, 4, 5, 6, 7, 8, 9, 0x11, 0x19, 0x1b):
                continue
            self.setUp()
            buf = self.buffer(32)
            for _ in range(2):
                if op in legacy:
                    self.assertEqual(self.k.call(op, 0, self.statusp, buf, 32), errno.ENOENT)
                    self.assertEqual(self.result[1], 0x5a5a5a5a)
                else:
                    self.call(op, 0, buf, 32, 0x800d0219)
                self.assertEqual(bytes(buf), b"\xa5" * 32)
            self.assertEqual(self.k.log_count(), 1)


class StoreBackend(unittest.TestCase):
    """Run the production VFS backend and commit latch with checked VOPs."""
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="regmgr-vfs-")
        cls.addClassCleanup(cls.tmp.cleanup)
        root = Path(cls.tmp.name)
        handler = (REPO / "kernel/sys/compat/sce/sce_regmgr.c").read_text()
        store = (REPO / "kernel/sys/compat/sce/sce_regmgr_store.c").read_text()
        store = "\n".join(line for line in store.splitlines() if not line.startswith("#include"))
        shim = (REPO / "tests/orbis/host/regmgr_store_shim.h").read_text()
        src, lib = root / "test.c", root / "test.so"
        src.write_text(SHIM + shim + store + handler[handler.index("/* Start of handlers"):] +
                       API[API.index("unsigned record_size"):])
        cc = os.environ.get("CC") or shutil.which("clang")
        result = subprocess.run([cc, "-shared", "-fPIC", "-pthread", "-Wall", "-Wextra", "-Werror",
                                 "-I", str(REPO / "kernel/sys"),
                                 "-I", str(REPO / "tests/orbis/images"), str(src), "-o", str(lib)],
                                capture_output=True, text=True)
        if result.returncode:
            raise RuntimeError(result.stderr)
        cls.k = C.CDLL(str(lib))
        cls.k.allow.argtypes = [C.c_void_p, C.c_size_t, C.c_int]
        cls.k.call.argtypes = [C.c_int, C.c_uint32, C.c_void_p, C.c_void_p, C.c_size_t]
        cls.k.setup()
        cls.addClassCleanup(cls.k.shutdown_test)

    def setUp(self):
        self.k.clear_store()
        self.k.reset()

    def tearDown(self):
        self.k.clear_domains()
        self.k.backend_balanced()
        self.assertEqual(self.k.allocated(), 0)

    integer = Handler.integer
    ready = Handler.ready
    byte_value = Handler.byte_value
    test_system_unknown_type_size_string_and_copy_faults_refuse = Handler.test_system_unknown_type_size_string_and_copy_faults_refuse

    def test_system_runtime_writes_use_production_vfs(self):
        self.integer(1, 0x41820000, 1)
        self.integer(1, 0x05010000, 120)
        self.byte_value(5, 0x02bc0100, 8, bytes(range(8)))
        self.byte_value(3, 0x142d0200, 3, b'AP\0')
        self.k.clear_domains()
        self.assertEqual(self.integer(2, 0x41820000, system=False), 1)
        self.assertEqual(self.integer(2, 0x05010000, system=False), 120)
        self.assertEqual(self.byte_value(6, 0x02bc0100, 8, system=False), bytes(range(8)))
        self.assertEqual(self.byte_value(4, 0x142d0200, 33, system=False), b'AP' + bytes(31))
        self.integer(1, 0x41820000, 0, system=False, status=0x800d0219)

    def test_production_vfs_upgrades_both_previous_layouts(self):
        for ssid in (False, True):
            self.k.clear_domains()
            self.setUp()
            self.integer(1, 0x02040000, 7)
            self.byte_value(3, 0x07800200, 4, b'Old\0')
            if ssid:
                self.byte_value(3, 0x142d0200, 4, b'AP1\0')
            self.k.backend_previous(ssid)
            self.k.clear_domains()
            self.assertEqual(self.integer(2, 0x02040000), 7)
            self.assertEqual(self.byte_value(4, 0x07800200, 17), b'Old' + bytes(14))
            self.assertEqual(self.byte_value(4, 0x142d0200, 33),
                             b'AP1' + bytes(30) if ssid else b'PlayStation4'.ljust(33, b'\0'))
            self.integer(1, 0x41820000, 1)
            self.k.clear_domains()
            self.assertEqual(self.integer(2, 0x41820000, system=False), 1)
            self.assertEqual(self.integer(2, 0x02040000), 7)
            self.assertEqual(self.byte_value(4, 0x07800200, 17), b'Old' + bytes(14))

    def test_namespace_relookup_once_and_twice_succeeds_without_latching(self):
        # mkdir, create, rename, and the lookups preceding each VOP.
        for op in range(1, 8):
            for count in (1, 2):
                with self.subTest(op=op, retries=count):
                    self.k.clear_domains();self.k.clear_store()
                    self.k.backend_fault(op, count, 991, 0)
                    self.integer(1, 0x02040000, 7)
                    self.assertEqual(self.k.backend_calls(op), count + 1)
                    self.assertEqual(self.k.backend_signals(), count)
                    self.assertEqual(self.k.log_count(), 0)
                    if op <= 3:
                        lookup = {1: 4, 2: 5, 3: 6}[op]
                        self.assertEqual(self.k.backend_calls(lookup), count + 1)
                        if op == 3:
                            self.assertEqual(self.k.backend_calls(7), count + 1)
                    self.ready()
                    self.assertEqual(self.integer(2, 0x02040000), 7)
                    # Exercise replacement of an existing target vnode as well.
                    self.integer(1, 0x02040000, 9)
                    if op in (3, 7):
                        self.k.backend_fault(op, count, 991, 0)
                    self.integer(1, 0x02040000, 11)
                    if op in (3, 7):
                        self.assertEqual(self.k.backend_calls(op), count + 1)
                    self.k.clear_domains()
                    self.assertEqual(self.integer(2, 0x02040000), 11)

    def test_interrupted_relookup_returns_signal_without_latching(self):
        for op in range(1, 8):
            with self.subTest(op=op):
                self.k.clear_domains();self.k.clear_store()
                self.k.backend_fault(op, 2, 991, errno.EINTR)
                self.integer(1, 0x02040000, 7, native_error=errno.EINTR)
                self.assertEqual(self.k.backend_calls(op), 1)
                self.assertEqual(self.k.backend_signals(), 1)
                self.k.backend_fault(0, 0, 0, 0)
                self.ready()
                self.integer(1, 0x02040000, 9)
                self.assertEqual(self.integer(2, 0x02040000), 9)

    def test_real_rename_error_still_latches(self):
        self.integer(1, 0x02040000, 7)
        self.k.backend_fault(3, 1, errno.EIO, 0)
        self.integer(1, 0x02040000, 9, native_error=errno.EIO)
        self.assertEqual(self.k.backend_signals(), 0)
        self.ready(errno.EIO)
        self.integer(2, 0x02040000, native_error=errno.EIO)


class FreeBSDCompilation(unittest.TestCase):
    def test_production_source(self):
        from test_metadbg import KERNEL_WARNINGS
        fb = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        with tempfile.TemporaryDirectory(prefix='regmgr-kernel-headers-') as tmp:
            subprocess.run(['awk', '-f', str(fb / 'sys/tools/vnode_if.awk'),
                            str(fb / 'sys/kern/vnode_if.src'), '-h', '-p', '-q'],
                           cwd=tmp, check=True)
            flags = [os.environ.get('CC') or shutil.which('clang'),
                     '-ffreestanding', '-fsyntax-only', '-std=gnu17', '-nostdinc',
                     *KERNEL_WARNINGS, '-I', tmp, '-I', str(REPO / 'kernel/sys'),
                     '-I', str(fb / 'sys'), '-I', str(fb / 'include'), '-D_KERNEL',
                     '-DKLD_MODULE', '-DWITNESS', '-DINVARIANTS',
                     '-D__printf__=__freebsd_kprintf__']
            for arch, target in (('amd64', 'x86_64'), ('arm64', 'aarch64')):
                includes = Path(tmp, arch)
                includes.mkdir()
                (includes / 'machine').symlink_to(fb / f'sys/{arch}/include')
                if arch == 'amd64':
                    (includes / 'x86').symlink_to(fb / 'sys/x86/include')
                for name in ('sce_regmgr.c', 'sce_regmgr_store.c'):
                    with self.subTest(arch=arch, source=name):
                        result = subprocess.run([*flags, '-target', f'{target}-unknown-freebsd15',
                                                 '-I', str(includes),
                                                 str(REPO / 'kernel/sys/compat/sce' / name)],
                                                capture_output=True, text=True)
                        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
