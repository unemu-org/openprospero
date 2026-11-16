"""Execute production birth projection/publication with authored clock doubles.

No hardware timing, guest code, or firmware is used. Compiler artifacts belong
under TMPDIR (packet T uses /private/tmp/m2t3/T).
"""
import concurrent.futures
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
SHIM = r'''
#include <assert.h>
#include <errno.h>
#include <limits.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/time.h>
#define SCE_HOST_AMD64 1
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define SYSINIT(...)
struct sx { pthread_mutex_t mutex; };
struct sce_proc {
 struct sx lock;
 uint64_t clock_ptc, clock_freq, clock_error_ns;
 int clock_error;
 bool clock_initialized;
};
struct pstats { struct timeval p_start; };
struct proc { struct pstats *p_stats; struct sce_proc *state; };
struct thread { struct proc *td_proc; };
static struct sce_proc state = { .lock = { PTHREAD_MUTEX_INITIALIZER } };
static struct pstats stats;
static struct proc process = { &stats, &state };
static struct thread td = { &process };
static struct thread *curthread = &td;
static uint64_t tsc_freq, raw_counter, raw_step;
static long resolution_ns;
static void sx_xlock(struct sx *s) { assert(!pthread_mutex_lock(&s->mutex)); }
static void sx_xunlock(struct sx *s) { assert(!pthread_mutex_unlock(&s->mutex)); }
#define sx_slock sx_xlock
#define sx_sunlock sx_xunlock
static struct sce_proc *sce_proc_get(struct proc *p) { return p->state; }
static __attribute__((unused)) void lfence(void) {}
static __attribute__((unused)) uint64_t rdtsc(void) {
 uint64_t result=raw_counter; raw_counter+=raw_step; return result;
}
static void nanouptime(struct timespec *ts) { *ts=(struct timespec){100,500000000}; }
static int kern_clock_getres(struct thread *t, int id, struct timespec *ts) {
 (void)t; assert(id==CLOCK_MONOTONIC); *ts=(struct timespec){0,resolution_ns}; return 0;
}
'''
API = r'''
void origin(uint64_t freq, uint64_t sample, uint64_t step, long resolution) {
 tsc_freq=freq; raw_counter=sample; raw_step=step; resolution_ns=resolution;
 memset(&sce_clock_origin,0,sizeof(sce_clock_origin));
 sce_clock_origin.error=EOPNOTSUPP; sce_clock_init(NULL);
}
int origin_error(void) { return sce_clock_origin.error; }
uint64_t bound(void) { return sce_clock_origin.error_ns; }
void reset(long sec, long usec) {
 stats.p_start=(struct timeval){sec,usec};
 state.clock_initialized=false;
}
void initialize(void) { sce_clock_proc_init(&process,&state); }
int snapshot(uint64_t *ptc, uint64_t *freq) { return sce_clock_snapshot(&td,ptc,freq); }
int elapsed(long *sec, long *ns) {
 struct timespec ts; int error=sce_process_time(&td,&ts);
 if (!error) { *sec=ts.tv_sec; *ns=ts.tv_nsec; } return error;
}
void counter(uint64_t value) { raw_counter=value; raw_step=0; }
void frequency(uint64_t value) { tsc_freq=value; }
'''


class ProcessClock(unittest.TestCase):
    ARCH = '#define SCE_HOST_AMD64 1\n'
    ARCH_DOUBLES = ''

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix='sce-clock-')
        cls.addClassCleanup(cls.tmp.cleanup)
        path = Path(cls.tmp.name)
        source = (REPO / 'kernel/sys/compat/sce/sce_clock.c').read_text()
        clock = source[source.index('#if defined(SCE_HOST_AMD64)'):
                       source.index("/* FreeBSD's meaning")]
        elapsed = source[source.index('static int\nsce_process_time('):
                         source.index('int\nsys_orbis_clock_gettime')]
        clock = re.sub(r'^#include .*$', '', clock, flags=re.M)
        shim = SHIM.replace('#define SCE_HOST_AMD64 1\n', cls.ARCH)
        (path / 'test.c').write_text(shim + cls.ARCH_DOUBLES + clock + elapsed + API)
        cc = os.environ.get('CC') or shutil.which('clang')
        result = subprocess.run([cc, '-shared', '-fPIC', '-pthread', '-std=gnu11',
                                 '-Wall', '-Wextra', '-Werror', str(path / 'test.c'),
                                 '-o', str(path / 'test.so')], capture_output=True, text=True)
        if result.returncode:
            raise AssertionError(result.stderr)
        cls.lib = C.CDLL(str(path / 'test.so'))
        cls.lib.origin.argtypes = [C.c_uint64, C.c_uint64, C.c_uint64, C.c_long]
        cls.lib.counter.argtypes = cls.lib.frequency.argtypes = [C.c_uint64]
        cls.lib.reset.argtypes = [C.c_long, C.c_long]
        cls.lib.bound.restype = C.c_uint64

    def setUp(self):
        # Midpoint is 500,000,003,000 at uptime 100.5 s.
        self.lib.origin(3000000000, 500000000000, 6000, 1)
        self.lib.reset(99, 250000)

    def snapshot(self):
        ptc, freq = C.c_uint64(), C.c_uint64()
        error = self.lib.snapshot(C.byref(ptc), C.byref(freq))
        return error, ptc.value, freq.value

    def elapsed(self, now):
        self.lib.counter(now)
        sec, ns = C.c_long(), C.c_long()
        error = self.lib.elapsed(C.byref(sec), C.byref(ns))
        return error, sec.value * 1000000000 + ns.value

    def test_birth_before_correlation_exec_and_child(self):
        self.lib.initialize()
        expected = (0, 496250003000, 3000000000)
        self.assertEqual(self.snapshot(), expected)
        # Arbitrarily late registration/main/read cannot move the epoch.
        self.lib.counter(900000000000)
        for _ in range(10):
            self.lib.initialize()
            self.assertEqual(self.snapshot(), expected)
        # Fresh exec state projects the same birth; a fork gets its own birth.
        self.lib.reset(99, 250000)
        self.lib.initialize()
        self.assertEqual(self.snapshot(), expected)
        self.lib.reset(101, 750000)
        self.lib.initialize()
        self.assertEqual(self.snapshot(), (0, 503750003000, 3000000000))

    def test_negative_fraction_is_floor_and_bound_is_retained(self):
        self.lib.origin(3000000001, 500000000000, 0, 1)
        self.lib.reset(100, 499999)
        self.lib.initialize()
        self.assertEqual(self.snapshot()[1], 500000000000 - 3001)
        self.assertGreaterEqual(self.lib.bound(), 1001)
        self.assertLessEqual(self.lib.bound(), 1000000)

    def test_concurrent_publication_and_reads(self):
        def read(_):
            self.lib.initialize()
            return self.snapshot()
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            values = list(pool.map(read, range(128)))
        self.assertEqual(set(values), {(0, 496250003000, 3000000000)})

    def test_counter_scale_equality_progress_and_backwards(self):
        self.lib.initialize()
        base = self.snapshot()[1]
        self.assertEqual(self.elapsed(base), (0, 0))
        self.assertEqual(self.elapsed(base), (0, 0))
        self.assertEqual(self.elapsed(base + 4500000001), (0, 1500000000))
        self.assertEqual(self.elapsed(base - 1)[0], errno.EIO)
        self.lib.frequency(2999999999)
        self.assertEqual(self.snapshot()[0], errno.EIO)

    def test_bad_origin_frequency_bracket_resolution(self):
        for freq, step, resolution in ((0, 0, 1), (2**64-1, 0, 1),
                                        (3000000000, 3000000, 1),
                                        (3000000000, 1, 1000001),
                                        (3000000000, 1, -1)):
            self.lib.origin(freq, 500000000000, step, resolution)
            self.assertNotEqual(self.lib.origin_error(), 0)
            self.lib.reset(99, 0)
            self.lib.initialize()
            self.assertNotEqual(self.snapshot()[0], 0)

    def test_future_overflow_and_uninitialized_fail(self):
        self.assertEqual(self.snapshot()[0], errno.EIO)
        for sec, usec, error in ((102, 0, errno.EIO),
                                 (2**63-1, 0, errno.EOVERFLOW),
                                 (-1, 0, errno.EINVAL), (99, 1000000, errno.EINVAL)):
            self.lib.reset(sec, usec)
            self.lib.initialize()
            self.assertEqual(self.snapshot()[0], error)
        self.lib.origin(3000000000, 1000, 0, 1)
        self.lib.reset(0, 0)
        self.lib.initialize()
        self.assertEqual(self.snapshot()[0], errno.EOVERFLOW)

    def test_failed_initialization_cannot_be_reset_by_later_registration(self):
        self.lib.reset(102, 0)
        self.lib.initialize()
        self.assertEqual(self.snapshot()[0], errno.EIO)
        self.lib.counter(900000000000)
        self.lib.initialize()
        self.assertEqual(self.snapshot()[0], errno.EIO)

    def test_lifecycle_initializes_before_guest_startup_and_preserves_schedtail(self):
        source = (REPO / 'kernel/sys/compat/sce/imgact_sce.c').read_text()
        self.assertLess(source.index('sce_clock_proc_init(imgp->proc, sp)'),
                        source.index('error = sce_dynlib_load(td, sp,'))
        sysvec = (REPO / 'kernel/sys/compat/orbis/orbis_sysvec.c').read_text()
        self.assertIn('sv_schedtail = orbis_schedtail;', sysvec)
        body = sysvec[sysvec.index('\norbis_schedtail('):]
        self.assertLess(body.index('sce_clock_proc_init('), body.index('sce_thread_schedtail(td)'))
        body = sysvec[sysvec.index('\norbis_exec_setregs('):]
        self.assertLess(body.index('sce_clock_proc_init('), body.index('sce_thread_start(td)'))


WITNESS = r'''
#include <assert.h>
#include <string.h>
#define XLATE_TIME_HOST 1
static long raw6(long,long,long,long,long,long,long,int *);
static unsigned long counter(int);
#define main fixture_main
#include "xlate_lk_time.c"
#undef main
#define BASE 123000000000UL
#define FREQ 3000000000UL
static int mode, in_child, ptc_reads, written, timed_calls;
static u64 ticks;
static void timed_call(void) {
 if (mode==22 && timed_calls==0) ticks+=FREQ/100;
 if (mode==23 && timed_calls==1) ticks+=FREQ/100;
 timed_calls++;
}
static u64 counter(int serial) {
 if (mode==1 || (mode==17 && !serial) || (mode==18 && serial)) return BASE+2*FREQ;
 u64 value=ticks;
 ticks+=mode==7 ? FREQ/100 : 3000;
 return mode==2 ? ~value : value;
}
static long raw6(long nr,long a,long b,long c,long d,long e,long f,int *cf) {
 *cf=0;
 if (nr==4) {
  assert(a==1 && c==sizeof(records));
  for (unsigned i=3;i<24;i++) assert(((u64 *)b)[i]==1);
  for (unsigned i=24;i<42;i++) assert(((u64 *)b)[i]<=CAP_NS);
  written++; return mode==10 ? c-1 : c;
 }
 if (nr==232) {
  assert(a==15 && !c && !d && !e && !f);
  timed_call();
  if (mode==11) { *cf=1; return 5; }
  long *ts=(long *)b;
  u64 ns=(ticks-BASE)/3;
  if (mode==5) ns*=2;
  if (mode==24 && timed_calls==2) ns+=1000000000UL;
  ts[0]=ns/1000000000UL;
  ts[1]=mode==6 ? 1000000000 : ns%1000000000UL;
  if (mode==19) ts[0]=0x7fffffffffffffffL;
  return 0;
 }
 assert(nr==202);
 const int *mib=(const int *)a;
 usize *size=(usize *)d;
 if (mib[0]==0) {
  assert(b==2 && mib[1]==3 && e && f);
  int *out=(int *)c;
  out[0]=!strcmp((const char *)e,"kern.proc.ptc") ? 101 : 202;
  out[1]=303;
  *size=mode==20 ? 7 : 8; return 0;
 }
 assert(mib[0]==101 || mib[0]==202);
 if (e || f) { *cf=1; return EPERM_; }
 if (b!=2) { *cf=1; return EINVAL_; }
 if (c==1 || d==1) { *cf=1; return EFAULT_; }
 u64 value=mib[0]==101 ? BASE : (mode==13 ? 0 : FREQ);
 if (mib[0]==101) {
  if (mode==3 && ptc_reads++) value+=FREQ;
  if (mode==4 && in_child) value+=FREQ;
 }
 if (!c) { *size=8; return 0; }
 usize n=*size<8 ? *size : 8;
 memcpy((void *)c,&value,n);
 *size=mode==12 ? 4 : n;
 if (n<8) { *cf=1; return ENOMEM_; }
 return 0;
}
int sysctlbyname(const char *name,void *out,usize *size,const void *in,usize n) {
 assert(!in && !n && *size==8);
 *(u64 *)out=!strcmp(name,"kern.proc.ptc") ? BASE : FREQ;
 return mode==21 ? -1 : 0;
}
int sceKernelUsleep(unsigned us) { assert(us==2000); ticks+=FREQ/500; return 0; }
u64 sceKernelGetProcessTime(void) {
 timed_call();
 return (ticks-BASE)/3000 + (mode==14 ? 1000000 : 0);
}
u64 sceKernelGetProcessTimeCounter(void) {
 timed_call();
 return ticks-BASE + (mode==15 ? FREQ : 0);
}
u64 sceKernelGetProcessTimeCounterFrequency(void) { return FREQ+(mode==9); }
static void *child_result;
int scePthreadCreate(Pthread *thread,const PthreadAttr *attr,
 void *(*fn)(void *),void *arg,const char *name) {
 assert(!attr && !strcmp(name,"xlate-time")); *thread=(void *)123;
 in_child=1; child_result=mode==8 ? 0 : fn(arg); in_child=0; return 0;
}
int scePthreadJoin(Pthread thread,void **out) {
 assert(thread==(void *)123); *out=child_result; return mode==16 ? 1 : 0;
}
int witness(int selected) {
 mode=selected; in_child=ptc_reads=written=0; ticks=BASE+2*FREQ; last=0;
 memset(records+3,0,sizeof(records)-3*sizeof(u64));
 int rc=fixture_main();
 if (!rc) assert(written==1);
 return rc;
}
int sample_calls(int kind, int selected) {
 mode=selected; timed_calls=0;
 ticks=BASE+2*FREQ; ptc=BASE; freq=FREQ; last=0;
 return sample(0,kind) ? timed_calls : 0;
}
'''


class TimeWitness(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix='time-witness-')
        cls.addClassCleanup(cls.tmp.cleanup)
        path = Path(cls.tmp.name)
        (path / 'test.c').write_text(WITNESS)
        cc = os.environ.get('CC') or shutil.which('clang')
        result = subprocess.run([cc, '-shared', '-fPIC', '-std=c11', '-Wall', '-Wextra',
                                 '-Werror', '-I', str(REPO / 'tests/orbis/images'),
                                 str(path / 'test.c'), '-o', str(path / 'test.so')],
                                capture_output=True, text=True)
        if result.returncode:
            raise AssertionError(result.stderr)
        cls.lib = C.CDLL(str(path / 'test.so'))

    def test_calibrated_brackets_and_ordered_thread_handoffs(self):
        self.assertEqual(self.lib.witness(0), 0)

    def test_fixed_samples_ignore_speed_and_keep_checking_after_success(self):
        # A wide first or second bracket must keep the same four calls for
        # every path. A later narrow but wrong value must still fail.
        for kind in range(3):
            for mode in (0, 22, 23):
                self.assertEqual(self.lib.sample_calls(kind, mode), 4)
        self.assertEqual(self.lib.sample_calls(0, 24), 0)

    def test_rejects_counter_base_scale_libkernel_and_missing_evidence(self):
        cases = ('constant', 'backwards', 'read_time_base', 'thread_base',
                 'wrong_clock_scale', 'invalid_nsec', 'wide_brackets',
                 'missing_child', 'wrong_cached_freq', 'short_output',
                 'clock_error', 'short_leaf', 'zero_freq', 'wrong_process_time',
                 'wrong_libcounter', 'join_error', 'constant_rdtsc',
                 'constant_rdtscp', 'overflow', 'bad_mib_size', 'byname_error')
        for mode, name in enumerate(cases, 1):
            with self.subTest(name=name):
                self.assertNotEqual(self.lib.witness(mode), 0)


class ProcessClockArm64(ProcessClock):
    """Same production code with the arm64 counter domain: CNTVCT_EL0 at
    CNTFRQ_EL0 (the arm64 translator's RDTSC), read through doubles."""
    ARCH = '#define SCE_HOST_ARM64 1\n'
    ARCH_DOUBLES = r'''
static void isb(void) {}
static uint64_t read_cntvct_el0(void) { return rdtsc(); }
static uint64_t read_cntfrq_el0(void) { return tsc_freq; }
#define READ_SPECIALREG(r) read_##r()
'''


if __name__ == '__main__':
    unittest.main()
