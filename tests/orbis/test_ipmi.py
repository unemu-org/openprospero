"""Execute production sce_ipmi.c with checked mutex/CV/OSD/copy doubles.
Host evidence, not evidence of PS4 policy or a running FreeBSD kernel.
"""
import concurrent.futures
import ctypes as C
import errno
import importlib.util
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile
import threading
import time
import unittest

REPO = Path(__file__).resolve().parents[2]
KERNEL = REPO / 'kernel/sys'
U32, U64 = C.c_uint32, C.c_uint64

class Config(C.Structure):
    _fields_ = [('size', U64), ('sync_count', U32), ('pad0', U32),
                ('sync_input', U64), ('sync_output', U64), ('async_count', U32), ('pad1', U32),
                ('async_input', U64), ('async_output', U64), ('queues', U32), ('pad2', U32),
                ('queue_size', U64*32), ('parameter', U32), ('flags', U32), ('user_data', U64)]

class Data(C.Structure):
    _fields_ = [('data', U64), ('size', U64)]
class Buffer(C.Structure):
    _fields_ = [('data', U64), ('capacity', U64), ('actual', U64)]
class Invoke(C.Structure):
    _fields_ = [('method', U32), ('inputs', U32), ('outputs', U32), ('reserved', U32),
                ('in_', U64), ('out', U64), ('result', U64), ('mode', U32), ('pad', U32)]
class Async(C.Structure):
    _fields_ = [('method', U32), ('event_index', U32), ('event_bits', U64),
                ('inputs', U32), ('reserved', U32), ('in_', U64), ('context', U64),
                ('mode', U32), ('pad', U32)]
class AsyncReply(C.Structure):
    _fields_ = [('method', U32), ('context', U32), ('result', C.c_int32), ('count', U32),
                ('data', U64), ('mode', U32), ('pad', U32)]
class AsyncGet(C.Structure):
    _fields_ = [('method', U32), ('context', U32), ('result', U64), ('count', U32),
                ('reserved', U32), ('buffers', U64), ('mode', U32), ('pad', U32)]
class Reply(C.Structure):
    _fields_ = [('result', C.c_int32), ('count', U32), ('buffers', U64), ('mode', U32), ('pad', U32)]


def addr(x):
    return C.addressof(x)

def config():
    c = Config(size=0x150, sync_count=1, sync_input=256, sync_output=256,
               async_count=1, async_input=256, async_output=256, queues=1, user_data=0x22552255)
    c.queue_size[0] = 64
    return c


def console_records(name):
    """Complete byte windows only; discard the documented single-descriptor
    capture gap. KIDs and process-local identities are normalized explicitly."""
    records, control, payload = [], {}, {}
    for line in (REPO/'tests/experiments'/name).read_text().splitlines():
        m = re.search(r'201\.(control.capacity256|payload.capacity1024) \+0x([0-9a-f]+) (.*)$', line)
        if m:
            kind, offset, data = m.group(1), int(m.group(2),16), m.group(3)
            if kind.startswith('control') and offset == 0:
                control, payload = {}, {}
            data = data.replace('{pid_le32}', struct.pack('<I',101).hex())
            data = data.replace('{addr_16_le64}', struct.pack('<Q',0xffff100000000003).hex())
            if '{' not in data:
                target = control if kind.startswith('control') else payload
                for i, byte in enumerate(bytes.fromhex(data)):
                    target[offset+i] = byte
        if re.search(r'201 kind 0x[0-9a-f]+ dispatchKid ', line):
            if len(control) == 256 and len(payload) == 1024:
                c = bytearray(control[i] for i in range(256))
                p = bytes(payload[i] for i in range(1024))
                if struct.unpack_from('<I',c,8)[0] != 0xb0:
                    struct.pack_into('<I',c,12,0x123456)
                records.append((bytes(c),p))
            control, payload = {}, {}
    return records


def normalized_record(control, payload):
    c=bytearray(control)
    if struct.unpack_from('<I',c,8)[0] != 0xb0:
        struct.pack_into('<I',c,12,0x123456)
    return bytes(c),payload


class IPMI(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix='orbis-ipmi-')
        cls.addClassCleanup(cls.tmp.cleanup)
        p = Path(cls.tmp.name)
        src = (KERNEL/'compat/sce/sce_ipmi.c').read_text()
        src = re.sub(r'^#include .*\n', '', src, flags=re.M)
        (p/'test.c').write_text((REPO/'tests/orbis/host/ipmi_shim.h').read_text() +
                              '\n#include <compat/sce/sce_ipmi.h>\n' + src +
                              (REPO/'tests/orbis/host/ipmi_api.h').read_text())
        cc = os.environ.get('CC') or shutil.which('clang')
        subprocess.run([cc, '-std=c11', '-shared', '-fPIC', '-pthread', '-Wall', '-Wextra', '-Werror',
                        '-I', str(KERNEL), str(p/'test.c'), '-o', str(p/'ipmi.so')], check=True)
        cls.lib = C.CDLL(str(p/'ipmi.so'))
        cls.lib.probe.argtypes = [C.c_int, U32, U32, C.c_void_p, C.c_size_t, C.POINTER(C.c_int32)]
        cls.lib.probe_cookie.argtypes = cls.lib.probe.argtypes + [U64]
        cls.lib.bytes.restype = U64
        cls.lib.gate_at.argtypes = [U64]
        cls.lib.fault_at.argtypes = [U64]
        cls.lib.probe_dispatcher.argtypes = [C.c_int, U32, C.c_void_p, C.POINTER(C.c_int32)]
        cls.lib.probe_thread.argtypes = [C.c_int, C.c_int, U32, U32, C.c_void_p,
                                       C.c_size_t, C.POINTER(C.c_int32)]

    def setUp(self):
        self.lib.setup()
        self.pool = concurrent.futures.ThreadPoolExecutor(max_workers=8)

    def tearDown(self):
        self.lib.release_gate()
        for i in range(8):
            self.lib.detach(i)
        self.pool.shutdown(wait=True)
        self.assertEqual(self.lib.teardown(), 0, 'all allocations and reserved credits must return')

    def call(self, who, op, kid=-1, args=None, size=None, error=0, result_ptr=None, cookie=None):
        result = C.c_int32(0x76543210)
        if result_ptr is None:
            result_ptr = C.byref(result)
        fn = self.lib.probe if cookie is None else self.lib.probe_cookie
        argv = [who, op, kid, C.byref(args) if args is not None else None,
                C.sizeof(args) if size is None and args is not None else size or 0, result_ptr]
        if getattr(self,'host_peers',None) is not None and who in (0,1):
            got = self.host_peers.call(who,op,U32(kid).value,
                addr(args) if args is not None else 0,argv[4],
                C.cast(result_ptr,C.c_void_p).value,0x1234 if cookie is None else cookie,error)
        else:
            got = fn(*argv) if cookie is None else fn(*argv, cookie)
        self.assertEqual(got, error, (who, hex(op), kid, got, error))
        if got:
            expected = -1 if ((op == 0x400 and got in (errno.ESRCH, errno.EAGAIN))
                              or (op == 3 and got == errno.EBUSY and self.lib.connecting(who, kid))) else 0x76543210
            self.assertEqual(result.value, expected, 'operation result error channel')
        return result.value

    def create(self, who=0, server=True, name=b'OpStep1IPMI', size=24, identity=None,
               capacity=768, client_config=None, handler=0):
        cfg = ((U64*7)(0x38,capacity,capacity,1<<32,0,0x22554455,handler)
               if server else client_config or config())
        text = C.create_string_buffer(name)
        a = (U64*3)(identity or (0xFFFF100000000001 if server else 0xFFFF100000000002), addr(text), addr(cfg))
        return self.call(who, 0 if server else 2, args=a, size=size)

    def receive(self, server, who=0, capacity=1024, error=0, control_ptr=None, optional=0):
        payload = (C.c_ubyte*1024)(*([0xa5]*1024))
        control = (C.c_ubyte*256)(*([0xa5]*256))
        a = (U64*4)(addr(payload), capacity, addr(control) if control_ptr is None else control_ptr, optional)
        self.call(who, 0x201, server, a, error=error)
        return bytes(control), bytes(payload)

    def test_s22_client_getter_and_size_23_create(self):
        # Match the config/cookie and successful operations in the two retail
        # records; the size-23 case still supplies a complete pointer block.
        for size in (24, 23):
            with self.subTest(size=size):
                cfg=config()
                name=C.create_string_buffer(b'OpS22Echo')
                identity=U64(0)
                args=(U64*3)(addr(identity),addr(name),addr(cfg))
                kid=self.call(1,2,args=args,size=size,cookie=0xdeadbadecafebeaf)
                self.assertGreaterEqual(kid,0)
                self.assertNotEqual(kid,0x76543210)
                if size==24:
                    value=(U64*3)(0x11223344,0xffffffffffffffff,0x55667788)
                    result=self.call(1,0x467,kid,U64(addr(value)+8),cookie=0xdeadbadecafebeaf)
                    self.assertEqual(result,0)
                    self.assertEqual(list(value),[0x11223344,0x22552255,0x55667788])
                self.assertEqual(self.call(1,3,kid,cookie=0xdeadbadecafebeaf),0)

    def test_home4_voice_dispatch_polls_without_aborting_or_consuming_on_fault(self):
        # READ libSceIpmi 1d90/1dd3/1df0: mode 2 drains with a pointer
        # to a zero u32 and treats EAGAIN as the end of this dispatch pass.
        server,client=self.create(),self.create(1,False)
        word=U32(0)
        control,payload=self.receive(server,optional=addr(word),error=errno.EAGAIN)
        self.assertEqual((control,payload),(b'\xa5'*256,b'\xa5'*1024))
        self.receive(server,optional=1,error=errno.EFAULT)
        word.value=1
        self.receive(server,optional=addr(word),error=errno.ENOSYS)
        word.value=0
        f,_,_=self.start_connect(client)
        self.wait_state(1,0)
        self.receive(server,optional=addr(word),control_ptr=1,error=errno.EFAULT)
        control,_=self.receive(server,optional=addr(word))
        self.assertEqual(struct.unpack_from('<I',control,8)[0],1)
        session=self.session();self.call(0,0x212,client,C.c_int32(0));f.result(1)
        # Replay the newly reached dispatcher: real sync traffic followed by
        # DB async promotions, then the empty pass. No service result is made
        # by the kernel, and polling must retain the server acknowledgement KID.
        f,keep=self.start_invoke(client,(b'boot',),(4,))
        self.wait_state(1,0)
        self.receive(server,optional=addr(word));self.reply(session,(b'live',));f.result(1)
        for method in (0x160009,0x150007):
            context=self.async_submit(client,method,values=())
            control,_=self.receive(server,optional=addr(word))
            self.assertEqual(struct.unpack_from('<I',control,12)[0],server)
            self.async_reply(session,method+1,context,values=())
            self.async_ack(server,method,context)
            self.async_get(client,method+1,context,capacities=())
        self.receive(server,optional=addr(word),error=errno.EAGAIN)
        self.call(0,0x202,server,(U64*3)(1,0,0))
        control,_=self.receive(server,optional=addr(word))
        self.assertEqual(struct.unpack_from('<I',control,8)[0],0xb0)
        self.assertEqual(word.value,0)
        # The original NULL form remains an interruptible blocking receive.
        f=self.pool.submit(self.receive,server)
        self.wait_for_waiters(1)
        self.call(0,0x202,server,(U64*3)(1,0,0))
        self.assertEqual(struct.unpack_from('<I',f.result(1)[0],8)[0],0xb0)

    def test_home4_disconnect_status_is_output_not_an_input_deadline(self):
        # READ I+7d7/7e5/7f0: the public client passes uninitialized
        # stack storage and requires zero only after the real 222 reply.
        for initial in (0,1,0xa5a5a5a5,0xffffffff):
            with self.subTest(initial=initial):
                server,client,session=self.connected()
                status=U32(initial)
                f=self.pool.submit(self.call,1,0x310,client,U64(addr(status)))
                self.wait_for_waiters(1)
                control,_=self.receive(server)
                self.assertEqual(struct.unpack_from('<I',control,8)[0],3)
                self.assertFalse(f.done())
                self.assertEqual(status.value,initial)
                self.call(0,5,session)
                self.call(0,0x222,client,C.c_int32(0));f.result(1)
                self.assertEqual(status.value,0)
                self.call(1,3,client);self.call(0,1,server)
                self.assertEqual(self.lib.bytes(0),0)

    def test_home4_disconnect_output_fault_does_not_replay_completed_close(self):
        server,client,session=self.connected()
        f=self.pool.submit(self.call,1,0x310,client,U64(1),error=errno.EFAULT)
        self.wait_for_waiters(1);self.receive(server)
        self.call(0,5,session)
        self.call(0,0x222,client,C.c_int32(0));f.result(1)
        self.call(0,0x222,client,C.c_int32(0),error=errno.ENOENT)
        self.call(1,3,client);self.call(0,1,server)
        self.assertEqual(self.lib.bytes(0),0)

    def session(self, who=0):
        cfg = (U64*2)(16,0x22553355)
        args = (U64*2)(0xffff100000000003, addr(cfg))
        return self.call(who,4,args=args)

    def start_connect(self, client, who=1, timeout_us=1000000, error=0):
        hs, timeout = C.c_int32(0x76543210), U32(timeout_us or 0)
        args = (U64*4)(0,0,addr(hs),addr(timeout) if timeout_us is not None else 0)
        future = self.pool.submit(self.call,who,0x400,client,args,error=error)
        return future,hs,timeout

    def connected(self, client_config=None):
        server,client = self.create(size=23),self.create(1,False,client_config=client_config)
        future,hs,_ = self.start_connect(client)
        control,payload = self.receive(server)
        self.assertEqual(struct.unpack('<QIIQ',control[:24]), (0x154,1,client,0))
        expected = bytearray(0x154)
        struct.pack_into('<I', expected, 0, 101)
        cfg = bytes(client_config or config())
        expected[8:0x38] = cfg[8:0x38]
        struct.pack_into('<I',expected,0x40,(client_config or config()).queues)
        expected[0x48:0x148]=bytes((client_config or config()).queue_size)
        struct.pack_into('<I',expected,0x38,(client_config or config()).parameter)
        struct.pack_into('<I',expected,0x3c,(client_config or config()).flags)
        self.assertEqual(payload, bytes(expected)+b'\xa5'*(1024-len(expected)))
        self.assertEqual(control[24:],b'\xa5'*232)
        session = self.session()
        self.call(0,0x212,client,C.c_int32(0))
        self.assertEqual(future.result(2),0)
        self.assertEqual(hs.value,0)
        return server,client,session

    def test_connect_failure_probe_names_endpoint_and_preserves_results(self):
        def event():
            pid, kid, error = C.c_int(), U32(), C.c_int()
            name = C.create_string_buffer(256)
            count = self.lib.connect_failure(C.byref(pid), C.byref(kid), name,
                                             C.byref(error))
            return count, pid.value, kid.value, name.value, error.value

        for count, name in enumerate((b'S37MissingA', b'S37MissingB'), 1):
            client = self.create(1, False, name=name)
            future, hs, timeout = self.start_connect(client, timeout_us=0,
                                                      error=errno.ESRCH)
            self.assertEqual(future.result(2), -1)
            self.assertEqual((hs.value, timeout.value), (0x76543210, 0))
            self.assertEqual(event(), (count, 101, client, name, errno.ESRCH))
            self.call(1, 3, client)

        server, client, session = self.connected()
        self.assertEqual(event()[0], 2, 'successful connect must not fire')
        self.call(0, 5, session)
        self.call(1, 3, client)
        # Client teardown during acceptance yields reset; its name stays pinned.
        client = self.create(1, False)
        future, _, _ = self.start_connect(client, timeout_us=None,
                                          error=errno.ECONNRESET)
        self.receive(server)
        self.lib.detach(1)
        future.result(2)
        self.assertEqual(event(), (3, 101, client, b'OpStep1IPMI', errno.ECONNRESET))
        self.call(0, 1, server)

    def start_invoke(self, client, inputs=(b'hello',), outputs=(10,), method=0x22550001, error=0, mode=1,
                     prefill=None, tid=None):
        data = [C.create_string_buffer(x) for x in inputs]
        bufs = [C.create_string_buffer(n or 1) for n in outputs]
        if prefill is not None:
            for b,value in zip(bufs,prefill):
                b.raw=value
        ins = (Data*len(data))(*(Data(addr(b),len(x)) for b,x in zip(data,inputs)))
        outs = (Buffer*len(bufs))(*(Buffer(addr(b),n,0xffffffffffffffff) for b,n in zip(bufs,outputs)))
        result = C.c_int32(0x76543210)
        args = Invoke(method,len(ins),len(outs),0,addr(ins),addr(outs),addr(result),mode,0)
        future = self.pool.submit(self.call if tid is None else self.thread_call,
                                  1,0x320,client,args,error=error,
                                  **({} if tid is None else {"tid":tid}))
        # Keep snapshots alive until syscall return, including on failure.
        return future,(data,bufs,ins,outs,result,args)

    def thread_call(self, who, op, kid, args, error=0, tid=3001):
        result = C.c_int32(0x76543210)
        got = self.lib.probe_thread(who,tid,op,kid,C.byref(args),C.sizeof(args),C.byref(result))
        self.assertEqual(got,error)
        self.assertEqual(result.value,0x76543210 if error else 0)
        return result.value

    def test_shared_client_serializes_sync_without_allocating_waiter(self):
        server,client,session=self.connected()
        first,old=self.start_invoke(client,method=11)
        self.receive(server)
        charged=self.lib.bytes(0)
        second,new=self.start_invoke(client,method=12,tid=3001)
        self.wait_waiters(2)
        self.assertFalse(second.done())
        self.assertEqual(self.lib.requests(0),1)
        self.assertEqual(self.lib.bytes(0),charged)
        # Disconnect remains retail-measured EBUSY with a delivered call.
        self.call(1,0x310,client,U64(0),error=errno.EBUSY)
        self.reply(session,(b'first',));first.result(2)
        control,payload=self.receive(server)
        self.assertEqual(struct.unpack_from('<I',payload,12)[0],12)
        self.reply(session,(b'second',));second.result(2)
        self.assertEqual(old[1][0].raw[:5],b'first')
        self.assertEqual(new[1][0].raw[:6],b'second')
        self.assertEqual(self.lib.requests(0),0)

    def test_sync_admission_signal_does_not_enqueue_and_retry_runs_once(self):
        server,client,session=self.connected()
        first,old=self.start_invoke(client,tid=3001)
        self.receive(server)
        waiter,keep=self.start_invoke(client,method=12,error=errno.EINTR)
        self.wait_waiters(2)
        self.lib.interrupt(1,999)
        waiter.result(2)
        self.assertEqual(self.lib.requests(0),1)
        # Both native EINTR and restartable signals leave admission untouched.
        waiter,keep=self.start_invoke(client,method=12,error=errno.EINTR)
        self.wait_waiters(2);self.lib.interrupt(1,errno.EINTR);waiter.result(2)
        self.assertEqual(self.lib.requests(0),1)
        self.reply(session,(b'first',));first.result(2)
        retry,new=self.start_invoke(client,method=12)
        control,payload=self.receive(server)
        self.assertEqual(struct.unpack_from('<I',payload,12)[0],12)
        self.reply(session,(b'once',));retry.result(2)
        self.assertEqual(new[1][0].raw[:4],b'once')
        poll=U32(0)
        self.receive(server,optional=addr(poll),error=errno.EAGAIN)

    def test_sync_admission_teardown_wakes_waiters(self):
        for ending in ('session','server','client','terminate'):
            with self.subTest(ending=ending):
                server,client,session=self.connected()
                first,old=self.start_invoke(client,tid=3001,
                    error=errno.ESRCH if ending=='server' else errno.ECONNRESET)
                self.receive(server)
                waiter,keep=self.start_invoke(client,error=errno.ECONNRESET)
                self.wait_waiters(2)
                if ending=='session':
                    self.call(0,5,session)
                elif ending=='terminate':
                    self.call(1,0x520,client)
                else:
                    self.lib.detach(0 if ending=='server' else 1)
                waiter.result(2);first.result(2)
                self.lib.detach(0);self.lib.detach(1)

    def test_sync_reservation_covers_unlocked_copy_and_fault_rollback(self):
        server,client,session=self.connected()
        # Hold the first call before publication, after it reserved admission.
        data=C.create_string_buffer(b'gate')
        inp=Data(addr(data),4);out=Buffer(0,0,0);method=C.c_int32(123)
        args=Invoke(11,1,1,0,addr(inp),addr(out),addr(method),1,0)
        self.lib.gate_at(addr(data))
        first=self.pool.submit(self.thread_call,1,0x320,client,args)
        self.wait_gate()
        charged=self.lib.bytes(0)
        waiter,keep=self.start_invoke(client,method=12)
        self.wait_waiters(1)
        self.assertEqual(self.lib.requests(0),0)
        self.assertEqual(self.lib.bytes(0),charged)
        self.call(1,0x310,client,U64(0),error=errno.EBUSY)
        self.lib.release_gate()
        self.receive(server);self.reply(session,(b'',));first.result(2)
        self.receive(server);self.reply(session,(b'next',));waiter.result(2)
        # A failed snapshot must release its reservation too.
        inp.data=1
        self.thread_call(1,0x320,client,args,error=errno.EFAULT)
        self.assert_further_call(server,client,session)

    def test_sync_same_wire_other_thread_waits_for_owner_retry(self):
        server,client,session=self.connected()
        first,old=self.start_invoke(client,error=errno.EINTR)
        self.receive(server);self.lib.interrupt(1,errno.EINTR);first.result(2)
        other,new=self.start_invoke(client,tid=3001)
        self.wait_waiters(1)
        self.reply(session,(b'owner',))
        self.assertFalse(other.done())
        # Only tid 1001 can consume this retained response.
        self.call(1,0x320,client,old[5])
        self.assertEqual(old[1][0].raw[:5],b'owner')
        self.receive(server);self.reply(session,(b'other',));other.result(2)
        self.assertEqual(new[1][0].raw[:5],b'other')

    def test_sync_retained_owner_exit_or_abandonment_bounds_wait(self):
        for retained in ('interrupted','copy_fault'):
            with self.subTest(retained=retained):
                server,client,session=self.connected()
                first,old=self.start_invoke(client,
                    error=errno.EINTR if retained=='interrupted' else errno.EFAULT)
                self.receive(server)
                if retained=='interrupted':
                    self.lib.interrupt(1,errno.EINTR)
                else:
                    self.lib.fault_at(old[3][0].data)
                    self.reply(session,(b'late',))
                first.result(2);self.lib.fault_at(0)
                # The owner makes no further call (including if its host thread
                # exits). Its retained slot must not trap another caller forever.
                waiter,keep=self.start_invoke(client,tid=3001,error=errno.ECONNRESET)
                self.wait_waiters(1)
                waiter.result(2)
                self.assertEqual(self.lib.requests(0),1)
                self.assertEqual(keep[4].value,0x76543210)
                # Failure did not steal the reply or run the method again.
                if retained=='interrupted':self.reply(session,(b'late',))
                self.call(1,0x320,client,old[5])
                self.assertEqual(old[1][0].raw[:4],b'late')
                self.lib.detach(0);self.lib.detach(1)

    def test_sync_reused_tid_with_same_wire_executes_fresh_request(self):
        for completed in (False, True):
            with self.subTest(reply_before_thread_exit=completed):
                server,client,session=self.connected()
                first,old=self.start_invoke(client,error=errno.EINTR)
                _,old_wire=self.receive(server)
                self.lib.interrupt(1,errno.EINTR);first.result(2)
                if completed:
                    self.reply(session,(b'old',))
                self.lib.recycle_thread(1)
                # Same process, connection, numeric TID, thread address and bytes.
                fresh,new=self.start_invoke(client)
                if not completed:
                    self.wait_waiters(1)
                    self.assertFalse(fresh.done())
                    self.assertEqual(self.lib.requests(0),1)
                    self.reply(session,(b'old',))
                self.wait_state(0,0)
                self.assertFalse(fresh.done())
                _,fresh_wire=self.receive(server)
                self.assertEqual(fresh_wire,old_wire)
                self.assertFalse(fresh.done())
                self.reply(session,(b'new',));fresh.result(2)
                self.assertEqual(new[1][0].raw[:3],b'new')
                self.assertEqual(old[3][0].actual,0xffffffffffffffff)
                self.assertEqual(self.lib.requests(0),0)
                self.lib.detach(0);self.lib.detach(1)

    def test_sync_retained_owner_host_thread_exits_waiter_returns_error(self):
        server,client,session=self.connected()
        method=C.c_int32(123)
        args=Invoke(11,0,0,0,0,0,addr(method),1,0)
        outcome=[]
        def owner():
            outcome.append(self.call(1,0x320,client,args,error=errno.EINTR))
        owner_thread=threading.Thread(target=owner)
        owner_thread.start()
        self.receive(server)
        # A waiter already asleep must learn that the slot became retained.
        waiter,keep=self.start_invoke(client,tid=3001,error=errno.ECONNRESET)
        self.wait_waiters(2)
        self.lib.interrupt(1,errno.EINTR)
        owner_thread.join(2)
        self.assertFalse(owner_thread.is_alive())
        self.assertEqual(outcome,[0x76543210])
        waiter.result(2)
        self.assertEqual(self.lib.requests(0),1)
        # Preserve the old callback's correlation until connection cleanup.
        self.reply(session,())

    def test_sync_contention_beyond_request_count_repeatedly_reclaims_admission(self):
        # title9: a default sync_count=1 client has more than two callers.
        # The old admission bound failed the third before any interruption.
        for count in (1,2):
            with self.subTest(sync_count=count):
                cfg=config();cfg.sync_count=count
                server,client,session=self.connected(client_config=cfg)
                baseline=self.lib.bytes(0)
                for iteration in range(128):
                    mode=iteration%2
                    first,old=self.start_invoke(client,method=11,mode=mode)
                    self.receive(server)
                    charged=self.lib.bytes(0)
                    waiting=[self.start_invoke(client,method=12+i,tid=3001+i,mode=mode)
                             for i in range(4)]
                    self.wait_waiters(5)  # active invoke plus four admission sleepers
                    self.assertTrue(all(not f.done() for f,_ in waiting))
                    self.assertEqual(self.lib.requests(0),1)
                    self.assertEqual(self.lib.bytes(0),charged)
                    self.reply(session,(b'first',),mode=mode);first.result(2)
                    methods=[]
                    for _ in waiting:
                        control,payload=self.receive(server)
                        methods.append(struct.unpack_from('<I',payload,12)[0])
                        self.assertEqual(self.lib.requests(0),1)
                        self.reply(session,(b'next',),mode=mode)
                    for future,keep in waiting:
                        future.result(2)
                        self.assertEqual(keep[1][0].raw[:4],b'next')
                    self.assertCountEqual(methods,range(12,16))
                    self.assertEqual(self.lib.requests(0),0)
                    self.assertEqual(self.lib.bytes(0),baseline)
                self.assert_further_call(server,client,session)
                self.lib.detach(0);self.lib.detach(1)

    def test_sync_repeated_interrupt_and_copy_fault_paths_reclaim_slot(self):
        server,client,session=self.connected()
        baseline=self.lib.bytes(0)
        for iteration in range(128):
            with self.subTest(iteration=iteration):
                first,old=self.start_invoke(client,tid=3001)
                self.receive(server)
                # Repeated interruption before admission allocates no request.
                waiter,keep=self.start_invoke(client,error=errno.EINTR)
                self.wait_waiters(2)
                self.lib.interrupt(1,errno.EINTR if iteration%2 else 999)
                waiter.result(2)
                self.reply(session,(b'first',));first.result(2)
                # A queued interruption must drop both publication and slot.
                queued,keep=self.start_invoke(client,error=errno.EINTR)
                self.wait_waiters(1)
                self.lib.interrupt(1,errno.EINTR);queued.result(2)
                self.assertEqual(self.lib.requests(0),0)
                # A delivered interruption retains the request for its owner;
                # retry snapshot and completed-reply copy faults must not add slots.
                delivered,old=self.start_invoke(client,error=errno.EINTR)
                self.receive(server)
                self.lib.interrupt(1,errno.EINTR);delivered.result(2)
                original_input=old[2][0].data
                old[2][0].data=1
                self.call(1,0x320,client,old[5],error=errno.EFAULT)
                old[2][0].data=original_input
                self.reply(session,(b'late',))
                self.lib.fault_at(old[3][0].data)
                self.call(1,0x320,client,old[5],error=errno.EFAULT)
                self.lib.fault_at(0)
                self.call(1,0x320,client,old[5])
                self.assertEqual(old[1][0].raw[:4],b'late')
                self.assertEqual(self.lib.requests(0),0)
                self.assertEqual(self.lib.bytes(0),baseline)
        self.assert_further_call(server,client,session)

    def reply(self, session, values, method=0x2255, error=0, mode=1):
        data = [C.create_string_buffer(x) for x in values]
        bufs = (Buffer*len(data))(*(Buffer(addr(b),len(x),len(x)) for b,x in zip(data,values)))
        a = Reply(method,len(data),addr(bufs),mode,0)
        return self.call(0,0x232,session,a,error=error)

    def wait_state(self, who, state):
        end=time.monotonic()+2
        while time.monotonic()<end:
            if self.lib.request_state(who)==state:
                return
            time.sleep(.001)
        self.fail(f'request did not reach {state}')

    def async_submit(self, client, method=160009, values=(b'input',), mode=1,
                     index=0xffffffff, bits=0, error=0, context_ptr=None):
        data=[C.create_string_buffer(v) for v in values]
        ins=(Data*len(data))(*(Data(addr(b),len(v)) for b,v in zip(data,values)))
        context=U32(0xdeadbeef)
        a=Async(method,index,bits,len(ins),0,addr(ins),addr(context) if context_ptr is None else context_ptr,mode,0)
        self.call(1,0x241,client,a,error=error)
        return context.value

    def async_reply(self, session, method, context, values=(b'answer',), mode=1, error=0,
                    method_result=-37):
        data=[C.create_string_buffer(v) for v in values]
        ins=(Data*len(data))(*(Data(addr(b),len(v)) for b,v in zip(data,values)))
        self.call(0,0x242,session,AsyncReply(method if mode else 0,context,method_result,len(ins),addr(ins),mode,0),error=error)

    def async_get(self, client, method, context, capacities=(16,), mode=1, error=0, bad=False):
        data=[C.create_string_buffer(n or 1) for n in capacities]
        bufs=(Buffer*len(data))(*(Buffer(1 if bad else addr(b),n,0xdeadbeef) for b,n in zip(data,capacities)))
        result=C.c_int32(0x12345678)
        a=AsyncGet(method if mode else 0,context,addr(result),len(bufs),0,addr(bufs),mode,0)
        self.call(1,0x243,client,a,error=error)
        if error:
            self.assertEqual(result.value,0x12345678)
        return tuple(b.raw[:v.actual] for b,v in zip(data,bufs)) if not error else (), result.value

    def async_ack(self, server, method, context, error=0):
        self.call(0,0x444,server,U32(context),cookie=method,error=error)

    def test_home_async_response_method_and_acknowledgement_identity(self):
        server,client,session=self.connected();baseline=self.lib.bytes(0)
        # The original recovery and DbPreparation callers use distinct IDs.
        for request,response,values in ((0x150007,0x150008,()),
                                        (0x160009,0x16000a,(b'answer',)),
                                        (0x230009,0,(b'zero',))):
            with self.subTest(request=hex(request)):
                capacities=(16,)*len(values)
                context=self.async_submit(client,request)
                control,payload=self.receive(server)
                _,kind,ack_kid,_=struct.unpack('<QIIQ',control[:24])
                self.assertEqual((kind,ack_kid),(0x43,server))
                self.assertNotEqual(ack_kid,session)
                self.assertEqual(struct.unpack_from('<QII',payload),
                                 (0xffff100000000003,request,context))
                self.async_get(client,response,context,error=errno.EAGAIN)
                self.async_reply(session,response,context,values=values)
                self.async_get(client,request,context,error=errno.ENOENT)
                self.async_ack(ack_kid,response,context,error=errno.ENOENT)
                self.async_ack(session,request,context,error=errno.EINVAL)
                self.assertEqual(self.async_get(client,response,context,capacities=capacities),(values,-37))
                self.assertEqual(self.lib.requests(0),1)  # callback still owns it
                self.call(0,0x444,ack_kid,U32(context),cookie=request,error=errno.EFAULT,
                          result_ptr=C.cast(1,C.POINTER(C.c_int32)))
                self.assertEqual(self.lib.requests(0),1)
                self.async_ack(ack_kid,request,context)
                self.async_ack(ack_kid,request,context,error=errno.ENOENT)
                self.assertEqual(self.lib.bytes(0),baseline)

    def test_home1_startup_async_notifications_allow_omitted_flag_output(self):
        # READ libSceSystemService+92c2/94ac: 30025/30027 use AND with
        # requested-bit clear (0x21), NULL flag output and NULL timeout
        # before retrieving 30026/30028. home1 got EFAULT at this boundary.
        cfg=config();cfg.parameter=1;cfg.async_count=2
        server,client,session=self.connected(cfg);baseline=self.lib.bytes(0)
        # DbPreparation completes first, with acknowledgement before reply.
        context=self.async_submit(client,0x160009,values=(),index=0,bits=1)
        control,_=self.receive(server)
        self.async_ack(struct.unpack_from('<I',control,12)[0],0x160009,context)
        self.async_reply(session,0x16000a,context,values=())
        bits=U64(99)
        self.call(1,0x490,client,(U64*5)(0,1,0x11,addr(bits),0))
        self.assertEqual(bits.value,1)
        self.assertEqual(self.async_get(client,0x16000a,context,capacities=()),((),-37))
        for request,inputs,method_result in ((0x30025,(bytes(16),),-2147352560),
                                             (0x30027,(bytes(4),),0)):
            for ready_first in (False,True):
                context=self.async_submit(client,request,values=inputs,index=0,bits=1<<32)
                control,payload=self.receive(server)
                self.assertEqual(struct.unpack_from('<QII',payload),
                                 (0xffff100000000003,request,context))
                args=(U64*5)(0,1<<32,0x21,0,0)
                if not ready_first:
                    waiting=self.pool.submit(self.call,1,0x490,client,args)
                    self.wait_for_waiters(1)
                self.async_ack(struct.unpack_from('<I',control,12)[0],request,context)
                self.async_reply(session,request+1,context,values=(),method_result=method_result)
                if ready_first:self.call(1,0x490,client,args)
                else:waiting.result(2)
                # A sync startup request still has the session KID in control,
                # and can finish while an async result remains unconsumed.
                sync,keep=self.start_invoke(client,method=0x30006)
                control,_=self.receive(server)
                self.assertEqual(struct.unpack_from('<II',control,8),(0x8041,session))
                self.reply(session,(b'ok',));sync.result(2)
                self.assertEqual(keep[1][0].raw[:2],b'ok')
                self.assertEqual(self.async_get(client,request+1,context,capacities=()),((),method_result))
                self.assertEqual(self.lib.requests(0),0)
                self.assertEqual(self.lib.bytes(0),baseline)
                self.call(1,0x491,client,(U64*4)(0,1<<32,2,addr(bits)),error=errno.EBUSY)
                self.assertEqual(bits.value,0)
        # Both workers may have completed before either waiter runs. Mode
        # 0x21 must consume only its own notification, even with no snapshot.
        contexts=[]
        for request,inputs,method_result in ((0x30025,(bytes(16),),-2147352560),
                                             (0x30027,(bytes(4),),0)):
            context=self.async_submit(client,request,values=inputs,index=0,bits=1<<len(contexts))
            control,_=self.receive(server)
            contexts.append((request,context,method_result,struct.unpack_from('<I',control,12)[0]))
        for request,context,method_result,ack_kid in reversed(contexts):
            self.async_ack(ack_kid,request,context)
            self.async_reply(session,request+1,context,values=(),method_result=method_result)
        for i,(request,context,method_result,_) in enumerate(contexts):
            self.call(1,0x490,client,(U64*5)(0,1<<i,0x21,0,0))
            self.assertEqual(self.async_get(client,request+1,context,capacities=()),((),method_result))
        self.assertEqual(self.lib.requests(0),0)
        self.assertEqual(self.lib.bytes(0),baseline)

    def test_home1_optional_flag_output_keeps_errors_and_copy_rollback(self):
        cfg=config();cfg.parameter=1
        server,client,session=self.connected(cfg)
        self.call(1,0x491,client,(U64*4)(0,1,2,0),error=errno.EBUSY)
        timeout=U32(1000)
        self.call(1,0x490,client,(U64*5)(0,1,0x11,0,addr(timeout)),error=errno.EAGAIN)
        self.assertEqual(timeout.value,0)
        bits=U64(0)
        for mode in (0x11,0x21):
            self.call(0,0x493,session,(U64*2)(0,3))
            # NULL output is optional; a non-NULL inaccessible address is not.
            self.call(1,0x491,client,(U64*4)(0,1,mode,1),error=errno.EFAULT)
            self.call(1,0x491,client,(U64*4)(0,3,1,addr(bits)))
            self.assertEqual(bits.value,3)
            self.call(1,0x491,client,(U64*4)(0,1,mode,0),error=errno.EFAULT,
                      result_ptr=C.cast(1,C.POINTER(C.c_int32)))
            self.call(1,0x491,client,(U64*4)(0,3,1,addr(bits)))
            self.assertEqual(bits.value,3)
            self.call(1,0x490,client,(U64*5)(0,1,mode,0,0))
            self.call(1,0x491,client,(U64*4)(0,2,2,addr(bits)),
                      error=errno.EBUSY if mode==0x11 else 0)
            self.assertEqual(bits.value,0 if mode==0x11 else 2)

    def test_home_async_repeated_promotions_reclaim_single_slot(self):
        server,client,session=self.connected();baseline=self.lib.bytes(0)
        previous=0
        for n in range(128):
            request,response=((0x150007,0x150008),(0x160009,0x16000a))[n%2]
            context=self.async_submit(client,request)
            self.assertGreater(context,previous);previous=context
            control,_=self.receive(server)
            ack_kid=struct.unpack_from('<I',control,12)[0]
            value=struct.pack('<I',n)
            self.async_reply(session,response,context,values=(value,))
            if n%2:
                self.async_ack(ack_kid,request,context)
            else:
                self.assertEqual(self.async_get(client,response,context),((value,),-37))
            self.async_submit(client,request,error=errno.ENOSPC)
            if n%2:
                self.assertEqual(self.async_get(client,response,context),((value,),-37))
            else:
                self.async_ack(ack_kid,request,context)
            self.assertEqual(self.lib.requests(0),0)
            self.assertEqual(self.lib.bytes(0),baseline)

    def test_home_async_response_method_copy_faults_and_owner_scope(self):
        server,client,session=self.connected()
        other=self.create(1,False);f,_,_=self.start_connect(other)
        self.receive(server);other_session=self.session()
        self.call(0,0x212,other,C.c_int32(0));f.result(1)
        baseline=self.lib.bytes(0)
        request,response=0x150007,0x150008
        context=self.async_submit(client,request)
        self.receive(server,error=errno.EFAULT,control_ptr=1)
        control,_=self.receive(server)
        self.assertEqual(struct.unpack_from('<I',control,12)[0],server)
        self.async_reply(other_session,response,context,error=errno.ENOENT)
        self.async_get(other,response,context,error=errno.ENOENT)
        payload=C.create_string_buffer(b'worker')
        data=(Data*1)(Data(addr(payload),6))
        a=AsyncReply(response,context,-37,1,addr(data),1,0)
        # Neither a payload fault nor a final result fault commits the method.
        data[0].data=1
        self.call(0,0x242,session,a,error=errno.EFAULT)
        data[0].data=addr(payload)
        self.call(0,0x242,session,a,error=errno.EFAULT,
                  result_ptr=C.cast(1,C.POINTER(C.c_int32)))
        self.async_get(client,response,context,error=errno.EAGAIN)
        self.lib.gate_at(addr(payload))
        f=self.pool.submit(self.call,0,0x242,session,a)
        self.wait_gate()
        self.async_get(client,response,context,error=errno.EAGAIN)
        self.async_ack(server,response,context,error=errno.ENOENT)
        self.async_ack(server,request,context)
        self.lib.release_gate();f.result(1)
        self.async_get(client,request,context,error=errno.ENOENT)
        self.async_get(client,response,context,bad=True,error=errno.EFAULT)
        self.assertEqual(self.async_get(client,response,context),((b'worker',),-37))
        self.assertEqual(self.lib.bytes(0),baseline)

    def test_c7_all_17_lifecycle_cases(self):
        """C7 errno/result/writeback matrix, driven by two host peer processes.
        Actual exec/death and fatal process status are also checked in the VM.
        """
        spec=importlib.util.spec_from_file_location('ipmi_process',REPO/'tests/orbis/host/ipmi_process.py')
        bridge=importlib.util.module_from_spec(spec);spec.loader.exec_module(bridge)
        self.host_peers=bridge.Peers(self.lib)
        self.addCleanup(self.host_peers.close)
        self.assertNotEqual(self.host_peers.processes[0].pid,self.host_peers.processes[1].pid)
        for case in range(1,18):
            with self.subTest(case=case):
                cfg=config();cfg.parameter=1;cfg.queue_size[0]=1024
                if case in (1,8):
                    server,client=self.create(),self.create(1,False,client_config=cfg)
                    f,hs,timeout=self.start_connect(client,error=errno.EALREADY if case==1 else errno.ECONNRESET)
                    self.receive(server)
                    self.lib.detach(0 if case==1 else 1);f.result(1)
                    if case==1:
                        self.assertEqual(hs.value,0x76543210)
                        self.assertLess(timeout.value,1000000);self.call(1,3,client)
                    else:
                        self.call(0,0x212,client,C.c_int32(0),error=errno.ENOENT)
                        self.call(0,1,server)
                else:
                    server,client,session=self.connected(cfg)
                    delivered=case in (3,5,10,12,15,16,17)
                    async_case=case in (4,5,11,12,17)
                    keep=None;f=None
                    timeout=U32(800000);bits=U64(0xa5a5a5a5a5a5a5a5)
                    actual=U64(0xa5a5a5a5a5a5a5a5);data=(C.c_ubyte*48)(*([0xa5]*48))
                    if async_case:
                        context=self.async_submit(client,values=())
                        self.async_get(client,160009,context,error=errno.EWOULDBLOCK)
                    elif case in (6,7,13,14):
                        a=(U64*5)(0,1,0x21,addr(bits),addr(timeout)) if case in (7,14) else (U64*5)(0,addr(data)+16,addr(actual),16,addr(timeout))
                        f=self.pool.submit(self.call,1,0x490 if case in (7,14) else 0x251,client,a,
                                           error=errno.ESRCH if case<8 else errno.ECONNRESET)
                        self.wait_for_waiters(1)
                    else:
                        f,keep=self.start_invoke(client,inputs=(),outputs=(16,),error=errno.EINTR if case==15 else errno.ESRCH if case in (2,3,16) else errno.ECONNRESET)
                    if case in (2,9):self.wait_state(1,0)
                    if delivered:
                        control,payload=self.receive(server)
                        self.assertEqual(struct.unpack_from('<II',control,8),
                                         (0x43,server) if async_case else (0x8041,session))
                        self.assertEqual(struct.unpack_from('<I',payload,8 if async_case else 12)[0],160009 if async_case else 0x22550001)
                    if case==15:
                        self.lib.interrupt(1,errno.EINTR);f.result(1)
                        snapshot=[bytes(x) for x in (keep[1][0],keep[3],keep[4])]
                        self.reply(session,(b'late',))
                        self.call(1,0x310,client,U64(addr(timeout)),error=errno.EBUSY)
                        self.call(1,3,client,error=errno.EBUSY)
                        self.assertEqual(timeout.value,800000)
                        self.assertEqual([bytes(x) for x in (keep[1][0],keep[3],keep[4])],snapshot)
                        self.call(0,0x202,server,(U64*3)(1,0,0))
                        self.assertEqual(struct.unpack_from('<I',self.receive(server)[0],8)[0],0xb0)
                    elif case==16:
                        self.call(1,0x310,client,U64(addr(timeout)),error=errno.EBUSY)
                        self.assertEqual(timeout.value,800000)
                        self.call(0,0x202,server,(U64*3)(1,0,0))
                        self.receive(server,error=-6)
                        self.assertEqual(self.lib.exception_option(),0x02010006)
                        self.lib.detach(0);f.result(1);self.call(1,3,client)
                    elif case in (2,3,4,5,6,7,17):
                        self.lib.detach(0)
                        if f:f.result(1)
                        if keep:
                            self.assertEqual((keep[4].value,keep[3][0].actual),(0x76543210,0xffffffffffffffff))
                            self.assertEqual(keep[1][0].raw,b'\0'*16)
                        if async_case:self.async_get(client,160009,context,error=errno.ESRCH)
                        if case in (6,7):
                            self.assertLess(timeout.value,800000)
                            self.assertEqual(bits.value,0 if case==7 else 0xa5a5a5a5a5a5a5a5)
                            self.assertEqual(actual.value,0xa5a5a5a5a5a5a5a5)
                            self.assertEqual(bytes(data),b'\xa5'*48)
                        if case==17:
                            server=self.create();f,_,_=self.start_connect(client)
                            self.receive(server);session=self.session();self.call(0,0x212,client,C.c_int32(0));f.result(1)
                            self.async_get(client,160009,context,error=errno.EINVAL)
                            f,keep=self.start_invoke(client,inputs=(),outputs=(16,))
                            self.receive(server);self.reply(session,(b'new generation!!',),method=-37);f.result(1)
                            self.assertEqual(keep[1][0].raw,b'new generation!!')
                            f=self.pool.submit(self.call,1,0x310,client,U64(addr(timeout)))
                            self.receive(server);self.call(0,0x222,client,C.c_int32(0));f.result(1)
                            self.assertEqual(timeout.value,0)
                            self.call(0,1,server)
                        self.call(1,3,client)
                    else:
                        self.lib.detach(1)
                        if f:f.result(1)
                        if case==12:
                            self.async_reply(session,160009,context)
                            self.async_ack(server,160009,context,error=-6)
                            self.assertEqual(self.lib.exception_option(),0x04440000)
                        else:
                            if case==13:
                                self.call(0,0x254,session,(U64*3)(0,addr(data),8),error=errno.EINVAL)
                            if case==14:self.call(0,0x493,session,(U64*2)(0,1))
                            for i in range(4):
                                self.call(0,0x202,server,(U64*3)(1,0,0))
                                control,_=self.receive(server)
                                self.assertEqual(struct.unpack_from('<I',control,8)[0],0xa0 if i==0 else 0xb0)
                        self.call(0,5,session);self.call(0,1,server)
                self.lib.detach(0);self.lib.detach(1)
                # A new owner in the same domain verifies exact recovery.
                probe=self.create();self.call(0,1,probe)
                self.assertEqual(self.lib.bytes(0),0)

    def test_c7_fatal_scope_excludes_simple_async_and_completed_pending_disconnect(self):
        server,client,session=self.connected()
        context=self.async_submit(client,mode=0,values=(b'x',))
        self.receive(server);self.lib.detach(1)
        self.async_reply(session,160009,context,mode=0)
        self.async_ack(server,160009,context)
        self.assertEqual(self.lib.exception_option(),0)
        self.call(0,5,session);self.call(0,1,server)
        server,client,session=self.connected()
        f,_=self.start_invoke(client,inputs=(),outputs=(4,))
        self.receive(server)
        self.call(1,0x310,client,U64(0),error=errno.EBUSY)
        self.reply(session,(b'done',));f.result(1)
        self.call(0,0x202,server,(U64*3)(1,0,0))
        self.assertEqual(struct.unpack_from('<I',self.receive(server)[0],8)[0],0xb0)
        self.assertEqual(self.lib.exception_option(),0)
        self.call(1,3,client);self.call(0,1,server)

    def test_step8_many_sessions_reverse_replies_exhaustion_recovery_isolation(self):
        cfg=config();cfg.async_count=2;cfg.parameter=1;cfg.queue_size[0]=1024
        server=self.create();clients=[];sessions=[]
        for i in range(8):
            client=self.create(1,False,client_config=cfg);clients.append(client)
            f,_,_=self.start_connect(client);self.receive(server)
            sessions.append(self.session());self.call(0,0x212,client,C.c_int32(0));f.result(1)
        baseline=self.lib.bytes(0)
        futures=[self.start_invoke(client,inputs=(),outputs=(4,),method=0x810000+i) for i,client in enumerate(clients)]
        seen=set()
        for _ in clients:
            control,payload=self.receive(server)
            i=sessions.index(struct.unpack_from('<I',control,12)[0]);seen.add(i)
            self.assertEqual(struct.unpack_from('<I',payload,12)[0],0x810000+i)
        self.assertEqual(seen,set(range(8)))
        for i in reversed(range(8)):self.reply(sessions[i],(struct.pack('<I',i+100),),method=-i-1)
        for i,(f,keep) in enumerate(futures):
            f.result(1);self.assertEqual((keep[1][0].raw,keep[4].value),(struct.pack('<I',i+100),-i-1))
        for round in range(2):
            contexts=[]
            for i,client in enumerate(clients):
                contexts.append([self.async_submit(client,method=0x820000+i*2+k,values=(),index=0,bits=1) for k in range(2)])
                self.async_submit(client,error=errno.ENOSPC)
            for _ in range(16):self.receive(server)
            self.async_reply(sessions[1],0x820000,contexts[0][0],error=errno.ENOENT)
            self.async_get(clients[1],0x820000,contexts[0][0],error=errno.ENOENT)
            for n in reversed(range(16)):
                i,k=divmod(n,2)
                self.async_reply(sessions[i],0x820000+n,contexts[i][k],values=(struct.pack('<I',n+round*100),))
                self.async_ack(server,0x820000+n,contexts[i][k])
            for n in reversed(range(16)):
                i,k=divmod(n,2)
                self.assertEqual(self.async_get(clients[i],0x820000+n,contexts[i][k]),((struct.pack('<I',n+round*100),),-37))
            for i in range(8):
                data=C.create_string_buffer(struct.pack('<I',i+555));bits=U64(0);actual=U64(99);out=C.create_string_buffer(4)
                self.call(0,0x254,sessions[i],(U64*3)(0,addr(data),4))
                self.call(0,0x493,sessions[i],(U64*2)(0,2))
                self.call(1,0x491,clients[i],(U64*4)(0,3,0x21,addr(bits)))
                self.assertEqual(bits.value,3)
                self.call(1,0x252,clients[i],(U64*4)(0,addr(out),addr(actual),4))
                self.assertEqual((out.raw,actual.value),(struct.pack('<I',i+555),4))
            self.assertEqual(self.lib.bytes(0),baseline)
        # One unrelated session progresses after another client's exit.
        extra=self.create(2,False);f,_,_=self.start_connect(extra,who=2)
        self.receive(server);extra_session=self.session();self.call(0,0x212,extra,C.c_int32(0));f.result(1)
        self.lib.detach(1)
        self.call(0,0x493,extra_session,(U64*2)(0,1),error=errno.EINVAL) # extra config has no flags
        for session in sessions:self.call(0,5,session)
        self.call(2,3,extra);self.call(0,1,server);self.assertEqual(self.lib.bytes(0),0)

    def test_step57_async_reverse_completion_modes_notifications_and_retention(self):
        cfg=config();cfg.async_count=2;cfg.parameter=1
        server,client,session=self.connected(cfg);baseline=self.lib.bytes(0)
        for mode in (0,1):
            contexts=[self.async_submit(client,method,values=(b'a\0b',),mode=mode,
                      index=0 if method==24 else 0xffffffff,bits=8 if method==24 else 0)
                      for method in (160009,24)]
            self.assertNotEqual(*contexts)
            self.async_submit(client,error=errno.ENOSPC)
            for method,context in zip((160009,24),contexts):
                control,payload=self.receive(server)
                wire=struct.pack('<QIIII',0xffff100000000003,method,context,1,3)+b'a\0b'
                self.assertEqual(struct.unpack('<QIIQ',control[:24]),(len(wire),0x53 if mode==0 else 0x43,server,0))
                self.assertEqual(payload,wire+b'\xa5'*(1024-len(wire)))
                self.async_get(client,method,context,mode=mode,error=errno.EAGAIN)
            bits=U64(99)
            self.call(1,0x491,client,(U64*4)(0,8,2,addr(bits)),error=errno.EBUSY)
            self.assertEqual(bits.value,0)
            # A wrong context or server cannot complete/ack.
            self.async_reply(session,24,contexts[1]+1,mode=mode,error=errno.ENOENT)
            other_server=self.create(2,name=b'OtherAsync')
            self.call(2,0x444,other_server,U32(contexts[1]),cookie=24,error=errno.ENOENT)
            self.call(2,1,other_server)
            self.async_ack(server,160009,contexts[0])  # reply after callback return
            self.async_reply(session,24,contexts[1],mode=mode)
            self.call(1,0x491,client,(U64*4)(0,8,0x22,addr(bits)))
            self.assertEqual(bits.value,8)  # visible only after 242, before 444
            self.async_get(client,24,contexts[1],mode=mode,capacities=(5,),error=errno.EBADMSG)
            self.async_get(client,24,contexts[1],mode=mode,bad=True,error=errno.EFAULT)
            got,result=self.async_get(client,24,contexts[1],mode=mode)
            self.assertEqual((got,result),((b'answer',),-37))
            self.async_get(client,24,contexts[1],mode=mode,error=errno.ENOENT)
            self.async_ack(server,24,contexts[1])  # result retrieved inside callback
            self.async_reply(session,160009,contexts[0],values=(b'late',),mode=mode)
            self.assertEqual(self.async_get(client,160009,contexts[0],mode=mode),((b'late',),-37))
            self.assertEqual(self.lib.bytes(0),baseline)
            self.assertEqual(self.lib.requests(0),0)
        # Async does not block an independent sync round trip.
        context=self.async_submit(client)
        f,keep=self.start_invoke(client);self.receive(server);self.receive(server)
        self.reply(session,(b'ok',));f.result(1)
        self.async_ack(server,160009,context);self.async_reply(session,160009,context)
        self.async_get(client,160009,context)
        self.assertEqual(self.lib.bytes(0),baseline)

    def test_step57_async_faults_slots_wrong_session_and_peer_cleanup(self):
        cfg=config();cfg.async_count=2
        server,client,session=self.connected(cfg);baseline=self.lib.bytes(0)
        self.call(0,0x242,session,AsyncReply(0,0,0,0xffffffff,1,2,0),error=errno.ENOSYS)
        self.call(1,0x243,client,AsyncGet(0,0,1,0xffffffff,0,1,2,0),error=errno.ENOSYS)
        self.async_submit(client,context_ptr=1,error=errno.EFAULT)
        self.assertEqual(self.lib.bytes(0),baseline)
        self.async_submit(client,values=(b'x'*257,),error=errno.EMSGSIZE)
        self.async_submit(client,index=0,bits=1,error=errno.EINVAL)
        context=self.async_submit(client);self.receive(server)
        other=self.create(1,False);f,_,_=self.start_connect(other)
        self.receive(server);other_session=self.session();self.call(0,0x212,other,C.c_int32(0));f.result(1)
        self.async_reply(other_session,160009,context,error=errno.ENOENT)
        self.async_get(other,160009,context,error=errno.ENOENT)
        bad=(Data*1)(Data(1,4))
        self.call(0,0x242,session,AsyncReply(160009,context,-37,1,addr(bad),1,0),error=errno.EFAULT)
        self.async_reply(session,160009,context,values=(b'x'*257,),error=errno.EMSGSIZE)
        self.async_reply(session,160009,context)
        self.async_reply(session,160009,context,error=errno.ENOENT)
        # Disconnect cancels queued, delivered and completed contexts, even
        # when clients never retrieve or dispatchers never send 444.
        self.async_submit(client,24)
        timeout=U32(200000);closing=self.pool.submit(self.call,1,0x310,client,U64(addr(timeout)))
        self.receive(server);self.receive(server)
        self.call(0,5,session);self.call(0,0x222,client,C.c_int32(0));closing.result(1)
        self.async_ack(server,160009,context,error=errno.ENOENT)
        self.async_get(client,160009,context,error=errno.ENOENT)
        self.call(1,3,other);self.call(1,3,client);self.call(0,1,server)
        self.assertEqual(self.lib.bytes(0),0)
        for exiting in (0,1):
            for phase in ('queued','delivered','ready'):
                server,client,session=self.connected(cfg)
                context=self.async_submit(client)
                if phase!='queued':self.receive(server)
                if phase=='ready':self.async_reply(session,160009,context)
                self.lib.detach(exiting)
                if exiting==0:self.call(1,3,client)
                else:
                    if phase=='delivered':
                        self.async_reply(session,160009,context)
                        self.async_ack(server,160009,context,error=-6)
                    else:self.async_ack(server,160009,context,error=errno.ENOENT)
                    self.call(0,5,session);self.call(0,1,server)
                self.assertEqual(self.lib.bytes(1-exiting),0)

    def test_step57_async_ack_races_response_copy_and_completed_copy_survives_exit(self):
        server,client,session=self.connected();baseline=self.lib.bytes(0)
        context=self.async_submit(client);self.receive(server)
        payload=C.create_string_buffer(b'worker')
        data=(Data*1)(Data(addr(payload),6))
        a=AsyncReply(160009,context,-37,1,addr(data),1,0)
        self.lib.gate_at(addr(payload))
        f=self.pool.submit(self.call,0,0x242,session,a)
        self.wait_gate()
        self.async_ack(server,160009,context)  # cannot return copy EBUSY
        self.async_get(client,160009,context,error=errno.EAGAIN)
        self.lib.release_gate();f.result(1)
        self.assertEqual(self.async_get(client,160009,context),((b'worker',),-37))
        self.assertEqual(self.lib.bytes(0),baseline)
        context=self.async_submit(client);self.receive(server)
        self.async_reply(session,160010,context);self.async_ack(server,160009,context)
        output=C.create_string_buffer(32);buffers=(Buffer*1)(Buffer(addr(output),32,99))
        result=C.c_int32(0x76543210)
        g=AsyncGet(160010,context,addr(result),1,0,addr(buffers),1,0)
        self.lib.gate_at(addr(output))
        f=self.pool.submit(self.call,1,0x243,client,g)
        self.wait_gate();self.lib.detach(0);self.lib.release_gate();f.result(1)
        self.assertEqual((output.raw[:6],buffers[0].actual,result.value),(b'answer',6,-37))
        self.call(1,3,client);self.assertEqual(self.lib.bytes(1),0)

    def test_step57_mode12_clears_whole_word_null_wait_signal_and_death(self):
        cfg=config();cfg.parameter=1
        server,client,session=self.connected(cfg)
        bits=U64(0xa5)
        a=(U64*5)(0,1,0x12,addr(bits),0)
        f=self.pool.submit(self.call,1,0x490,client,a)
        self.wait_for_waiters(1);self.assertFalse(f.done())
        self.call(0,0x493,session,(U64*2)(0,3));f.result(1)
        self.assertEqual(bits.value,3)
        self.call(1,0x491,client,(U64*4)(0,2,2,addr(bits)),error=errno.EBUSY)
        self.assertEqual(bits.value,0)
        # Snapshot/output fault rolls back all consumed bits.
        self.call(0,0x493,session,(U64*2)(0,7))
        self.call(1,0x491,client,(U64*4)(0,1,0x12,1),error=errno.EFAULT)
        self.call(1,0x491,client,(U64*4)(0,7,1,addr(bits)))
        self.assertEqual(bits.value,7)
        self.call(1,0x491,client,(U64*4)(0,7,0x12,addr(bits)))
        f=self.pool.submit(self.call,1,0x490,client,a,error=errno.EINTR)
        self.wait_for_waiters(1);self.lib.interrupt(1,errno.EINTR);f.result(1)
        f=self.pool.submit(self.call,1,0x490,client,a,error=errno.ESRCH)
        self.wait_for_waiters(1);self.lib.detach(0);f.result(1)
        self.call(1,3,client);self.assertEqual(self.lib.bytes(1),0)

    def test_step57_blocking_message_timeout_signal_fault_retention_and_peer_death(self):
        cfg=config();cfg.queue_size[0]=1024
        server,client,session=self.connected(cfg)
        data=C.create_string_buffer(64);actual=U64(0xdeadbeef);timeout=U32(30000)
        a=(U64*5)(0,addr(data),addr(actual),64,addr(timeout))
        f=self.pool.submit(self.call,1,0x251,client,a,error=errno.EAGAIN)
        self.wait_for_waiters(1)
        for _ in range(10):self.lib.spurious(1);time.sleep(.005)
        f.result(1);self.assertEqual((actual.value,timeout.value),(0xdeadbeef,0))
        a[4]=0
        f=self.pool.submit(self.call,1,0x251,client,a)
        self.wait_for_waiters(1);send=C.create_string_buffer(b'queued-data')
        self.call(0,0x254,session,(U64*3)(0,addr(send),11));f.result(1)
        self.assertEqual((actual.value,data.raw[:11]),(11,b'queued-data'))
        self.call(0,0x254,session,(U64*3)(0,addr(send),11))
        a[3]=10;self.call(1,0x251,client,a,error=errno.EBADMSG)
        a[3]=64;a[1]=1;self.call(1,0x251,client,a,error=errno.EFAULT)
        a[1]=addr(data);self.call(1,0x251,client,a)
        f=self.pool.submit(self.call,1,0x251,client,a,error=errno.EINTR)
        self.wait_for_waiters(1);self.lib.interrupt(1,errno.EINTR);f.result(1)
        # A timeout-copy fault must retain an otherwise valid FIFO head.
        self.call(0,0x254,session,(U64*3)(0,addr(send),11));a[4]=addr(timeout)
        self.lib.fault_at(addr(timeout))
        self.call(1,0x251,client,a,error=errno.EFAULT)
        self.lib.fault_at(0);a[4]=0;self.call(1,0x251,client,a)
        f=self.pool.submit(self.call,1,0x251,client,a,error=errno.ESRCH)
        self.wait_for_waiters(1);self.lib.detach(0);f.result(1)
        self.call(1,3,client);self.assertEqual(self.lib.bytes(1),0)
        # Client death also releases a blocked receive and queued storage.
        server,client,session=self.connected(cfg)
        f=self.pool.submit(self.call,1,0x251,client,a,error=errno.ECONNRESET)
        self.wait_for_waiters(1);self.lib.detach(1);f.result(1)
        self.call(0,5,session);self.call(0,1,server)
        self.assertEqual(self.lib.bytes(0),0)

    def test_rpd_null_receivers_ignore_other_disconnect_and_wake_on_own_close(self):
        # DESIGN regression on production code, not a console errno oracle.
        # RPD retries disconnect LoginMgr, while its receive uses a persistent
        # messaging client. A domain-wide CV wake must not cancel that client.
        for ending in ('disconnect', 'client_destroy', 'session_destroy'):
            with self.subTest(ending=ending):
                server,client,session=self.connected()
                other=self.create(1,False)
                connected,_,_=self.start_connect(other)
                self.receive(server);self.session()
                self.call(0,0x212,other,C.c_int32(0));connected.result(1)
                buffers=[C.create_string_buffer(b'\xa5'*8216) for _ in range(2)]
                actuals=[U64(0xdeadbeef) for _ in buffers]
                args=[(U64*5)(0,addr(buf),addr(actual),8216,0)
                      for buf,actual in zip(buffers,actuals)]
                waiting=[self.pool.submit(self.call,1,0x251,client,a,
                                         error=errno.ECONNRESET) for a in args]
                self.wait_for_waiters(2)
                closing=self.pool.submit(self.call,1,0x310,other,U64(0))
                self.wait_for_waiters(3)
                control,_=self.receive(server)
                self.assertEqual(struct.unpack_from('<II',control,8),(3,other))
                self.call(0,0x222,other,C.c_int32(0));closing.result(1)
                self.call(1,3,other)
                self.wait_for_waiters(2)
                self.assertTrue(all(not f.done() for f in waiting))
                if ending=='disconnect':
                    closing=self.pool.submit(self.call,1,0x310,client,U64(0))
                    control,_=self.receive(server)
                    self.assertEqual(struct.unpack_from('<II',control,8),(3,client))
                    self.call(0,0x222,client,C.c_int32(0));closing.result(1)
                elif ending=='client_destroy':
                    self.call(1,3,client)
                else:
                    self.call(0,5,session)
                for f in waiting:f.result(1)
                self.assertEqual([a.value for a in actuals],[0xdeadbeef]*2)
                self.assertTrue(all(b.raw[:8216]==b'\xa5'*8216 for b in buffers))
                self.assertEqual(self.lib.waiters(1),0)
                if ending!='client_destroy':self.call(1,3,client)
                self.call(0,1,server)
                self.assertEqual((self.lib.bytes(0),self.lib.bytes(1)),(0,0))

    def test_step57_disconnect_delete_before_reply_and_reconnect_beyond_object_cap(self):
        # Same long-lived owners, >4096 sessions. No process exit may hide a
        # leak; both the ID namespace and charged bytes must return each time.
        server=self.create();client=self.create(1,False);baseline=self.lib.bytes(0)
        for n in range(4100):
            f,_,_=self.start_connect(client);self.receive(server);session=self.session()
            self.call(0,0x212,client,C.c_int32(0));f.result(1)
            timeout=U32(200000)
            f=self.pool.submit(self.call,1,0x310,client,U64(addr(timeout)))
            self.receive(server);self.call(0,5,session)
            self.assertFalse(f.done())
            self.call(0,0x222,client,C.c_int32(0));f.result(1)
            self.assertEqual(timeout.value,0)
            self.assertEqual((self.lib.objects(0),self.lib.objects(1)),(1,1))
            self.assertEqual(self.lib.bytes(0),baseline)
        # Deleted-session disconnects still close and release everything when
        # no 222 arrives: interruption, server exit, or client exit.
        # 310's pointer is an output, not the old assumed finite timeout.
        for ending in ('interrupt','server_exit','client_exit'):
            f,_,_=self.start_connect(client);self.receive(server);session=self.session()
            self.call(0,0x212,client,C.c_int32(0));f.result(1)
            status=U32(0xa5a5a5a5)
            f=self.pool.submit(self.call,1,0x310,client,U64(addr(status)),
                               error=errno.EINTR if ending=='interrupt' else errno.ESRCH if ending=='server_exit' else errno.ECONNRESET)
            self.receive(server);self.call(0,5,session)
            if ending=='interrupt':self.lib.interrupt(1,errno.EINTR)
            else:self.lib.detach(0 if ending=='server_exit' else 1)
            f.result(1)
            if ending=='interrupt':
                self.call(0,0x222,client,C.c_int32(0),error=errno.ENOENT)
                self.assertEqual(self.lib.bytes(0),baseline)
            elif ending=='server_exit':
                self.call(1,3,client);self.assertEqual(self.lib.bytes(1),0)
                server=self.create();client=self.create(1,False);baseline=self.lib.bytes(0)
        self.call(0,1,server);self.assertEqual(self.lib.bytes(0),0)

    def test_simple_and_descriptor_share_session_without_padding(self):
        server,client,session = self.connected()
        for n in (0,1,15,16,17):
            for capacity in (0,23):
                for mode in (0,1):
                    data=bytes(range(n))
                    f,keep=self.start_invoke(client,(data,),(capacity,),mode=mode)
                    control,payload=self.receive(server)
                    wire=struct.pack('<QIIIII',0xffff100000000003,101,0x22550001,1,1,n)
                    wire+=data+struct.pack('<I',capacity)
                    self.assertEqual(struct.unpack('<QIIQ',control[:24]),
                                     (len(wire)+capacity,0x8051 if mode==0 else 0x8041,session,0))
                    self.assertEqual(payload,wire+b'\0'*capacity+b'\xa5'*(1024-len(wire)-capacity))
                    answer=bytes(x^0x5a for x in data) if capacity else b''
                    self.reply(session,(answer,),method=-37,mode=mode)
                    self.assertEqual(f.result(2),0)
                    self.assertEqual(keep[4].value,-37)
                    self.assertEqual(keep[3][0].actual,len(answer))
                    self.assertEqual(keep[1][0].raw[:len(answer)],answer)

    def test_simple_fault_short_receive_excess_reply_and_retry(self):
        server,client,session=self.connected()
        f,keep=self.start_invoke(client,(b'abc',),(7,),mode=0,error=errno.EFAULT)
        self.wait_state(1,0)
        # Header + length + abc + capacity + reserved output = 42 bytes.
        self.receive(server,capacity=41,error=errno.EMSGSIZE)
        self.receive(server,control_ptr=1,error=errno.EFAULT)
        control,_=self.receive(server,capacity=42)
        self.assertEqual(struct.unpack_from('<Q',control)[0],42)
        self.reply(session,(b'12345678',),mode=0,error=errno.EMSGSIZE)
        self.reply(session,(b'123',),mode=1,error=errno.EINVAL)
        bad=(Buffer*1)(Buffer(1,7,3))
        self.call(0,0x232,session,Reply(-37,1,addr(bad),0,0),error=errno.EFAULT)
        self.lib.fault_at(keep[3][0].data)
        self.reply(session,(b'answer',),method=-37,mode=0)
        f.result(2)
        self.lib.fault_at(0)
        # Changing only mode must not consume the retained simple reply.
        keep[5].mode=1
        self.call(1,0x320,client,keep[5],error=errno.EBUSY)
        keep[5].mode=0
        self.assertEqual(self.call(1,0x320,client,keep[5]),0)
        self.assertEqual(keep[4].value,-37)
        self.assertEqual(keep[3][0].actual,6)
        self.assertEqual(keep[1][0].raw[:6],b'answer')
        # A new descriptor call works, with no phantom second delivery.
        f,keep=self.start_invoke(client,(),(),mode=1)
        self.receive(server)
        self.reply(session,())
        self.assertEqual(f.result(2),0)

    def test_simple_rejects_bad_counts_and_unknown_modes(self):
        server,client,session=self.connected()
        for inputs,outputs,mode,error in (((),(0,),0,errno.EINVAL),
                ((b'',),(),0,errno.EINVAL),((b'',b''),(0,),0,errno.EINVAL),
                ((b'',),(0,),2,errno.ENOSYS)):
            f,_=self.start_invoke(client,inputs,outputs,mode=mode,error=error)
            f.result(2)
        self.call(0,0x232,session,Reply(0,0,0,0,0),error=errno.EINVAL)
        self.assertEqual(self.lib.requests(1),0)

    def test_simple_delivered_interrupt_retry_and_peer_teardown(self):
        server,client,session=self.connected()
        f,keep=self.start_invoke(client,(b'x',),(1,),mode=0,error=errno.EINTR)
        self.receive(server)
        self.lib.interrupt(1,errno.EINTR)
        f.result(2)
        self.reply(session,(b'y',),method=-5,mode=0)
        self.assertEqual(self.call(1,0x320,client,keep[5]),0)
        self.assertEqual(keep[4].value,-5)
        f,_=self.start_invoke(client,(b'x',),(1,),mode=0,error=errno.ESRCH)
        self.receive(server)
        self.lib.detach(0)
        f.result(2)

    def test_simple_r41_shape_and_termination(self):
        server,client,session=self.connected()
        f,keep=self.start_invoke(client,(struct.pack('<I',11),),(0,),method=0,mode=0)
        control,payload=self.receive(server)
        self.assertEqual(struct.unpack('<QIIQ',control[:24]),(36,0x8051,session,0))
        self.assertEqual(payload[12:36],struct.pack('<IIIIII',0,1,1,4,11,0))
        self.reply(session,(b'',),method=-7,mode=0)
        self.assertEqual(f.result(2),0)
        self.assertEqual(keep[4].value,-7)
        self.assertEqual(keep[3][0].actual,0)
        f,_=self.start_invoke(client,(b'x',),(1,),mode=0,error=errno.ECONNRESET)
        self.receive(server)
        self.call(1,0x520,client)
        f.result(2)
        self.assertEqual(struct.unpack_from('<I',self.receive(server)[0],8)[0],0xa0)
        self.reply(session,(b'y',),mode=0,error=errno.ENOENT)

    def test_two_process_sync_matrix_and_disconnect(self):
        server,client,session=self.connected()
        self.call(0,1,server,error=errno.EBUSY)
        for count in (1,2):
            for n,length in enumerate((0,1,15,16,17)):
                inputs=tuple(bytes((j+31*i+n)%256 for j in range(length)) for i in range(count))
                future,keep=self.start_invoke(client,inputs,(length,)*count)
                control,payload=self.receive(server)
                wire=struct.pack('<QIIII',0xffff100000000003,101,0x22550001,count,count)
                wire+=b''.join(struct.pack('<I',len(x))+x for x in inputs)
                wire+=struct.pack('<'+'I'*count,*([length]*count))
                self.assertEqual(payload,wire+b'\0'*(length*count)+b'\xa5'*(1024-len(wire)-length*count))
                self.assertEqual(control,struct.pack('<QIIQ',len(wire)+length*count,0x8041,session,0)+b'\xa5'*232)
                replies=tuple(bytes((0xc0+j+7*i+n)%256 for j in range(length)) for i in range(count))
                self.reply(session,replies)
                self.assertEqual(future.result(2),0)
                self.assertEqual(keep[4].value,0x2255)
                for b,desc,x in zip(keep[1],keep[3],replies):
                    self.assertEqual(b.raw[:length],x);self.assertEqual(desc.actual,length)
        timeout=U32(1000000);args=U64(addr(timeout))
        future=self.pool.submit(self.call,1,0x310,client,args)
        control,payload=self.receive(server)
        self.assertEqual(control,struct.pack('<QIIQ',8,3,client,0)+b'\xa5'*232)
        self.assertEqual(payload,struct.pack('<Q',0xffff100000000003)+b'\xa5'*1016)
        self.call(0,0x222,client,C.c_int32(0));self.assertEqual(future.result(2),0)
        self.assertEqual(timeout.value,0)
        self.call(0,5,session,error=errno.ENOENT);self.call(1,3,client);self.call(0,1,server)

    def test_descriptor_list_size_flags_and_two_outputs_preserved(self):
        # Authored peers exercise the READ AutoMounter transport shape, not
        # its service behavior. Four is flags; the client itself supplies
        # sixteen as the list size. Neither value may be scaled or swapped.
        server,client,session=self.connected()
        for actual in (0,16,64):
            with self.subTest(actual=actual):
                data=C.create_string_buffer(struct.pack('<QII',16,4,0x5aa55aa5))
                ins=(Data*1)(Data(addr(data),16))
                windows=[C.create_string_buffer(b'P'*16+b'\xa5'*n+b'S'*16,32+n)
                         for n in (64,4)]
                outs=(Buffer*2)(*(Buffer(addr(w)+16,n,0xffffffffffffffff)
                                   for w,n in zip(windows,(64,4))))
                method=C.c_int32(0x76543210)
                invoke=Invoke(0x30022,1,2,0,addr(ins),addr(outs),addr(method),1,0)
                future=self.pool.submit(self.call,1,0x320,client,invoke)
                control,payload=self.receive(server)
                expected=(struct.pack('<QIIII',0xffff100000000003,101,0x30022,1,2)+
                          struct.pack('<I',16)+data.raw[:16]+struct.pack('<II',64,4))
                self.assertEqual(len(expected),52)
                self.assertEqual(payload,expected+b'\xa5'*(1024-len(expected)))
                self.assertEqual(struct.unpack('<QIIQ',control[:24]),(120,0x8041,session,0))
                # The original parser consumes the qword at input+0 as size,
                # u32 at +8 as flags, and two capacities after the input.
                self.assertEqual(struct.unpack_from('<QI',payload,28),(16,4))
                self.assertEqual(struct.unpack_from('<II',payload,44),(64,4))
                self.reply(session,(b'R'*actual,struct.pack('<I',0)),method=0)
                self.assertEqual(future.result(2),0)
                self.assertEqual(method.value,0)
                self.assertEqual((outs[0].actual,outs[1].actual),(actual,4))
                self.assertEqual(windows[0].raw,b'P'*16+b'R'*actual+b'\xa5'*(64-actual)+b'S'*16)
                self.assertEqual(windows[1].raw,b'P'*16+b'\0'*4+b'S'*16)
                self.assertEqual(tuple((b.data,b.capacity) for b in outs),
                                 tuple((addr(w)+16,n) for w,n in zip(windows,(64,4))))

    def test_output_prefill_is_submit_snapshot_and_unwritten_reply_round_trips(self):
        # MEASURED s27_ipmi_output_extent.expected, seq 9/10/server_input:
        # 16 input bytes, capacities 64/4, prefill at payload+52/+116.
        server,client,session=self.connected()
        for mode,capacities in ((1,(64,4)),(0,(7,)),(1,(0,3,0,2)),(0,(0,)),(1,())):
            with self.subTest(mode=mode,capacities=capacities):
                values=tuple(bytes((0x30+17*i+j)%256 for j in range(n))
                             for i,n in enumerate(capacities))
                data=struct.pack('<QII',16,4,0x5aa55aa5)
                f,keep=self.start_invoke(client,(data,),capacities,mode=mode,prefill=values)
                self.wait_state(1,0)
                # The measured shape returns unchanged client bytes. Other
                # shapes also prove later writes cannot change the snapshot.
                if capacities!=(64,4):
                    for b in keep[1]:
                        C.memset(addr(b),0xee,C.sizeof(b))
                payload=(C.c_ubyte*1024)(*([0xa5]*1024))
                control=(C.c_ubyte*256)(*([0xa5]*256))
                rx=(U64*4)(addr(payload),1024,addr(control),0)
                self.call(0,0x201,server,rx)
                wire=(struct.pack('<QIIIII',0xffff100000000003,101,0x22550001,
                                  1,len(capacities),16)+data+
                      b''.join(struct.pack('<I',n) for n in capacities))
                size=len(wire)+sum(capacities)
                self.assertEqual(struct.unpack('<QIIQ',bytes(control)[:24]),
                                 (size,0x8051 if mode==0 else 0x8041,session,0))
                self.assertEqual(bytes(payload),wire+b''.join(values)+b'\xa5'*(1024-size))
                self.assertEqual(bytes(control)[24:],b'\xa5'*232)
                if capacities==(64,4):
                    self.assertEqual((len(wire),size),(52,120))
                    self.assertEqual(bytes(payload)[52:116],values[0])
                    self.assertEqual(bytes(payload)[116:120],values[1])
                # Reply descriptors reference the receive area without a write.
                reply=(Buffer*len(capacities))()
                pos=len(wire)
                for i,n in enumerate(capacities):
                    reply[i]=Buffer(addr(payload)+pos,n,n)
                    pos+=n
                self.call(0,0x232,session,Reply(-37,len(reply),addr(reply),mode,0))
                f.result(2)
                self.assertEqual(keep[4].value,-37)
                self.assertEqual(tuple(b.actual for b in keep[3]),capacities)
                self.assertEqual(tuple(b.raw[:n] for b,n in zip(keep[1],capacities)),values)

    def test_output_prefill_fault_unwinds_submit_before_publication(self):
        server,client,session=self.connected()
        baseline=self.lib.bytes(1)
        for mode,capacities,bad in ((1,(64,4),0),(1,(64,4),1),(0,(7,),0)):
            with self.subTest(mode=mode,bad=bad):
                data=C.create_string_buffer(b'input')
                ins=Data(addr(data),5)
                windows=[C.create_string_buffer(b'P'*n,n) for n in capacities]
                outs=(Buffer*len(capacities))(*(Buffer(1 if i==bad else addr(b),n,0xdeadbeef)
                         for i,(b,n) in enumerate(zip(windows,capacities))))
                before=bytes(outs)
                method=C.c_int32(123)
                a=Invoke(7,1,len(outs),0,addr(ins),addr(outs),addr(method),mode,0)
                f=self.pool.submit(self.call,1,0x320,client,a,error=errno.EFAULT)
                f.result(2)
                self.assertEqual((method.value,bytes(outs)),(123,before))
                self.assertEqual(tuple(b.raw for b in windows),tuple(b'P'*n for n in capacities))
                self.assertEqual(self.lib.requests(0),0)
                self.assertEqual(self.lib.bytes(1),baseline)
                # No phantom queued request or busy reservation after the fault.
                self.assert_further_call(server,client,session)

    def test_output_prefill_zero_capacity_skips_inaccessible_address(self):
        server,client,session=self.connected()
        for mode,count in ((0,1),(1,3)):
            with self.subTest(mode=mode):
                ins=Data(1,0)
                outs=(Buffer*count)(*(Buffer(1,0,0xdeadbeef) for _ in range(count)))
                method=C.c_int32(123)
                a=Invoke(7,1,count,0,addr(ins),addr(outs),addr(method),mode,0)
                f=self.pool.submit(self.call,1,0x320,client,a)
                control,payload=self.receive(server)
                size=28+4*count
                self.assertEqual(struct.unpack_from('<Q',control)[0],size)
                self.assertEqual(payload[size:],b'\xa5'*(1024-size))
                self.reply(session,(b'',)*count,mode=mode)
                f.result(2)
                self.assertEqual(tuple(b.actual for b in outs),(0,)*count)

    def test_output_prefill_receive_tail_fault_retains_original_snapshot(self):
        server,client,session=self.connected()
        values=(b'P'*64,b'Q'*4)
        f,keep=self.start_invoke(client,(b'i'*16,),(64,4),prefill=values)
        self.wait_state(1,0)
        payload=(C.c_ubyte*1024)(*([0xa5]*1024))
        control=(C.c_ubyte*256)(*([0xa5]*256))
        rx=(U64*4)(addr(payload),1024,addr(control),0)
        self.lib.fault_at(addr(payload)+52)
        try:
            self.call(0,0x201,server,rx,error=errno.EFAULT)
        finally:
            self.lib.fault_at(0)
        self.assertEqual(bytes(control),b'\xa5'*256)
        self.wait_state(1,0)
        for b in keep[1]:
            C.memset(addr(b),0xee,C.sizeof(b))
        control,payload=self.receive(server)
        self.assertEqual(struct.unpack_from('<Q',control)[0],120)
        self.assertEqual(payload[52:120],b''.join(values))
        self.reply(session,values)
        f.result(2)

    def test_user4_copyouts_in_an_owned_frame_image(self):
        # MEASURED VM + READ frame geometry, not a retail transport oracle.
        # Every advertised byte belongs to this allocation. The marker at
        # list+32 models the caller's canary without corrupting a real frame.
        server,client,session=self.connected()
        for actual in (0,16,32,40,64):
            with self.subTest(actual=actual):
                arena=C.create_string_buffer(b'\xa5'*0x300,0x300)
                base=addr(arena)
                struct.pack_into('<QII',arena,0x158,16,4,0)
                ins=Data.from_buffer(arena,0x1a0)
                ins.data,ins.size=base+0x158,16
                outs=(Buffer*2).from_buffer(arena,0x170)
                outs[0]=Buffer(base+0x200,64,0xffffffffffffffff)
                outs[1]=Buffer(base+0x1fc,4,0xffffffffffffffff)
                struct.pack_into('<Q',arena,0x220,0x725349504d493034)
                before=arena.raw
                method=C.c_int32.from_buffer(arena,0x16c)
                transport=C.c_int32.from_buffer(arena,0x7c)
                invoke=Invoke(0x30022,1,2,0,addr(ins),addr(outs),addr(method),1,0)
                future=self.pool.submit(self.lib.probe,1,0x320,client,
                    C.byref(invoke),C.sizeof(invoke),C.byref(transport))
                self.receive(server)
                # Empty device count is application data. The server still
                # supplies its explicit descriptor lengths independently.
                answer=bytes(0x40+i for i in range(64))
                data=C.create_string_buffer(answer,64)
                count=U32(0)
                reply=(Buffer*2)(Buffer(addr(data),64,actual),Buffer(addr(count),4,4))
                self.call(0,0x232,session,Reply(0,2,addr(reply),1,0))
                self.assertEqual(future.result(2),0)
                expected=bytearray(before)
                expected[0x200:0x200+actual]=answer[:actual]
                for off,value,width in ((0x180,actual,8),(0x198,4,8),
                        (0x1fc,0,4),(0x16c,0,4),(0x7c,0,4)):
                    expected[off:off+width]=value.to_bytes(width,'little')
                self.assertEqual(arena.raw,expected)
                self.assertEqual(arena.raw[0x240:0x250],before[0x240:0x250])
                self.assertEqual(arena.raw[0x220:0x228]==before[0x220:0x228],actual<=32)
                self.assertEqual(arena.raw[0x228:0x240]==before[0x228:0x240],actual<=40)

    def test_console_record_windows_byte_for_byte(self):
        fixtures=console_records('s22_ipmi_all.app.expected')
        kinds=[struct.unpack_from('<I',c,8)[0] for c,p in fixtures]
        self.assertTrue({1,3,0x8041,0xb0,0xa0} <= set(kinds))
        server,client=self.create(),self.create(1,False)
        f,_,_=self.start_connect(client)
        self.assertIn(normalized_record(*self.receive(server)),fixtures)
        session=self.session();self.call(0,0x212,client,C.c_int32(0));f.result(2)
        for n,length in enumerate((0,1,15,16,17)):
            ins=tuple(bytes((j+31*i+n)%256 for j in range(length)) for i in range(2))
            # The retail peer prefills its output buffers with 0xa5 too.
            f,keep=self.start_invoke(client,ins,(length,length),prefill=(b'\xa5'*length,)*2)
            self.assertIn(normalized_record(*self.receive(server)),fixtures)
            self.reply(session,(b'x'*length,b'y'*length));f.result(2)
        self.call(1,0x520,client)
        self.assertIn(normalized_record(*self.receive(server)),fixtures)
        timeout=U32(1000000);a=U64(addr(timeout))
        f=self.pool.submit(self.call,1,0x310,client,a)
        self.assertIn(normalized_record(*self.receive(server)),fixtures)
        self.call(0,0x222,client,C.c_int32(0));f.result(2)
        self.call(0,0x202,server,(U64*3)(1,0,0))
        self.assertIn(normalized_record(*self.receive(server)),fixtures)

    def test_missing_stale_native_and_unknown(self):
        client=self.create(1,False)
        hs,timeout=C.c_int32(123),U32(10000)
        args=(U64*4)(0,0,addr(hs),addr(timeout))
        start=time.monotonic();self.call(1,0x400,client,args,error=errno.EAGAIN)
        self.assertGreaterEqual(time.monotonic()-start,.005)
        self.assertEqual((hs.value,timeout.value),(123,0))
        self.call(1,3,client);self.call(1,3,client,error=errno.ENOENT)
        self.call(1,0x467,client,U64(0),error=errno.ENOENT)
        self.lib.native(2);self.call(2,0,args=(U64*3)(),error=errno.ENOSYS)
        for op in (0x11,0x12d,0xdead):
            self.call(0,op,error=errno.ENOSYS)

    def test_peer_proc_type_uses_client_image_and_four_byte_output(self):
        # ASSUMED policy values, not retail measurements. A privileged
        # server must not make its default/title client privileged.
        for client_title,server_title in ((1,0),(0,1)):
            with self.subTest(client_title=client_title):
                self.lib.title_profile(0,server_title)
                self.lib.title_profile(1,client_title)
                server,client,session=self.connected()
                out=(U32*3)(0xa5a5a5a5,0xcccccccc,0x5a5a5a5a)
                self.call(0,0x464,session,U64(addr(out)+4))
                self.assertEqual(list(out),[0xa5a5a5a5,1-client_title,0x5a5a5a5a])
                # An existing owner's identity stays tied to that image.
                self.lib.title_profile(1,1-client_title)
                self.call(0,0x464,session,U64(addr(out)+4))
                self.assertEqual(out[1],1-client_title)
                self.lib.detach(0);self.lib.detach(1)

    def test_peer_proc_type_owner_kind_domain_and_faults(self):
        self.lib.title_profile(1,1)
        server,client,session=self.connected()
        out=U64(0xa5a5a5a5a5a5a5a5)
        args=U64(addr(out))
        for who,kid,error in ((1,session,errno.EPERM),(0,server,errno.EINVAL),
                              (1,client,errno.EINVAL),(0,0xffffffff,errno.ENOENT)):
            self.call(who,0x464,kid,args,error=error)
            self.assertEqual(out.value,0xa5a5a5a5a5a5a5a5)
        self.lib.jail(2,2)
        self.call(2,0x464,session,args,error=errno.ENOENT)
        self.call(0,0x464,session,args,size=7,error=errno.EINVAL)
        result=C.c_int32(0x76543210)
        self.assertEqual(self.lib.probe(0,0x464,session,1,8,C.byref(result)),errno.EFAULT)
        self.assertEqual(result.value,0x76543210)
        self.call(0,0x464,session,U64(1),error=errno.EFAULT)
        self.lib.fault_at(addr(out))
        self.call(0,0x464,session,args,error=errno.EFAULT)
        self.assertEqual(out.value,0xa5a5a5a5a5a5a5a5)
        self.lib.fault_at(0)
        self.call(0,0x464,session,args,result_ptr=C.cast(1,C.POINTER(C.c_int32)),error=errno.EFAULT)
        # The getter can publish its value before a final result fault,
        # but consumes no transport state. Retry and a real method work.
        self.assertEqual(out.value,0xa5a5a5a500000000)
        self.call(0,0x464,session,args)
        f,keep=self.start_invoke(client)
        self.receive(server);self.reply(session,(b'normal',));f.result(2)
        self.assertEqual(keep[1][0].raw[:6],b'normal')
        self.lib.detach(1)
        self.call(0,0x464,session,args,error=errno.ENOENT)

    def test_peer_proc_type_snapshot_survives_client_exit_during_copy(self):
        self.lib.title_profile(1,0)
        _,_,session=self.connected()
        out=(U32*2)(0xcccccccc,0x5a5a5a5a)
        args=U64(addr(out))
        self.lib.gate_at(addr(out))
        f=self.pool.submit(self.call,0,0x464,session,args)
        self.wait_gate()
        self.lib.detach(1)
        self.lib.release_gate();f.result(2)
        self.assertEqual(list(out),[1,0x5a5a5a5a])
        # Detach models exec/exit: the new owner snapshots the new image.
        self.lib.detach(0)
        self.lib.title_profile(1,1)
        _,_,new_session=self.connected()
        self.assertNotEqual(session,new_session)
        self.call(0,0x464,new_session,args)
        self.assertEqual(list(out),[0,0x5a5a5a5a])
        self.call(0,0x464,session,args,error=errno.ENOENT)

    def test_step46_remaining_unresolved_preserves_live_connection(self):
        # Uncaptured operations retain ENOSYS and cannot disturb a real reply.
        server,client,session=self.connected()
        baseline=self.lib.bytes(0)
        data=C.create_string_buffer(b'\xa5'*64)
        actual,bits,timeout=U64(0xabcdef0123456789),U64(0xabcdef0123456789),U32(200000)
        cases=[(1,client,0x492,24),
               (0,session,0x255,4),(0,session,0x456,40),(0,session,0x457,32)]
        for who,kid,op,size in cases:
            for index in (0,1,31,32,0xffffffff):
                args=(U64*5)(index,addr(data),addr(actual),8,addr(timeout))
                if op in (0x490,0x491):
                    args[1:4]=3,0x22,addr(bits)
                elif op==0x492:
                    args[1:3]=3,addr(bits)
                elif op==0x493:
                    args[1]=3
                elif op in (0x253,0x254):
                    args[2:4]=8,addr(timeout)
                with self.subTest(op=hex(op),index=index):
                    before=bytes(args)
                    self.call(who,op,kid,args,size=size,error=errno.ENOSYS)
                    self.assertEqual(bytes(args),before)
                    self.assertEqual(data.raw,b'\xa5'*64+b'\0')
                    self.assertEqual((actual.value,bits.value,timeout.value),
                                     (0xabcdef0123456789,0xabcdef0123456789,200000))
                    self.assertEqual(self.lib.bytes(0),baseline)
                    self.assertEqual(self.lib.requests(0),0)
        f,keep=self.start_invoke(client,(b'peer',),(8,))
        self.receive(server)
        self.reply(session,(b'real',),method=-37)
        f.result(2)
        self.assertEqual(keep[1][0].raw[:4],b'real')
        self.assertEqual(keep[4].value,-37)
        self.call(1,3,client)
        self.call(0,5,session,error=errno.ENOENT)
        self.call(0,1,server)

    def c46_pair(self):
        cfg=config();cfg.queues=2;cfg.queue_size[0]=cfg.queue_size[1]=16384
        cfg.parameter=7;cfg.async_count=cfg.async_input=cfg.async_output=0
        server,client,session=self.connected(cfg)
        other=self.create(1,False,client_config=cfg)
        future,hs,_=self.start_connect(other)
        self.receive(server);second=self.session();self.call(0,0x212,other,C.c_int32(0))
        future.result(2);self.assertEqual(hs.value,0)
        return server,(client,other),(session,second)

    def c46_flag(self,clients,sessions,k,index,mask,mode,op=0x491,error=0,budget=0):
        bits,timeout=U64(0xa5a5a5a5a5a5a5a5),U32(budget)
        a=(U64*5)(index,mask,mode,addr(bits),addr(timeout))
        self.call(0 if op==0x493 else 1,op,sessions[k] if op==0x493 else clients[k],a,
                  size=16 if op==0x493 else 32 if op==0x491 else 40,error=error)
        self.assertLessEqual(timeout.value,budget)
        return bits.value,timeout.value

    def test_c46_reference_sequence_1_through_87(self):
        # Same lifecycle, config, operation order, modes, sizes and sentinels.
        # Public wrapper translation is independently checked by the VM replay.
        server,clients,sessions=self.c46_pair()  # seq 1–11
        sent=0xa5a5a5a5a5a5a5a5
        def flag(k,index,mask,mode,expected,error=0,op=0x491,budget=0):
            bits,left=self.c46_flag(clients,sessions,k,index,mask,mode,op,error,budget)
            self.assertEqual(bits,expected)
            return left
        for i,mode in enumerate((1,2,0x21,0x22)):  # seq 12–35
            flag(0,i,3,mode,0,errno.EBUSY)
            flag(0,i,3,0,sent,op=0x493)
            flag(0,i,1,mode,3)
            flag(0,i,1,mode,3 if i<2 else 2,0 if i<2 else errno.EBUSY)
            flag(0,i,2,1,3 if i<2 else 2)
            flag(1,i,3,2,0,errno.EBUSY)
        for i,mode in enumerate((1,2,0x21,0x22)):  # seq 36–47
            k=1 if i==1 else 0;index=4 if i<2 else i+3
            flag(k,index,1,0,sent,op=0x493)
            flag(k,index,3,mode,1,0 if i&1 else errno.EBUSY)
            flag(k,index,3,mode,0 if i==3 else 1,0 if i==1 else errno.EBUSY)
        flag(1,5,8,2,0,errno.EBUSY)  # seq 48
        for index,mode in ((5,0x21),(6,0x22)):  # seq 49–50
            self.assertLessEqual(flag(1,index,0x100,mode,0,errno.EAGAIN,0x490,100000),1000)
        flag(1,1,0x200,0,sent,op=0x493)  # seq 51
        self.assertGreater(flag(1,1,0x200,0x21,0x200,op=0x490,budget=200000),0)
        flag(1,1,0x200,1,0,errno.EBUSY)  # seq 53
        for index,mode in ((5,0x21),(6,0x22)):  # seq 54–59
            f=self.pool.submit(self.c46_flag,clients,sessions,1,index,0x100,mode,0x490,0,200000)
            self.wait_for_waiters(1)
            flag(1,index,0x100,0,sent,op=0x493)
            bits,left=f.result(1);self.assertEqual(bits,0x100);self.assertGreater(left,0)
            flag(1,index,0x100,1,0,errno.EBUSY)
        # seq 60–62: host CV wait enrollment, no assumed winning thread.
        outputs=[U64(sent),U64(sent)];timeouts=[U32(200000),U32(200000)]
        args=[(U64*5)(0,8,0x21,addr(outputs[i]),addr(timeouts[i])) for i in range(2)]
        results=[C.c_int32(0x76543210),C.c_int32(0x76543210)]
        fs=[self.pool.submit(self.lib.probe_thread,1,3000+i,0x490,clients[1],C.byref(args[i]),40,C.byref(results[i])) for i in range(2)]
        self.wait_for_waiters(2);flag(1,0,8,0,sent,op=0x493)
        errors=[f.result(1) for f in fs];self.assertEqual(sorted(errors),[0,errno.EAGAIN])
        for i,e in enumerate(errors):
            self.assertEqual(outputs[i].value,0 if e else 8)
            self.assertEqual(results[i].value,0x76543210 if e else 0)
        def payload(n,sequence):
            return bytes((sequence>>(8*i) if n>=4 and i<4 else sequence+17*i)&255 for i in range(n))
        def send(n,sequence,op=0x254):
            data=C.create_string_buffer(payload(n,sequence));timeout=U32(100000 if op==0x253 else 0)
            a=(U64*4)(0,addr(data),n,addr(timeout))
            self.call(0,op,sessions[0],a,size=24 if op==0x254 else 32)
            self.assertEqual(timeout.value,100000 if op==0x253 else 0)
        def receive(n,sequence=0,k=0,index=0,error=0):
            data=(C.c_ubyte*1280)(*([0xa5]*1280));actual=U64(sent)
            a=(U64*4)(index,addr(data),addr(actual),n)
            self.call(1,0x252,clients[k],a,error=error)
            self.assertEqual(actual.value,sent if error else n)
            if not error:self.assertEqual(bytes(data[:n]),payload(n,sequence))
            self.assertEqual(bytes(data[n:]),b'\xa5'*(1280-n))
        receive(8,error=errno.EAGAIN)  # seq 63
        sizes=(8,20,32,48,1,15,16,17)
        for i,n in enumerate(sizes):send(n,i+1,0x253 if i>=6 else 0x254)  # 64–71
        receive(48,index=1,error=errno.EAGAIN);receive(48,k=1,error=errno.EAGAIN)  # 72–73
        for i,n in enumerate(sizes):receive(n,i+1)  # 74–81
        send(17,0x60);receive(16,error=errno.EBADMSG);receive(17,0x60)  # 82–84
        receive(128,error=errno.EAGAIN)  # 85/86: one call, duplicated report
        send(17,0x61)  # 87; teardown must free a retained message
        for c in clients:self.call(1,3,c)
        for s in sessions:self.call(0,5,s,error=errno.ENOENT)
        self.call(0,1,server)
        self.assertEqual(self.lib.bytes(0),0)

    def wait_for_waiters(self,n):
        end=time.monotonic()+1
        while self.lib.waiters(1)<n and time.monotonic()<end:time.sleep(.001)
        self.assertGreaterEqual(self.lib.waiters(1),n)

    def test_c46_design_copy_reservations_bounds_and_teardown(self):
        # DESIGN, not retail evidence: fault rollback, quota/copy bounds,
        # zero/full unsupported behavior, and closing during an unlocked copy.
        server,clients,sessions=self.c46_pair();baseline=self.lib.bytes(0)
        data=C.create_string_buffer(b'owned-17-bytes!!!?');actual=U64(123)
        tx=(U64*3)(0,addr(data),17);rx=(U64*4)(0,addr(data),addr(actual),17)
        self.call(0,0x254,sessions[0],tx)
        stored=self.lib.bytes(0);self.assertGreater(stored,baseline)
        rx[1]=1;self.call(1,0x252,clients[0],rx,error=errno.EFAULT)
        rx[1]=addr(data);rx[2]=1;self.call(1,0x252,clients[0],rx,error=errno.EFAULT)
        rx[2]=addr(actual);self.call(1,0x252,clients[0],rx,result_ptr=C.cast(1,C.POINTER(C.c_int32)),error=errno.EFAULT)
        self.assertEqual(self.lib.bytes(0),stored)
        self.call(1,0x252,clients[0],rx);self.assertEqual(actual.value,17)
        self.assertEqual(self.lib.bytes(0),baseline)
        for n,error in ((0,errno.ENOSYS),(1024*1024+1,errno.EINVAL),(16384,errno.ENOSYS)):
            self.call(0,0x254,sessions[0],(U64*3)(0,1,n),error=error)
            self.assertEqual(self.lib.bytes(0),baseline)
        self.call(0,0x254,sessions[0],(U64*3)(0,1,17),error=errno.EFAULT)
        self.assertEqual(self.lib.bytes(0),baseline)
        self.c46_flag(clients,sessions,0,0,3,0,0x493)
        bits=U64(0);a=(U64*4)(0,1,0x21,1)
        self.call(1,0x491,clients[0],a,error=errno.EFAULT)
        self.assertEqual(self.c46_flag(clients,sessions,0,0,1,1)[0],3)
        self.c46_flag(clients,sessions,0,7,1,1,error=errno.EINVAL)
        self.c46_flag(clients,sessions,0,0,1,0x31,error=errno.ENOSYS)
        self.call(1,0x490,clients[0],(U64*5)(0,1,1,addr(bits),0))
        self.call(0,0x254,sessions[0],tx)
        self.lib.gate_at(addr(data))
        f=self.pool.submit(self.call,1,0x252,clients[0],rx)
        end=time.monotonic()+1
        while not self.lib.gate_waiting() and time.monotonic()<end:time.sleep(.001)
        self.assertTrue(self.lib.gate_waiting())
        self.call(1,0x252,clients[0],rx,error=errno.EBUSY)
        self.call(1,3,clients[0]);self.lib.release_gate();f.result(1)
        # The in-flight copy pins storage, then releases it after close.
        self.call(0,5,sessions[0],error=errno.ENOENT);self.call(1,3,clients[1]);self.call(0,5,sessions[1],error=errno.ENOENT);self.call(0,1,server)
        self.assertEqual(self.lib.bytes(0),0)

    def test_c46_design_wait_deadline_and_disconnect(self):
        server,clients,sessions=self.c46_pair()
        f=self.pool.submit(self.c46_flag,clients,sessions,1,0,8,0x21,0x490,errno.ECONNRESET,200000)
        self.wait_for_waiters(1)
        # Complete the existing 310/201/222 disconnect while flag wait sleeps.
        timeout=U32(200000);disc=U64(addr(timeout))
        closing=self.pool.submit(self.call,1,0x310,clients[1],disc)
        control,_=self.receive(server);self.assertEqual(struct.unpack_from('<I',control,8)[0],3)
        self.call(0,0x222,clients[1],C.c_int32(0));closing.result(1);f.result(1)
        # Spurious wakeups cannot restart the absolute timeout.
        f=self.pool.submit(self.c46_flag,clients,sessions,0,6,0x800,0x21,0x490,errno.EAGAIN,40000)
        self.wait_for_waiters(1)
        for _ in range(15):time.sleep(.005);self.lib.spurious(1)
        self.assertTrue(f.done());self.assertEqual(f.result(1)[0],0)

    def test_c46_zero_masks_preserve_canaries_and_flag_state(self):
        server,clients,sessions=self.c46_pair()
        self.c46_flag(clients,sessions,0,0,3,0,0x493)
        for op in (0x490,0x491,0x493):
            for mode in ((1,2,0x21,0x22) if op!=0x493 else (0,)):
                with self.subTest(op=hex(op),mode=mode):
                    bits=(U64*3)(0x11223344,0xa5a5a5a5a5a5a5a5,0x55667788)
                    timeout=(U32*3)(0x11223344,200000,0x55667788)
                    result=(C.c_int32*3)(0x11223344,0x76543210,0x55667788)
                    a=(U64*5)(0,0,mode,addr(bits)+8,addr(timeout)+4)
                    snapshots=[bytes(x) for x in (bits,timeout,result,a)]
                    self.call(0 if op==0x493 else 1,op,
                              sessions[0] if op==0x493 else clients[0],a,
                              size=16 if op==0x493 else 32 if op==0x491 else 40,
                              error=errno.ENOSYS,
                              result_ptr=C.cast(addr(result)+4,C.POINTER(C.c_int32)))
                    self.assertEqual([bytes(x) for x in (bits,timeout,result,a)],snapshots)
                    self.assertEqual(self.c46_flag(clients,sessions,0,0,3,1)[0],3)
        # Rejection precedes reading even a faulting timeout/output pointer.
        self.call(1,0x490,clients[0],(U64*5)(0,0,0x21,1,1),error=errno.ENOSYS)

    def test_c46_signal_and_exit_with_wait_and_queued_messages_release_storage(self):
        for exiting in (0,1):
            with self.subTest(exiting=exiting):
                server,clients,sessions=self.c46_pair()
                data=C.create_string_buffer(b'queued')
                self.call(0,0x254,sessions[0],(U64*3)(0,addr(data),6))
                pending=self.pool.submit(self.c46_flag,clients,sessions,0,0,8,0x21,
                                         0x490,errno.EINTR,1000000)
                self.wait_for_waiters(1);self.lib.interrupt(1,errno.EINTR)
                self.assertEqual(pending.result(1)[0],0)
                pending=self.pool.submit(self.c46_flag,clients,sessions,0,0,8,0x21,
                                         0x490,errno.ESRCH if exiting==0 else errno.ECONNRESET,1000000)
                self.wait_for_waiters(1);self.lib.detach(exiting);pending.result(1)
                if exiting==0:
                    self.call(1,0x252,clients[0],(U64*4)(0,addr(data),1,6),error=errno.ENOTCONN)
                    for kid in clients:self.call(1,3,kid)
                else:
                    self.call(0,0x493,sessions[0],(U64*2)(0,8))
                    self.call(0,0x254,sessions[0],(U64*3)(0,addr(data),6),error=errno.EINVAL)
                    for kid in sessions:self.call(0,5,kid)
                    self.call(0,1,server)
                self.assertEqual(self.lib.bytes(1-exiting),0)

    def test_zero_discovery_and_finite_error_channels(self):
        client=self.create(1,False,name=b'missing')
        hs=C.c_int32(123);timeout=U32(0)
        a=(U64*4)(0,0,addr(hs),addr(timeout))
        self.assertEqual(self.call(1,0x400,client,a,error=errno.ESRCH),-1)
        self.assertEqual((hs.value,timeout.value),(123,0))
        for budget in (20000,200000):
            timeout.value=budget
            self.assertEqual(self.call(1,0x400,client,a,error=errno.EAGAIN),-1)
            self.assertEqual((hs.value,timeout.value),(123,0))
        self.call(1,3,client)

    def test_pending_null_discovery_destroy_busy_then_real_accept(self):
        client=self.create(1,False)
        f,hs,_=self.start_connect(client,timeout_us=None)
        # No server/connection/request exists yet. Destroy must still be busy.
        end=time.monotonic()+2
        while not self.lib.waiters(1) and time.monotonic()<end:
            time.sleep(.001)
        self.assertGreater(self.lib.waiters(1),0)
        self.assertEqual(self.call(1,3,client,error=errno.EBUSY),-1)
        self.assertFalse(f.done());self.assertEqual(hs.value,0x76543210)
        self.call(1,0x400,client,(U64*4)(0,0,addr(hs),0),error=errno.EBUSY)
        server=self.create()
        self.receive(server);session=self.session()
        self.assertFalse(f.done())
        self.call(0,0x212,client,C.c_int32(0))
        self.assertEqual(f.result(2),0);self.assertEqual(hs.value,0)
        self.call(0,5,session);self.call(1,3,client);self.call(0,1,server)

    def test_zero_published_waits_for_delayed_accept_or_rejection(self):
        server=self.create()
        for answer in (0,-7):
            client=self.create(1,False)
            f,hs,timeout=self.start_connect(client,timeout_us=0)
            self.wait_state(0,0)
            time.sleep(.12)  # ASSUMED zero acceptance wait, unlike zero discovery.
            self.assertFalse(f.done())
            self.receive(server)
            session=self.session() if answer==0 else None
            self.assertEqual(self.call(1,3,client,error=errno.EBUSY),-1)
            self.call(0,0x212,client,C.c_int32(answer))
            self.assertEqual(f.result(2),0)
            self.assertEqual((hs.value,timeout.value),(answer,0))
            if session is not None:self.call(0,5,session)
            self.call(1,3,client)
        self.call(0,1,server)

    def test_finite_connect_expiry_removes_delivery_and_busy_state(self):
        server=self.create();client=self.create(1,False)
        f,hs,timeout=self.start_connect(client,timeout_us=50000,error=errno.EAGAIN)
        received=self.pool.submit(self.receive,server)
        try:
            received.result(2)
        except concurrent.futures.TimeoutError:
            # Expiry can remove the record before the dispatcher runs.
            # Detach wakes that receive so executor teardown can finish.
            self.lib.detach(0)
            concurrent.futures.wait((received,),timeout=2)
            self.fail('connect record was not delivered before expiry')
        session=self.session()
        # ASSUMED finite deadline covers acceptance too; late reply is stale.
        self.assertEqual(f.result(2),-1)
        self.assertEqual((hs.value,timeout.value),(0x76543210,0))
        self.call(0,0x212,client,C.c_int32(0),error=errno.ENOENT)
        self.call(0,5,session,error=errno.ENOENT);self.call(1,3,client);self.call(0,1,server)

    def test_connect_expiry_timeout_copyout_fault(self):
        for published in (False,True):
            with self.subTest(published=published):
                server=self.create(name=b'OpStep1IPMI' if published else b'other')
                client=self.create(1,False)
                f,hs,timeout=self.start_connect(client,timeout_us=200000,error=errno.EFAULT)
                self.wait_waiters(1)  # timeout was read; discovery/acceptance now sleeps
                self.lib.fault_at(addr(timeout))  # writable mapping disappears
                try:
                    f.result(2)
                    self.assertEqual((hs.value,timeout.value),(0x76543210,200000))
                    self.assertEqual(self.lib.requests(0),0)
                    self.call(1,3,client)  # copy fault releases the connect reservation
                    self.call(0,1,server)
                finally:
                    self.lib.fault_at(0)

    def test_nonzero_connect_packing_and_owner_local_handler(self):
        handler=0xffff200000001234
        cfg=config();cfg.parameter=8;cfg.flags=1
        cfg.queues=2;cfg.queue_size[1]=128
        server=self.create(handler=handler)
        client=self.create(1,False,client_config=cfg)
        f,hs,_=self.start_connect(client,timeout_us=0)
        control,payload=self.receive(server)
        expected=bytearray(0x154)
        struct.pack_into('<I',expected,0,101)
        expected[8:0x38]=bytes(cfg)[8:0x38]
        struct.pack_into('<III',expected,0x38,8,1,2)
        expected[0x48:0x148]=bytes(cfg)[0x40:0x140]
        self.assertEqual(payload,expected+b'\xa5'*(1024-len(expected)))
        self.assertEqual(struct.unpack('<QIIQ',control[:24]),(0x154,1,client,handler))
        session=self.session();self.call(0,0x212,client,C.c_int32(0));f.result(2)
        f,keep=self.start_invoke(client,(),(),method=0xaa120012)
        control,payload=self.receive(server)
        self.assertEqual(struct.unpack('<QIIQ',control[:24]),(24,0x8041,session,handler))
        self.assertEqual(struct.unpack_from('<Q',payload)[0],0xffff100000000003)
        self.reply(session,(),method=-9);f.result(2)
        self.assertEqual(keep[4].value,-9)
        self.call(1,0x520,client)
        control,_=self.receive(server)
        self.assertEqual(struct.unpack('<QIIQ',control[:24]),(8,0xa0,session,handler))
        timeout=U32(1000000)
        f=self.pool.submit(self.call,1,0x310,client,U64(addr(timeout)))
        control,_=self.receive(server)
        self.assertEqual(struct.unpack('<QIIQ',control[:24]),(8,3,client,handler))
        self.call(0,0x222,client,C.c_int32(0));f.result(2)

    def test_connect_busy_through_handshake_copyout(self):
        server=self.create();client=self.create(1,False)
        f,hs,_=self.start_connect(client,timeout_us=0)
        self.receive(server);session=self.session()
        self.lib.gate_at(addr(hs))
        self.call(0,0x212,client,C.c_int32(0));self.wait_gate()
        self.assertEqual(self.call(1,3,client,error=errno.EBUSY),-1)
        self.assertFalse(f.done())
        self.lib.release_gate();f.result(2)
        self.call(0,5,session);self.call(1,3,client);self.call(0,1,server)

    def test_two_endpoints_eight_dispatchers_keep_callback_and_session_identity(self):
        servers=[self.create(name=name,handler=0xffff200000000000+i)
                 for i,name in enumerate((b'SceOwnApp',b'SceOwnApp2'))]
        cfg=config();cfg.parameter=8;cfg.flags=1
        clients=[self.create(i+1,False,name=name,client_config=cfg)
                 for i,name in enumerate((b'SceOwnApp',b'SceOwnApp2'))]

        def dispatch(index):
            payload=(C.c_ubyte*1024)();control=(C.c_ubyte*256)();r=C.c_int32(123)
            a=(U64*4)(addr(payload),1024,addr(control),0)
            e=self.lib.probe_thread(0,3000+index,0x201,servers[index//4],
                                    C.byref(a),32,C.byref(r))
            self.assertEqual((e,r.value),(0,0))
            return bytes(control),bytes(payload)

        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as workers:
            receives=[workers.submit(dispatch,i) for i in range(8)]
            try:
                self.wait_waiters(8)
                connects=[self.start_connect(client,who=i+1,timeout_us=0)
                          for i,client in enumerate(clients)]
                completed=set();sessions=[]
                end=time.monotonic()+2
                while len(completed)<2 and time.monotonic()<end:
                    for index,f in enumerate(receives):
                        if index in completed or not f.done():continue
                        c,p=f.result();endpoint=index//4
                        self.assertEqual(struct.unpack('<QIIQ',c[:24]),
                            (0x154,1,clients[endpoint],0xffff200000000000+endpoint))
                        self.assertEqual(struct.unpack_from('<Q',p,0x148)[0],0)
                        sc=(U64*2)(16,0x22553355)
                        a=(U64*2)(0xffff100000000100+endpoint,addr(sc));r=C.c_int32(-1)
                        self.assertEqual(self.lib.probe_thread(0,3000+index,4,U32(-1),
                            C.byref(a),16,C.byref(r)),0)
                        self.call(0,0x212,clients[endpoint],C.c_int32(0))
                        sessions.append(r.value)
                        completed.add(index)
                    time.sleep(.001)
                self.assertEqual(len(completed),2)
                for f,hs,_ in connects:
                    self.assertEqual(f.result(2),0);self.assertEqual(hs.value,0)
                for session in sessions:self.call(0,5,session)
            finally:
                # Wake and drain each remaining receiver, without coalescing wakes.
                for server in servers:
                    for _ in range(3):
                        before=sum(f.done() for f in receives)
                        self.call(0,0x202,server,(U64*3)(1,0,0))
                        end=time.monotonic()+2
                        while sum(f.done() for f in receives)==before and time.monotonic()<end:
                            time.sleep(.001)
                if not all(f.done() for f in receives):self.lib.detach(0)
                for f in receives:f.result(2)

    def diag(self):
        pid, kid, size, record = C.c_int(), U32(), C.c_size_t(), (U64*8)()
        fired = self.lib.diag(C.byref(pid), C.byref(kid), C.byref(size), record)
        return fired, pid.value, kid.value, size.value, list(record)

    def test_diag_event_0x10_is_traced_without_state(self):
        """op 0x10: event id in kid (S22 READ), 64-byte record as in the VM trace
        (op-mol.10). Accepted with result 0, traced through SDT, no object state."""
        # Shape seen from SysCore (S24 r14): server KID, local address, 0x7100, zeros.
        words = (U64*8)(1,0x880012cd0,0x7100,0,0,0,0,0xffffffffffffffff)
        self.assertEqual(self.call(3,0x10,0x1f00,words),0)
        self.assertEqual(self.diag(),(1,103,0x1f00,64,list(words)))
        self.assertFalse(self.lib.owner(3),'a diagnostic event must not create IPMI state')
        self.assertEqual(self.call(3,0x10,0x1f01,None,0),0)
        self.assertEqual(self.diag(),(2,103,0x1f01,0,[0]*8))
        # Malformed sizes and faults: no probe, result32 untouched.
        for n in (8,24,63,65,128):
            self.call(3,0x10,0x1f00,words,n,error=errno.EINVAL)
        self.call(3,0x10,0x1f00,None,64,error=errno.EFAULT)
        self.call(3,0x10,0x1f00,words,error=errno.EFAULT,result_ptr=C.POINTER(C.c_int32)())
        self.assertEqual(self.diag()[0],2)
        self.assertFalse(self.lib.owner(3))
        # kid is an event id, not an object: a server with that KID is untouched.
        server=self.create(3)
        self.assertEqual(self.call(3,0x10,server,words),0)
        self.call(3,1,server);self.call(3,1,server,error=errno.ENOENT)
        self.lib.native(4);self.call(4,0x10,0x1f00,words,error=errno.ENOSYS)
        self.assertEqual(self.diag()[0],3)

    def test_pending_session_send_is_hidden_until_successful_answer(self):
        # READ userspace sends from onNewClient before 212, and drains after
        # connect returns. Host evidence checks our ASSUMED visibility rule.
        for send_op in (0x253, 0x254):
            with self.subTest(send_op=hex(send_op)):
                server,client=self.create(),self.create(1,False)
                future,hs,_=self.start_connect(client,timeout_us=None)
                self.receive(server);session=self.session()
                baseline=self.lib.bytes(0)
                tx=C.create_string_buffer(b'login')
                send=(U64*4)(0,addr(tx),5,0)
                rx=C.create_string_buffer(16);actual=U64(0xdeadbeef)
                recv=(U64*5)(0,addr(rx),addr(actual),16,0)
                self.call(0,send_op,session,send)
                charge=self.lib.bytes(0)-baseline
                self.assertGreater(charge,5)
                self.assertFalse(future.done())
                for op in (0x251,0x252):
                    self.call(1,op,client,recv,error=errno.ENOTCONN)
                self.assertEqual((rx.raw,actual.value),(b'\0'*16,0xdeadbeef))
                # Existing admission and copy-failure accounting still apply.
                self.call(0,send_op,session,(U64*4)(1,addr(tx),5,0),error=errno.EINVAL)
                self.call(0,send_op,session,(U64*4)(0,addr(tx),64,0),error=errno.ENOSYS)
                self.call(0,send_op,session,(U64*4)(0,1,5,0),error=errno.EFAULT)
                self.assertEqual(self.lib.bytes(0),baseline+charge)
                self.call(0,0x212,client,C.c_int32(0))
                self.assertEqual((future.result(2),hs.value),(0,0))
                queued=self.lib.bytes(0)
                self.call(1,0x252,client,recv)
                self.assertEqual((rx.raw[:5],actual.value),(b'login',5))
                self.assertEqual(self.lib.bytes(0),queued-charge)
                self.call(1,0x252,client,recv,error=errno.EAGAIN)
                self.call(1,3,client);self.call(0,1,server)
                self.assertEqual(self.lib.bytes(0),0)

    def test_pending_session_send_rejected_answer_frees_and_uncharges(self):
        server,client=self.create(),self.create(1,False)
        baseline=self.lib.bytes(0)
        for _ in range(3):
            future,hs,_=self.start_connect(client,timeout_us=None)
            self.receive(server);session=self.session()
            tx=C.create_string_buffer(b'login')
            before=self.lib.bytes(0)
            self.call(0,0x254,session,(U64*3)(0,addr(tx),5))
            self.assertGreater(self.lib.bytes(0),before)
            self.call(0,0x212,client,C.c_int32(-7))
            self.assertEqual((future.result(2),hs.value),(0,-7))
            self.assertEqual(self.lib.bytes(0),baseline)
            self.call(0,0x254,session,(U64*3)(0,addr(tx),5),error=errno.ENOENT)
            self.call(1,0x252,client,(U64*4)(0,1,1,5),error=errno.ENOTCONN)

    def test_pending_session_send_client_abandons(self):
        for abandon in ('interrupt','exit'):
            with self.subTest(abandon=abandon):
                server,client=self.create(),self.create(1,False)
                baseline=self.lib.bytes(0)
                future,hs,timeout=self.start_connect(client,timeout_us=None,
                    error=errno.EINTR if abandon=='interrupt' else errno.ECONNRESET)
                self.receive(server);session=self.session()
                tx=C.create_string_buffer(b'login')
                self.call(0,0x254,session,(U64*3)(0,addr(tx),5))
                if abandon=='interrupt':
                    self.lib.interrupt(1,errno.EINTR)
                else:
                    self.lib.detach(1)
                future.result(2)
                self.call(0,0x254,session,(U64*3)(0,addr(tx),5),error=errno.ENOENT)
                if abandon=='interrupt':
                    self.assertEqual(self.lib.bytes(0),baseline)
                    self.call(1,3,client)
                self.call(0,1,server)
                self.assertEqual(self.lib.bytes(0),0)

    def test_pending_send_copy_cannot_publish_after_rejection_or_abandonment(self):
        for ending in ('reject','interrupt'):
            with self.subTest(ending=ending):
                server,client=self.create(),self.create(1,False)
                baseline=self.lib.bytes(0)
                future,hs,timeout=self.start_connect(client,timeout_us=None,
                    error=errno.EINTR if ending=='interrupt' else 0)
                self.receive(server);session=self.session()
                tx=C.create_string_buffer(b'login')
                send_result=C.c_int32(0x76543210)
                self.lib.gate_at(addr(tx))
                sending=self.pool.submit(self.call,0,0x254,session,
                    (U64*3)(0,addr(tx),5),error=errno.ECONNRESET,
                    result_ptr=C.byref(send_result))
                self.wait_gate()
                if ending=='reject':
                    self.call(0,0x212,client,C.c_int32(-7))
                else:
                    self.lib.interrupt(1,errno.EINTR)
                future.result(2)
                self.assertGreater(self.lib.bytes(0),baseline,'copy pins reservation and connection')
                self.lib.release_gate();sending.result(2)
                # Existing send result32 publication precedes close
                # revalidation; the syscall still reports ECONNRESET.
                self.assertEqual(send_result.value,0)
                self.assertEqual(self.lib.bytes(0),baseline)
                self.call(1,3,client);self.call(0,1,server)
                self.assertEqual(self.lib.bytes(0),0)

    def test_closed_session_cannot_send_on_an_unrelated_pending_connect(self):
        server,client=self.create(),self.create(1,False)
        future,hs,timeout=self.start_connect(client,timeout_us=None,error=errno.EINTR)
        self.receive(server);old_session=self.session()
        self.lib.interrupt(1,errno.EINTR);future.result(2)
        other=self.create(1,False)
        future,hs,timeout=self.start_connect(other,timeout_us=None)
        self.wait_state(0,0) # An unrelated, still undelivered connect.
        tx=C.create_string_buffer(b'login')
        for delivered in (False,True):
            if delivered:
                self.receive(server);session=self.session()
            before=self.lib.bytes(0)
            self.call(0,0x254,old_session,(U64*3)(0,addr(tx),5),error=errno.ENOENT)
            self.call(1,0x254,other,(U64*3)(0,addr(tx),5),error=errno.EINVAL)
            self.assertEqual(self.lib.bytes(0),before)
        # Owning a different server does not grant access to this session.
        unrelated_server=self.create(2,name=b'UnrelatedIPMI')
        self.call(2,0x254,session,(U64*3)(0,addr(tx),5),error=errno.EPERM)
        self.call(0,0x212,other,C.c_int32(-7));future.result(2)
        self.call(2,1,unrelated_server)

    def test_rejected_handshake(self):
        server,client=self.create(),self.create(1,False)
        future,hs,_=self.start_connect(client)
        self.receive(server);self.call(0,0x212,client,C.c_int32(-7))
        self.assertEqual(future.result(2),0);self.assertEqual(hs.value,-7)
        self.call(0,1,server)

    def test_nonnegative_connect_results_keep_real_session_usable(self):
        # READ SceSysAvControl@11.00 +110c0..11315 returns the allocated
        # client index (0..15); libSceAvSetting +936..942 accepts its sign.
        # The transport must preserve that service result and connection.
        server=self.create()
        for answer in (0,1,15,0x7fffffff):
            with self.subTest(answer=answer):
                client=self.create(1,False)
                f,hs,_=self.start_connect(client,timeout_us=None)
                self.receive(server);session=self.session()
                self.call(0,0x212,client,C.c_int32(answer))
                self.assertEqual(f.result(2),0)
                self.assertEqual(hs.value,answer)
                # Original AV callback mask: sync descriptor method zero.
                f,keep=self.start_invoke(client,(struct.pack('<I',8),),(),method=0)
                self.wait_state(0,0)
                self.receive(server);self.reply(session,(),method=0);f.result(2)
                self.assertEqual(keep[4].value,0)
                # Its tryGetMsg uses queue zero after the same handshake.
                data=C.create_string_buffer(b'event');actual=U64(0)
                self.call(1,0x252,client,(U64*4)(0,addr(data),addr(actual),5),
                          error=errno.EAGAIN)
                self.call(0,0x254,session,(U64*3)(0,addr(data),5))
                self.call(1,0x252,client,(U64*4)(0,addr(data),addr(actual),5))
                self.assertEqual((data.raw[:5],actual.value),(b'event',5))
                self.call(0,5,session);self.call(1,3,client)
        self.call(0,1,server)

    def test_positive_accept_requires_session_and_fault_does_not_accept(self):
        server,client=self.create(),self.create(1,False)
        f,hs,_=self.start_connect(client)
        self.receive(server)
        self.call(0,0x212,client,C.c_int32(1),error=errno.EINVAL)
        self.assertFalse(f.done());self.assertEqual(hs.value,0x76543210)
        session=self.session()
        self.call(0,0x212,client,C.c_int32(1),
                  result_ptr=C.cast(C.c_void_p(1),C.POINTER(C.c_int32)),
                  error=errno.EFAULT)
        self.assertFalse(f.done());self.assertEqual(hs.value,0x76543210)
        self.call(0,0x212,client,C.c_int32(1))
        self.assertEqual(f.result(2),0);self.assertEqual(hs.value,1)
        self.call(0,5,session);self.call(1,3,client);self.call(0,1,server)

    def test_server_death_while_client_in_320(self):
        server,client,session=self.connected()
        future,keep=self.start_invoke(client,error=errno.ESRCH)
        self.receive(server);self.lib.detach(0)
        future.result(2);self.assertEqual(keep[4].value,0x76543210)
        self.call(1,3,client)

    def test_client_death_while_server_holds_request(self):
        server,client,session=self.connected()
        future,keep=self.start_invoke(client,error=errno.ECONNRESET)
        self.receive(server);self.lib.detach(1);future.result(2)
        self.reply(session,(b'late',),error=errno.ENOENT)
        self.call(0,5,session);self.call(0,1,server)

    def test_receive_fault_rolls_back_and_small_capacity(self):
        server,client=self.create(),self.create(1,False)
        future,_,_=self.start_connect(client)
        self.receive(server,capacity=1,error=errno.EMSGSIZE)
        self.receive(server,error=errno.EFAULT,control_ptr=1)
        self.wait_state(0,0)
        self.receive(server);session=self.session()
        self.call(0,0x212,client,C.c_int32(0));future.result(2)
        before=self.lib.bytes(1)
        future,keep=self.start_invoke(client)
        self.receive(server)
        self.reply(session,(b'x'*11,),error=errno.EMSGSIZE)
        self.reply(session,(b'ok',));future.result(2)
        self.assertEqual(self.lib.bytes(1),before)

    def test_server_envelope_rejects_oversize_then_normal_client_progresses(self):
        cfg=config();cfg.sync_input=4096;cfg.sync_output=4096
        server,client,session=self.connected(client_config=cfg)
        self.assertEqual(self.lib.requests(0),0)
        for inputs,outputs in (((b'x'*2048,),(0,)),
                               ((),(997,)), ((b'x'*993,),(0,))):
            f,keep=self.start_invoke(client,inputs,outputs,error=errno.EMSGSIZE)
            f.result(2)
            self.assertEqual(self.lib.requests(0),0)
        # Exact packed envelope: 24-byte header, one capacity and 996 reply bytes.
        f,keep=self.start_invoke(client,(),(996,))
        c,p=self.receive(server)
        self.assertEqual(struct.unpack_from('<Q',c)[0],1024)
        self.reply(session,(b'boundary',));f.result(2)
        # Connect framing (0x154) counts too, and no failed admission binds it.
        rejected=self.create(1,False)
        for size in (2048,685):
            data=C.create_string_buffer(b'x'*size)
            hs=C.c_int32(123);timeout=U32(50000)
            a=(U64*4)(addr(data),size,addr(hs),addr(timeout))
            self.call(1,0x400,rejected,a,error=errno.EMSGSIZE)
            self.assertEqual(hs.value,123)
            self.assertEqual(self.lib.requests(0),0)
        data=C.create_string_buffer(b'c'*684)
        hs=C.c_int32(123);timeout=U32(1000000)
        a=(U64*4)(addr(data),684,addr(hs),addr(timeout))
        f=self.pool.submit(self.call,1,0x400,rejected,a)
        c,p=self.receive(server)
        self.assertEqual(struct.unpack_from('<Q',c)[0],1024)
        self.assertEqual(p[0x154:],b'c'*684)
        self.session();self.call(0,0x212,rejected,C.c_int32(0));f.result(2)
        normal=self.create(1,False)
        f,_,_=self.start_connect(normal)
        self.receive(server);normal_session=self.session()
        self.call(0,0x212,normal,C.c_int32(0));f.result(2)
        self.assert_further_call(server,normal,normal_session)
        self.assert_further_call(server,client,session)

    def test_small_dispatcher_skips_ineligible_head_without_losing_it(self):
        cfg=config();cfg.sync_input=800
        server,client,session=self.connected(client_config=cfg)
        other=self.create(1,False)
        f,_,_=self.start_connect(other)
        self.receive(server);other_session=self.session()
        self.call(0,0x212,other,C.c_int32(0));f.result(2)
        large,keep=self.start_invoke(client,(b'x'*600,))
        self.wait_state(0,0)
        small,other_keep=self.start_invoke(other)
        self.wait_waiters(2)
        c,p=self.receive(server,capacity=64)
        self.assertEqual(struct.unpack_from('<I',c,12)[0],other_session)
        self.reply(other_session,(b'small',));small.result(2)
        self.receive(server,capacity=64,error=errno.EMSGSIZE)
        self.assertFalse(large.done())
        c,p=self.receive(server)
        self.assertEqual(struct.unpack_from('<I',c,12)[0],session)
        self.reply(session,(b'large',));large.result(2)

    def test_receive_fault_wakes_second_sleeping_dispatcher(self):
        server,client,session=self.connected()
        for stage in ('payload','control','result'):
            with self.subTest(stage=stage):
                f,keep=self.start_invoke(client)
                self.wait_state(0,0)
                payload=(C.c_ubyte*1024)();control=(C.c_ubyte*256)();result=C.c_int32(123)
                target=addr({'payload':payload,'control':control,'result':result}[stage])
                a=(U64*4)(addr(payload),1024,addr(control),0)
                self.lib.gate_at(target);self.lib.fault_at(target)
                first=self.pool.submit(self.lib.probe,0,0x201,server,C.byref(a),32,C.byref(result))
                self.wait_gate()
                p2=(C.c_ubyte*1024)();c2=(C.c_ubyte*256)();r2=C.c_int32(123)
                a2=(U64*4)(addr(p2),1024,addr(c2),0)
                second=self.pool.submit(self.lib.probe_dispatcher,0,server,C.byref(a2),C.byref(r2))
                self.wait_waiters(2) # client plus second dispatcher, first holds reservation
                self.lib.release_gate()
                self.assertEqual(first.result(2),errno.EFAULT)
                self.assertEqual(second.result(2),0)
                self.assertEqual(struct.unpack_from('<I',bytes(c2),8)[0],0x8041)
                self.lib.fault_at(0)
                self.reply(session,(b'ok',));f.result(2)

    def test_eintr_before_delivery_removes_request(self):
        server,client,session=self.connected()
        future,keep=self.start_invoke(client,error=errno.EINTR)
        self.wait_state(0,0);self.lib.interrupt(1,errno.EINTR);future.result(2)
        self.assertEqual(self.lib.request_state(0),-1)
        future,keep=self.start_invoke(client)
        self.receive(server);self.reply(session,(b'ok',));future.result(2)

    def assert_further_call(self, server, client, session):
        future,keep=self.start_invoke(client,method=0x22550002)
        control,payload=self.receive(server)
        self.assertEqual(struct.unpack_from('<I',payload,12)[0],0x22550002)
        self.reply(session,(b'next',));future.result(2)
        self.assertEqual(keep[1][0].raw[:4],b'next')
        self.assertEqual(self.lib.requests(0),0)

    def test_delivered_eintr_retry_before_and_after_late_reply(self):
        server,client,session=self.connected()
        for reply_first in (False,True):
            future,old=self.start_invoke(client,error=errno.EINTR)
            self.receive(server);self.lib.interrupt(1,errno.EINTR);future.result(2)
            self.assertEqual(old[4].value,0x76543210)
            # Changed method, bytes, descriptor boundaries or output capacity
            # cannot take ownership of the retained result.
            for inputs,outputs,method in (((b'hello',),(10,),99),
                    ((b'other',),(10,),0x22550001),
                    ((b'he',b'llo'),(10,),0x22550001),
                    ((b'hello',),(11,),0x22550001)):
                bad,keep=self.start_invoke(client,inputs,outputs,method,error=errno.EBUSY)
                bad.result(2)
            if reply_first:
                self.reply(session,(b'late',),method=-7)
                self.assertEqual(self.lib.requests(0),1)
            retry,new=self.start_invoke(client)
            if not reply_first:
                self.wait_waiters(1)
                self.assertFalse(retry.done())
                # An active retry excludes even an identical concurrent retry.
                extra,keep=self.start_invoke(client,error=errno.EBUSY);extra.result(2)
                self.reply(session,(b'late',),method=-7)
            retry.result(2)
            self.assertEqual(new[1][0].raw[:4],b'late')
            self.assertEqual(new[3][0].actual,4)
            self.assertEqual(new[4].value,-7)
            self.assertEqual(old[1][0].raw,b'\0'*10)
            self.assertEqual(old[4].value,0x76543210)
            # A queued duplicate would precede this fresh method and fail it.
            self.assert_further_call(server,client,session)

    def test_repeated_signal_and_retry_copy_fault_keep_original_reply(self):
        server,client,session=self.connected()
        original,old=self.start_invoke(client,error=errno.EINTR)
        self.receive(server);self.lib.interrupt(1,errno.EINTR);original.result(2)
        retry,keep=self.start_invoke(client,error=errno.EINTR)
        self.wait_waiters(1);self.lib.interrupt(1,errno.EINTR);retry.result(2)
        self.reply(session,(b'late',),method=17)
        # A snapshot fault releases the retry reservation.
        bad=Data(1,5);outs=(Buffer*1)(Buffer(1,10,0));method=C.c_int32(123)
        a=Invoke(0x22550001,1,1,0,addr(bad),addr(outs),addr(method),1,0)
        self.call(1,0x320,client,a,error=errno.EFAULT)
        # A result-copy fault retains the completed reply, too.
        data=C.create_string_buffer(b'hello');good=Data(addr(data),5)
        a.in_=addr(good)
        self.call(1,0x320,client,a,error=errno.EFAULT)
        final,keep=self.start_invoke(client);final.result(2)
        self.assertEqual(keep[1][0].raw[:4],b'late')
        self.assertEqual(keep[4].value,17)
        self.assert_further_call(server,client,session)

    def wait_waiters(self, count):
        end=time.monotonic()+2
        while time.monotonic()<end:
            if self.lib.waiters(0)>=count:
                return
            time.sleep(.001)
        self.fail(f'{count} syscall waiters did not sleep')

    def test_receive_and_connect_eintr(self):
        server=self.create()
        future=self.pool.submit(self.receive,server,0,1024,errno.EINTR)
        time.sleep(.01);self.lib.interrupt(0,errno.EINTR);future.result(2)
        client=self.create(1,False,name=b'missing')
        hs=C.c_int32(123);a=(U64*4)(0,0,addr(hs),0)
        future=self.pool.submit(self.call,1,0x400,client,a,error=errno.EINTR)
        time.sleep(.01);self.lib.interrupt(1,errno.EINTR);future.result(2)

    def wait_gate(self):
        end=time.monotonic()+2
        while time.monotonic()<end:
            if self.lib.gate_waiting():
                return
            time.sleep(.001)
        self.fail('copy operation never reached the reservation gate')

    def test_signal_during_delivery_resumes_without_replay(self):
        server,client,session=self.connected()
        f,keep=self.start_invoke(client,error=errno.EINTR)
        payload=(C.c_ubyte*1024)();control=(C.c_ubyte*256)();result=C.c_int32(123)
        a=(U64*4)(addr(payload),1024,addr(control),0)
        self.lib.gate_at(addr(control))
        receiver=self.pool.submit(self.lib.probe,0,0x201,server,C.byref(a),32,C.byref(result))
        self.wait_gate();self.lib.interrupt(1,errno.EINTR);f.result(2)
        self.lib.release_gate()
        self.assertEqual(receiver.result(2),0)
        self.assertEqual(keep[4].value,0x76543210)
        retry,retry_keep=self.start_invoke(client)
        self.wait_waiters(1)
        self.reply(session,(b'late',));retry.result(2)
        self.assertEqual(retry_keep[1][0].raw[:4],b'late')
        self.assert_further_call(server,client,session)

    def test_client_detach_during_reply_copy_never_touches_client_output(self):
        server,client,session=self.connected()
        f,keep=self.start_invoke(client,error=errno.ECONNRESET)
        self.receive(server)
        data=C.create_string_buffer(b'late');buf=(Buffer*1)(Buffer(addr(data),4,4))
        a=Reply(0,1,addr(buf),1,0);result=C.c_int32(123)
        self.lib.gate_at(addr(data))
        reply=self.pool.submit(self.lib.probe,0,0x232,session,C.byref(a),24,C.byref(result))
        self.wait_gate();self.lib.detach(1);f.result(2)
        self.lib.release_gate();self.assertEqual(reply.result(2),errno.ENOENT)
        self.assertEqual(keep[4].value,0x76543210)
        self.assertEqual(keep[1][0].raw,b'\0'*10)

    def test_completed_reply_survives_teardown_during_client_copyout(self):
        for teardown in ('session_destroy','client_destroy','server_exit','client_exit','terminate'):
            for stage in ('payload','actual','method','empty'):
                with self.subTest(teardown=teardown,stage=stage):
                    server,client,session=self.connected()
                    values=() if stage=='empty' else (b'reply',b'\0\xffok')
                    capacities=() if stage=='empty' else (10,8)
                    f,keep=self.start_invoke(client,outputs=capacities)
                    self.receive(server)
                    if stage=='payload':
                        target=addr(keep[1][0])
                    elif stage=='actual':
                        target=addr(keep[3])+Buffer.actual.offset
                    else:
                        target=addr(keep[4])
                    self.lib.gate_at(target)
                    try:
                        self.reply(session,values,method=-7)
                        self.wait_gate()
                        # Reply is committed, but the active client still owns
                        # its reference and has not finished copying it out.
                        self.assertEqual(self.lib.request_state(0),3) # DONE
                        self.assertEqual(self.lib.requests(0),1)
                        self.assertFalse(f.done())
                        self.call(0,1,server,error=errno.EBUSY)
                        if teardown=='session_destroy':
                            self.call(0,5,session)
                        elif teardown=='client_destroy':
                            self.call(1,3,client)
                        elif teardown=='terminate':
                            self.call(1,0x520,client)
                            control,_=self.receive(server)
                            self.assertEqual(struct.unpack_from('<I',control,8)[0],0xa0)
                        else:
                            self.lib.detach(0 if teardown=='server_exit' else 1)
                        survivor=1 if teardown=='server_exit' else 0
                        self.assertEqual(self.lib.requests(survivor),0)
                        if teardown in ('session_destroy','client_destroy'):
                            self.call(0,1,server)
                        self.assertFalse(f.done())
                    finally:
                        self.lib.release_gate()
                    try:
                        self.assertEqual(f.result(2),0)
                        self.assertEqual(keep[4].value,-7)
                        for buf,desc,value,capacity in zip(keep[1],keep[3],values,capacities):
                            self.assertEqual(buf.raw,value+b'\0'*(capacity-len(value)))
                            self.assertEqual(desc.actual,len(value))
                            self.assertEqual(desc.capacity,capacity)
                            self.assertEqual(desc.data,addr(buf))
                    finally:
                        self.lib.detach(0);self.lib.detach(1)

    def test_reply_fault_retry_and_result_fault_rollback(self):
        server,client,session=self.connected()
        f,keep=self.start_invoke(client)
        self.receive(server)
        bad=(Buffer*1)(Buffer(1,2,2))
        self.call(0,0x232,session,Reply(0,1,addr(bad),1,0),error=errno.EFAULT)
        self.assertEqual(self.lib.request_state(0),2)
        self.reply(session,(b'ok',));f.result(2)
        # A failed result32 publication must remove both KID and name.
        cfg=(U64*7)(0x38,256,256,1<<32,0,0,0);name=C.create_string_buffer(b'fault')
        a=(U64*3)(1,addr(name),addr(cfg))
        self.call(0,0,args=a,result_ptr=C.cast(1,C.POINTER(C.c_int32)),error=errno.EFAULT)
        other=self.create(name=b'fault');self.call(0,1,other)

    def test_reply_credit_reserved_and_released_and_wake_needs_no_credit(self):
        server=self.create(capacity=1024*1024)
        clients=[]
        for _ in range(8):
            cfg=config();cfg.sync_output=1024*1024
            name=C.create_string_buffer(b'OpStep1IPMI')
            client=self.call(1,2,args=(U64*3)(2,addr(name),addr(cfg)))
            clients.append(client)
            f,_,_=self.start_connect(client)
            self.receive(server);self.session()
            self.call(0,0x212,client,C.c_int32(0));f.result(2)
        baseline=self.lib.bytes(0)
        pending=[]
        for i,client in enumerate(clients):
            f,keep=self.start_invoke(client,(),(1024*1024,),
                                     error=errno.ENOSPC if i==7 else errno.ECONNRESET)
            pending.append((f,keep))
            if i==7:
                f.result(2)
            else:
                end=time.monotonic()+2
                while self.lib.requests(0) < i+1 and time.monotonic()<end:
                    time.sleep(.001)
                self.assertEqual(self.lib.requests(0),i+1)
        self.call(0,0x202,server,(U64*3)(1,0,0))
        # Closing peers returns every reserved input/reply/scratch byte.
        for client in clients:
            self.call(1,3,client)
        for f,keep in pending:
            f.result(2)
        c,p=self.receive(server)
        self.assertEqual(struct.unpack_from('<I',c,8)[0],0xb0)
        self.assertEqual(p,b'\xa5'*1024)
        self.assertLess(self.lib.bytes(0),baseline)

    def test_faulting_create_config_preserves_errno_and_credit(self):
        name=C.create_string_buffer(b'bad-config')
        for op in (0,2):
            self.call(0,op,args=(U64*3)(1,addr(name),1),error=errno.EFAULT)
        server=self.create()
        self.assertGreater(server,0)

    def test_kid_exhaustion_never_wraps(self):
        self.create()
        self.lib.next_kid(0,0x7fffffff)
        last=self.create(name=b'last');self.assertEqual(last,0x7fffffff)
        cfg=(U64*7)(0x38,256,256,1<<32,0,0,0);name=C.create_string_buffer(b'overflow')
        a=(U64*3)(1,addr(name),addr(cfg))
        self.call(0,0,args=a,error=errno.ENOSPC)
        self.call(0,1,last)
        self.call(0,0,args=a,error=errno.ENOSPC)

    def test_owner_object_limit_includes_reservations(self):
        for n in range(4096):
            self.create(1,False)
        cfg=config();name=C.create_string_buffer(b'limit')
        a=(U64*3)(1,addr(name),addr(cfg))
        self.call(1,2,args=a,error=errno.ENOSPC)

    def test_deadline_is_not_extended_by_spurious_wakes(self):
        client=self.create(1,False,name=b'missing')
        hs,timeout=C.c_int32(0),U32(40000)
        a=(U64*4)(0,0,addr(hs),addr(timeout))
        start=time.monotonic()
        f=self.pool.submit(self.call,1,0x400,client,a,error=errno.EAGAIN)
        # A fixed monotonic deadline must win despite repeated broadcasts.
        for _ in range(20):
            time.sleep(.005);self.lib.spurious(1)
        self.assertTrue(f.done(), 'deadline must expire while broadcasts continue')
        f.result(1)
        self.assertLess(time.monotonic()-start,.3)
        self.assertEqual(timeout.value,0)

    def test_wake_and_terminate_record(self):
        server,client,session=self.connected()
        self.call(0,0x202,server,(U64*3)(1,0,0))
        c,p=self.receive(server)
        self.assertEqual(c,struct.pack('<QIIQ',0,0xb0,0xffffffff,0)+b'\xa5'*232)
        self.assertEqual(p,b'\xa5'*1024)
        self.call(1,0x520,client)
        c,p=self.receive(server)
        self.assertEqual(c,struct.pack('<QIIQ',8,0xa0,session,0)+b'\xa5'*232)
        self.assertEqual(p,struct.pack('<Q',0xffff100000000003)+b'\xa5'*1016)
        self.call(0,1,server,error=errno.EBUSY)

    def test_owner_isolation_jail_tree_and_no_kid_reuse(self):
        self.lib.jail(0,0);self.lib.jail(1,1);self.lib.jail(2,2)
        server,client,session=self.connected()
        self.call(1,1,server,error=errno.EPERM)
        self.call(2,1,server,error=errno.ENOENT)
        self.assertEqual(self.lib.attach_to(1,2),errno.EBUSY)
        self.assertEqual(self.lib.attach_to(1,0),0)
        self.call(1,3,client)
        other=self.create(1,False);self.assertGreater(other,client)
        self.call(1,3,client,error=errno.ENOENT)

    def test_0x30013_is_ordinary_transport(self):
        server,client,session=self.connected()
        f,keep=self.start_invoke(client,(),(12,),0x30013)
        self.receive(server)
        response=bytes.fromhex('0e2c00600125006005000000')
        self.reply(session,(response,),method=0);f.result(2)
        self.assertEqual(keep[1][0].raw[:12],response)
        self.assertEqual(keep[4].value,0)


if __name__=='__main__': unittest.main()
