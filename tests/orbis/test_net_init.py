"""Execute production net-init handlers with faultable kernel services.

The guest probe covers real sockets/kqueue. These checks cover copy bounds,
error propagation, refusing unknown requests without mutations, and retaining
the provisional P2P seed. No Sony bytes/code or host networking is used.
"""
import ctypes as C
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

import run
import contracts

REPO = Path(__file__).resolve().parents[2]
SHIM = r'''
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <string.h>
#include <errno.h>
#include <stdio.h>
#include <stdarg.h>
/* Guest errno values, independent of the host's errno.h. */
#undef ENOSYS
#define ENOSYS 78
#undef ENAMETOOLONG
#define ENAMETOOLONG 63
#undef EOPNOTSUPP
#define EOPNOTSUPP 45
#undef ENOTSOCK
#define ENOTSOCK 38
#define SCE_NET_NAME_MAX 32
#define AF_INET 2
#define SOCK_DGRAM 2
#define CAP_IOCTL 1
#define SDT_PROBE4(a,b,c,d,p,fd,kind,name) trace(fd,kind,name)
struct proc { int p_pid; };
struct thread { long td_retval[2]; struct proc *td_proc; };
struct socket { int so_type; };
struct file { void *f_data; };
typedef int cap_rights_t;
struct sce_proc { int lock; unsigned char net_p2p_seed[16]; bool net_p2p_seed_set; };
struct orbis_socketex_args { const char *name; int domain,type,protocol; };
struct orbis_netcontrol_args { int fd,op; void *buf; unsigned int size; };
struct orbis_socketclose_args { int fd; };
struct orbis_kqueueex_args { const char *name; };
static struct proc proc;
static struct thread td={.td_proc=&proc};
static struct sce_proc sp;
static struct socket socket;
static struct file file={&socket};
static struct { uintptr_t p; size_t n; bool write; } regions[16];
static int nregions, creates, backend_error, drops, logs, last_fd, closed;
static char last_name[32], last_kind[16];
void reset(void) {
 memset(&sp,0,sizeof(sp)); nregions=creates=backend_error=drops=logs=0;
 last_fd=closed=-999; last_name[0]=last_kind[0]=0; td.td_retval[0]=0xdead;
}
void allow(void *p, size_t n, int write) {
 regions[nregions].p=(uintptr_t)p; regions[nregions].n=n; regions[nregions++].write=write;
}
static int accessible(const void *ptr,size_t n,bool write) {
 uintptr_t p=(uintptr_t)ptr;
 for (int i=0;i<nregions;i++)
  if (p>=regions[i].p && p-regions[i].p<=regions[i].n &&
      n<=regions[i].n-(p-regions[i].p) && (!write || regions[i].write)) return 1;
 return 0;
}
static int copyin(const void *p,void *out,size_t n) {
 if (!accessible(p,n,false)) return EFAULT;
 memcpy(out,p,n); return 0;
}
static int copyout(const void *p,void *out,size_t n) {
 if (!accessible(out,n,true)) return EFAULT;
 memcpy(out,p,n); return 0;
}
static int copyinstr(const char *p,char *out,size_t n,size_t *done) {
 for (size_t i=0;i<n;i++) {
  if (!accessible(p+i,1,false)) return EFAULT;
  out[i]=p[i]; if (!p[i]) { if (done) *done=i+1; return 0; }
 }
 return ENAMETOOLONG;
}
static uint32_t net_random(void) { return 0x1234abcd; }
#define arc4random net_random
static int kern_socket(struct thread *t,int domain,int type,int protocol) {
 (void)domain;(void)type;(void)protocol; creates++; t->td_retval[0]=40; return backend_error;
}
static int sce_netif_socket(struct thread *t) { (void)t;return ENOSYS; }
static int sce_netif_control(struct thread *t,int fd,unsigned op,void *b,unsigned n) {
 (void)t;(void)fd;(void)op;(void)b;(void)n;return ENOSYS;
}
static int kern_kqueue(struct thread *t,int flags,bool cp,void *caps) {
 (void)flags;(void)cp;(void)caps; creates++; t->td_retval[0]=50; return backend_error;
}
static int kern_close(struct thread *t,int fd) {
 if (fd<0) return EBADF;
 closed=fd; t->td_retval[0]=0; return 0;
}
static void trace(int fd,const char *kind,const char *name) {
 last_fd=fd; snprintf(last_name,sizeof(last_name),"%s",name);
 snprintf(last_kind,sizeof(last_kind),"%s",kind);
}
static void sce_unsupported(struct thread *t,const char *what,const char *fmt,...) {
 (void)t;(void)what;(void)fmt; logs++;
}
static cap_rights_t *cap_rights_init_one(cap_rights_t *r,int cap) { *r=cap; return r; }
static int getsock(struct thread *t,int fd,const cap_rights_t *r,struct file **fp) {
 (void)t;(void)r;
 if (fd<0) return EBADF;
 if (fd==42) return ENOTSOCK;
 socket.so_type=fd==40 ? 2 : 1; *fp=&file; return 0;
}
static void fdrop(struct file *f,struct thread *t) { (void)f;(void)t; drops++; }
static struct sce_proc *sce_proc_get(struct proc *p) { (void)p;return &sp; }
static void sx_xlock(int *lock) { *lock=1; }
static void sx_xunlock(int *lock) { *lock=0; }
'''
API = r'''
int socketex(const char *name,int domain,int type,int protocol) {
 struct orbis_socketex_args a={name,domain,type,protocol}; return sys_orbis_socketex(&td,&a);
}
int netcontrol(int fd,int op,void *buf,unsigned int size) {
 struct orbis_netcontrol_args a={fd,op,buf,size}; return sys_orbis_netcontrol(&td,&a);
}
int kqueueex(const char *name) {
 struct orbis_kqueueex_args a={name}; return sys_orbis_kqueueex(&td,&a);
}
int socketclose(int fd) { struct orbis_socketclose_args a={fd};return sys_orbis_socketclose(&td,&a); }
int init_ioctl(int fd,const void *arg) { return sce_net_ioctl(&td,fd,arg); }
void fail_backend(int error) { backend_error=error; }
int count_creates(void) { return creates; }
int count_logs(void) { return logs; }
int count_drops(void) { return drops; }
int trace_fd(void) { return last_fd; }
const char *trace_name(void) { return last_name; }
int seed_set(void) { return sp.net_p2p_seed_set; }
const void *saved_seed(void) { return sp.net_p2p_seed; }
long retval(void) { return td.td_retval[0]; }
'''


class NetInit(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = tempfile.TemporaryDirectory(prefix='orbis-net-init-')
        cls.addClassCleanup(tmp.cleanup)
        source = (REPO / 'kernel/sys/compat/sce/sce_net.c').read_text()
        source = source[source.index('/* Start of handlers'):]
        path, lib = Path(tmp.name, 'net.c'), Path(tmp.name, 'net.so')
        path.write_text(SHIM + source + API)
        cc = os.environ.get('CC') or shutil.which('clang')
        result = subprocess.run([cc, '-shared', '-fPIC', '-Wall', '-Wextra', '-Werror',
                                 str(path), '-o', str(lib)], capture_output=True, text=True)
        if result.returncode:
            raise RuntimeError(result.stderr)
        cls.k = C.CDLL(str(lib))
        cls.k.allow.argtypes = [C.c_void_p, C.c_size_t, C.c_int]
        cls.k.socketex.argtypes = [C.c_void_p, C.c_int, C.c_int, C.c_int]
        cls.k.kqueueex.argtypes = [C.c_void_p]
        cls.k.netcontrol.argtypes = [C.c_int, C.c_int, C.c_void_p, C.c_uint]
        cls.k.init_ioctl.argtypes = [C.c_int, C.c_void_p]
        cls.k.trace_name.restype = C.c_char_p
        cls.k.saved_seed.restype = C.c_void_p
        cls.k.retval.restype = C.c_long

    def setUp(self):
        self.k.reset()

    def buffer(self, data, write=False):
        b = C.create_string_buffer(data)
        self.k.allow(b, C.sizeof(b), write)
        return b

    def test_names_are_copied_before_allocation_and_recorded_on_errors(self):
        for create in (lambda name: self.k.socketex(name, 2, 1, 0), self.k.kqueueex):
            self.k.reset()
            self.assertEqual(create(1), 14)
            self.assertEqual(create(self.buffer(b'x'*32)), 63)  # FreeBSD ENAMETOOLONG
            self.assertEqual(self.k.count_creates(), 0)
            name = self.buffer(b'x'*31)
            self.assertEqual(create(name), 0)
            self.assertEqual(self.k.trace_name(), b'x'*31)
            self.k.fail_backend(24)  # EMFILE
            self.assertEqual(create(name), 24)
            self.assertEqual(self.k.trace_fd(), -24)
            self.assertEqual(self.k.trace_name(), b'x'*31)

    def test_p2p_is_limited_to_init_and_unknown_requests_are_logged(self):
        name = self.buffer(b'SceNetInit')
        self.assertEqual(self.k.socketex(name, 2, 6, 0), 0)
        for domain, protocol, other in ((1,0,name), (2,17,name), (2,0,self.buffer(b'other'))):
            self.assertEqual(self.k.socketex(other, domain, 6, protocol), 78)
        self.assertEqual(self.k.count_creates(), 1)
        self.assertEqual(self.k.count_logs(), 3)

    def test_seed_query_writes_exactly_four_bytes_and_checks_access(self):
        b = self.buffer(b'ABCDxxxxEFGH', write=True)
        self.assertEqual(self.k.netcontrol(-1, 0x14, C.byref(b,4), 4), 0)
        self.assertEqual(b.raw[:12], b'ABCD\xcd\xab\x34\x12EFGH')
        self.assertEqual(self.k.retval(), 0)
        old = b.raw
        for fd, op, size, error in ((-1,99,4,78), (40,0x14,4,78), (-1,0x14,3,22)):
            self.assertEqual(self.k.netcontrol(fd,op,C.byref(b,4),size), error)
            self.assertEqual(b.raw, old)
        self.assertEqual(self.k.netcontrol(-1,0x14,1,4), 14)
        readonly = self.buffer(b'xxxx')
        self.assertEqual(self.k.netcontrol(-1,0x14,readonly,4), 14)

    def test_ioctl_input_is_atomic_and_drops_file_on_every_path(self):
        b = self.buffer(bytes(16)+bytes(range(16))+bytes(4))
        self.assertEqual(self.k.init_ioctl(40,b), 0)
        self.assertEqual(self.k.seed_set(), 1)
        seed = C.string_at(self.k.saved_seed(),16)
        self.assertEqual(seed, bytes(range(16)))
        for offset in (0,15,32,35):
            b[offset] = b'!'
            self.assertEqual(self.k.init_ioctl(40,b), 22)
            b[offset] = b'\0'
            self.assertEqual(C.string_at(self.k.saved_seed(),16), seed)
        self.assertEqual(self.k.init_ioctl(40,1), 14)
        self.assertEqual(self.k.init_ioctl(41,b), 45)
        self.assertEqual(self.k.init_ioctl(42,b), 38)  # FreeBSD ENOTSOCK (host differs)
        self.assertEqual(self.k.init_ioctl(-1,b), 9)
        self.assertEqual(self.k.count_drops(), 7)

    def test_guest_coverage_and_selection_require_every_anchor(self):
        source = 'tests/orbis/images/net_init.c'
        checks = contracts.check_names(source, (REPO/source).read_text())
        good = ''.join('ok   '+name+'\n' for name in checks)+'net-init-rc=0\n'
        self.assertTrue(run.dmem_ok(good,'net_init.c','net-init-rc'))
        for name in checks:
            self.assertFalse(run.dmem_ok(good.replace('ok   '+name+'\n',''),
                                         'net_init.c','net-init-rc'))
        plan = run.make_plan({'self': {'refused': {}}})
        records = contracts.load_toml(str(REPO/'contracts/orbis/syscalls.toml'),'syscall')
        for selector in ('net_init', 'net_init.c', '99', '113', '114', '141'):
            self.assertEqual(run.select_groups([selector],plan,records),{'setup','net_init'})


if __name__ == '__main__':
    unittest.main()
