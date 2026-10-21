"""Execute production semaphore syscalls with checked FreeBSD KPI doubles.
These tests verify our provisional policy (t2-sema.md), not uncollected PS4 measurements.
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
U32 = C.c_uint32
NAME = C.c_char_p(b'OpSema')
SHARED = C.c_char_p(b'OpSemaShared')


class Sema(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix='op-sema-')
        p = Path(cls.tmp.name)
        shim = (REPO/'tests/orbis/host/ipmi_shim.h').read_text()
        shim = shim.replace('struct sce_ipmi_owner *ipmi;', 'struct sce_ipmi_owner *ipmi;struct sce_sema_owner *sema;')
        shim = shim.replace('int td_tid;', 'int td_tid;int td_priority;')
        shim = shim.replace('static _Thread_local struct thread *current;',
                            'static _Thread_local struct thread *current;static _Atomic int host_interrupt;')
        shim = shim.replace('return atomic_exchange(&current->interrupt,0);',
                            'return atomic_exchange(&host_interrupt,0);')
        shim = shim.replace('int sig=atomic_exchange(&current->interrupt,0);',
                            'int sig=atomic_exchange(&host_interrupt,0);')
        shim += '\n#define thread_lock(td) ((void)(td))\n#define thread_unlock(td) ((void)(td))\n'
        args = (REPO/'kernel/sys/compat/orbis/orbis_proto.h').read_text()
        # The generated argument structs, without the register padding macros.
        structs = re.findall(r'struct orbis_osem_\w+_args \{.*?\n\};', args, re.S)
        assert len(structs) == 8, structs
        args = '\n'.join(re.sub(r'char \w+_[lr]_\[PAD[LR]_\([^)]*\)\];', '', s) for s in structs) + '\n'
        src = (REPO/'kernel/sys/compat/sce/sce_sema.c').read_text()
        src = re.sub(r'^#include .*\n', '', src, flags=re.M)
        (p/'test.c').write_text(shim+args+src+(REPO/'tests/orbis/host/sema_api.h').read_text())
        subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-std=c11', '-shared',
                        '-DHOST_EVF_CLOCK',
                        '-fPIC', '-pthread', '-Wall', '-Wextra', '-Werror', '-Wno-unused-function',
                        str(p/'test.c'), '-o', str(p/'sema.so')], check=True)
        cls.lib = C.CDLL(str(p/'sema.so'))
        cls.lib.probe.argtypes = [C.c_int,C.c_int,U32,C.c_int,C.c_int,C.c_void_p,C.c_int]
        cls.lib.probe.restype = C.c_long
        cls.lib.fault_at.argtypes = [C.c_uint64]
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
        for i in range(8):
            self.lib.detach(i)
        self.pool.shutdown(wait=True)
        self.assertEqual(self.lib.teardown(), 0, 'all allocations must return')

    def call(self, op, id=0, a=0, b=0, p=None, who=0, prio=100):
        return self.lib.probe(who,op,id,a,b,p,prio)

    def create(self, attr=1, init=0, mx=3, name=NAME, who=0):
        r = self.call(549,attr,init,mx,name,who)
        self.assertGreater(r,0)
        return r

    def open(self, name=SHARED, who=0):
        return self.call(551,p=name,who=who)

    def post(self, id, n=1, who=0):
        return self.call(555,id,n,who=who)

    def poll(self, id, need=1, who=0):
        return self.call(554,id,need,who=who)

    def cancel(self, id, count, who=0):
        n = C.c_int(-7)
        r = self.call(556,id,count,p=C.byref(n),who=who)
        return r, n.value

    def wait(self, id, need=1, us=1000000, who=0, prio=100):
        t = U32(us or 0)
        r = self.call(553,id,need,p=None if us is None else C.byref(t),who=who,prio=prio)
        return r, t.value

    def blocked(self, n=1, who=0):
        end = time.monotonic()+2
        while time.monotonic()<end:
            if self.lib.waiters(who)==n:
                return
            time.sleep(.001)
        self.fail(f'expected {n} sleeping waiters')

    def test_create_validation_and_caller_attrs(self):
        # Every constant attr read at 11.00 sceKernelCreateSema call sites.
        for attr in (0,1,2,0x100,0x101,0x102):
            self.assertEqual(self.call(550,self.create(attr,0,0x7fffffff)),0)
        for attr in (3,4,0x10,0x20,0x80,0x103,0x200,0x1000,0x80000000):
            self.assertEqual(self.call(549,attr,0,1,NAME),-errno.EINVAL)
        for init,mx in ((-1,1),(2,1),(0,0),(0,-1)):
            self.assertEqual(self.call(549,1,init,mx,NAME),-errno.EINVAL)
        self.assertEqual(self.call(549,1,0,1,None),-errno.EINVAL)
        self.assertEqual(self.call(549,1,0,1,1),-errno.EFAULT)
        self.assertEqual(self.call(549,1,0,1,C.c_char_p(b'x'*256)),-errno.ENAMETOOLONG)
        self.assertEqual(self.lib.credits(0),0)

    def test_counts_max_and_argument_errors(self):
        id = self.create(init=2,mx=3)
        self.assertEqual(self.poll(id,2),0)
        self.assertEqual(self.poll(id),-errno.EBUSY)
        self.assertEqual(self.post(id,3),0)
        self.assertEqual(self.post(id,1),-errno.EINVAL)
        self.assertEqual(self.post(id,0),0)
        self.assertEqual(self.post(id,-1),-errno.EINVAL)
        self.assertEqual(self.poll(id,4),-errno.EINVAL)
        self.assertEqual(self.poll(id,0),-errno.EINVAL)
        self.assertEqual(self.wait(id,-1)[0],-errno.EINVAL)
        self.assertEqual(self.poll(id,3),0)
        big = self.create(init=0x7fffffff,mx=0x7fffffff)
        self.assertEqual(self.post(big,1),-errno.EINVAL)
        self.assertEqual(self.poll(big,0x7fffffff),0)

    def test_http2_module_start_sequence(self):
        h = self.create(1,0,1,C.c_char_p(b'SceHttp2PrxUnloadable'))
        self.assertEqual(self.post(h),0)
        self.assertEqual(self.wait(h,1,None)[0],0)
        self.assertEqual(self.call(550,h),0)
        self.assertEqual(self.post(h),-errno.ESRCH)
        self.assertEqual(self.lib.credits(0),0)

    def test_timeout_remaining_spurious_and_success(self):
        id = self.create()
        self.assertEqual(self.wait(id,us=0),(-errno.ETIMEDOUT,0))
        self.post(id)
        self.assertEqual(self.wait(id,us=0),(0,0))
        f = self.pool.submit(self.wait,id,1,40000)
        self.blocked()
        for _ in range(5):
            self.lib.spurious(0)
            time.sleep(.002)
        self.assertEqual(f.result(2),(-errno.ETIMEDOUT,0))
        f = self.pool.submit(self.wait,id)
        self.blocked();self.assertEqual(self.post(id),0)
        rc,left = f.result(2)
        self.assertEqual(rc,0);self.assertTrue(0<left<1000000)
        self.assertEqual(self.poll(id),-errno.EBUSY)

    def test_eintr_and_restart_keep_budget_without_consuming(self):
        id = self.create()
        start, budget, elapsed = 10000000, 0xffffffff, 123456789
        remaining_ticks = ((budget<<32)+999999)//1000000 - ((elapsed<<32)+999999)//1000000
        remaining = remaining_ticks*1000000//(1<<32)
        for sigerr in (errno.EINTR,999):
            self.lib.clock_at_us(start)
            f = self.pool.submit(self.wait,id,1,budget)
            self.blocked()
            # ustosbt rounds up to a 32.32 tick; independent rational arithmetic.
            self.assertEqual(self.lib.deadline_sbt(),(start*(1<<32)+999999)//1000000
                             + (budget*(1<<32)+999999)//1000000)
            self.lib.clock_at_us(start+elapsed)
            self.lib.interrupt_waiters(0,sigerr)
            self.assertEqual(f.result(2),(-errno.EINTR,remaining))
        self.post(id)
        self.assertEqual(self.poll(id),0)

    def test_fifo_priority_and_no_barging(self):
        # 0x100 must not change queue order.
        for attr, expected in ((0,0),(1,0),(2,1),(0x101,0),(0x102,1)):
            id = self.create(attr)
            a = self.pool.submit(self.wait,id,1,None,0,150)
            self.blocked()
            b = self.pool.submit(self.wait,id,1,None,0,50)
            self.blocked(2)
            self.assertEqual(self.poll(id),-errno.EBUSY)
            self.post(id)
            winner,loser = (a,b) if expected==0 else (b,a)
            self.assertEqual(winner.result(2)[0],0)
            self.blocked();self.assertFalse(loser.done())
            self.assertEqual(self.cancel(id,0),(0,1))
            self.assertEqual(loser.result(2)[0],-errno.ECANCELED)
            self.call(550,id)

    def test_priority_insert_ahead_of_blocked_head_is_granted(self):
        id = self.create(2,0,3)
        a = self.pool.submit(self.wait,id,3,None,0,150)
        self.blocked()
        self.assertEqual(self.post(id,2),0)
        self.assertEqual(self.wait(id,1,300000,prio=50)[0],0)
        self.assertFalse(a.done())
        self.assertEqual(self.post(id,2),0)
        self.assertEqual(a.result(2)[0],0)

    def test_head_of_line_and_departing_head(self):
        id = self.create(1,0,3)
        a = self.pool.submit(self.wait,id,2,None)
        self.blocked()
        b = self.pool.submit(self.wait,id,1,None)
        self.blocked(2)
        self.post(id)
        time.sleep(.02)
        self.assertFalse(a.done() or b.done())
        self.assertEqual(self.poll(id),-errno.EBUSY, 'no barging past queued waiters')
        self.post(id)
        self.assertEqual(a.result(2)[0],0)
        self.blocked()
        self.post(id)
        self.assertEqual(b.result(2)[0],0)
        # A timed-out head lets the next waiter take the available count.
        a = self.pool.submit(self.wait,id,3,30000)
        self.blocked()
        b = self.pool.submit(self.wait,id,1,None)
        self.blocked(2)
        self.post(id)
        self.assertEqual(a.result(2),(-errno.ETIMEDOUT,0))
        self.assertEqual(b.result(2)[0],0)
        self.assertEqual(self.poll(id),-errno.EBUSY)

    def test_cancel_counts_sets_and_validates(self):
        id = self.create(1,1,3)
        fs = [self.pool.submit(self.wait,id,2,None) for _ in range(2)]
        self.blocked(2)
        self.assertEqual(self.cancel(id,4),(-errno.EINVAL,-7))
        self.assertEqual(self.cancel(id,-2),(-errno.EINVAL,-7))
        self.assertEqual(self.cancel(id,3),(0,2))
        for f in fs:
            self.assertEqual(f.result(2)[0],-errno.ECANCELED)
        self.assertEqual(self.poll(id,3),0)
        self.post(id,2)
        self.assertEqual(self.cancel(id,-1),(0,0))
        self.assertEqual(self.poll(id,1),0)
        self.assertEqual(self.poll(id,1),-errno.EBUSY)
        self.assertEqual(self.call(556,id,0,p=None),0)
        self.assertEqual(self.call(556,id,1,p=1),-errno.EFAULT)
        self.assertEqual(self.poll(id),0, 'cancel commits before its output copy')

    def test_delete_close_and_detach_wake_waiters(self):
        for action in (550,552,'detach'):
            id = self.create()
            fs = [self.pool.submit(self.wait,id,1,None) for _ in range(2)]
            self.blocked(2)
            if action=='detach':
                self.lib.detach(0)
            else:
                self.assertEqual(self.call(action,id),0)
            for f in fs:
                self.assertEqual(f.result(2)[0],-errno.EACCES)
            self.assertEqual(self.post(id),-errno.ESRCH)
            self.assertEqual(self.call(550,id),-errno.ESRCH)
            self.assertEqual(self.lib.credits(0),0)

    def test_private_name_is_never_opened(self):
        self.create(1,name=SHARED)
        self.create(0,name=SHARED)
        self.create(2,name=SHARED)
        self.assertEqual(self.open(),-errno.ESRCH)
        self.assertEqual(self.open(who=1),-errno.ESRCH)
        self.assertEqual(self.call(551,p=None),-errno.EINVAL)
        self.assertEqual(self.call(551,p=1),-errno.EFAULT)

    def test_shared_name_handles_across_processes(self):
        s = self.create(0x101,0,2,SHARED)
        o = self.open(who=1)
        self.assertGreater(o,0);self.assertNotEqual(o,s)
        self.assertEqual(self.post(s,who=1),-errno.ESRCH, 'handles belong to their image')
        self.assertEqual(self.post(o,who=1),0)
        self.assertEqual(self.poll(s),0)
        # A waiter in one process is woken by a post from the other.
        f = self.pool.submit(self.wait,o,1,None,1)
        self.blocked(who=1)
        self.assertEqual(self.post(s),0)
        self.assertEqual(f.result(2)[0],0)
        # Closing an opened handle keeps the object; reopen gets a new ID.
        self.assertEqual(self.call(552,o,who=1),0)
        self.assertEqual(self.post(o,who=1),-errno.ESRCH)
        o2 = self.open(who=1)
        self.assertGreater(o2,o)
        # Creator exit keeps the object for the other handle (provisional).
        self.lib.detach(0)
        self.assertEqual(self.post(o2,who=1),0)
        o3 = self.open(who=2)
        self.assertEqual(self.poll(o3,who=2),0)
        # Delete through any handle ends it; the other handle is stale.
        self.assertEqual(self.call(550,o3,who=2),0)
        self.assertEqual(self.open(who=2),-errno.ESRCH)
        self.assertEqual(self.post(o2,who=1),-errno.ESRCH)
        self.assertEqual(self.call(550,o2,who=1),-errno.ESRCH)
        self.assertEqual(self.call(552,o2,who=1),-errno.ESRCH, 'stale delete released it')
        self.assertEqual(self.lib.credits(1),0)

    def test_last_handle_close_ends_shared_object(self):
        s = self.create(0x100,1,1,SHARED)
        o = self.open(who=1)
        self.assertEqual(self.call(552,s),0)
        self.assertEqual(self.open(who=2),self.open(who=2)-1)
        self.lib.detach(2)
        self.assertEqual(self.poll(o,who=1),0)
        self.assertEqual(self.call(552,o,who=1),0)
        self.assertEqual(self.open(who=1),-errno.ESRCH)
        self.assertEqual(self.lib.credits(1),0)

    def test_duplicate_shared_names_open_the_oldest(self):
        a = self.create(0x101,1,1,SHARED)
        b = self.create(0x101,0,1,SHARED)
        o = self.open()
        self.assertEqual(self.poll(o),0)
        self.assertEqual(self.poll(a),-errno.EBUSY)
        self.call(550,a)
        o = self.open()
        self.assertEqual(self.post(o),0)
        self.assertEqual(self.poll(b),0)

    def test_jail_tree_domains_attach_and_native(self):
        self.lib.jail(0,0);self.lib.jail(1,1);self.lib.jail(2,2)
        s = self.create(0x101,1,1,SHARED)
        self.assertGreater(self.open(who=1),0)
        self.assertEqual(self.open(who=2),-errno.ESRCH)
        self.assertTrue(self.lib.same_domain(0,1));self.assertFalse(self.lib.same_domain(0,2))
        self.assertEqual(self.lib.attach_to(0,1),0)
        self.assertEqual(self.lib.attach_to(0,2),errno.EBUSY)
        self.lib.native(3)
        for op in range(549,557):
            self.assertEqual(self.call(op,s,1,1,SHARED,who=3),-errno.ENOSYS)

    def test_bounds_stale_ids_and_exhaustion(self):
        ids = [self.create() for _ in range(1024)]
        self.assertEqual(self.call(549,1,0,1,NAME),-errno.ENOSPC)
        self.assertEqual(self.lib.credits(0),2048)
        self.call(550,ids[0])
        fresh = self.create()
        self.assertNotIn(fresh,ids)
        self.assertEqual(self.call(550,ids[0]),-errno.ESRCH)
        for id in ids[1:]+[fresh]:
            self.call(550,id)
        self.assertEqual(self.lib.credits(0),0)
        s = self.create(0x101,name=SHARED)
        self.lib.next_id(0,0x80000000)
        self.assertEqual(self.call(549,1,0,1,NAME),-errno.ENOSPC)
        self.assertEqual(self.open(),-errno.ENOSPC)
        self.assertEqual(self.post(s),0)

    def test_wait_copy_faults(self):
        id = self.create(1,1,1)
        self.assertEqual(self.call(553,id,1,p=1),-errno.EFAULT)
        self.assertEqual(self.poll(id),0, 'copyin fault happens before the wait')
        self.post(id)
        t = U32(5)
        self.lib.fault_at(C.addressof(t))
        self.assertEqual(self.call(553,id,1,p=C.byref(t)),-errno.EFAULT)
        self.lib.fault_at(0)
        self.assertEqual(self.poll(id),-errno.EBUSY, 'a granted count stays taken')

    def test_jail_osd_release_with_active_owner_and_waiter(self):
        self.lib.jail(0,0)
        id = self.create()
        f = self.pool.submit(self.wait,id,1,None)
        self.blocked()
        self.lib.remove_jail(0)
        self.lib.detach(0)
        self.assertEqual(f.result(2)[0],-errno.EACCES)


if __name__ == '__main__':
    unittest.main()
