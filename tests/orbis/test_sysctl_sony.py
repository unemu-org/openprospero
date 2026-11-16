"""Host execution of the complete production 202 adapter with kernel I/O/lifetime doubles."""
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
# machdep.idps (op-gf6.5): retail CEX product code 0x0183 at +4, the rest zero (ASSUMED).
IDPS = bytes(4) + bytes.fromhex('0183') + bytes(10)
SHIM = r"""
#include <errno.h>
#include <assert.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdlib.h>
#include <sys/types.h>
#include "compat/sce/sce_sysctl.h"
#define CTL_MAXNAME 24
#define MAXPATHLEN 1024
#define CTL_SYSCTL 0
#define CTL_SYSCTL_NAME 1
#define CTL_SYSCTL_NEXT 2
#define CTL_SYSCTL_NAME2OID 3
#define CTL_SYSCTL_OIDFMT 4
#define CTL_SYSCTL_OIDDESCR 5
#define CTL_SYSCTL_OIDLABEL 6
#define CTL_SYSCTL_NEXTNOSKIP 7
#define CTLTYPE_U64 9
#define CTL_VM 2
#define CTLTYPE_INT 2
#define CTLTYPE_OPAQUE 5
#define CTLFLAG_RD 0x80000000
#define CTLFLAG_MPSAFE 0x00040000
#define CTL_KERN 1
#define KERN_PROC 14
#define CTL_HW 6
#define CTL_MACHDEP 7
#define HW_PAGESIZE 7
#define SCE_PAGE_SIZE 16384
#define P_WEXIT 1
#define MIN(a,b) ((a)<(b)?(a):(b))
#define nitems(a) (sizeof(a)/sizeof((a)[0]))
struct kinfo_proc { int ki_structsize; unsigned char pad[68]; int ki_pid;
 unsigned char before_comm[0x1bf-76]; char ki_comm[20]; unsigned char rest[1088-0x1bf-20]; };
#define M_TEMP 0
#define M_WAITOK 0
#undef bzero
#define bzero(p,n) memset(p,0,n)
#define arc4random_buf host_arc4random_buf
static void *host_mallocarray(size_t n, size_t s) { return calloc(n,s); }
static void host_free(void *p) { free(p); }
#define mallocarray(n,s,t,f) host_mallocarray(n,s)
#define free(p,t) host_free(p)
struct sx { int locked; };
struct sce_obj { uint32_t compiled_sdk_version; };
struct sce_mem_profile { uint64_t flex_total; bool flex_charge; };
static const struct sce_mem_profile service_mem={768ULL<<20,false}, title_mem={448ULL<<20,true};
struct sce_aspace { uint64_t flex_charged; const struct sce_mem_profile *mem; struct sx lock; struct sce_obj *static_exec, *exec; };
struct sce_proc { struct sx lock; unsigned char appinfo[SCE_APPINFO_SIZE]; bool title; int refs; unsigned int appinfo_logged[2]; struct sce_aspace *aspace; };
#define SCE_DYNLIB_HANDLE_EXEC 0
static struct sce_obj *sce_dynlib_find_handle(struct sce_proc *sp, int handle) {
 assert(handle == 0 && sp->aspace->lock.locked); return sp->aspace->exec;
}
struct proc { void *p_sysent; int p_flag; struct sce_proc *state; int p_pid; };
static unsigned int atomic_load_acq_int(volatile unsigned int *p) { return *p; }
static int atomic_cmpset_int(volatile unsigned int *p, unsigned int old, unsigned int val) {
 if (*p != old) return 0; *p=val; return 1;
}
static int sce_mutex_depth;
struct thread { struct proc *td_proc; void *td_ucred; };
struct mtx { int locked; };
#define MTX_DEF 0
#define MTX_SYSINIT(name, ptr, desc, flags)
#define SYSCTL_DECL(name)
#define SYSCTL_PROC(...)
struct sysctl_req { struct thread *td; const void *newptr; size_t newlen; };
#define SYSCTL_HANDLER_ARGS void *oidp, void *arg1, int arg2, struct sysctl_req *req
static int jailed(void *cred) { return cred != NULL; }
static void mtx_lock(struct mtx *m) { assert(!m->locked); m->locked=1; sce_mutex_depth++; }
static void mtx_unlock(struct mtx *m) { assert(m->locked); m->locked=0; sce_mutex_depth--; }
static int sysctl_handle_string(void *oidp, char *buf, int capacity, struct sysctl_req *req) {
 (void)oidp;
 if (!req->newptr || (uintptr_t)req->newptr<4096) return EFAULT;
 if (req->newlen>=(size_t)capacity) return EINVAL;
 memcpy(buf,req->newptr,req->newlen); buf[req->newlen]=0; return 0;
}
struct orbis_sysctl_args {
 const int *name; unsigned int namelen; void *old; size_t *oldlenp;
 const void *new; size_t newlen;
};
struct __sysctl_args { struct orbis_sysctl_args a; };
static int sysvec;
static void *sce_exec_sysvec = &sysvec;
static struct sce_proc self_state, other_state;
static struct sce_aspace self_aspace, other_aspace;
static struct sce_obj self_exec, other_exec;
static struct proc self_proc, other_proc, native_proc;
static int proc_locked, sce_locked, visibility, native_calls, logs;
static int trace_logs;
static char trace_line[256];
static int trace_printf(const char *fmt, ...) {
 assert(!proc_locked && !sce_locked);
 va_list ap; va_start(ap,fmt);
 int n=vsnprintf(trace_line,sizeof(trace_line),fmt,ap);
 va_end(ap); trace_logs++; return n;
}
#define printf trace_printf
static int clock_error;
static int sce_clock_snapshot(struct thread *td, uint64_t *ptc, uint64_t *freq) {
 (void)td; assert(!proc_locked && !sce_locked && !sce_mutex_depth);
 *ptc=123456789; *freq=3000000000ULL; return clock_error;
}
static int next_error, next_calls;
static int kinfo_error, kinfo_grow;
static unsigned char rng_counter;
static size_t rng_bytes;
/* Distinct bytes on every call stand in for arc4random. */
static void arc4random_buf(void *buf, size_t n) {
 for (size_t i=0; i<n; i++) ((unsigned char *)buf)[i]=++rng_counter;
 rng_bytes+=n;
}
static void explicit_bzero(void *buf, size_t n) { memset(buf,0,n); }
static int copyin(const void *src, void *dst, size_t n) {
 if (proc_locked || sce_locked || sce_mutex_depth) return 900;
 if ((uintptr_t)src < 4096) return EFAULT;
 memcpy(dst,src,n); return 0;
}
static int copyout(const void *src, void *dst, size_t n) {
 if (proc_locked || sce_locked || sce_mutex_depth) return 900;
 if ((uintptr_t)dst < 4096) return EFAULT;
 memcpy(dst,src,n); return 0;
}
static struct proc *pfind(int pid) {
 struct proc *p=pid==10 ? &self_proc : pid==20 ? &other_proc : pid==30 ? &native_proc : NULL;
 if (p) proc_locked++;
 return p;
}
#define PROC_UNLOCK(p) ((void)(p), proc_locked--)
#define PROC_LOCK(p) ((void)(p), proc_locked++)
#define SIGSYS 12
static int signals;
static void tdsignal(struct thread *td, int sig) { (void)td; if (sig == SIGSYS && proc_locked) signals++; }
static int p_cansee(struct thread *td, struct proc *p) { (void)td; (void)p; return visibility; }
static struct sce_proc *sce_proc_get(struct proc *p) { return p->state; }
static struct sce_proc *sce_proc_hold(struct proc *p) {
 assert(proc_locked > 0);
 if (p->state) p->state->refs++;
 return p->state;
}
static void sce_proc_release(struct sce_proc *sp) {
 assert(!sce_locked && sp->refs > 0); sp->refs--;
}
static void sx_slock(struct sx *sx) {
 assert(!proc_locked && !sx->locked); sx->locked++; sce_locked++;
}
static void sx_sunlock(struct sx *sx) {
 assert(sx->locked && sce_locked); sx->locked--; sce_locked--;
}
static int write_locks;
static void sx_xlock(struct sx *sx) { sx_slock(sx); write_locks++; }
static void sx_xunlock(struct sx *sx) { sx_sunlock(sx); }
static void sce_unsupported(struct thread *td, const char *what, const char *fmt, ...) {
 (void)td; (void)what; (void)fmt; logs++;
}
static int sys___sysctl(struct thread *td, struct __sysctl_args *ap) {
 (void)td; (void)ap; native_calls++; return 1234;
}
/* A native tree with env/sigtramp collisions and neighbors, but no SDK OID.
 * Match kernel_sysctl's separate capacity and retval (oldlenp is input only). */
static int kernel_sysctl(struct thread *td, int *name, unsigned int namelen,
 void *old, size_t *oldlenp, void *new, size_t newlen, size_t *retval, int flags) {
 static const struct { int mib[3]; unsigned int len; int node; } tree[] = {
  {{1},1,1}, {{1,14},2,1}, {{1,14,34},3,0}, {{1,14,35},3,0},
  {{1,14,36},3,0}, {{1,14,41},3,0}, {{1,14,42},3,0}, {{1,20},2,0}, {{6,7},2,0}
 };
 (void)td; (void)flags;
 if (namelen>=3 && name[0]==1 && name[1]==14 && (name[2]==1 || name[2]==8)) {
  if ((name[2]==1 && namelen!=4) ||
      (name[2]==8 && namelen!=3 && namelen!=4)) return EINVAL;
  if (kinfo_error) return kinfo_error;
  if (old && kinfo_grow) return ENOMEM;
  struct kinfo_proc records[2]={
   {.ki_structsize=1088,.ki_pid=10,.ki_comm="self"},
   {.ki_structsize=1088,.ki_pid=20,.ki_comm="other"}};
  size_t size=name[2]==1 ? sizeof(records[0]) : sizeof(records);
  *retval=!old && name[2]==8 ? size+5*sizeof(records[0]) : size;
  if (old) { assert(*oldlenp>=size); memcpy(old,records,size); }
  return 0;
 }
 next_calls++;
 if (next_error) return next_error;
 if (name[0]!=0 || (name[1]!=2 && name[1]!=7) || new || newlen) return EINVAL;
 for (unsigned int i=0; i<nitems(tree); i++) {
  unsigned int j=0, len=namelen-2;
  if (tree[i].node && name[1]==2) continue;
  while (j<len && j<tree[i].len && tree[i].mib[j]==name[j+2]) j++;
  int greater = j<len && j<tree[i].len ? tree[i].mib[j]>name[j+2] : tree[i].len>len;
  if (!greater) continue;
  size_t bytes=tree[i].len*sizeof(int);
  if (*oldlenp<bytes) return ENOMEM;
  memcpy(old,tree[i].mib,bytes); *retval=bytes; return 0;
 }
 return ENOENT;
}
"""
API = r"""
void reset(void) {
 sce_openpsid_ready=false; memset(sce_openpsid,0,sizeof(sce_openpsid));
 memset(&self_state,0,sizeof(self_state)); memset(&other_state,0,sizeof(other_state));
 self_exec.compiled_sdk_version=0x01000051; other_exec.compiled_sdk_version=0x07508001;
 self_aspace=(struct sce_aspace){.mem=&service_mem,.exec=&self_exec};
 other_aspace=(struct sce_aspace){.mem=&service_mem,.static_exec=&other_exec};
 self_state.aspace=&self_aspace; other_state.aspace=&other_aspace;
 self_proc=(struct proc){sce_exec_sysvec,0,&self_state,10};
 other_proc=(struct proc){sce_exec_sysvec,0,&other_state,20};
 /* Native emuldata may be stale or belong to a different ABI. */
 native_proc=(struct proc){NULL,0,&other_state,30};
 proc_locked=sce_locked=visibility=native_calls=logs=next_error=next_calls=signals=0;
 rng_counter=0; rng_bytes=0;
 write_locks=0; clock_error=0;
 trace_logs=0; trace_line[0]=0;
 kinfo_error=kinfo_grow=0;
}
void clock_policy(int error) { clock_error=error; }
void charge(uint64_t value) { self_aspace.flex_charged=value; }
void memory_profile(int title) { self_aspace.mem=title ? &title_mem : &service_mem; }
void policy(int err, int dying, int absent) {
 visibility=err; other_proc.p_flag=dying; if (absent) other_proc.state=NULL;
}
void pattern(int val) { memset(other_state.appinfo,val,sizeof(other_state.appinfo)); }
void no_param(void) { other_exec.compiled_sdk_version=0; }
int call(struct orbis_sysctl_args *ap) {
 struct thread td={.td_proc=&self_proc}; int r=sys_orbis_sysctl(&td,ap);
 if (proc_locked || sce_locked || self_state.refs || other_state.refs) return 901;
 return r;
}
int seed(const char *hex, size_t len, int prison) {
 struct thread td={.td_proc=&self_proc,.td_ucred=prison ? &self_proc : NULL};
 struct sysctl_req req={.td=&td,.newptr=hex,.newlen=len};
 return sce_openpsid_seed(NULL,NULL,0,&req);
}
int delegated(void) { return native_calls; }
int replacements(void) { return write_locks; }
void set_title(int t) { self_state.title = t; }
int signalled(void) { return signals; }
int logged(void) { return logs; }
int traces(void) { return trace_logs; }
const char *last_trace(void) { return trace_line; }
void next_policy(int error) { next_error=error; }
int walked(void) { return next_calls; }
size_t rng_drawn(void) { return rng_bytes; }
void kinfo_policy(int error, int grow) { kinfo_error=error; kinfo_grow=grow; }
"""


class Args(C.Structure):
    _fields_ = [('name', C.POINTER(C.c_int)), ('namelen', C.c_uint),
                ('old', C.c_void_p), ('oldlenp', C.POINTER(C.c_size_t)),
                ('new', C.c_void_p), ('newlen', C.c_size_t)]


class SonySysctl(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix='orbis-sysctl-')
        cls.addClassCleanup(cls.tmp.cleanup)
        src = (REPO / 'kernel/sys/compat/sce/sce_sysctl.c').read_text()
        src = re.sub(r'^#include .*$', '', src, flags=re.M)
        path = Path(cls.tmp.name)
        (path / 'test.c').write_text(SHIM + src + API)
        cc = os.environ.get('CC') or shutil.which('clang')
        subprocess.run([cc, '-shared', '-fPIC', '-Wall', '-Wextra', '-Werror', '-Wno-unused-parameter',
                        '-I', str(REPO / 'kernel/sys'), str(path / 'test.c'),
                        '-o', str(path / 'test.so')], check=True, capture_output=True)
        cls.lib = C.CDLL(str(path / 'test.so'))
        cls.lib.call.argtypes = [C.POINTER(Args)]
        cls.lib.seed.argtypes = [C.c_char_p, C.c_size_t, C.c_int]
        cls.lib.last_trace.restype = C.c_char_p

    def test_configured_flexible_budget_name2oid_and_uint64_value(self):
        # MEASURED s02_budget B1; READ wrapper 0x1915c asks for eight bytes.
        rc, n, buf = self.invoke([0, 3], new=C.create_string_buffer(b'vm.budgets.mlock_total'))
        self.assertEqual(rc, 0)
        self.assertEqual(n, 8)
        mib = list((C.c_int * 2).from_buffer_copy(buf[:n]))
        self.assertEqual(mib, [2, 0x53434509])
        want = (768 << 20).to_bytes(8, 'little')
        rc, n, _ = self.invoke(mib, size=8, data=want)
        self.assertEqual((rc, n), (0, 8))
        rc, n, buf = self.invoke([0, 4] + mib)
        self.assertEqual((rc, n, buf[4:n]), (0, 7, b'QU\0'))
        self.assertEqual(self.invoke(mib, new=C.create_string_buffer(b'x'))[0], errno.EPERM)
        self.assertEqual(self.invoke(mib + [1])[0], errno.EINVAL)
        self.assertEqual(self.lib.delegated(), 0)

    def test_title_mlock_total_comes_from_profile_independent_of_authority(self):
        self.lib.memory_profile(1)
        want=(448<<20).to_bytes(8,'little')
        self.assertEqual(self.invoke([2,0x53434509],size=8,data=want)[:2],(0,8))
        self.assertEqual(self.invoke([2,0x53434509],new=C.create_string_buffer(b'x'))[0],errno.EPERM)

    def test_available_flexible_raw_ledger_value_and_metadata(self):
        name = C.create_string_buffer(b'vm.budgets.mlock_avail')
        rc, n, buf = self.invoke([0, 3], new=name)
        self.assertEqual((rc, n), (0, 8))
        mib = list((C.c_int * 2).from_buffer_copy(buf[:n]))
        self.assertEqual(mib, [2, 0x5343450a])
        self.assertEqual(self.invoke(mib)[0], errno.ENOENT)  # SERVICE until S7
        self.lib.memory_profile(1)
        self.lib.charge.argtypes = [C.c_uint64]
        for charged in (0, 0x4000, 16<<20, (448<<20)-0x4000, 448<<20):
            self.lib.charge(charged)
            want = ((448<<20)-charged).to_bytes(8, 'little')
            self.assert_output(mib, want)
        self.assertEqual(self.invoke([0, 4]+mib)[2][4:7], b'QU\0')
        self.assertEqual(self.invoke(mib, new=C.create_string_buffer(b'x'))[0], errno.EPERM)
        self.assertEqual(self.invoke(mib+[1])[0], errno.EINVAL)
        self.assertEqual(self.lib.delegated(), 0)

    def setUp(self):
        self.lib.reset()

    def invoke(self, mib, size=80, data=None, old=True, length=True, new=None, newlen=None):
        name = (C.c_int * len(mib))(*mib)
        buf = C.create_string_buffer(b'\xa5' * max(80, size + 1))
        n = C.c_size_t(size)
        ap = Args(name, len(mib), C.addressof(buf) if old else None,
                  C.pointer(n) if length else None,
                  C.cast(new, C.c_void_p) if new is not None else None,
                  (len(new) if new is not None else 0) if newlen is None else newlen)
        rc = self.lib.call(C.byref(ap))
        if data is not None and rc == 0 and old:
            self.assertEqual(buf.raw[:len(data)], data)
            self.assertEqual(buf.raw[len(data)], 0xa5)
        return rc, n.value, buf.raw

    def test_retail_process_record_stride_and_fields(self):
        for node, count in ((1, 1), (8, 2)):
            mib = [1, 14, node, 10 if node == 1 else 0]
            rc, n, data = self.invoke(mib, size=3000)
            self.assertEqual((rc, n), (0, count * 1096))
            for i in range(count):
                off = i * 1096
                self.assertEqual(int.from_bytes(data[off:off+4], 'little'), 1096)
                self.assertEqual(int.from_bytes(data[off+72:off+76], 'little'), 10*(i+1))
                self.assertEqual(data[off+0x1bf:off+0x1bf+4], b'self' if i == 0 else b'othe')
                self.assertEqual(data[off+1088:off+1096], bytes(8))
            self.assertEqual(data[n], 0xa5)
            self.assertEqual(self.invoke(mib, old=False)[:2],
                             (0, (count + (5 if node == 8 else 0))*1096))
            for size in (0, 1, 1095):
                rc, n, short = self.invoke(mib, size=size)
                self.assertEqual((rc, n, short[:size], short[size]),
                                 (errno.ENOMEM, size, data[:size], 0xa5))
        self.assertEqual(self.invoke([1,14,1])[0], errno.EINVAL)
        self.assertEqual(self.invoke([1,14,8,0,0])[0], errno.EINVAL)
        for error, grow, want in ((errno.ESRCH, 0, errno.ESRCH), (0, 1, errno.ENOMEM)):
            self.lib.kinfo_policy(error, grow)
            rc, n, data = self.invoke([1,14,8,0], size=3000)
            self.assertEqual((rc, n, data[:3000]), (want, 3000, b'\xa5'*3000))
        self.assertEqual(self.lib.delegated(), 0)

    def test_absent_thread_nodes_do_not_reach_native_handlers(self):
        for node in (16, 17, 24):
            for tail in ([], [10 if node == 17 else 0], [10, 0]):
                for kwargs in ({}, {'old': False}, {'new': b'x'}):
                    self.assertEqual(self.invoke([1,14,node]+tail, **kwargs)[0], errno.ENOENT)
        self.assertEqual(self.lib.delegated(), 0)

    def test_openpsid_measured_sizes_and_no_partial_copy(self):
        identity = bytes(range(16))  # own test value, never a retail ID
        self.assertEqual(self.lib.seed(identity.hex().encode(), 32, 0), 0)
        for title in (0, 1):
            self.lib.set_title(title)
            for oid, name in ((1075, b'machdep.openpsid_for_sys'),
                              (1076, b'machdep.openpsid')):
                mib = [7, oid]
                self.assertEqual(self.invoke([0, 3], new=name,
                    data=bytes((C.c_int*2)(*mib)))[:2], (0, 8))
                for cap in (0, 1, 15, 16, 17, 32):
                    rc, n, buf = self.invoke(mib, size=cap)
                    if cap < 16:
                        self.assertEqual((rc, n, buf[:80]),
                                         (errno.ENOMEM, cap, b'\xa5'*80))
                    else:
                        self.assertEqual((rc, n, buf[:80]),
                                         (0, 16, identity+b'\xa5'*64))
                    self.assertEqual(self.invoke(mib, size=cap, old=False)[:2], (0, 16))
                self.assertEqual(self.invoke(mib, old=False, length=False)[0], 0)
                self.assertEqual(self.invoke(mib, length=False)[0], errno.ENOMEM)
                self.assertEqual(self.invoke(mib+[0])[0], errno.EINVAL)
                for shape in (mib, mib+[0]):
                    for new, n in ((b'', 0), (b'X'*16, 16), (None, 16)):
                        rc, size, buf = self.invoke(shape, new=new, newlen=n)
                        self.assertEqual((rc, size, buf[:80]), (errno.EPERM, 80, b'\xa5'*80))
                name = (C.c_int*2)(*mib)
                length = C.c_size_t(16)
                self.assertEqual(self.lib.call(C.byref(Args(name,2,1,C.pointer(length),None,0))), errno.EFAULT)
                self.assertEqual(length.value, 16)
        self.assertEqual(self.lib.signalled(), 0)
        self.assertEqual(self.lib.delegated(), 0)

    def test_openpsid_handoff_fail_closed_and_write_once(self):
        # Size metadata works before handoff, but no synthetic zeros escape.
        self.assertEqual(self.invoke([7,1076], old=False)[:2], (0,16))
        rc, n, buf = self.invoke([7,1076])
        self.assertEqual((rc,n,buf[:80]), (errno.ENXIO,80,b'\xa5'*80))
        good = b'0123456789abcdef0123456789abcdef'
        for bad in (b'', b'0'*31, b'g'*32, b'0'*33, b'0'*31+b'G'):
            self.assertEqual(self.lib.seed(bad,len(bad),0), errno.EINVAL)
        self.assertEqual(self.lib.seed(good,32,1), errno.EPERM)
        self.assertEqual(self.lib.seed(None,0,0), errno.EPERM)
        self.assertEqual(self.lib.seed(good,32,0), 0)
        self.assertEqual(self.lib.seed(good,32,0), 0)
        self.assertEqual(self.lib.seed(b'0'*32,32,0), errno.EBUSY)
        self.assertEqual(self.invoke([7,1075], data=bytes.fromhex(good.decode()))[:2], (0,16))

    def test_values_sizes_prefixes_and_queries(self):
        for mib, data in (([1, 14, 35, 10], bytes(72)), ([1, 14, 41], bytes(4)),
                          ([1, 0x53434501], bytes.fromhex('01800011')),
                          ([7, 0x53434502], IDPS),
                          ([1, 0x53434504], bytes(4)),
                          ([1, 0x53434505], bytes(4)),
                          ([7, 0x53434506], bytes(4)),
                          ([6, 7], bytes.fromhex('00400000'))):
            with self.subTest(mib=mib):
                self.assertEqual(self.invoke(mib, data=data)[:2], (0, len(data)))
                self.assertEqual(self.invoke(mib, old=False)[:2], (0, len(data)))
                for size in (0, 1, len(data)-1):
                    rc, n, buf = self.invoke(mib, size=size)
                    self.assertEqual((rc, n), (errno.ENOMEM, size))
                    self.assertEqual(buf[:size], data[:size])
                    self.assertEqual(buf[size], 0xa5)
                self.assertEqual(self.invoke(mib, length=False)[0], errno.ENOMEM)
                self.assertEqual(self.invoke(mib, old=False, length=False)[0], 0)

    def test_compiled_sdk_target_and_bounds(self):
        for pid, expected in ((10, bytes.fromhex('51000001')),
                              (20, bytes.fromhex('01805007'))):
            mib = [1, 14, 36, pid]
            self.assertEqual(self.invoke(mib, size=4, data=expected)[:2], (0, 4))
            self.assertEqual(self.invoke(mib, old=False)[:2], (0, 4))
            for size in (0, 1, 3):
                rc, n, buf = self.invoke(mib, size=size)
                self.assertEqual((rc, n, buf[:size], buf[size]),
                                 (errno.ENOMEM, size, expected[:size], 0xa5))
            self.assertEqual(self.invoke(mib, new=b'abcd')[0], errno.EPERM)
        for pid in (0, -1, 30, 2147483647):
            self.assertEqual(self.invoke([1, 14, 36, pid])[0], errno.ESRCH)
        for mib in ([1, 14, 36], [1, 14, 36, 10, 0]):
            self.assertEqual(self.invoke(mib)[0], errno.EINVAL)
            self.assertEqual(self.invoke(mib, new=b'abcd')[0], errno.EINVAL)
        for visible, dying, absent, err in ((errno.ESRCH, 0, 0, errno.ESRCH),
                                            (0, 1, 0, errno.ESRCH),
                                            (0, 0, 1, errno.ESRCH)):
            self.lib.policy(visible, dying, absent)
            self.assertEqual(self.invoke([1, 14, 36, 20])[0], err)
        self.lib.reset()
        self.lib.no_param()
        self.assertEqual(self.invoke([1, 14, 36, 20], data=bytes(4))[0], 0)
        self.assertEqual(self.invoke([0, 3], new=b'kern.proc.auxv')[0], errno.ENOENT)
        self.assertEqual(self.lib.delegated(), 0)

    def test_rng_pseudo_reads(self):
        # READ: 11.00 callers pass a 64-byte buffer and oldlen 64 (op-mol.4).
        rng = [1, 0x53434503]
        self.assertEqual(self.invoke([0, 3], new=b'kern.rng_pseudo',
                                     data=bytes.fromhex('0100000003454353'))[0], 0)
        reads = []
        for _ in range(2):
            rc, n, buf = self.invoke(rng, size=64)
            self.assertEqual((rc, n, buf[64]), (0, 64, 0xa5))
            reads.append(buf[:64])
        self.assertNotEqual(reads[0], reads[1])
        # Larger buffers get 64 bytes; a size query reports 64.
        rc, n, buf = self.invoke(rng, size=80)
        self.assertEqual((rc, n, buf[64]), (0, 64, 0xa5))
        self.assertEqual(self.invoke(rng, old=False)[:2], (0, 64))
        self.assertEqual(self.invoke(rng, old=False, length=False)[0], 0)
        # Short buffers: that many fresh bytes and no ENOMEM, as kern.arandom.
        for size in (0, 1, 4, 40, 63):
            rc, n, buf = self.invoke(rng, size=size)
            self.assertEqual((rc, n, buf[size]), (0, size, 0xa5))
        self.assertEqual(self.invoke(rng, length=False)[:1], (0,))
        for kwargs in ({'old': 1}, {'oldlenp': C.cast(1, C.POINTER(C.c_size_t))}):
            name, buf, n = (C.c_int * 2)(*rng), C.create_string_buffer(80), C.c_size_t(64)
            ap = Args(name, 2, C.addressof(buf), C.pointer(n), None, 0)
            for key, value in kwargs.items(): setattr(ap, key, value)
            self.assertEqual(self.lib.call(C.byref(ap)), errno.EFAULT)
        self.assertGreater(self.lib.rng_drawn(), 0)
        self.assertEqual(self.lib.delegated(), 0)

    def test_cpusetsize_private_value_and_readonly_dispatch(self):
        mib = [1, 0x5343450b]
        want = (8).to_bytes(4, 'little')
        # By-name reads use name2oid followed by the returned private MIB.
        rc, n, buf = self.invoke([0, 3], new=b'kern.sched.cpusetsize')
        self.assertEqual((rc, n), (0, 8))
        resolved = list((C.c_int * 2).from_buffer_copy(buf[:n]))
        self.assertEqual(resolved, mib)
        self.assert_output(resolved, want)
        self.assert_output(mib, want)
        for title in (0, 1):
            self.lib.set_title(title)
            for shape in (mib, mib + [0]):
                for new, size in ((b'abcd', 4), (b'', 0), (None, 4)):
                    rc, n, buf = self.invoke(shape, new=new, newlen=size)
                    self.assertEqual((rc, n, buf[:4]),
                                     (errno.EPERM, 80, b'\xa5' * 4))
            self.assertEqual(self.invoke(mib + [0])[0], errno.EINVAL)
            name = (C.c_int * 2)(*mib)
            self.assertEqual(self.lib.call(C.byref(Args(name, 2, None, None, 1, 4))),
                             errno.EPERM)
            self.assert_output(mib, want)
        self.assertEqual(self.lib.delegated(), 0)

    def test_title_idps_read_is_sigsys(self):
        # MEASURED (m3_authinfo.app.expected A4): name2oid works, a title's read dies by SIGSYS.
        self.lib.set_title(1)
        self.assertEqual(self.invoke([0, 3], new=b'machdep.idps',
                                     data=bytes.fromhex('0700000002454353'))[0], 0)
        for kwargs in ({}, {'old': False}):
            rc, n, buf = self.invoke([7, 0x53434502], **kwargs)
            self.assertEqual(rc, errno.ENOSYS)
            self.assertEqual(buf[:16], b'\xa5' * 16)
        self.assertEqual(self.lib.signalled(), 2)
        self.assert_output([0, 1, 7, 0x53434502], b'machdep.idps\0')
        self.lib.set_title(0)
        self.assertEqual(self.invoke([7, 0x53434502], data=IDPS)[0], 0)
        self.assertEqual(self.lib.signalled(), 2)
        self.assertEqual(self.lib.delegated(), 0)

    def test_process_clock_leaves_errors_and_no_native_fallthrough(self):
        for mib, value in (([1, 0x5343450c], 123456789),
                           ([7, 0x5343450d], 3000000000)):
            # Authored routing IDs, not measured Sony numeric leaves.
            self.assert_output(mib, value.to_bytes(8, 'little'))
            self.assert_output([0, 4] + mib, bytes.fromhex('09000480') + b'QU\0')
            for shape in (mib, mib + [0]):
                self.assertEqual(self.invoke(shape, new=b'x')[0], errno.EPERM)
                self.assertEqual(self.invoke(shape, newlen=1)[0], errno.EPERM)
            self.assertEqual(self.invoke(mib + [0])[0], errno.EINVAL)
            name = (C.c_int * 2)(*mib)
            buf, n = C.create_string_buffer(8), C.c_size_t(8)
            for old, length in ((1, C.pointer(n)),
                                (C.addressof(buf), C.cast(1, C.POINTER(C.c_size_t)))):
                self.assertEqual(self.lib.call(C.byref(Args(name, 2, old, length, None, 0))),
                                 errno.EFAULT)
            for error in (errno.EIO, errno.EOVERFLOW, errno.EOPNOTSUPP):
                self.lib.clock_policy(error)
                self.assertEqual(self.invoke(mib)[0], error)
                self.assertEqual(self.invoke(mib, old=False)[0], error)
            self.lib.clock_policy(0)
        self.assertEqual(self.lib.delegated(), 0)

    def test_target_state_and_visibility(self):
        self.lib.pattern(0x5a)
        self.assertEqual(self.invoke([1, 14, 35, 20], data=b'Z'*72)[0], 0)
        self.assertEqual(self.invoke([1, 14, 35, 10], data=bytes(72))[0], 0)
        for pid in (-1, 0, 30, 2147483647):
            self.assertEqual(self.invoke([1, 14, 35, pid])[0], errno.ESRCH)
        self.lib.policy(errno.EPERM, 0, 0)
        self.assertEqual(self.invoke([1, 14, 35, 20])[0], errno.EPERM)
        self.lib.policy(0, 1, 0)
        self.assertEqual(self.invoke([1, 14, 35, 20])[0], errno.ESRCH)
        self.lib.policy(0, 0, 1)
        self.assertEqual(self.invoke([1, 14, 35, 20])[0], errno.ESRCH)
        self.assertEqual(self.lib.delegated(), 0)

    def test_name2oid_and_unavailable_values(self):
        for name, data in ((b'kern.proc.appinfo', bytes.fromhex('010000000e00000023000000')),
                           (b'kern.proc.41', bytes.fromhex('010000000e00000029000000')),
                           (b'kern.sdk_version', bytes.fromhex('0100000001454353')),
                           (b'machdep.idps', bytes.fromhex('0700000002454353')),
                           (b'kern.rng_pseudo', bytes.fromhex('0100000003454353')),
                           (b'kern.sched.cpusetsize', bytes.fromhex('010000000b454353')),
                           (b'kern.proc.ptc', bytes.fromhex('010000000c454353')),
                           (b'machdep.tsc_freq', bytes.fromhex('070000000d454353')),
                           (b'kern.backup_restore_mode', bytes.fromhex('0100000004454353')),
                           (b'kern.init_safe_mode', bytes.fromhex('0100000005454353')),
                           (b'machdep.curr_manumode', bytes.fromhex('0700000006454353'))):
            for suffix in (b'', b'\0', b'.', b'.\0'):
                self.assertEqual(self.invoke([0, 3], new=name+suffix, data=data)[:2], (0, len(data)))
            self.assertEqual(self.invoke([0, 3], new=name, old=False)[:2], (0, len(data)))
            rc, n, buf = self.invoke([0, 3], new=name, size=3)
            self.assertEqual((rc, n, buf[:4]), (errno.ENOMEM, 3, data[:3]+b'\xa5'))
        for name in (b'vm.ps4dev.trcmem_total', b'vm.ps4dev.trcmem_avail'):
            self.assertEqual(self.invoke([0, 3], new=name)[0], errno.ENOENT)
        self.assertEqual(self.lib.logged(), 2)
        for name in (b'kern.proc.env', b'kern.proc.sigtramp'):
            for suffix in (b'', b'.\0'):
                self.assertEqual(self.invoke([0, 3], new=name+suffix)[0], errno.ENOENT)
        for name in (b'kern.smp.cpus',
                     b'kern.sdk_version.extra', b'unknown', b'', b'x'*1024):
            self.assertEqual(self.invoke([0, 3], new=name)[0], 1234)

    def assert_output(self, mib, data):
        """Check metadata's wire bytes, lengths, short copies and canaries."""
        self.assertEqual(self.invoke(mib, data=data)[:2], (0, len(data)))
        self.assertEqual(self.invoke(mib, old=False)[:2], (0, len(data)))
        for size in range(len(data)):
            rc, n, buf = self.invoke(mib, size=size)
            self.assertEqual((rc, n, buf[:size+1]),
                             (errno.ENOMEM, size, data[:size]+b'\xa5'))

    def test_metadata_round_trips(self):
        for name, mib, kind, fmt, size, descr in (
                (b'kern.proc.appinfo', [1, 14, 35], 5, b'S', 72,
                 b'Orbis process appinfo (72 opaque bytes; append pid)'),
                (b'kern.proc.41', [1, 14, 41], 2, b'I', 4,
                 b'Orbis PS4 11.00 game-process value (4 bytes; meaning unknown)'),
                (b'kern.sdk_version', [1, 0x53434501], 2, b'I', 4,
                 b'Orbis personality firmware SDK version (4 bytes)'),
                (b'machdep.idps', [7, 0x53434502], 5, b'S', 16,
                 b'Orbis console IDPS (16 bytes; retail CEX product code)'),
                (b'kern.rng_pseudo', [1, 0x53434503], 5, b'S', 64,
                 b'Orbis pseudo-random bytes (up to 64 per read)'),
                (b'kern.sched.cpusetsize', [1, 0x5343450b], 2, b'I', 4,
                 b'Orbis affinity set size (MEASURED 8; 4 bytes)'),
                (b'kern.backup_restore_mode', [1, 0x53434504], 2, b'I', 4,
                 b'Orbis normal boot: no backup/restore (ASSUMED; 4 bytes)'),
                (b'kern.init_safe_mode', [1, 0x53434505], 2, b'I', 4,
                 b'Orbis normal boot: no safe mode (ASSUMED; 4 bytes)'),
                (b'machdep.curr_manumode', [7, 0x53434506], 2, b'I', 4,
                 b'Orbis retail boot: no manufacturing mode (ASSUMED; 4 bytes)')):
            with self.subTest(name=name):
                rc, n, buf = self.invoke([0, 3], new=name)
                self.assertEqual(rc, 0)
                resolved = list((C.c_int * (n//4)).from_buffer_copy(buf[:n]))
                self.assertEqual(resolved, mib)
                self.assert_output([0, 1]+resolved, name+b'\0')
                wire_fmt = (kind | 0x80040000).to_bytes(4, 'little') + fmt+b'\0'
                self.assert_output([0, 4]+resolved, wire_fmt)
                self.assert_output([0, 5]+resolved, descr+b'\0')
                self.assertEqual(self.invoke([0, 6]+resolved)[0], errno.ENOENT)
                if size == 72:
                    resolved += [10]
                self.assertEqual(self.invoke(resolved, old=False)[:2], (0, size))
        # Metadata does not look up a pid or require access to its appinfo.
        self.lib.policy(errno.EPERM, 1, 1)
        for pid in (10, 20, 30, 0, -2147483648, 2147483647):
            self.assert_output([0, 1, 1, 14, 35, pid],
                               f'kern.proc.appinfo.{pid}'.encode()+b'\0')
            self.assert_output([0, 4, 1, 14, 35, pid], bytes.fromhex('050004805300'))
            self.assertEqual(self.invoke([0, 5, 1, 14, 35, pid])[0], 0)
            self.assertEqual(self.invoke([0, 6, 1, 14, 35, pid])[0], errno.ENOENT)
        self.assertEqual(self.lib.delegated(), 0)

    def test_metadata_shapes_and_passthrough(self):
        for op in (1, 4, 5, 6):
            for mib in ([1, 14, 35, 10, 0], [1, 14, 41, 10], [1, 0x53434501, 0],
                        [7, 0x53434502, 0], [1, 0x53434503, 0],
                        [1, 0x5343450b, 0],
                        [1, 0x53434504, 0], [1, 0x53434505, 0], [7, 0x53434506, 0]):
                self.assertEqual(self.invoke([0, op]+mib)[0], errno.EINVAL)
            for mib in ([], [1], [1, 14], [6, 7]):
                self.assertEqual(self.invoke([0, op]+mib)[0], 1234)

    def test_next_merges_native_tree_and_sony_leaves(self):
        leaves = [[1, 14, n] for n in (34, 35, 36, 41, 42)] + [[1, 20], [1, 0x53434501],
                                                              [1, 0x53434503],
                                                              [1, 0x53434504],
                                                              [1, 0x53434505], [1, 0x5343450b], [1, 0x5343450c],
                                                              [2, 0x53434509], [2, 0x5343450a], [6, 7],
                                                              [7, 1075], [7, 1076], [7, 0x53434502],
                                                              [7, 0x53434506],
                                                              *[[7, 0x53434507, 0, i] for i in range(3)],
                                                              [7, 0x53434508], [7, 0x5343450d]]
        for op in (2, 7):
            expected = ([[1], [1, 14]] if op == 7 else []) + leaves
            cursor = []
            for mib in expected:
                wire = bytes((C.c_int * len(mib))(*mib))
                self.assert_output([0, op]+cursor, wire)
                cursor = mib
            self.assertEqual(self.invoke([0, op]+cursor)[0], errno.ENOENT)
            for cursor in ([1, 14, 35, 10], [1, 14, 40], [1, 14, 41]):
                following = next(m for m in expected if m > cursor)
                wire = bytes((C.c_int * len(following))(*following))
                self.assertEqual(self.invoke([0, op]+cursor, data=wire)[0], 0)
            # End of native tree can still expose SDK and IDPS; unrelated errors survive.
            self.lib.next_policy(errno.ENOENT)
            self.assertEqual(self.invoke([0, op, 1, 20], data=bytes.fromhex('0100000001454353'))[0], 0)
            self.assertEqual(self.invoke([0, op, 1, 0x53434501],
                                         data=bytes.fromhex('0100000003454353'))[0], 0)
            self.assertEqual(self.invoke([0, op, 1, 0x53434503],
                                         data=bytes.fromhex('0100000004454353'))[0], 0)
            self.assertEqual(self.invoke([0, op, 1, 0x53434504],
                                         data=bytes.fromhex('0100000005454353'))[0], 0)
            self.assertEqual(self.invoke([0, op, 1, 0x53434505],
                                         data=bytes.fromhex('010000000b454353'))[0], 0)
            self.assertEqual(self.invoke([0, op, 1, 0x5343450c],
                                         data=bytes.fromhex('0200000009454353'))[0], 0)
            self.assertEqual(self.invoke([0, op, 2, 0x53434509],
                                         data=bytes.fromhex('020000000a454353'))[0], 0)
            self.assertEqual(self.invoke([0, op, 7, 0x53434502],
                                         data=bytes.fromhex('0700000006454353'))[0], 0)
            self.assertEqual(self.invoke([0, op, 7, 0x5343450d])[0], errno.ENOENT)
            self.lib.next_policy(errno.EACCES)
            self.assertEqual(self.invoke([0, op, 1, 20])[0], errno.EACCES)
            self.lib.next_policy(0)
        self.assertGreater(self.lib.walked(), 0)
        self.assertEqual(self.lib.delegated(), 0)

    def test_metadata_faults_and_writes(self):
        for mib in ([0, 1, 1, 14, 35, 10], [0, 4, 1, 14, 41],
                    [0, 5, 1, 0x53434501], [0, 2, 1, 20], [0, 7, 1, 20]):
            for kwargs in ({'old': 1}, {'oldlenp': C.cast(1, C.POINTER(C.c_size_t))}):
                name = (C.c_int * len(mib))(*mib)
                buf, n = C.create_string_buffer(80), C.c_size_t(80)
                ap = Args(name, len(mib), C.addressof(buf), C.pointer(n), None, 0)
                for key, value in kwargs.items(): setattr(ap, key, value)
                self.assertEqual(self.lib.call(C.byref(ap)), errno.EFAULT)
            for new, newlen in ((b'1234', 4), (b'', 0), (None, 1)):
                self.assertEqual(self.invoke(mib, new=new, newlen=newlen)[0], 1234)

    def test_other_writes_remain_delegated(self):
        for mib in ([1, 14, 41], [1, 0x53434501], [6, 7], [7, 0x53434502],
                    [1, 0x53434503]):
            self.assertEqual(self.invoke(mib, new=b'1234')[0], 1234)
        for mib in ([1, 14, 41], [1, 0x53434501]):
            self.assertEqual(self.invoke(mib, new=b'', newlen=0)[0], 1234)
            self.assertEqual(self.invoke(mib, newlen=1)[0], 1234)

    def test_icc_thermal_measured_values_metadata_and_refused_writes(self):
        for i in range(3):
            mib = [7, 0x53434507, 0, i]
            name = f'machdep.aeolia.alert.thermal{i}'.encode()
            self.assertEqual(self.invoke([0, 3], new=name, data=bytes((C.c_int*4)(*mib)))[:2], (0, 16))
            self.assert_output([0, 1]+mib, name+b'\0')
            self.assert_output([0, 4]+mib, bytes.fromhex('020004804900'))
            self.assert_output(mib, b'\1\0\0\0')
            for _ in range(100):
                self.assertEqual(self.invoke(mib, data=b'\1\0\0\0')[:2], (0, 4))
            for new, size in ((b'X'*4, 4), (b'', 0), (None, 4)):
                self.assertEqual(self.invoke(mib, new=new, newlen=size)[0], errno.EPERM)
            self.assertEqual(self.invoke(mib, data=b'\1\0\0\0')[:2], (0, 4))
        for mib in ([7, 0x53434507], [7, 0x53434507, 0], [7, 0x53434507, 0, 3],
                    [7, 0x53434507, 1, 0], [7, 0x53434507, 0, -1], [7, 0x53434508, 0]):
            self.assertEqual(self.invoke(mib)[0], errno.EINVAL)
            self.assertEqual(self.invoke(mib, new=b'X')[0], errno.EPERM)
        for mib in ([7, 0x53434507, 0, 0], [7, 0x53434508]):
            oid = (C.c_int*len(mib))(*mib)
            n = C.c_size_t(4)
            self.assertEqual(self.lib.call(C.byref(Args(oid, len(mib), 1, C.pointer(n), None, 0))), errno.EFAULT)
        self.assertEqual(self.lib.delegated(), 0)

    def test_icc_error_log_assumed_fresh_console_is_0x404_zero_bytes(self):
        mib = [7, 0x53434508]
        self.assertEqual(self.invoke([0, 3], new=b'machdep.icc.err_log',
                                    data=bytes((C.c_int*2)(*mib)))[:2], (0, 8))
        self.assertEqual(self.invoke(mib, old=False)[:2], (0, 0x404))
        name = (C.c_int*2)(*mib)
        buf = C.create_string_buffer(b'\xa5'*0x405)
        n = C.c_size_t(0x404)
        self.assertEqual(self.lib.call(C.byref(Args(name, 2, C.addressof(buf), C.pointer(n), None, 0))), 0)
        self.assertEqual((n.value, buf.raw[:0x405]), (0x404, bytes(0x404)+b'\xa5'))
        rc, n, buf = self.invoke(mib, size=1)
        self.assertEqual((rc,n,buf[:2]), (errno.ENOMEM,1,b'\0\xa5'))
        self.assertEqual(self.invoke(mib, new=b'X')[0], errno.EPERM)
        self.assertEqual(self.lib.delegated(), 0)

    def test_bootmode_writes_are_rejected_logged_and_never_delegated(self):
        # The recovery setter's persistence/reboot effects are OPEN. Do not
        # accept even zero, a malformed shape, a bad pointer, or a system caller.
        attempts = 0
        for title in (0, 1):
            self.lib.set_title(title)
            for root, oid in ((1, 0x53434504), (1, 0x53434505), (7, 0x53434506)):
                for mib in ([root, oid], [root, oid, 0]):
                    for new, size in ((b'\0'*4, 4), (b'\1\0\0\0', 4),
                                      (b'', 0), (b'x', 1), (None, 4)):
                        rc, n, buf = self.invoke(mib, new=new, newlen=size)
                        self.assertEqual((rc, n, buf[:4]),
                                         (errno.EOPNOTSUPP, 80, b'\xa5'*4))
                        attempts += 1
                name = (C.c_int*2)(root, oid)
                self.assertEqual(self.lib.call(C.byref(Args(name, 2, None, None, 1, 4))),
                                 errno.EOPNOTSUPP)
                attempts += 1
                self.assertEqual(self.invoke([root, oid], data=bytes(4))[:2], (0, 4))
        self.assertEqual(self.lib.logged(), attempts)
        self.assertEqual(self.lib.delegated(), 0)
        self.assertEqual(self.lib.replacements(), 0)

    def test_bootmode_read_faults_and_descendants_do_not_fall_through(self):
        for root, oid in ((1, 0x53434504), (1, 0x53434505), (7, 0x53434506)):
            self.assertEqual(self.invoke([root, oid, 0])[0], errno.EINVAL)
            name = (C.c_int*2)(root, oid)
            buf, n = C.create_string_buffer(4), C.c_size_t(4)
            for old, length in ((1, C.pointer(n)),
                                (C.addressof(buf), C.cast(1, C.POINTER(C.c_size_t)))):
                self.assertEqual(self.lib.call(C.byref(Args(name, 2, old, length, None, 0))),
                                 errno.EFAULT)
        self.assertEqual(self.lib.logged(), 0)
        self.assertEqual(self.lib.delegated(), 0)

    def test_appinfo_system_writes_self_and_child(self):
        # ASSUMED policy: reset's listed/system caller may set either pid.
        for pid in (10, 20):
            data = bytes((i + pid) % 256 for i in range(72))
            self.assertEqual(self.invoke([1, 14, 35, pid], old=False,
                                         length=False, new=data)[0], 0)
            self.assertEqual(self.invoke([1, 14, 35, pid], data=data)[:2], (0, 72))
        self.assertEqual(self.lib.replacements(), 2)
        self.assertEqual(self.lib.delegated(), 0)

    def test_appinfo_trace_values_and_per_target_direction_bound(self):
        data = bytes.fromhex('0102006002000000') + bytes(64)
        for _ in range(70):
            self.assertEqual(self.invoke([1, 14, 35, 20], old=False,
                                         length=False, new=data)[0], 0)
        self.assertEqual(self.lib.traces(), 64)
        self.assertIn(b'write caller 10 target 20 appId 0x60000201 flags 0x2 error 0',
                      self.lib.last_trace())
        for _ in range(70):
            self.assertEqual(self.invoke([1, 14, 35, 20], data=data)[0], 0)
        self.assertEqual(self.lib.traces(), 128)
        self.assertIn(b'read caller 10 target 20 appId 0x60000201', self.lib.last_trace())
        self.assertEqual(self.invoke([1, 14, 35, 10])[0], 0)
        self.assertEqual(self.lib.traces(), 129)

    def test_appinfo_title_cannot_write_even_self(self):
        self.lib.set_title(1)
        for pid in (10, 20):
            rc, n, buf = self.invoke([1, 14, 35, pid], new=b'X' * 72)
            self.assertEqual((rc, n, buf[:72]), (errno.EPERM, 80, b'\xa5' * 72))
            self.assertEqual(self.invoke([1, 14, 35, pid], data=bytes(72))[0], 0)
        self.assertEqual(self.lib.replacements(), 0)
        self.assertEqual(self.lib.delegated(), 0)

    def test_appinfo_write_size_shape_and_input_faults(self):
        for size in (0, 1, 71, 73, 4096):
            self.assertEqual(self.invoke([1, 14, 35, 10], new=b'X' * size)[0], errno.EINVAL)
        for newlen in (1, 71, 73):
            self.assertEqual(self.invoke([1, 14, 35, 10], newlen=newlen)[0], errno.EINVAL)
        # Exact size with NULL or inaccessible new is a copyin fault.
        self.assertEqual(self.invoke([1, 14, 35, 10], newlen=72)[0], errno.EFAULT)
        mib = (C.c_int * 4)(1, 14, 35, 10)
        self.assertEqual(self.lib.call(C.byref(Args(mib, 4, None, None, 1, 72))), errno.EFAULT)
        for mib in ([1, 14, 35], [1, 14, 35, 10, 0]):
            self.assertEqual(self.invoke(mib, new=b'X' * 72)[0], errno.EINVAL)
        self.assertEqual(self.invoke([1, 14, 35, 10], data=bytes(72))[0], 0)
        self.assertEqual(self.lib.replacements(), 0)
        self.assertEqual(self.lib.delegated(), 0)

    def test_appinfo_write_target_checks(self):
        for pid in (-1, 0, 30, 2147483647):
            self.assertEqual(self.invoke([1, 14, 35, pid], new=b'X'*72)[0], errno.ESRCH)
        for visibility, dying, absent, error in ((errno.EPERM, 0, 0, errno.EPERM),
                                                (errno.ESRCH, 0, 0, errno.ESRCH),
                                                (0, 1, 0, errno.ESRCH),
                                                (0, 0, 1, errno.ESRCH)):
            self.lib.policy(visibility, dying, absent)
            self.assertEqual(self.invoke([1, 14, 35, 20], new=b'X'*72)[0], error)
        self.lib.policy(0, 0, 0)
        self.assertEqual(self.invoke([1, 14, 35, 10], data=bytes(72))[0], 0)
        self.assertEqual(self.lib.replacements(), 0)
        self.assertEqual(self.lib.delegated(), 0)

    def test_appinfo_combined_read_write_and_output_errors(self):
        mib = [1, 14, 35, 20]
        self.lib.pattern(0x5a)
        # Return the preceding snapshot and store all 72 new bytes.
        self.assertEqual(self.invoke(mib, new=b'X'*72, data=b'Z'*72)[:2], (0, 72))
        self.assertEqual(self.invoke(mib, data=b'X'*72)[0], 0)
        self.assertEqual(self.invoke(mib, size=71, new=b'Y'*72)[:2], (errno.ENOMEM, 71))
        for field, pointer in (('old', 1), ('oldlenp', C.cast(1, C.POINTER(C.c_size_t)))):
            name, buf, n, new = ((C.c_int*4)(*mib), C.create_string_buffer(80),
                                 C.c_size_t(80), C.create_string_buffer(b'Y'*72))
            ap = Args(name, 4, C.addressof(buf), C.pointer(n), C.addressof(new), 72)
            setattr(ap, field, pointer)
            self.assertEqual(self.lib.call(C.byref(ap)), errno.EFAULT)
        self.assertEqual(self.invoke(mib, data=b'X'*72)[0], 0)
        self.assertEqual(self.lib.replacements(), 1)
        self.assertEqual(self.lib.delegated(), 0)

    def test_malformed_mibs_and_user_faults(self):
        for mib in ([1], [1]*25, [1, 14, 35], [1, 14, 35, 10, 0], [1, 14, 41, 10]):
            self.assertEqual(self.invoke(mib)[0], errno.EINVAL)
        name = (C.c_int*4)(1,14,35,10)
        buf = C.create_string_buffer(80)
        n = C.c_size_t(80)
        for kwargs in ({'name': C.cast(1, C.POINTER(C.c_int))},
                       {'old': 1}, {'oldlenp': C.cast(1, C.POINTER(C.c_size_t))}):
            ap = Args(name, 4, C.addressof(buf), C.pointer(n), None, 0)
            for key, value in kwargs.items(): setattr(ap, key, value)
            self.assertEqual(self.lib.call(C.byref(ap)), errno.EFAULT)
        ap = Args((C.c_int*2)(0,3),2,C.addressof(buf),C.pointer(n),1,16)
        self.assertEqual(self.lib.call(C.byref(ap)), errno.EFAULT)
        self.assertEqual(self.lib.delegated(), 0)


class GuestProcessPtc(unittest.TestCase):
    """Execute the real guest verdict with synthetic sysctl/TSC responses."""
    @classmethod
    def setUpClass(cls):
        cc = os.environ.get('CC') or shutil.which('clang')
        if not cc:
            raise unittest.SkipTest('clang is required')
        cls.tmp = tempfile.TemporaryDirectory(prefix='sysctl-guest-ptc-')
        cls.addClassCleanup(cls.tmp.cleanup)
        path = Path(cls.tmp.name)
        source = (REPO / 'tests/orbis/images/sysctl_sony.c').read_text()
        verdict = source[source.index('static int process_ptc(void)'):
                         source.index('/* Same short-buffer rules')]
        shim = r'''
#include <assert.h>
#include <string.h>
typedef unsigned long u64;
typedef long i64;
static int mode, reads;
static i64 byname(const char *name, int *mib, u64 *len, int nul, int *f) {
 assert(!strcmp(name,"kern.proc.ptc") && !nul && *len==24*sizeof(int));
 mib[0]=101; mib[1]=202; /* Synthetic routing; no Sony numeric MIB claim. */
 *f=mode==1; *len=mode==2 ? 7 : mode==3 ? 100 : 8;
 return mode==1 ? 2 : mode==4 ? 22 : 0;
}
static i64 read_mib(const int *mib, int count, void *buf, u64 *len, int *f) {
 assert(count==2 && mib[0]==101 && mib[1]==202);
 *f=0;
 if (!buf) {
  assert(*len==0); *len=mode==5 ? 4 : 8;
  *f=mode==6; return mode==7 ? 22 : 0;
 }
 assert(*len==8); reads++;
 *(u64 *)buf=mode==8 ? 0 : mode==9 ? 1001 :
             mode==10 && reads==2 ? 101 : mode==15 ? 1000 : 100;
 *len=mode==11 ? 4 : mode==12 && reads==2 ? 4 : 8;
 *f=mode==13 && reads==2;
 return mode==14 && reads==2 ? 22 : 0;
}
static u64 read_tsc(void) { assert(reads==2); return 1000; }
'''
        api = '\nint probe(int m) { mode=m; reads=0; return process_ptc(); }\n'
        (path / 'test.c').write_text(shim + verdict + api)
        result = subprocess.run([cc, '-shared', '-fPIC', '-std=gnu11',
                                 '-Wall', '-Wextra', '-Werror', str(path / 'test.c'),
                                 '-o', str(path / 'test.so')], capture_output=True, text=True)
        if result.returncode:
            raise AssertionError(result.stderr)
        cls.lib = C.CDLL(str(path / 'test.so'))

    def test_constant_nonzero_process_start_at_or_before_later_tsc(self):
        for mode in (0, 15):  # Before/equal: adjacent counter equality is valid.
            with self.subTest(mode=mode):
                self.assertEqual(self.lib.probe(mode), 1)

    def test_missing_malformed_changing_zero_future_and_failed_reads(self):
        for mode in range(1, 15):
            with self.subTest(mode=mode):
                self.assertEqual(self.lib.probe(mode), 0)


class FreeBSDCompilation(unittest.TestCase):
    """Compile production and guest C against actual headers, rather than just doubles."""
    def test_kernel_and_guest_translation_units(self):
        cc = os.environ.get('CC') or shutil.which('clang')
        freebsd = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        with tempfile.TemporaryDirectory(prefix='orbis-sysctl-headers-') as tmp:
            Path(tmp, 'machine').symlink_to(freebsd / 'sys/amd64/include')
            Path(tmp, 'x86').symlink_to(freebsd / 'sys/x86/include')
            common = [cc, '-target', 'x86_64-unknown-freebsd15', '-ffreestanding',
                      '-fsyntax-only', '-std=gnu11', '-nostdinc', '-Wall', '-Wextra',
                      '-Werror', '-I', tmp, '-I', str(freebsd / 'sys'),
                      '-I', str(freebsd / 'include'), '-I', str(REPO / 'kernel/sys')]
            for source, flags in (
                    ('kernel/sys/compat/sce/sce_sysctl.c',
                     ['-D_KERNEL', '-DKLD_MODULE', '-Wno-unused-parameter']),
                    ('tests/orbis/images/sysctl_sony.c', []),
                    ('tests/orbis/images/fork_orbis.c', []),
                    ('tests/orbis/images/appinfo_write.c', []),
                    ('tests/orbis/images/openpsid.c', []),
                    ('tests/orbis/images/sysctl_sony_native.c', [])):
                with self.subTest(source=source):
                    result = subprocess.run([*common, *flags, str(REPO / source)],
                                            capture_output=True, text=True)
                    self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == '__main__':
    unittest.main()
