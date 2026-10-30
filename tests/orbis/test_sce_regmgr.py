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
struct prison { struct prison *pr_parent; struct mtx pr_mtx; void *osd; };
static struct prison prison0, jails[4];
struct ucred { struct prison *cr_prison; };
static _Thread_local struct ucred cred;
struct thread { struct ucred *td_ucred; long td_retval[2]; };
static void (*destructor)(void *);
static int osd_jail_register(void (*f)(void *),void *m) { (void)m;destructor=f;return 1; }
static void remove_domain(struct prison *pr) {
 mtx_lock(&pr->pr_mtx);void *p=pr->osd;pr->osd=0;mtx_unlock(&pr->pr_mtx);
 if(p)destructor(p);
}
void clear_domains(void) {
 remove_domain(&prison0);for(int i=0;i<4;i++)remove_domain(&jails[i]);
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
static _Thread_local struct thread td;
void select_jail(int n) { cred.cr_prison=n<0?&prison0:&jails[n];td.td_ucred=&cred; }
void reset(void) { count = 0; logs = 0; td.td_retval[0] = 123; select_jail(0); }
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
 assert(!locks);
 if (!accessible(s, n, 0)) return EFAULT;
 memcpy(d, s, n); return 0;
}
static int copyout(const void *s, void *d, size_t n) {
 assert(!locks);gate(d);
 if (!accessible(d, n, 1)) return EFAULT;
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
'''
API = r'''
int call(int op, uint32_t id, void *result, void *value, size_t len) {
 struct orbis_regmgr_call_args a = {op, (int)id, result, value, len};
 return sys_orbis_regmgr_call(&td, &a);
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
int allocated(void) { return allocations; }
void destroy_jail(int n) { remove_domain(&jails[n]); }
void gate_at(uintptr_t p) { gate_address=p;gated=0;released=0; }
int gate_waiting(void) { return gated; }
void release_gate(void) {
 pthread_mutex_lock(&gate_lock);released=1;gate_address=0;
 pthread_cond_broadcast(&gate_cv);pthread_mutex_unlock(&gate_lock);
}
'''


class Handler(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.tmp.cleanup)
        root = Path(cls.tmp.name)
        src, lib = root / "test.c", root / "test.so"
        text = (REPO / "kernel/sys/compat/sce/sce_regmgr.c").read_text()
        src.write_text(SHIM + text[text.index("/* Start of handlers"):] + API)
        cc = os.environ.get("CC") or shutil.which("clang")
        result = subprocess.run([cc, "-shared", "-fPIC", "-pthread", "-Wall", "-Wextra", "-Werror",
                        "-I", str(REPO / "kernel/sys"), str(src), "-o", str(lib)],
                       capture_output=True, text=True)
        if result.returncode:
            raise RuntimeError(result.stderr)
        cls.k = C.CDLL(str(lib))
        cls.k.allow.argtypes = [C.c_void_p, C.c_size_t, C.c_int]
        cls.k.call.argtypes = [C.c_int, C.c_uint32, C.c_void_p, C.c_void_p, C.c_size_t]
        cls.k.retval.restype = C.c_long
        cls.k.gate_at.argtypes = [C.c_size_t]
        cls.k.setup()
        cls.addClassCleanup(cls.k.shutdown_test)

    def setUp(self):
        self.k.clear_domains()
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

    def test_every_policy_current_and_initial(self):
        for key in R.from_repo(REPO)["keys"]:
            for initial in (False, True):
                with self.subTest(id=hex(key["id"]), initial=initial):
                    self.setUp()
                    buf = self.buffer(key["size"] + 16)
                    op = (7 + key["type"]) if initial else (2 + 2 * key["type"])
                    self.call(op, key["id"], buf, key["size"])
                    self.assertEqual(bytes(buf), key["initial" if initial else "current"] + b"\xa5" * 16)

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

    def test_integer_tokens_do_not_map_to_numeric_keys(self):
        import struct
        tokens = (0x1ac46343411b3f40, 0x503f69bde385a6ac, 0x2d946f62aef8f878,
                  0x0c82671adf0eeb34, 0x1be26343c3d71f40, 0x32ab6083911038b2,
                  0x1867623ad98d3b92, 2**64-1)
        for token in tokens:
            self.setUp()
            buf = self.buffer(16)
            C.memmove(buf, struct.pack("<QII", token, 0, 0xa5a5a5a5), 16)
            before = bytes(buf)
            self.call(0x19, 0, buf, 16, 0x800d0204 if token == 2**64-1 else 0x800d0203)
            self.assertEqual(bytes(buf), before)

    def integer(self, op, ident, value=0, size=4, jail=0, status=0,
                result_writable=True, native_error=0):
        self.k.reset();self.k.select_jail(jail)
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
            self.integer(1, ident, value)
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
        self.assertEqual(self.integer(2, ident, jail=1), 0, 'new storage instance has no overrides')
        self.assertEqual(self.integer(2, ident, jail=3), 11)

    def test_overlay_refuses_unknown_user_templates_other_keys_types_and_lengths(self):
        for slot in range(16):
            ident = 0x07800100 + (slot << 16)
            for op in (1, 2, 7):
                self.integer(op, ident, value=123, status=0x800d0203)
        self.integer(1, 0xffffffff, status=0x800d0203)
        self.integer(1, 0xdeadbeef, status=0x800d0203)
        self.integer(1, 0x02020000, status=0x800d0219)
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
        self.assertEqual(self.integer(2, ident), 0)
        self.integer(1, ident, 7)
        # Input and final result faults must leave the existing value intact.
        self.k.reset();self.k.allow(self.statusp, 4, 1)
        self.call(1, ident, C.c_void_p(1), 4, 0x800d020f)
        short = self.buffer(2, write=0)
        self.call(1, ident, short, 4, 0x800d020f)
        self.call(2, ident, C.c_void_p(1), 4, 0x800d0210)
        self.integer(1, ident, 9, result_writable=False, native_error=errno.EFAULT)
        self.assertEqual(self.integer(2, ident), 7)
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
        self.assertEqual(self.integer(2, 0x02040000), 0, 'old write cannot reach new instance')

    def test_all_other_ops_fail_and_log_once(self):
        self.k.clear_logs()
        legacy = (0, 5, 11, 18, 22, 23, 36)
        for op in range(0x3b):
            if op in (1, 2, 4, 6, 7, 8, 9, 0x11, 0x19, 0x1b):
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


class FreeBSDCompilation(unittest.TestCase):
    def test_production_source(self):
        from test_start_stubs import FreeBSDCompilation as Start
        # Reuse the pinned-header compile command setup with the new source.
        import test_start_stubs
        old = test_start_stubs.SOURCE
        try:
            test_start_stubs.SOURCE = REPO / "kernel/sys/compat/sce/sce_regmgr.c"
            Start("test_actual_handlers_and_generated_argument_layout").test_actual_handlers_and_generated_argument_layout()
        finally:
            test_start_stubs.SOURCE = old


if __name__ == "__main__":
    unittest.main()
