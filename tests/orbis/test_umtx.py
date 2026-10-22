"""Execute the production ABI adapter with bounded user-memory/native doubles.

Real queue/scheduling behaviour belongs to umtx.c and its native guest twin.
These tests check conversion, rejected paths, output bounds and errno propagation.
"""
import ctypes as C
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
SHIM = r'''
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <string.h>
#include <limits.h>
#include <sys/types.h>
#include <sys/time.h>
#include <errno.h>
#include <stdarg.h>
#include <stdio.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define maybe_yield() ((void)0)
#undef EOPNOTSUPP
#define EOPNOTSUPP 45
#undef ENOSYS
#define ENOSYS 78
#define USYNC_PROCESS_SHARED 1
#define UMUTEX_PRIO_INHERIT 4
#define UMUTEX_PRIO_PROTECT 8
#define UMUTEX_ROBUST 16
#define UMUTEX_NONCONSISTENT 32
#define URWLOCK_PREFER_READER 2
#define SEM_NAMED 2
#define CVWAIT_CHECK_UNPARKING 1
#define CVWAIT_ABSTIME 2
#define CVWAIT_CLOCKID 4
#define UMTX_OP_CV_SIGNAL 9
#define UMTX_OP_MUTEX_WAKE2 22
#define LOG_WARNING 4
#define timespecvalid_interval(t) ((t)->tv_sec>=0 && (t)->tv_nsec>=0 && (t)->tv_nsec<1000000000)
struct umutex { uint32_t m_owner,m_flags,m_ceilings[2],spare[4]; };
struct ucond { uint32_t c_has_waiters,c_flags,c_clockid,spare; };
struct urwlock { uint32_t state,rw_flags,readers,writers,spare[4]; };
struct _usem { uint32_t waiters,count,_flags; };
struct _umtx_time { struct timespec _timeout; uint32_t _flags,_clockid; };
struct umtx_robust_lists_params;
struct sce_proc { unsigned umtx_logged[2]; };
struct proc { int p_pid; char p_comm[16]; };
struct thread { struct proc *td_proc; long td_retval[2]; };
struct orbis_umtx_op_args { void *obj; int op; unsigned long val; void *uaddr1,*uaddr2; };
static struct sce_proc sp;
static struct proc proc;
static struct thread td={.td_proc=&proc};
#define curthread (&td)
static struct sce_proc *sce_proc_get(struct proc *p) { (void)p; return &sp; }
static int atomic_testandset_int(unsigned *p,unsigned bit) { unsigned mask=1U<<bit; unsigned old=*p; *p|=mask; return !!(old&mask); }
static int logs;
static char last_log[256];
static void test_log(int level,const char *fmt,...) { (void)level; va_list ap; va_start(ap,fmt);vsnprintf(last_log,sizeof(last_log),fmt,ap);va_end(ap);logs++; }
#define log test_log
static struct { uintptr_t start; size_t len; int writable; } regions[16];
static int region_count, writes;
static int access_ok(const void *ptr,size_t n,int write) {
 uintptr_t p=(uintptr_t)ptr;
 for(int i=0;i<region_count;i++) if(p>=regions[i].start && p-regions[i].start<=regions[i].len &&
     n<=regions[i].len-(p-regions[i].start) && (!write||regions[i].writable)) return 1;
 return 0;
}
static int copyin(const void *a,void *b,size_t n) { if(!access_ok(a,n,0)) return EFAULT; memcpy(b,a,n);return 0; }
static int fueword32(const void *p,int32_t *v) { return copyin(p,v,4)==0 ? 0 : -1; }
'''
NATIVE = r'''
static int calls, native_error, seen_op, queued;
static unsigned long seen_val;
static void *seen_obj,*seen_a,*seen_b;
static int kern__umtx_op(struct thread *t,void *obj,int op,unsigned long val,void *a,void *b,const struct umtx_copyops *ops) {
 calls++; seen_op=op; seen_val=val;seen_obj=obj;seen_a=a;seen_b=b;(void)ops;t->td_retval[0]=99;
 if (!native_error && op==9 && queued>=0) { if(queued>0) queued--; ((struct ucond *)obj)->c_has_waiters=queued!=0; }
 return native_error;
}
'''
API = r'''
void reset(void) { memset(&sp,0,sizeof(sp));region_count=writes=logs=calls=native_error=0; td.td_retval[0]=0;queued=-1;last_log[0]=0; }
void allow(void *p,size_t n,int w) { regions[region_count].start=(uintptr_t)p;regions[region_count].len=n;regions[region_count++].writable=w; }
int dispatch(void *p,int op,unsigned long val,void *a,void *b) { struct orbis_umtx_op_args ap={p,op,val,a,b};return sys_orbis_umtx_op(&td,&ap); }
void set_native_error(int n) { native_error=n; }
int delegated(void) { return calls; }
int operation(void) { return seen_op; }
unsigned long value(void) { return seen_val; }
void *object(void) { return seen_obj; }
void *address1(void) { return seen_a; }
void *address2(void) { return seen_b; }
int log_count(void) { return logs; }
int copyouts(void) { return writes; }
void set_waiters(int n) { queued=n; }
const char *last_diagnostic(void) { return last_log; }
int timeout_in(void *p,size_t n,void *out) { return sce_umtx_copyops.copyin_umtx_time(p,n,out); }
int unused_copyops(void) {
 return sce_umtx_copyops.copyout_timeout(0,0,0)==EINVAL &&
     sce_umtx_copyops.copyin_robust_lists(0,0,0)==EINVAL;
}
'''


class Umtx(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.work = tempfile.TemporaryDirectory(prefix='orbis-umtx-')
        cls.addClassCleanup(cls.work.cleanup)
        patch = (REPO / 'tools/build/patches/umtx-copyops.patch').read_text()
        added = '\n'.join(x[1:] for x in patch.splitlines() if x.startswith('+') and not x.startswith('+++'))
        definition = re.search(r'struct umtx_copyops \{.*?\n\};', added, re.S).group()
        production = re.sub(r'^#include[^\n]*\n', '', (REPO / 'kernel/sys/compat/sce/sce_umtx.c').read_text(), flags=re.M)
        src = Path(cls.work.name, 'umtx.c'); lib = Path(cls.work.name, 'umtx.so')
        src.write_text(SHIM + definition + '\n' + NATIVE + production + API)
        cc = os.environ.get('CC') or shutil.which('clang')
        subprocess.run([cc,'-shared','-fPIC','-Wall','-Wextra','-Werror','-Wcast-qual',str(src),'-o',str(lib)],check=True)
        cls.k=C.CDLL(str(lib))
        cls.k.allow.argtypes=[C.c_void_p,C.c_size_t,C.c_int]
        cls.k.dispatch.argtypes=[C.c_void_p,C.c_int,C.c_ulong,C.c_void_p,C.c_void_p]
        cls.k.last_diagnostic.restype=C.c_char_p
        cls.k.timeout_in.argtypes=[C.c_void_p,C.c_size_t,C.c_void_p]
        cls.k.object.restype=C.c_void_p
        cls.k.address1.restype=cls.k.address2.restype=C.c_void_p
        cls.k.value.restype=C.c_ulong

    def setUp(self):
        self.k.reset()

    def object(self, flags=0):
        obj=(C.c_uint32*12)();obj[1]=flags;self.k.allow(obj,C.sizeof(obj),1);return obj

    def test_all_selectors_keep_object_identity_and_select_correct_native_operation(self):
        for op in range(2,24):
            with self.subTest(op=op):
                self.k.reset();obj=self.object();mutex=self.object()
                if op==7:
                    self.assertEqual(self.k.dispatch(obj,op,256,None,None),45)
                    self.assertEqual(self.k.delegated(),0)
                    continue
                val=1 if op==22 else 0
                if op==22:
                    obj[0]=1;self.k.set_waiters(1)
                self.assertEqual(self.k.dispatch(obj,op,val,mutex if op==8 else None,None),0)
                self.assertEqual(self.k.delegated(),1)
                self.assertEqual(self.k.operation(),9 if op==22 else 22 if op in (18,23) else op)
                self.assertEqual(self.k.object(),C.addressof(obj))
                self.assertEqual(self.k.value(),0 if op==22 else val)

    def test_dispatch_retains_original_user_timeout_and_mutex_pointers(self):
        obj=self.object();a=C.c_long(16);b=C.c_long(32)
        self.assertEqual(self.k.dispatch(obj,17,0,C.byref(a),C.byref(b)),0)
        self.assertEqual(self.k.address1(),C.addressof(a))
        self.assertEqual(self.k.address2(),C.addressof(b))

    def test_legacy_wake_always_uses_wake2_and_object_flags(self):
        for owner in (0,0x80000000,123,0x8000007b):
            for raw in (0,1,4,0x100,0x780,0x785):
                self.k.reset();obj=self.object(raw);obj[0]=owner;before=bytes(obj)
                self.assertEqual(self.k.dispatch(obj,18,0xdeadbeef,None,None),0)
                self.assertEqual((self.k.delegated(),self.k.operation(),self.k.value()),(1,22,raw))
                self.assertEqual(self.k.object(),C.addressof(obj))
                self.assertEqual(bytes(obj),before)
        self.k.reset();obj=self.object();self.k.set_native_error(14)
        self.assertEqual(self.k.dispatch(obj,18,0,None,None),14)
        self.assertEqual(self.k.operation(),22)

    def test_counted_cv_stops_at_minimum_of_count_and_queue_length(self):
        for count,waiters in ((0,4),(2,4),(7,3),(3,0)):
            self.k.reset();obj=self.object();obj[0]=bool(waiters)
            self.k.set_waiters(waiters)
            self.assertEqual(self.k.dispatch(obj,22,count,None,None),0)
            self.assertEqual(self.k.delegated(),min(count,waiters))
            self.assertEqual(obj[0],waiters>count)
            if min(count,waiters): self.assertEqual(self.k.operation(),9)

    def test_counted_cv_propagates_native_failure(self):
        obj=self.object();obj[0]=1;self.k.set_waiters(3);self.k.set_native_error(45)
        self.assertEqual(self.k.dispatch(obj,22,2,None,None),45)
        self.assertEqual(self.k.delegated(),1)
        self.assertIn(b'native implementation',self.k.last_diagnostic())

    def test_rejects_all_other_selectors_without_entering_native_dispatch(self):
        for op in (-1,0,1,*range(24,101),0x40000002,-2147483646):
            self.assertEqual(self.k.dispatch(None,op,0,None,None),78)
        self.assertEqual(self.k.delegated(),0)
        self.assertLessEqual(self.k.log_count(),11)

    def test_known_mutex_flags_pass_without_rewriting_user_object(self):
        for raw in (0,1,4,0x780,0x785):
            for op in (4,5,6,17,18,23):
                self.k.reset();obj=self.object(raw);before=bytes(obj)
                self.assertEqual(self.k.dispatch(obj,op,raw if op==23 else 0,None,None),0)
                self.assertEqual(bytes(obj),before)
                self.assertEqual(self.k.value(),raw if op in (18,23) else 0)
        self.assertEqual(self.k.copyouts(),0)

    def test_mutex_boundary_rejects_robust_pp_unknown_including_cv_mutex(self):
        for raw,error,reason in ((16,45,b'ROBUST refused'),(32,45,b'ROBUST refused'),
                                 (8,45,b'PP refused'),(12,45,b'PP refused'),(0x800,22,None)):
            for op in (4,5,6,8,17,18,23):
                self.k.reset();obj=self.object(raw);cv=self.object()
                self.assertEqual(self.k.dispatch(cv if op==8 else obj,op,0,obj if op==8 else None,None),error)
                self.assertEqual(self.k.delegated(),0)
                if reason: self.assertIn(reason,self.k.last_diagnostic())
        self.k.reset();self.assertEqual(self.k.dispatch(C.c_void_p(1),5,0,None,None),14)

    def test_wake2_scalar_flags_and_set_ceiling_are_checked(self):
        for raw,error in ((16,45),(8,45),(0x800,22),(2**32,22)):
            self.k.reset();obj=self.object()
            self.assertEqual(self.k.dispatch(obj,23,raw,None,None),error)
            self.assertEqual(self.k.delegated(),0)
        self.k.reset();obj=self.object();obj[2]=256;before=bytes(obj)
        self.assertEqual(self.k.dispatch(obj,7,256,None,None),45)
        self.assertIn(b'PP refused',self.k.last_diagnostic())
        self.assertEqual(bytes(obj),before);self.assertEqual(self.k.delegated(),0)

    def test_unused_native_copy_paths_fail_explicitly(self):
        self.assertEqual(self.k.unused_copyops(),1)

    def test_legacy_timeout_validates_and_rejects_extended_native_form(self):
        ts=(C.c_long*2)(0,0);tm=(C.c_ubyte*24)(*([0xa5]*24));self.k.allow(ts,16,0)
        for size in (0,16):
            self.assertEqual(self.k.timeout_in(ts,size,tm),0)
            self.assertEqual(bytes(tm),bytes(24))
        for size in (1,17,24,40):
            self.assertEqual(self.k.timeout_in(ts,size,tm),22)
        ts[1]=1000000000
        self.assertEqual(self.k.timeout_in(ts,0,tm),22)
        self.assertEqual(self.k.timeout_in(None,0,tm),14)

    def test_invalid_prefixes_and_counts_fail_without_delegating(self):
        for op in (8,9,10,12,13,14,19,20,22):
            self.assertEqual(self.k.dispatch(None,op,0,None,None),14)
        for op in (3,16,21,22):
            obj=self.object();self.assertEqual(self.k.dispatch(obj,op,2**31,None,None),22)
        self.assertEqual(self.k.delegated(),0)

    def test_cv_clock_boundary_accepts_only_sony_clock_ids(self):
        for clock in (0,1,2,4,3,15,18,0xffffffff):
            self.k.reset();cv=self.object();mutex=self.object();cv[2]=clock
            expected=0 if clock in (0,1,2,4) else 22
            self.assertEqual(self.k.dispatch(cv,8,4,mutex,None),expected)
            self.assertEqual(self.k.delegated(),int(expected==0))

    def test_errors_are_propagated_without_success_fallback(self):
        obj=self.object()
        for error in (4,14,16,45,60,78):
            self.k.set_native_error(error)
            self.assertEqual(self.k.dispatch(obj,17,0,None,None),error)
            if error==45: self.assertIn(b'native implementation',self.k.last_diagnostic())

    def test_guest_twins_compile_with_freestanding_toolchain(self):
        import build
        llvm=build.llvm_bin()
        for name,crt in (('umtx','sce_crt.S'),('umtx_native','native_crt.S')):
            function=build.build_image if name=='umtx' else build.build_native
            function(llvm+'/clang',llvm+'/ld.lld',name,
                     [str(Path(build.IMAGES,x)) for x in (crt,'fork_child.S',name+'.c')],self.work.name)


if __name__=='__main__':
    unittest.main()
