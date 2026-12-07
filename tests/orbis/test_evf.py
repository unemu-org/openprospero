"""Execute production EVF syscalls with checked FreeBSD KPI doubles.
Measured named-handle rules and explicitly provisional wait/lifetime policies.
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
import time
import unittest

REPO = Path(__file__).resolve().parents[2]
U64, U32 = C.c_uint64, C.c_uint32


class Evf(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix='op-evf-')
        p = Path(cls.tmp.name)
        shim = (REPO/'tests/orbis/host/ipmi_shim.h').read_text()
        shim = shim.replace('struct sce_ipmi_owner *ipmi;', 'struct sce_ipmi_owner *ipmi;struct sce_evf_owner *evf;int ptype;')
        shim = shim.replace('int td_tid;', 'int td_tid;int td_priority;')
        shim = shim.replace('static _Thread_local struct thread *current;',
                            'static _Thread_local struct thread *current;static _Atomic int host_interrupt;')
        shim = shim.replace('return atomic_exchange(&current->interrupt,0);',
                            'return atomic_exchange(&host_interrupt,0);')
        shim = shim.replace('int sig=atomic_exchange(&current->interrupt,0);',
                            'int sig=atomic_exchange(&host_interrupt,0);')
        # Track the registry interlock separately: positive waits may sample
        # time under their object mutex, but never under the shared table lock.
        shim = shim.replace('struct mtx { pthread_mutex_t m; };',
                            'static _Thread_local int table_locks;\nstruct mtx { pthread_mutex_t m;const char *name; };')
        shim = shim.replace('(void)n;(void)p;(void)f;assert(!pthread_mutex_init',
                            'm->name=n;(void)p;(void)f;assert(!pthread_mutex_init')
        shim = shim.replace('locks++; }\nstatic void mtx_unlock',
                            'locks++;if(!strcmp(m->name,"sce_evf_table"))table_locks++; }\nstatic void mtx_unlock')
        shim = shim.replace('assert(locks>0);locks--;',
                            'assert(locks>0);if(!strcmp(m->name,"sce_evf_table"))table_locks--;locks--;')
        shim = shim.replace('sbinuptime(', 'host_sbinuptime(')
        shim += '''
static _Atomic unsigned clock_reads;
static sbintime_t sbinuptime(void) {assert(!table_locks);clock_reads++;return host_sbinuptime();}
void reset_clock_reads(void) {clock_reads=0;}
unsigned direct_clock_reads(void) {return clock_reads;}
void pending_signal(int error) {host_interrupt=error;}
'''
        shim += '\n#define nitems(a) (sizeof(a)/sizeof((a)[0]))\n#define thread_lock(td) ((void)(td))\n#define thread_unlock(td) ((void)(td))\n'
        shim += '''
static pthread_mutex_t trace_lock = PTHREAD_MUTEX_INITIALIZER;
static struct { char phase[8], name[32]; uint64_t words[11]; } traces[128];
static int trace_count;
static void host_evf_trace(const char *phase,const char *name,const uint64_t *words) {
 pthread_mutex_lock(&trace_lock);
 if(trace_count<128) {
  strcpy(traces[trace_count].phase,phase);strcpy(traces[trace_count].name,name);
  memcpy(traces[trace_count++].words,words,11*sizeof(uint64_t));
 }
 pthread_mutex_unlock(&trace_lock);
}
#define SDT_PROBE_DEFINE3(p,m,f,n,...)
#define SDT_PROBE3(p,m,f,n,phase,name,words) host_evf_trace(phase,name,words)
void trace_reset(void) {trace_count=0;}
int trace_size(void) {return trace_count;}
const char *trace_phase(int i) {return traces[i].phase;}
const char *trace_name(int i) {return traces[i].name;}
uint64_t trace_word(int i,int j) {return traces[i].words[j];}
'''
        args = '''
struct orbis_evf_create_args {const char *name;uint32_t attr;uint64_t bits;};
struct orbis_evf_delete_args {uint32_t id;};
struct orbis_evf_close_args {uint32_t id;};
struct orbis_evf_open_args {const char *name;};
struct orbis_evf_wait_args {uint32_t id;uint64_t bits;uint32_t mode;uint64_t *result;uint32_t *timeout;};
struct orbis_evf_trywait_args {uint32_t id;uint64_t bits;uint32_t mode;uint64_t *result;};
struct orbis_evf_set_args {uint32_t id;uint64_t bits;};
struct orbis_evf_clear_args {uint32_t id;uint64_t bits;};
struct orbis_evf_cancel_args {uint32_t id;uint64_t bits;int *count;};
'''
        src = (REPO/'kernel/sys/compat/sce/sce_evf.c').read_text()
        src = re.sub(r'^#include .*\n', '', src, flags=re.M)
        (p/'test.c').write_text(shim+args+src+(REPO/'tests/orbis/host/evf_api.h').read_text())
        subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-std=c11', '-shared',
                        '-DHOST_EVF_CLOCK',
                        '-fPIC', '-pthread', '-Wall', '-Wextra', '-Werror', '-Wno-unused-function',
                        str(p/'test.c'), '-o', str(p/'evf.so')], check=True)
        cls.lib = C.CDLL(str(p/'evf.so'))
        cls.lib.probe.argtypes = [C.c_int,C.c_int,U32,U64,U32,C.c_void_p,C.c_void_p]
        cls.lib.probe.restype = C.c_long
        cls.lib.fault_at.argtypes = [U64]
        cls.lib.gate_at.argtypes = [U64]
        cls.lib.next_id.argtypes = [C.c_int,U32]
        cls.lib.clock_at_us.argtypes = [C.c_int64]
        cls.lib.deadline_sbt.restype = C.c_int64
        cls.lib.hold_object.argtypes = [C.c_int, U32]
        cls.lib.trace_phase.restype = C.c_char_p
        cls.lib.trace_name.restype = C.c_char_p
        cls.lib.trace_word.restype = U64

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def setUp(self):
        self.lib.setup()
        self.lib.trace_reset()
        self.pool = concurrent.futures.ThreadPoolExecutor(max_workers=8)

    def tearDown(self):
        self.lib.release_object()
        self.lib.release_gate()
        for i in range(8):
            self.lib.detach(i)
        self.pool.shutdown(wait=True)
        self.assertEqual(self.lib.teardown(), 0, 'all allocations must return')

    def call(self, op, id=0, bits=0, mode=0, p=None, q=None, who=0):
        return self.lib.probe(who,op,id,bits,mode,p,q)

    def create(self, attr=0x21, bits=0, who=0, name=b'OpEvf'):
        r = self.call(538,bits=bits,mode=attr,p=C.c_char_p(name),who=who)
        self.assertGreater(r,0)
        return r

    def traces(self):
        keys = ('op', 'id', 'pattern', 'mode', 'timeout', 'before', 'after',
                'result', 'error', 'state_valid', 'result_valid')
        return [dict(zip(keys, (self.lib.trace_word(i, j) for j in range(11))),
                     phase=self.lib.trace_phase(i).decode(),
                     name=self.lib.trace_name(i).decode())
                for i in range(self.lib.trace_size())]

    def test_trace_locked_transitions_poll_timeout_and_copyout_error(self):
        id = self.create(bits=0x8000000000000000)
        self.assertEqual(self.call(544, id, 5), 0)
        self.assertEqual(self.call(545, id, 0xfffffffffffffffe), 0)
        self.assertEqual(self.wait(id, 4, 0x21, us=None)[:2], (0, 0x8000000000000004))
        self.assertEqual(self.wait(id, 1, poll=True)[:2], (-errno.EBUSY, 0x8000000000000000))
        self.assertEqual(self.wait(id, 1, us=0)[:2], (-errno.ETIMEDOUT, 0x8000000000000000))
        out = U64(123)
        self.lib.fault_at(C.addressof(out))
        self.assertEqual(self.call(543, id, 0x8000000000000000, 2, C.byref(out)), -errno.EFAULT)
        rows = self.traces()
        self.assertEqual([(r['phase'], r['op']) for r in rows],
                         [('change', 544), ('change', 545)] +
                         [(phase, op) for op in (542, 543, 542, 543)
                          for phase in ('enter', 'return')])
        self.assertEqual(len(rows), 10)
        self.assertTrue(all(r['name'] == 'OpEvf' and r['id'] == id and r['state_valid'] for r in rows))
        self.assertEqual([(r['before'], r['after']) for r in rows[:2]],
                         [(0x8000000000000000, 0x8000000000000005),
                          (0x8000000000000005, 0x8000000000000004)])
        returns = [r for r in rows if r['phase'] == 'return']
        self.assertEqual([(r['op'], r['mode'], r['timeout'], r['error'], r['result_valid'])
                          for r in returns], [(542, 0x21, 0, 0, 1), (543, 2, 0, errno.EBUSY, 1),
                                              (542, 2, 1, errno.ETIMEDOUT, 1),
                                              (543, 2, 0, errno.EFAULT, 0)])
        self.assertEqual((returns[0]['before'], returns[0]['after'], returns[0]['result']),
                         (0x8000000000000004, 0x8000000000000000, 0x8000000000000004))

    def test_trace_blocked_consuming_wait_survives_later_mutation_and_delete(self):
        id = self.create()
        out = U64(0)
        self.lib.gate_at(C.addressof(out))
        pending = self.pool.submit(self.call, 542, id, 8, 0x22, C.byref(out))
        self.blocked()
        self.assertEqual(self.call(544, id, 8), 0)
        end = time.monotonic() + 2
        while not self.lib.gate_waiting() and time.monotonic() < end:
            time.sleep(.001)
        self.assertTrue(self.lib.gate_waiting())
        self.assertEqual(self.call(544, id, 16), 0)
        self.assertEqual(self.call(539, id), 0)
        self.lib.release_gate()
        self.assertEqual(pending.result(2), 0)
        row = self.traces()[-1]
        self.assertEqual((row['name'], row['before'], row['after'], row['result'], row['error']),
                         ('OpEvf', 8, 0, 8, 0))

    def test_trace_unknown_handle_invalid_mode_and_unwritten_result(self):
        self.assertEqual(self.wait(999, us=None)[0], -errno.ESRCH)
        rows = self.traces()
        self.assertEqual([r['phase'] for r in rows], ['enter', 'return'])
        self.assertEqual((rows[-1]['id'], rows[-1]['name'], rows[-1]['state_valid'],
                          rows[-1]['result_valid'], rows[-1]['error']),
                         (999, '', 0, 0, errno.ESRCH))
        id = self.create(bits=1)
        self.assertEqual(self.call(542, id, 1, 0), -errno.EINVAL)
        self.assertEqual(self.traces()[-1]['error'], errno.EINVAL)
        self.assertEqual(self.call(543, id, 1, 2), 0)
        row = self.traces()[-1]
        self.assertEqual((row['result'], row['result_valid'], row['error']), (1, 0, 0))

    def blocked(self, n=1):
        end = time.monotonic()+2
        while time.monotonic()<end:
            if self.lib.waiters(0)==n:
                return
            time.sleep(.001)
        self.fail(f'expected {n} sleeping waiters')

    def wait(self, id, bits=1, mode=2, us=1000000, poll=False):
        out, timeout = U64(0xa5a5), U32(us or 0)
        r = self.call(543 if poll else 542,id,bits,mode,C.byref(out),
                      None if us is None else C.byref(timeout))
        return r,out.value,timeout.value

    def test_predicates_keep_mask_clear_modes_and_u64(self):
        id = self.create(bits=0x800000000000000d)
        self.assertEqual(self.wait(id,5,1,poll=True)[:2],(0,0x800000000000000d))
        self.assertEqual(self.wait(id,6,2,poll=True)[0],0)
        self.assertEqual(self.wait(id,6,1,poll=True)[:2],(-errno.EBUSY,0x800000000000000d))
        self.assertEqual(self.call(545,id,5),0)
        self.assertEqual(self.wait(id,5,0x21)[:2],(0,5))
        self.assertEqual(self.wait(id,poll=True)[0],-errno.EBUSY)
        self.call(544,id,13)
        self.assertEqual(self.wait(id,1,0x12)[:2],(0,13))
        self.assertEqual(self.wait(id,poll=True)[0],-errno.EBUSY)

    def test_timeout_success_spurious_and_remaining(self):
        id = self.create(bits=1)
        self.assertEqual(self.wait(id,us=0)[:2],(0,1))
        self.call(545,id,0)
        future = self.pool.submit(self.wait,id,1,2,40000)
        self.blocked()
        for _ in range(5):
            self.lib.spurious(0)
            time.sleep(.002)
        self.assertEqual(future.result(2),(-errno.ETIMEDOUT,0,0))
        future = self.pool.submit(self.wait,id)
        self.blocked();self.call(544,id,1)
        rc,out,left = future.result(2)
        self.assertEqual((rc,out),(0,1));self.assertTrue(0<left<1000000)

    def await_pins(self, count):
        end = time.monotonic() + 2
        while time.monotonic() < end:
            if self.lib.object_pins() == count:
                return
            time.sleep(.001)
        self.fail(f'expected {count} handle references')

    def test_zero_timeout_never_reads_timecounter(self):
        id = self.create(bits=1)
        self.lib.reset_clock_reads()
        self.assertEqual(self.wait(id, us=0), (0, 1, 0))
        self.assertEqual(self.wait(id, bits=2, us=0), (-errno.ETIMEDOUT, 1, 0))
        self.assertEqual(self.wait(id, bits=2, poll=True)[:2], (-errno.EBUSY, 1))
        self.assertEqual(self.lib.direct_clock_reads(), 0)
        self.wait(id, us=1000000)
        self.assertEqual(self.lib.direct_clock_reads(), 2)

    def test_stalled_object_does_not_hold_table_or_block_other_object(self):
        first = self.create()
        second = self.create(who=1)
        self.lib.hold_object(0, first)
        try:
            blocked = self.pool.submit(self.call, 544, first, 1)
            self.await_pins(3)  # table, held lock, setter past table lookup
            progress = self.pool.submit(self.call, 544, second, 2, who=1)
            self.assertEqual(progress.result(2), 0)
            self.assertFalse(blocked.done())
            # Publication/deletion also progress while first's lock is held.
            fresh = self.pool.submit(self.create, who=2).result(2)
            self.assertEqual(self.pool.submit(self.call, 539, fresh, who=2).result(2), 0)
        finally:
            self.lib.release_object()
        self.assertEqual(blocked.result(2), 0)

    def test_detach_waits_for_object_without_holding_table(self):
        first = self.create()
        second = self.create(who=1)
        self.lib.hold_object(0, first)
        try:
            detaching = self.pool.submit(self.lib.detach, 0)
            self.await_pins(3)
            self.assertEqual(self.pool.submit(self.call, 544, second, 2, who=1).result(2), 0)
            self.assertFalse(detaching.done())
        finally:
            self.lib.release_object()
        detaching.result(2)
        self.assertEqual(self.call(544, first, 1), -errno.ESRCH)

    def test_expired_deadline_after_lookup_wins_over_pending_signal(self):
        self.lib.clock_at_us(10000000)
        id = self.create()
        self.lib.hold_object(0, id)
        try:
            future = self.pool.submit(self.wait, id, 1, 2, 1000)
            self.await_pins(3)
            self.lib.clock_at_us(10002000)
            self.lib.pending_signal(errno.EINTR)
        finally:
            self.lib.release_object()
        try:
            self.assertEqual(future.result(2), (-errno.ETIMEDOUT, 0, 0))
        finally:
            self.lib.pending_signal(0)

    def test_lookup_pin_survives_delete_before_object_lock_acquisition(self):
        # A queued lookup already owns a handle reference but has not read any
        # object state. Delete must invalidate it without freeing either lock.
        for operation in (542, 544, 546, 539):
            with self.subTest(operation=operation):
                id = self.create()
                self.lib.hold_object(0, id)
                try:
                    future = self.pool.submit(self.call, operation, id, 1, 2)
                    self.await_pins(3)
                    self.lib.delete_held()
                finally:
                    self.lib.release_object()
                self.assertEqual(future.result(2), -errno.ESRCH)

    def test_last_opener_close_races_creator_delete_with_sleepers(self):
        for _ in range(40):
            creator = self.create(attr=0x121)
            opener = self.opened(who=1, name=b'OpEvf')
            # Use explicit owner for the shared-handle wait.
            pending = self.pool.submit(self.call, 542, opener, 1, 2, who=1)
            self.blocked()
            delete = self.pool.submit(self.call, 539, creator)
            close = self.pool.submit(self.call, 541, opener, who=1)
            self.assertEqual(delete.result(2), 0)
            self.assertEqual(close.result(2), 0)
            self.assertEqual(pending.result(2), -errno.EIDRM)

    def test_uint32_max_timeout_uses_full_precision_deadline(self):
        start, budget = 10000000, 0xffffffff
        self.lib.clock_at_us(start)
        id = self.create()
        future = self.pool.submit(self.wait,id,1,2,budget)
        self.blocked()
        # Independent rational arithmetic: ustosbt rounds up to a 32.32 tick.
        expected = (start*(1<<32)+999999)//1000000
        expected += (budget*(1<<32)+999999)//1000000
        self.assertEqual(self.lib.deadline_sbt(),expected)
        self.lib.interrupt_waiters(0,errno.EINTR)
        self.assertEqual(future.result(2),(-errno.EINTR,0xa5a5,budget))

    def test_large_remaining_budget_writeback_on_success_and_interrupt(self):
        start, budget, elapsed = 10000000, 0xffffffff, 123456789
        # start is an exact SBT second. Account for rounding elapsed time up
        # by a tick and remaining time down to a whole microsecond.
        remaining_ticks = ((budget<<32)+999999)//1000000 - ((elapsed<<32)+999999)//1000000
        remaining = remaining_ticks*1000000//(1<<32)
        self.lib.clock_at_us(start)
        id = self.create(bits=1)
        self.assertEqual(self.wait(id,us=budget),(0,1,budget))
        self.call(545,id,0)
        for error in (0,errno.EINTR,999):
            with self.subTest(error=error):
                self.lib.clock_at_us(start)
                future = self.pool.submit(self.wait,id,1,2,budget)
                self.blocked()
                self.lib.clock_at_us(start+elapsed)
                if error:
                    self.lib.interrupt_waiters(0,error)
                else:
                    self.call(544,id,1)
                self.assertEqual(future.result(2),
                                 (-errno.EINTR if error else 0,
                                  0xa5a5 if error else 1,remaining))
                self.call(545,id,0)

    def test_fifo_priority_and_clear_compete(self):
        # 0x100 must not change queue order (NpManager 0x121, Compositor 0x122).
        for attr, expected in ((0x21,0),(0x22,1),(0x121,0),(0x122,1)):
            id = self.create(attr)
            a = self.pool.submit(self.wait,id,1,0x22|(150<<16))
            self.blocked()
            b = self.pool.submit(self.wait,id,1,0x22|(50<<16))
            self.blocked(2);self.call(544,id,1)
            winner,loser = (a,b) if expected==0 else (b,a)
            self.assertEqual(winner.result(2)[0],0)
            self.blocked();self.assertFalse(loser.done())
            n = C.c_int(-1)
            self.assertEqual(self.call(546,id,0,p=C.byref(n)),0)
            self.assertEqual(n.value,1)
            self.assertEqual(loser.result(2)[0],-errno.ECANCELED)
            self.call(539,id)

    def test_cancel_broadcast_delete_close_and_detach(self):
        for action,err in ((546,errno.ECANCELED),(539,errno.EIDRM),
                           ('detach',errno.EIDRM)):
            id = self.create()
            futures = [self.pool.submit(self.wait,id,1,2,None) for _ in range(2)]
            self.blocked(2)
            if action=='detach':
                self.lib.detach(0)
            else:
                n = C.c_int(-1)
                self.assertEqual(self.call(action,id,8,p=C.byref(n)),0)
                if action==546:
                    self.assertEqual(n.value,2)
            for f in futures:
                self.assertEqual(f.result(2)[0],-err)
            if action==546:
                self.assertEqual(self.wait(id,8,poll=True)[:2],(0,8))
                self.call(539,id)
            else:
                self.assertEqual(self.call(544,id,1),-errno.ESRCH)

    def test_eintr_and_restart_preserve_budget_without_consuming(self):
        id = self.create()
        for sigerr in (errno.EINTR,999):
            f = self.pool.submit(self.wait,id)
            self.blocked();self.lib.interrupt_waiters(0,sigerr)
            rc,out,left = f.result(2)
            self.assertEqual((rc,out),(-errno.EINTR,0xa5a5))
            self.assertTrue(0<left<1000000)
        self.call(544,id,1)
        self.assertEqual(self.wait(id,us=left)[0],0)

    def test_private_named_open_owner_jail_tree_and_native(self):
        self.lib.jail(0,0);self.lib.jail(1,1);self.lib.jail(2,2)
        id = self.create(name=b'OpEvf')
        self.create(who=1);self.create(who=2)
        self.assertTrue(self.lib.same_domain(0,1));self.assertFalse(self.lib.same_domain(0,2))
        for who in (0,1,2):
            self.assertEqual(self.call(540,p=C.c_char_p(b'OpEvf'),who=who),-errno.ESRCH)
        self.assertEqual(self.call(544,id,1,who=1),-errno.ESRCH)
        self.assertEqual(self.lib.attach_to(0,1),0)
        self.assertEqual(self.lib.attach_to(0,2),errno.EBUSY)
        self.lib.native(3)
        for op in range(538,547):
            self.assertEqual(self.call(op,id,who=3),-errno.ENOSYS)

    def test_faults_validation_capacity_stale_and_id_exhaustion(self):
        self.assertEqual(self.call(538,p=1),-errno.EFAULT)
        self.assertEqual(self.call(538,p=C.c_char_p(b'x'*256)),-errno.ENAMETOOLONG)
        # Only bits read in 11.00 Sony callers are accepted (m3-evf.md).
        for attr in (3,0x30,0x40,0x80,0x103,0x130,0x200,0x400,0x1000,0x80000000):
            self.assertEqual(self.call(538,mode=attr,p=C.c_char_p(b'OpEvf')),-errno.EINVAL)
        id = self.create()
        for mode in (0,3,0x31,4):
            self.assertEqual(self.wait(id,mode=mode)[0],-errno.EINVAL)
        self.assertEqual(self.wait(id,bits=0)[0],-errno.EINVAL)
        self.assertEqual(self.call(542,id,1,2,p=1,q=1),-errno.EFAULT)
        self.call(544,id,1)
        self.assertEqual(self.call(543,id,1,2,p=1),-errno.EFAULT)
        self.assertEqual(self.call(546,id,p=1),-errno.EFAULT)
        ids = [id]+[self.create() for _ in range(1023)]
        self.assertEqual(self.call(538,p=C.c_char_p(b'OpEvf')),-errno.ENOSPC)
        self.call(539,id)
        fresh = self.create()
        self.assertNotIn(fresh,ids)
        self.assertEqual(self.call(539,id),-errno.ESRCH)
        self.lib.next_id(0,0x80000000)
        self.call(539,fresh)
        self.assertEqual(self.call(538,p=C.c_char_p(b'OpEvf')),-errno.ENOSPC)

    def test_committed_snapshot_survives_delete_detach_and_copy_fault(self):
        id = self.create()
        out, us = U64(0xa5a5), U32(1000000)
        self.lib.gate_at(C.addressof(out))
        f = self.pool.submit(self.call,542,id,1,0x22,C.byref(out),C.byref(us))
        self.blocked();self.call(544,id,1)
        end = time.monotonic()+2
        while not self.lib.gate_waiting() and time.monotonic()<end:
            time.sleep(.001)
        self.assertTrue(self.lib.gate_waiting())
        self.assertEqual(self.call(539,id),0)
        self.lib.detach(0)
        self.lib.release_gate()
        self.assertEqual(f.result(2),0)
        self.assertEqual(out.value,1)
        id = self.create(bits=1)
        self.lib.fault_at(C.addressof(out))
        self.assertEqual(self.call(543,id,1,0x22,C.byref(out)),-errno.EFAULT)
        self.lib.fault_at(0)
        self.assertEqual(self.wait(id,poll=True)[0],-errno.EBUSY)

    def test_jail_osd_release_with_active_owner_and_waiter(self):
        self.lib.jail(0,0)
        id = self.create()
        f = self.pool.submit(self.wait,id,1,2,None)
        self.blocked()
        self.lib.remove_jail(0)
        self.lib.detach(0)
        self.assertEqual(f.result(2)[0],-errno.EIDRM)

    def test_single_waiter_policy(self):
        id = self.create(0x11)
        f = self.pool.submit(self.wait,id)
        self.blocked()
        self.assertEqual(self.wait(id)[0],-errno.EPERM)
        self.call(544,id,1)
        self.assertEqual(f.result(2)[0],0)

    def test_sony_attr_combinations_and_shared_bit(self):
        # Every attr value read at 11.00 sceKernelCreateEventFlag call sites.
        for attr in (0,1,0x10,0x11,0x12,0x20,0x21,0x22,
                     0x100,0x101,0x110,0x111,0x112,0x120,0x121,0x122):
            id = self.create(attr)
            self.call(544,id,4)
            self.assertEqual(self.wait(id,4,1,poll=True)[:2],(0,4))
            self.assertEqual(self.call(539,id),0)
        # 0x100 keeps the waiter selector: 0x110 single, 0x120 multiple.
        id = self.create(0x110)
        future = self.pool.submit(self.wait,id)
        self.blocked()
        self.assertEqual(self.wait(id,mode=2,us=0)[0],-errno.EPERM)
        self.call(544,id,1);self.assertEqual(future.result(2)[0],0)
        self.call(539,id)
        id = self.create(0x120)
        a = self.pool.submit(self.wait,id)
        b = self.pool.submit(self.wait,id)
        self.blocked(2);self.call(544,id,1)
        self.assertEqual((a.result(2)[0],b.result(2)[0]),(0,0))


    def opened(self, name=b'OpEvfNamed', who=0):
        return self.call(540,p=C.c_char_p(name),who=who)

    def test_measured_publication_attributes(self):
        for attr in (0,1,2,0x10,0x20,0x21,0x100,0x120,0x121):
            id = self.create(attr,name=b'OpEvfNamed')
            h = self.opened(who=1)
            if attr & 0x100:
                self.assertGreater(h,0)
                self.assertNotEqual(h,id)
                self.assertEqual(self.call(541,h,who=1),0)
            else:
                self.assertEqual(h,-errno.ESRCH)
            self.assertEqual(self.call(539,id),0)

    def test_measured_distinct_handles_sharing_permissions_and_duplicate(self):
        id = self.create(0x120,bits=5,name=b'OpEvfNamed')
        a, b = self.opened(who=1), self.opened(who=1)
        self.assertEqual(len({id,a,b}),3)
        self.assertGreater(min(a,b),0)
        self.assertEqual(self.call(538,mode=0x120,p=C.c_char_p(b'OpEvfNamed'),who=1),-errno.EPERM)
        self.assertEqual(self.call(541,id),-errno.EPERM)
        self.assertEqual(self.call(539,a,who=1),-errno.EPERM)
        self.assertEqual(self.call(544,a,8,who=1),0)
        self.assertEqual(self.wait(id,1,poll=True)[:2],(0,13))
        self.assertEqual(self.call(541,a,who=1),0)
        self.assertEqual(self.call(544,a,1,who=1),-errno.ESRCH)
        out=U64(0)
        self.assertEqual(self.call(543,b,1,2,C.byref(out),who=1),0)
        self.assertEqual(out.value,13)
        self.assertEqual(self.call(539,id),0)
        self.assertEqual(self.opened(who=2),-errno.ESRCH)
        self.assertEqual(self.call(544,b,1,who=1),-errno.ESRCH)
        self.assertEqual(self.call(541,b,who=1),0)  # ASSUMED stale-close rule

    def test_measured_names_no_truncation_and_zero_poll(self):
        for n in (1,30,31):
            name=b'x'*n
            id=self.create(0x120,name=name)
            h=self.opened(name,who=1)
            self.assertGreater(h,0)
            self.assertEqual(self.call(543,h,0,2,who=1),-errno.EINVAL)
            self.call(541,h,who=1);self.call(539,id)
        for n in (32,33,64,256):
            name=C.c_char_p(b'x'*n)
            self.assertEqual(self.call(538,mode=0x120,p=name),-errno.ENAMETOOLONG)
            self.assertEqual(self.call(540,p=name),-errno.ENAMETOOLONG)
        self.assertEqual(self.opened(b''),-errno.ESRCH)
        for op in (538,540):
            self.assertEqual(self.call(op,p=1),-errno.EFAULT)

    def test_boot_flag_fresh_domain_zero_bits_protected_and_persistent(self):
        for who, jail in ((0,0),(1,1),(2,2)):
            self.lib.jail(who,jail)
        a=self.opened(b'SceBootStatusFlags')
        b=self.opened(b'SceBootStatusFlags',who=1)
        c=self.opened(b'SceBootStatusFlags',who=2)
        self.assertGreater(min(a,b,c),0)
        for who,h in ((0,a),(1,b),(2,c)):
            out=U64(0xa5a5)
            self.assertEqual(self.call(543,h,0xffffffffffffffff,2,C.byref(out),who=who),-errno.EBUSY)
            self.assertEqual(out.value,0)
            self.assertEqual(self.call(539,h,who=who),-errno.EPERM)
        self.assertEqual(self.call(544,a,8),0)
        out=U64(0)
        self.assertEqual(self.call(543,b,8,2,C.byref(out),who=1),0)
        self.assertEqual(out.value,8)
        self.assertEqual(self.call(543,c,8,2,who=2),-errno.EBUSY)
        self.lib.detach(0);self.lib.detach(1)
        h=self.opened(b'SceBootStatusFlags')
        self.assertEqual(self.wait(h,8,poll=True)[:2],(0,8))
        self.assertEqual(self.call(538,mode=0x120,p=C.c_char_p(b'SceBootStatusFlags')),-errno.EPERM)

    def test_original_launcher_creates_boot_flag_once_with_real_creator_lifetime(self):
        name=b'SceBootStatusFlags'
        self.lib.system_profile(0,2)
        h=self.create(0x121,name=name)
        other=self.opened(name,who=1)
        self.assertEqual(self.call(538,mode=0x121,p=C.c_char_p(name)),-errno.EPERM)
        self.assertEqual(self.call(544,h,0x40),0)
        out=U64(0)
        self.assertEqual(self.call(543,other,0x40,1,C.byref(out),who=1),0)
        self.assertEqual(out.value,0x40)
        self.lib.detach(0)
        self.assertEqual(self.opened(name,who=2),-errno.ESRCH)
        self.assertEqual(self.call(544,other,1,who=1),-errno.ESRCH)
        self.assertEqual(self.call(541,other,who=1),0)

    def test_boot_fallback_replacement_refuses_titles_wrong_type_bits_or_openers(self):
        name=b'SceBootStatusFlags'
        self.lib.title_profile(0,2)
        self.assertEqual(self.call(538,mode=0x121,p=C.c_char_p(name)),-errno.EPERM)
        self.lib.system_profile(0,1)
        self.assertEqual(self.call(538,mode=0x121,p=C.c_char_p(name)),-errno.EPERM)
        self.lib.system_profile(0,2)
        self.assertEqual(self.call(538,bits=1,mode=0x121,p=C.c_char_p(name)),-errno.EPERM)
        h=self.opened(name,who=1)
        self.assertEqual(self.call(538,mode=0x121,p=C.c_char_p(name)),-errno.EPERM)
        self.assertEqual(self.call(541,h,who=1),0)
        self.assertEqual(self.call(538,mode=0x121,p=C.c_char_p(name)),-errno.EPERM)

    def test_two_system_creators_publish_exactly_one_real_boot_flag(self):
        name=b'SceBootStatusFlags'
        for who in (0,1):
            self.lib.system_profile(who,2)
        def create(who):
            return self.call(538,mode=0x121,p=C.c_char_p(name),who=who)
        results=list(self.pool.map(create,(0,1)))
        self.assertEqual(sum(x>0 for x in results),1)
        self.assertIn(-errno.EPERM,results)

    def test_assumed_creator_exit_invalidates_live_openers_and_unpublishes(self):
        self.create(0x120,name=b'OpEvfNamed')
        a=self.opened(who=1)
        self.lib.detach(0)
        self.assertEqual(self.opened(who=2),-errno.ESRCH)
        self.assertEqual(self.call(544,a,1,who=1),-errno.ESRCH)
        fresh=self.create(0x120,name=b'OpEvfNamed',who=2)
        self.assertNotEqual(a,fresh)
        self.assertEqual(self.call(541,a,who=1),0)

    def test_opener_exit_preserves_creator_and_other_openers(self):
        id=self.create(0x120,name=b'OpEvfNamed')
        self.opened(who=1)
        b=self.opened(who=2)
        self.lib.detach(1)
        self.assertEqual(self.call(544,b,1,who=2),0)
        self.assertEqual(self.wait(id,poll=True)[:2],(0,1))

    def test_handle_limits_and_id_exhaustion_include_openers(self):
        self.create(0x120,name=b'OpEvfNamed')
        ids=[self.opened(who=1) for _ in range(1024)]
        self.assertGreater(min(ids),0)
        self.assertEqual(len(set(ids)),1024)
        self.assertEqual(self.opened(who=1),-errno.ENOSPC)
        self.call(541,ids[0],who=1)
        self.assertNotIn(self.opened(who=1),ids)
        self.lib.next_id(0,0x80000000)
        self.assertEqual(self.opened(who=2),-errno.ENOSPC)

    def test_concurrent_duplicate_publication_has_one_winner(self):
        def create(who):
            return self.call(538,mode=0x120,p=C.c_char_p(b'OpRace'),who=who)
        results=list(self.pool.map(create,range(8)))
        self.assertEqual(sum(r>0 for r in results),1)
        self.assertEqual(results.count(-errno.EPERM),7)

    def test_shared_name_jail_tree_and_owner_isolation(self):
        self.lib.jail(0,0);self.lib.jail(1,1);self.lib.jail(2,2)
        id=self.create(0x120,name=b'OpEvfNamed')
        h=self.opened(who=1)
        self.assertGreater(h,0)
        self.assertEqual(self.opened(who=2),-errno.ESRCH)
        self.assertEqual(self.call(544,h,1),-errno.ESRCH)
        self.assertEqual(self.call(544,id,1,who=1),-errno.ESRCH)
        self.create(0x120,name=b'OpEvfNamed',who=2)

    def test_closing_opener_aborts_only_its_wait_and_preserves_object(self):
        id=self.create(0x120,name=b'OpEvfNamed')
        h=self.opened()
        a=self.pool.submit(self.wait,h,1,2,None)
        self.blocked()
        b=self.pool.submit(self.wait,id,1,2,None)
        self.blocked(2)
        self.assertEqual(self.call(541,h),0)
        self.assertEqual(a.result(2)[0],-errno.EIDRM)
        self.blocked()
        self.assertEqual(self.call(544,id,1),0)
        self.assertEqual(b.result(2)[0],0)

    def test_domain_quota_counts_objects_handles_and_boot_object(self):
        ids=[]
        for who in range(4):
            for _ in range(1024 if who<3 else 1023):
                ids.append((who,self.create(who=who)))
        # 4095 objects + 4095 handles + one boot object = 8191 credits.
        boot=self.opened(b'SceBootStatusFlags',who=4)
        self.assertGreater(boot,0)
        self.assertEqual(self.opened(b'SceBootStatusFlags',who=5),-errno.ENOSPC)
        self.assertEqual(self.call(538,p=C.c_char_p(b'OverQuota'),who=5),-errno.ENOSPC)
        self.assertEqual(self.call(539,ids[0][1],who=ids[0][0]),0)
        self.assertGreater(self.create(who=5),0)

    def test_boot_object_with_waiter_survives_jail_osd_release(self):
        self.lib.jail(0,0)
        h=self.opened(b'SceBootStatusFlags')
        f=self.pool.submit(self.wait,h,8,2,None)
        self.blocked()
        self.lib.remove_jail(0)
        self.assertEqual(self.call(544,h,8),0)
        self.assertEqual(f.result(2)[:2],(0,8))
        self.assertEqual(self.call(541,h),0)
        self.lib.detach(0)  # final domain drop also frees its boot object

    def test_creator_exit_wakes_opener_waiter_with_assumed_eidrm(self):
        self.create(0x120,name=b'OpEvfNamed',who=1)
        h=self.opened()
        f=self.pool.submit(self.wait,h,1,2,None)
        self.blocked()
        self.lib.detach(1)
        self.assertEqual(f.result(2)[0],-errno.EIDRM)
        self.assertEqual(self.call(541,h),0)

    def test_measured_private_names_never_collide_with_private_or_shared(self):
        for attrs in ((0x21,0x21),(0x21,0x121),(0x121,0x21)):
            with self.subTest(attrs=attrs):
                a=self.create(attrs[0],bits=1)
                b=self.create(attrs[1],bits=2)
                self.assertNotEqual(a,b)
                self.assertEqual(self.wait(a,1,poll=True)[:2],(0,1))
                self.assertEqual(self.wait(b,2,poll=True)[:2],(0,2))
                h=self.opened(b'OpEvf',who=1)
                if 0x121 in attrs:
                    self.assertGreater(h,0)
                    out=U64(0)
                    shared_bits=1 if attrs[0]&0x100 else 2
                    self.assertEqual(self.call(543,h,shared_bits,2,C.byref(out),who=1),0)
                    self.assertEqual(out.value,shared_bits)
                    self.call(541,h,who=1)
                    self.assertEqual(self.call(538,mode=0x121,p=C.c_char_p(b'OpEvf')),-errno.EPERM)
                else:
                    self.assertEqual(h,-errno.ESRCH)
                self.assertEqual(self.call(541,a),-errno.EPERM)
                self.assertEqual(self.call(541,b),-errno.EPERM)
                self.call(539,a);self.call(539,b)

    def test_measured_private_empty_name_creates_and_requires_delete(self):
        a=self.create(name=b'')
        b=self.create(name=b'')
        self.assertNotEqual(a,b)
        self.assertEqual(self.opened(b''),-errno.ESRCH)
        self.assertEqual(self.call(541,a),-errno.EPERM)
        self.assertEqual(self.call(539,a),0)
        self.assertEqual(self.call(539,b),0)

    def test_measured_failed_poll_and_wait_write_current_bits_without_consuming(self):
        id=self.create(bits=0x15)
        for mode in (1,2,0x11,0x22):
            with self.subTest(mode=mode):
                self.assertEqual(self.wait(id,0x100,mode,poll=True)[:2],(-errno.EBUSY,0x15))
                self.assertEqual(self.wait(id,0x100,mode,us=0),(-errno.ETIMEDOUT,0x15,0))
                self.assertEqual(self.wait(id,0x100,mode,us=1000),(-errno.ETIMEDOUT,0x15,0))
                self.assertEqual(self.wait(id,1,poll=True)[:2],(0,0x15))
        for poll in (False,True):
            self.assertEqual(self.wait(id,0,2,poll=poll)[:2],(-errno.EINVAL,0xa5a5))
        self.assertEqual(self.call(543,id,0x100,2),-errno.EBUSY)  # NULL result
        for op in (542,543):
            us=U32(0)
            self.assertEqual(self.call(op,id,0x100,2,p=1,q=C.byref(us) if op==542 else None),-errno.EFAULT)
        # A queued timeout must observe changes since enqueue, without a match.
        future=self.pool.submit(self.wait,id,0x100,2,40000)
        self.blocked();self.call(544,id,0x40)
        self.assertEqual(future.result(2),(-errno.ETIMEDOUT,0x55,0))

    def test_failed_poll_snapshot_survives_delete_before_copyout(self):
        id=self.create(bits=0x15)
        out=U64(0xa5a5)
        self.lib.gate_at(C.addressof(out))
        future=self.pool.submit(self.call,543,id,0x100,2,C.byref(out))
        end=time.monotonic()+2
        while not self.lib.gate_waiting() and time.monotonic()<end:
            time.sleep(.001)
        self.assertTrue(self.lib.gate_waiting())
        self.call(544,id,0x40);self.call(539,id)
        self.lib.release_gate()
        self.assertEqual(future.result(2),-errno.EBUSY)
        self.assertEqual(out.value,0x15)
