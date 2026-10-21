"""Execute production EVF syscalls with checked FreeBSD KPI doubles.
These tests verify our provisional policy, not uncollected PS4 measurements.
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
        shim = shim.replace('struct sce_ipmi_owner *ipmi;', 'struct sce_ipmi_owner *ipmi;struct sce_evf_owner *evf;')
        shim = shim.replace('int td_tid;', 'int td_tid;int td_priority;')
        shim = shim.replace('static _Thread_local struct thread *current;',
                            'static _Thread_local struct thread *current;static _Atomic int host_interrupt;')
        shim = shim.replace('return atomic_exchange(&current->interrupt,0);',
                            'return atomic_exchange(&host_interrupt,0);')
        shim = shim.replace('int sig=atomic_exchange(&current->interrupt,0);',
                            'int sig=atomic_exchange(&host_interrupt,0);')
        shim += '\n#define thread_lock(td) ((void)(td))\n#define thread_unlock(td) ((void)(td))\n'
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

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def setUp(self):
        self.lib.setup()
        self.pool = concurrent.futures.ThreadPoolExecutor(max_workers=8)

    def tearDown(self):
        self.lib.release_gate()
        for i in range(8):
            self.lib.detach(i)
        self.pool.shutdown(wait=True)
        self.assertEqual(self.lib.teardown(), 0, 'all allocations must return')

    def call(self, op, id=0, bits=0, mode=0, p=None, q=None, who=0):
        return self.lib.probe(who,op,id,bits,mode,p,q)

    def create(self, attr=0x21, bits=0, who=0):
        r = self.call(538,bits=bits,mode=attr,p=C.c_char_p(b'OpEvf'),who=who)
        self.assertGreater(r,0)
        return r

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
        self.assertEqual(self.wait(id,6,1,poll=True)[:2],(-errno.EBUSY,0xa5a5))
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
        self.assertEqual(future.result(2),(-errno.ETIMEDOUT,0xa5a5,0))
        future = self.pool.submit(self.wait,id)
        self.blocked();self.call(544,id,1)
        rc,out,left = future.result(2)
        self.assertEqual((rc,out),(0,1));self.assertTrue(0<left<1000000)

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
                           (541,errno.EIDRM),('detach',errno.EIDRM)):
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
        id = self.create()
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
        for attr in (3,0x30,0x40,0x80,0x103,0x130,0x200,0x1000,0x80000000):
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
        id = self.create(0x120)
        a = self.pool.submit(self.wait,id)
        b = self.pool.submit(self.wait,id)
        self.blocked(2);self.call(544,id,1)
        self.assertEqual((a.result(2)[0],b.result(2)[0]),(0,0))
        # Publication is not implemented: no open oracle for 0x100 is asserted
        # beyond the current ESRCH placeholder, which the console must settle.
        self.assertEqual(self.call(540,p=C.c_char_p(b'OpEvf')),-errno.ESRCH)
