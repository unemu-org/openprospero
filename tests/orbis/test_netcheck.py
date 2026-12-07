"""Execute S27 production ABI admission with faultable user memory.

Native ifnet events, kqueue and VNET teardown are tested by the guest probe.
The callback harness uses real sleep locks and faultable copyout; it does not
model native networking or socket destruction.
"""
import ctypes as C
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
import sys
import threading

ROOT = Path(__file__).resolve().parents[2]


class CompletionObservationTests(unittest.TestCase):
    GOOD = ('pad-native-target pid 20\nnet-worker-target pid 10\n'
            'netctl-probe requested 0x00000001\nnetctl-probe-rc=0\n')
    TRACE = ('100 30 netctl-probe pad-ipmi-request tid 31 call 0 seq 2 endpoint '
             'SceNetCtl kind 0x8041 method_valid 1 method 0x2000d bytes 24\n'
             'net-ipmi-flag ms 110 actor 10 client 20 op 0x493 bank 0 mask 0x2 bits 0x0 errno 0\n')
    @classmethod
    def setUpClass(cls):
        sys.path.insert(0, str(ROOT / 'tests/experiments'))
        import s27_netcheck
        cls.status = staticmethod(s27_netcheck.completion_status)

    def test_success_requires_both_flag_and_clean_exit(self):
        good = self.GOOD
        self.assertEqual(self.status('ok', good, self.TRACE), 'ok')
        self.assertNotEqual(self.status('ok', good.replace('rc=0', 'rc=1'), self.TRACE), 'ok')
        self.assertNotEqual(self.status('ok', good, ''), 'ok')
        self.assertNotEqual(self.status('ok', ''), 'ok')

    def test_probe_success_preserves_other_observation_errors(self):
        self.assertEqual(self.status('observer failed', self.GOOD, self.TRACE), 'observer failed')

    def test_raw_or_unrelated_connections_and_stale_flags_do_not_prove_ui_delivery(self):
        for wrong in (self.TRACE.replace('client 20', 'client 30'),
                      self.TRACE.replace('actor 10', 'actor 30'),
                      self.TRACE.replace('ms 110', 'ms 90'),
                      self.TRACE.replace('mask 0x2', 'mask 0x1')):
            self.assertNotEqual(self.status('ok', self.GOOD, wrong), 'ok')


SHIM = r'''
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#include <string.h>
#include <pthread.h>
#include <time.h>
#ifndef __offsetof
#define __offsetof __builtin_offsetof
#endif
#include <compat/sce/sce_net.h>
#define EINVAL 22
#define ENOSYS 78
#define EOPNOTSUPP 45
#define ENXIO 6
#define EBADF 9
#define EFAULT 14
#define CAP_IOCTL 1
#define IFCOUNTER_IBYTES 0
#define IFCOUNTER_OBYTES 1
#define LINK_STATE_DOWN 1
#define CURVNET_SET(v) ((void)(v))
#define CURVNET_RESTORE() ((void)0)
#define TD_TO_VNET(td) 0
static void *curvnet;
struct thread { long td_retval[2]; };
struct ifnet { unsigned index,flags; char mac[6]; };
struct socket { void (*so_dtor)(struct socket *); void *so_vnet,*so_emuldata; };
struct file { void *f_data; };
struct sx { pthread_mutex_t mutex; };
struct net_callback { struct sx control; struct socket *so; int index; bool registered,outstanding;
 uint64_t pending,delivered,later; };
static struct ifnet iface={7,0x8002,{2,0,0,0,0,1}};
static struct { int lock; struct ifnet *ether; uint8_t policy[4][160],defaults[32]; } V_sce_net;
static struct thread td;
static struct socket so,other;
static struct net_callback cb;
static struct file file,other_file;
static int ensures,drops,ready;
static uint8_t memory[1024];
static unsigned allowed;
static int write_fault, pause_output, output_entered, release_output;
static pthread_mutex_t output_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t output_cv = PTHREAD_COND_INITIALIZER;
static int linkstate;
typedef int cap_rights_t;
static void net_socket_destroy(struct socket *s) {(void)s;}
static void mtx_lock(int *p) {(void)p;}
static void mtx_unlock(int *p) {(void)p;}
static void sx_xlock(struct sx *s) {pthread_mutex_lock(&s->mutex);}
static void sx_xunlock(struct sx *s) {pthread_mutex_unlock(&s->mutex);}
static int net_ensure(struct thread *t) {(void)t;__atomic_fetch_add(&ensures,1,__ATOMIC_RELAXED);return 0;}
static void net_ready(struct net_callback *c) { ready=(c->pending|c->later)!=0; }
static int copyin(const void *p,void *out,size_t n) {
 uintptr_t off=(uintptr_t)p-(uintptr_t)memory;
 if(off>allowed || n>allowed-off)return EFAULT;
 memcpy(out,p,n);return 0;
}
static int copyout(const void *p,void *out,size_t n) {
 uintptr_t off=(uintptr_t)out-(uintptr_t)memory;
 pthread_mutex_lock(&output_lock);
 if (pause_output) {
  output_entered=1;pthread_cond_broadcast(&output_cv);
  while(!release_output)pthread_cond_wait(&output_cv,&output_lock);
 }
 pthread_mutex_unlock(&output_lock);
 if(write_fault)return EFAULT;
 if(off>allowed || n>allowed-off)return EFAULT;
 memcpy(out,p,n);return 0;
}
static cap_rights_t *cap_rights_init_one(cap_rights_t *r,int n) {*r=n;return r;}
static int getsock(struct thread *t,int fd,cap_rights_t *r,struct file **fp) {
 (void)t;(void)r;if(fd!=20 && fd!=21 && fd!=22)return EBADF;
 *fp=fd==21 ? &other_file : &file;return 0;
}
static void fdrop(struct file *f,struct thread *t) {(void)f;(void)t;__atomic_fetch_add(&drops,1,__ATOMIC_RELAXED);}
static int if_getlinkstate(struct ifnet *i) {(void)i;return linkstate;}
static void net_event(struct ifnet *i,uint64_t bits) {
 if(cb.registered && cb.index==(int)i->index) {cb.later|=bits;net_ready(&cb);}
}
static int if_getindex(struct ifnet *i) {return (int)i->index;}
static uint64_t if_getcounter(struct ifnet *i,int c) {(void)i;return c==0?17:29;}
#undef bzero
#undef bcopy
#define bzero(p,n) memset(p,0,n)
#define bcopy(p,q,n) memcpy(q,p,n)
'''
API = r'''
void reset(void) {
 static int initialized;
 if(initialized)pthread_mutex_destroy(&cb.control.mutex);
 memset(&V_sce_net,0,sizeof(V_sce_net));V_sce_net.ether=&iface;
 memset(&cb,0,sizeof(cb));memset(&so,0,sizeof(so));memset(&other,0,sizeof(other));
 cb.so=&so;so.so_dtor=net_socket_destroy;so.so_emuldata=&cb;
 file.f_data=&so;other_file.f_data=&other;
 pthread_mutex_init(&cb.control.mutex,0);initialized=1;
 memset(memory,0xa5,sizeof(memory));allowed=1024;ensures=drops=ready=0;linkstate=LINK_STATE_DOWN;
 write_fault=pause_output=output_entered=release_output=0;
}
void link_state(int state) {linkstate=state;}
void *buffer(void) {return memory;}
void limit(unsigned n) {allowed=n;}
int control(int index,unsigned op,unsigned n) {return sce_netif_control(&td,index,op,memory,n);}
int control_at(int index,unsigned op,unsigned offset) {
 struct thread caller={0};return sce_netif_control(&caller,index,op,memory+offset,32);
}
void fail_output(int fail) {write_fault=fail;}
void pause_copyout(void) {pause_output=1;}
int wait_copyout(void) {
 struct timespec deadline={time(0)+2,0};int error=0;
 pthread_mutex_lock(&output_lock);
 while(!output_entered && !error)
  error=pthread_cond_timedwait(&output_cv,&output_lock,&deadline);
 pthread_mutex_unlock(&output_lock);
 return !error;
}
void resume_copyout(void) {
 pthread_mutex_lock(&output_lock);release_output=1;
 pthread_cond_broadcast(&output_cv);pthread_mutex_unlock(&output_lock);
}
void arrived(uint64_t bits) {cb.later|=bits;net_ready(&cb);}
int readable(void) {return ready;}
int ensured(void) {return ensures;}
int dropped(void) {return drops;}
unsigned stored(unsigned slot,unsigned word) {unsigned v;memcpy(&v,V_sce_net.policy[slot]+word*4,4);return v;}
'''


class NetcheckTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="netcheck-host-")
        source = (ROOT / "kernel/sys/compat/sce/sce_netif.c").read_text()
        start = source.index("static int\nnet_callback_control(")
        end = source.index("static void\nnet_vnet_init(", start)
        path = Path(cls.tmp.name)
        (path / "test.c").write_text(SHIM + source[start:end] + API)
        cc = shutil.which("clang") or shutil.which("cc")
        subprocess.run([cc, "-shared", "-fPIC", "-std=c11", "-Wall", "-Wextra",
                        "-Werror", "-pthread", "-I", str(ROOT / "kernel/sys"), str(path / "test.c"),
                        "-o", str(path / "test.so")], check=True, capture_output=True)
        cls.k = C.CDLL(str(path / "test.so"))
        cls.k.buffer.restype = C.c_void_p
        cls.k.control.argtypes = [C.c_int, C.c_uint, C.c_uint]
        cls.k.arrived.argtypes = [C.c_uint64]

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def setUp(self):
        self.k.reset()
        self.b = (C.c_ubyte * 1024).from_address(self.k.buffer())

    def words(self, values, size):
        self.b[:size] = bytes(size)
        for word, value in values.items():
            self.b[word*4:word*4+4] = value.to_bytes(4, "little")

    def test_reached_setters_store_only_sourced_shapes(self):
        for slot, selector in enumerate((0, 1, 16, 17)):
            values = {1: 0x100, 2: selector}
            if selector == 1:
                values.update({9: 0x40000000, 25: 0x40000000})
            elif selector == 16:
                values.update({9: 0x10000, 25: 0x40000})
            elif selector == 17:
                values.update({10: 30 << 16, 26: 30 << 16})
            self.words(values, 160)
            before = bytes(self.b)
            self.assertEqual(self.k.control(-1, 0x20000012, 160), 0)
            self.assertEqual(self.k.stored(slot, 2), selector)
            self.assertEqual(bytes(self.b), before)
            self.b[12] = 1
            self.assertEqual(self.k.control(-1, 0x20000012, 160), 45)
            self.assertEqual(self.k.control(-1, 0x20000012, 159), 22)
        self.words({0: 16, 1: 4}, 32)
        self.assertEqual(self.k.control(-1, 0x20000025, 32), 0)
        self.b[8] = 1
        self.assertEqual(self.k.control(-1, 0x20000025, 32), 45)

    def test_remoteplay_policy_is_exact_input_only_and_replaces_policy_one(self):
        # READ NPXS21006+b993..b9da; no guessed bandwidth units/direction.
        original = {1: 0x100, 2: 1, 9: 0x40000000, 25: 0x40000000}
        remoteplay = {1: 0x100, 2: 1, 9: 0x00c00000}
        for values in (original, remoteplay, remoteplay, original):
            self.words(values, 160)
            before = bytes(self.b)
            # A setter needs readable memory only; it must not copy out.
            self.k.fail_output(1)
            self.assertEqual(self.k.control(-1, 0x20000012, 160), 0)
            self.assertEqual(bytes(self.b), before)
            for word in range(40):
                self.assertEqual(self.k.stored(1, word), values.get(word, 0))

    def test_remoteplay_policy_rejects_mutations_and_faults_without_storing(self):
        self.words({1: 0x100, 2: 1, 9: 0x00c00000}, 160)
        request = bytes(self.b)
        self.assertEqual(self.k.control(-1, 0x20000012, 160), 0)
        for offset in range(160):
            self.b[:] = request
            self.b[offset] ^= 1
            before = bytes(self.b)
            self.assertEqual(self.k.control(-1, 0x20000012, 160), 45, offset)
            self.assertEqual(bytes(self.b), before)
        self.b[:] = request
        for size in (0, 159, 161):
            self.assertEqual(self.k.control(-1, 0x20000012, size), 22)
        self.assertEqual(self.k.control(7, 0x20000012, 160), 22)
        # A valid but unreadable replacement must leave the old policy intact.
        self.words({1: 0x100, 2: 1, 9: 0x40000000, 25: 0x40000000}, 160)
        self.k.limit(159)
        self.assertEqual(self.k.control(-1, 0x20000012, 160), 14)
        for word in range(40):
            self.assertEqual(self.k.stored(1, word),
                             int.from_bytes(request[word*4:word*4+4], 'little'))

    def test_cloud_policy_is_exact_input_only_and_replaces_policy_one(self):
        # OBSERVED original NPXS21010 on OpenProspero, cn1/co1, not retail.
        cloud = {1: 0x100, 2: 1, 9: 0x100000, 25: 0xf00000}
        for values in ({1: 0x100, 2: 1, 9: 0x40000000, 25: 0x40000000},
                       cloud, cloud, {1: 0x100, 2: 1, 9: 0x00c00000}, cloud):
            self.words(values, 160)
            before = bytes(self.b)
            self.k.fail_output(1)
            self.assertEqual(self.k.control(-1, 0x20000012, 160), 0)
            self.assertEqual(bytes(self.b), before)
            for word in range(40):
                self.assertEqual(self.k.stored(1, word), values.get(word, 0))

    def test_cloud_policy_rejects_mutations_and_faults_without_storing(self):
        cloud = {1: 0x100, 2: 1, 9: 0x100000, 25: 0xf00000}
        self.words(cloud, 160)
        request = bytes(self.b)
        self.assertEqual(self.k.control(-1, 0x20000012, 160), 0)

        def rejected(error, size=160, index=-1):
            before = bytes(self.b)
            self.assertEqual(self.k.control(index, 0x20000012, size), error)
            self.assertEqual(bytes(self.b), before)
            for word in range(40):
                self.assertEqual(self.k.stored(1, word), cloud.get(word, 0))

        for offset in range(160):
            with self.subTest(offset=offset):
                self.b[:] = request
                self.b[offset] ^= 1
                rejected(45)
        for first, second in ((0x100000, 0), (0x100000, 0x100000),
                              (0xf00000, 0xf00000), (0xf00000, 0x100000),
                              (0x00c00000, 0xf00000), (0x40000000, 0xf00000)):
            self.words({**cloud, 9: first, 25: second}, 160)
            rejected(45)
        self.b[:] = request
        for size in (0, 159, 161):
            rejected(22, size=size)
        rejected(22, index=7)
        # A readable prefix is insufficient; no partial policy replacement.
        self.words({1: 0x100, 2: 1, 9: 0x00c00000}, 160)
        self.k.limit(159)
        rejected(14)

    def test_traffic_is_from_ifnet_and_copyout_is_bounded(self):
        self.words({0: 0xffff00}, 64)
        guard = bytes(self.b[64:])
        self.assertEqual(self.k.control(-1, 0x10000028, 64), 0)
        self.assertEqual(int.from_bytes(self.b[16:24], "little"), 17)
        self.assertEqual(int.from_bytes(self.b[24:32], "little"), 29)
        self.assertEqual(bytes(self.b[64:]), guard)
        self.k.limit(63)
        self.assertEqual(self.k.control(-1, 0x10000028, 64), 14)

    def test_dns_empty_output_ignores_scratch_input_and_is_bounded(self):
        guard = bytes(self.b[40:])
        self.assertEqual(self.k.control(-1, 2, 40), 0)
        self.assertEqual(bytes(self.b[:40]), bytes(40))
        self.assertEqual(bytes(self.b[40:]), guard)
        self.k.limit(39)
        self.assertEqual(self.k.control(-1, 2, 40), 14)
        self.k.limit(1024)
        self.assertEqual(self.k.control(7, 2, 40), 22)
        self.assertEqual(self.k.control(-1, 2, 39), 22)
        self.assertEqual(self.k.control(-1, 0x20000002, 40), 0)
        self.b[0] = 1
        self.assertEqual(self.k.control(-1, 0x20000002, 40), 45)
        self.k.limit(39)
        self.assertEqual(self.k.control(-1, 0x20000002, 40), 14)
        self.k.limit(1024)
        self.k.link_state(2)
        self.assertEqual(self.k.control(-1, 2, 40), 45)

    def test_explicit_link_snapshot_requires_the_owned_index_and_shape(self):
        self.words({0: 20}, 8)
        self.assertEqual(self.k.control(7, 0x20000003, 8), 0)
        self.words({}, 4)
        self.assertEqual(self.k.control(7, 0x20000010, 4), 0)
        self.assertTrue(self.k.readable())
        self.assertEqual(self.k.control(-1, 0x20000010, 4), 22)
        self.assertEqual(self.k.control(7, 0x20000010, 3), 22)
        self.b[0] = 1
        self.assertEqual(self.k.control(7, 0x20000010, 4), 45)
        self.k.limit(3)
        self.assertEqual(self.k.control(7, 0x20000010, 4), 14)

    def test_callback_retains_new_arrivals_across_ack(self):
        self.words({0: 20}, 8)
        self.assertEqual(self.k.control(7, 0x20000003, 8), 0)
        self.k.arrived(4)
        self.words({0: 20}, 32)
        self.assertEqual(self.k.control(7, 0x10000002, 32), 0)
        self.assertEqual(int.from_bytes(self.b[16:24], "little"), 4)
        # The same bit can arrive again while userspace handles its snapshot.
        self.k.arrived(4)
        self.words({0: 20}, 32)
        self.assertEqual(self.k.control(7, 0x20000005, 32), 0)
        self.assertTrue(self.k.readable())
        self.assertEqual(self.k.control(7, 0x10000002, 32), 0)
        self.assertEqual(int.from_bytes(self.b[16:24], "little"), 4)
        self.words({0: 20}, 32)
        self.assertEqual(self.k.control(7, 0x20000005, 32), 0)
        self.assertFalse(self.k.readable())

    def test_original_dispatcher_empty_polls_need_no_ack_before_completion(self):
        # READ N+5620..5627: an empty query skips the callback AND ack.
        # Do not let those polls hide subsequent UP, link or DOWN results.
        self.words({0: 20}, 8)
        self.assertEqual(self.k.control(7, 0x20000003, 8), 0)
        for completion in (0x20000000, 4, 0x40000000):
            for _ in range(3):
                self.words({0: 20}, 32)
                self.assertEqual(self.k.control(7, 0x10000002, 32), 0)
                self.assertEqual(int.from_bytes(self.b[16:24], 'little'), 0)
            self.k.arrived(completion)
            self.words({0: 20}, 32)
            self.assertEqual(self.k.control(7, 0x10000002, 32), 0)
            self.assertEqual(int.from_bytes(self.b[16:24], 'little'), completion)
            self.words({0: 20}, 32)
            self.assertEqual(self.k.control(7, 0x20000005, 32), 0)
            self.assertFalse(self.k.readable())

    def test_event_during_empty_copyout_is_visible_without_ack(self):
        self.words({0: 20}, 8)
        self.assertEqual(self.k.control(7, 0x20000003, 8), 0)
        self.words({0: 20}, 32)
        self.k.pause_copyout()
        results = {}
        query = threading.Thread(target=lambda: results.update(
            query=self.k.control_at(7, 0x10000002, 0)))
        query.start()
        try:
            self.assertEqual(self.k.wait_copyout(), 1)
            self.k.arrived(0x20000000)
        finally:
            self.k.resume_copyout()
            query.join(2)
        self.assertEqual(results, {'query': 0})
        self.assertEqual(int.from_bytes(self.b[16:24], 'little'), 0)
        self.assertTrue(self.k.readable())
        self.words({0: 20}, 32)
        self.assertEqual(self.k.control(7, 0x20000005, 32), 22)
        self.assertTrue(self.k.readable())
        self.assertEqual(self.k.control(7, 0x10000002, 32), 0)
        self.assertEqual(int.from_bytes(self.b[16:24], 'little'), 0x20000000)

    def test_callback_validation_and_unknown_operations(self):
        self.assertEqual(self.k.control(-1, 0x123, 999), 78)
        self.assertEqual(self.k.ensured(), 0)
        self.words({0: 21}, 8)
        self.assertEqual(self.k.control(7, 0x20000003, 8), 22)
        self.assertEqual(self.k.dropped(), 1)
        self.words({0: 20}, 8)
        self.assertEqual(self.k.control(8, 0x20000003, 8), 6)
        self.k.limit(7)
        self.assertEqual(self.k.control(7, 0x20000003, 8), 14)
        self.assertEqual(self.k.control(7, 0x20000003, 7), 22)

    def test_registration_cannot_change_event_namespace(self):
        for first, second in ((7, -1), (-1, 7)):
            self.k.reset()
            self.words({0: 20}, 8)
            self.assertEqual(self.k.control(first, 0x20000003, 8), 0)
            self.k.arrived(4)
            self.assertEqual(self.k.control(first, 0x20000003, 8), 0)
            self.assertEqual(self.k.control(second, 0x20000003, 8), 22)
            self.words({0: 20}, 32)
            self.assertEqual(self.k.control(second, 0x10000002, 32), 22)
            self.assertEqual(self.k.control(first, 0x10000002, 32), 0)
            self.assertEqual(int.from_bytes(self.b[16:24], 'little'), 4)

    def test_faulted_duplicate_query_cannot_expand_an_outstanding_ack(self):
        self.words({0: 20}, 8)
        self.assertEqual(self.k.control(7, 0x20000003, 8), 0)
        self.k.arrived(4)
        self.words({0: 20}, 32)
        self.assertEqual(self.k.control(7, 0x10000002, 32), 0)
        self.k.arrived(0x20000000)
        self.words({0: 22}, 32)  # dup: same socket, independently faultable output
        self.k.fail_output(1)
        self.assertEqual(self.k.control(7, 0x10000002, 32), 14)
        self.k.fail_output(0)
        self.assertEqual(self.k.control(7, 0x10000002, 32), 0)
        self.assertEqual(int.from_bytes(self.b[16:24], 'little'), 4)
        self.words({0: 20}, 32)
        self.assertEqual(self.k.control(7, 0x20000005, 32), 0)
        self.assertTrue(self.k.readable())
        self.assertEqual(self.k.control(7, 0x10000002, 32), 0)
        self.assertEqual(int.from_bytes(self.b[16:24], 'little'), 0x20000000)

    def test_first_query_fault_keeps_events_and_copyout_arrivals(self):
        self.words({0: 20}, 8)
        self.assertEqual(self.k.control(7, 0x20000003, 8), 0)
        self.k.arrived(4)
        self.words({0: 20}, 32)
        self.k.fail_output(1)
        self.assertEqual(self.k.control(7, 0x10000002, 32), 14)
        self.k.fail_output(0)
        self.k.arrived(0x20000000)
        self.assertEqual(self.k.control(7, 0x20000005, 32), 22)
        self.assertEqual(self.k.control(7, 0x10000002, 32), 0)
        self.assertEqual(int.from_bytes(self.b[16:24], 'little'), 0x20000004)

    def test_ack_waits_for_query_copyout_on_another_descriptor(self):
        self.words({0: 20}, 8)
        self.assertEqual(self.k.control(7, 0x20000003, 8), 0)
        self.k.arrived(4)
        self.words({0: 20}, 32)
        self.b[64:96] = bytes(32)
        self.b[64:68] = (22).to_bytes(4, 'little')
        self.k.pause_copyout()
        results = {}
        query = threading.Thread(target=lambda: results.update(
            query=self.k.control_at(7, 0x10000002, 0)))
        ack_done = threading.Event()
        ack_started = threading.Event()
        def acknowledge():
            ack_started.set()
            results['ack'] = self.k.control_at(7, 0x20000005, 64)
            ack_done.set()
        ack = threading.Thread(target=acknowledge)
        query.start()
        try:
            self.assertEqual(self.k.wait_copyout(), 1)
            self.k.arrived(4)  # same-bit arrival during a sleeping copyout
            ack.start()
            self.assertTrue(ack_started.wait(1))
            self.assertFalse(ack_done.wait(0.05))
        finally:
            self.k.resume_copyout()
            query.join(2)
            if ack.ident is not None:
                ack.join(2)
        self.assertEqual(results, {'query': 0, 'ack': 0})
        self.assertTrue(self.k.readable())
        self.words({0: 20}, 32)
        self.assertEqual(self.k.control(7, 0x10000002, 32), 0)
        self.assertEqual(int.from_bytes(self.b[16:24], 'little'), 4)


class LifetimeAdmissionTests(unittest.TestCase):
    def test_native_completion_releases_socket_after_destructor_and_rejects_zero(self):
        source = (ROOT / 'kernel/sys/compat/sce/sce_netif.c').read_text()
        structs = source[source.index('struct net_callback {'):
                         source.index('VNET_DEFINE_STATIC')]
        busy = source[source.index('bool\nsce_netif_busy('):
                      source.index('static int\nnet_transmit(')]
        sockets = source[source.index('static void\nnet_socket_destroy('):
                         source.index('static int\nnet_send(')]
        publish = source[source.index('static void\nnet_events_init('):
                         source.index('SYSINIT(sce_net_events')]
        unpublish = source[source.index('static void\nnet_events_uninit('):
                           source.index('SYSUNINIT(sce_net_events')]
        harness = r'''
#include <assert.h>
#include <stdint.h>
#include <stdbool.h>
#include <stdlib.h>
#include <stdio.h>
#include <errno.h>
#include <sys/queue.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
typedef unsigned u_int;
struct sx { int unused; };
struct mtx { int unused; };
struct cv { int unused; };
struct ifnet { int unused; };
struct socket { void *so_emuldata,*so_vnet,*osd; void (*so_dtor)(struct socket *); };
struct sysentvec { int unused; } orbis_sysvec, native_sysvec;
struct proc { struct sysentvec *p_sysent; };
struct thread { struct proc *td_proc; };
@STRUCTS@
static struct net_vnet V_sce_net;
static bool protocol_registered,lifetime_registered;
static struct { void *h_zone; int h_id; unsigned h_refcount; } socket_lifetime;
#define refcount_load(p) (*(p))
#define refcount_acquire(p) (++*(p))
@BUSY@
static void restore(void) { assert(sce_netif_busy()); }
#define CURVNET_SET(v) ((void)(v))
#define CURVNET_RESTORE() restore()
#define mtx_lock(p) ((void)(p))
#define mtx_unlock(p) ((void)(p))
#define sx_init(p,n) ((void)(p),(void)(n))
#define sx_destroy(p) ((void)(p))
#define SOCK_LOCK(p) ((void)(p))
#define SOCK_UNLOCK(p) ((void)(p))
#define M_WAITOK 0
#define M_ZERO 0
#define UMA_ALIGN_PTR 0
#define OSD_KHELP 0
static int osd_error;
static void *uma_zalloc(void *z,int flags) {(void)z;(void)flags;return calloc(1,sizeof(struct net_callback));}
static void uma_zfree(void *z,void *p) {(void)z;free(p);}
static int osd_set(int kind,void **osd,int id,void *p) {
 (void)kind;(void)id;if(osd_error)return osd_error;*osd=p;return 0;
}
#define uma_zcreate(...) ((void *)1)
static int khelp_register_helper(void *h) {(void)h;socket_lifetime.h_id=1;return 0;}
#define panic(...) abort()
#define sodtor_set(so,fn) ((so)->so_dtor=(fn))
static int ensures,reserves;
static int net_ensure(struct thread *td) {(void)td;ensures++;return 0;}
static int soreserve(struct socket *so,int a,int b) {(void)so;(void)a;(void)b;reserves++;return 0;}
@SOCKETS@
static int inetdomain,net_protocol,link_tag,addr_tag,flags_tag;
#define EVENTHANDLER_PRI_ANY 0
#define EVENTHANDLER_REGISTER(a,b,c,d) 1
static int protosw_register(void *d,void *p) {(void)d;(void)p;return 0;}
@PUBLISH@
static int removed_events,removed_protocol,removed_helper,removed_zone,grace;
#define EVENTHANDLER_DEREGISTER(a,b) ((void)(b),++removed_events)
#define hz 1
static void pause_grace(const char *name,int ticks) {(void)name;assert(ticks==hz);grace++;}
#define pause pause_grace
static int protosw_unregister(void *p) {
 (void)p;assert(!sce_netif_busy() && removed_events==3);removed_protocol++;return 0;
}
static int khelp_deregister_helper(void *p) {
 (void)p;assert(removed_protocol && grace && !sce_netif_busy());removed_helper++;return 0;
}
static void uma_zdestroy(void *p) {(void)p;assert(removed_helper);removed_zone++;}
@UNPUBLISH@
int main(void) {
 struct socket so={0};struct proc p={&orbis_sysvec};struct thread td={&p};
 TAILQ_INIT(&V_sce_net.callbacks);
 assert(!sce_netif_busy());
 net_events_init(NULL);
 assert(link_tag && addr_tag && flags_tag);
 assert(protocol_registered && lifetime_registered);
 /* Registration alone does not pin an idle module. */
 assert(!sce_netif_busy());
 assert(net_socket_attach(&so,0,&td)==EPROTOTYPE);
 assert(net_socket_attach(&so,240,&td)==EPROTOTYPE);
 assert(ensures==0 && reserves==0 && so.so_dtor==NULL);
 p.p_sysent=&native_sysvec;
 assert(net_socket_attach(&so,241,&td)==EPROTONOSUPPORT);
 p.p_sysent=&orbis_sysvec;
 osd_error=ENOMEM;
 assert(net_socket_attach(&so,241,&td)==ENOMEM);
 assert(!sce_netif_busy() && so.so_dtor==NULL);
 osd_error=0;
 assert(net_socket_attach(&so,241,&td)==0);
 assert(ensures==2 && reserves==2 && sce_netif_busy());
 so.so_dtor(&so);
 assert(TAILQ_EMPTY(&V_sce_net.callbacks));
 /* sofree's cached pr still points into the module after the destructor. */
 assert(sce_netif_busy());
 /* Model native sodealloc's Khelp completion, after sofree's last read. */
 uma_zfree(socket_lifetime.h_zone,so.osd);so.osd=NULL;
 --socket_lifetime.h_refcount;
 assert(!sce_netif_busy());
 net_events_uninit(NULL);
 assert(!protocol_registered && !lifetime_registered && removed_zone==1);
 return 0;
}
'''.replace('@STRUCTS@', structs).replace('@BUSY@', busy).replace(
            '@SOCKETS@', sockets).replace('@PUBLISH@', publish).replace('@UNPUBLISH@', unpublish)
        with tempfile.TemporaryDirectory(prefix='netcheck-lifetime-') as tmp:
            c, exe = Path(tmp, 'test.c'), Path(tmp, 'test')
            c.write_text(harness)
            result = subprocess.run([shutil.which('clang') or shutil.which('cc'),
                                     '-std=c11', '-Wall', '-Wextra', '-Werror', str(c),
                                     '-o', str(exe)], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            subprocess.run([str(exe)], check=True, timeout=10)


class GuestWiringTests(unittest.TestCase):
    def test_every_guest_regression_anchor_is_required_by_the_network_group(self):
        sys.path.insert(0, str(ROOT / 'tests/orbis'))
        import run
        import contracts
        plan = run.make_plan({'self': {'refused': {}}})
        for image in ('netcheck.c', 'netcheck_lifetime_native.c'):
            source = 'tests/orbis/images/' + image
            checks = contracts.check_names(source, (ROOT / source).read_text())
            self.assertTrue(checks)
            good = ''.join('ok   ' + name + '\n' for name in checks) + 'probe-rc=0\n'
            self.assertTrue(run.dmem_ok(good, image, 'probe-rc'))
            for name in checks:
                self.assertFalse(run.dmem_ok(good.replace('ok   ' + name + '\n', ''),
                                             image, 'probe-rc'))
                self.assertEqual(plan.anchors[source, name],
                                 {'modules'} if 'lifetime' in image else {'netcheck'})
            self.assertEqual(plan.images[source],
                             {'modules'} if 'lifetime' in image else {'netcheck'})


if __name__ == "__main__":
    unittest.main()
