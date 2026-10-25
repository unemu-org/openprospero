"""Production codec-proxy peer adapter: real errors and held-file semantics."""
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
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <errno.h>
#include <stdbool.h>
#include <stdio.h>
typedef unsigned long u_long;
#define DTYPE_SOCKET 2
#define SOCK_STREAM 1
#define AF_UNIX 1
#define SOPT_GET 0
#define SOL_LOCAL 0
#define LOCAL_PEERCRED 1
#define SCE_LOCAL_PEER_ENABLE 0x80049301UL
#define SCE_LOCAL_PEER_PID 0x40049303UL
struct filedesc { bool locked; };
struct proc { struct filedesc *p_fd; };
struct thread { struct proc *td_proc; };
struct domain { int dom_family; };
struct protosw { struct domain *pr_domain; };
struct socket { int so_type; struct protosw *so_proto; };
struct file { int f_type, refs; void *f_data; };
struct xucred { int cr_pid; };
struct sockopt { int sopt_dir,sopt_level,sopt_name; void *sopt_val; size_t sopt_valsize; struct thread *sopt_td; };
static struct filedesc table;
static struct proc proc={&table};
static struct thread td={&proc};
static struct domain domain={AF_UNIX};
static struct protosw protocol={&domain};
static struct socket socket={SOCK_STREAM,&protocol};
static struct file file={DTYPE_SOCKET,0,&socket};
static int cap_error, backend_error, peer=2345, visits;
#define FILEDESC_SLOCK(t) do { assert(!(t)->locked);(t)->locked=true; } while(0)
#define FILEDESC_SUNLOCK(t) do { assert((t)->locked);(t)->locked=false; } while(0)
static struct file *fget_noref(struct filedesc *t,int fd) { assert(t->locked);return fd==3?&file:NULL; }
static int cap_ioctl_check(struct filedesc *t,int fd,u_long c) { assert(t->locked && fd==3);(void)c;return cap_error; }
static bool fhold(struct file *f) { assert(table.locked);f->refs++;return true; }
static void fdrop(struct file *f,struct thread *t) { assert(!table.locked && f==&file && t==&td && f->refs==1);f->refs--; }
static int copyin(const void *src,void *dst,size_t n) { if(!src)return EFAULT;memcpy(dst,src,n);return 0; }
static int copyout(const void *src,void *dst,size_t n) { if(!dst)return EFAULT;memcpy(dst,src,n);return 0; }
#define bzero(p,n) memset(p,0,n)
static int sogetopt(struct socket *s,struct sockopt *opt) {
 assert(s==&socket && file.refs==1 && !table.locked && !opt->sopt_td);
 assert(opt->sopt_level==SOL_LOCAL && opt->sopt_name==LOCAL_PEERCRED && opt->sopt_dir==SOPT_GET);
 visits++;if(backend_error)return backend_error;
 ((struct xucred *)opt->sopt_val)->cr_pid=peer;return 0;
}
'''
MAIN = r'''
int main(void) {
 uint32_t enable=1;struct { int pid;uint32_t guard; } result={0,0xa5};
 assert(!sce_net_local_ioctl(&td,3,SCE_LOCAL_PEER_ENABLE,&enable));
 assert(!file.refs && !visits);
 assert(!sce_net_local_ioctl(&td,3,SCE_LOCAL_PEER_PID,&result.pid) && result.pid==peer && result.guard==0xa5);
 peer=9876;assert(!sce_net_local_ioctl(&td,3,SCE_LOCAL_PEER_PID,&result.pid) && result.pid==9876);
 assert(sce_net_local_ioctl(&td,3,SCE_LOCAL_PEER_ENABLE,NULL)==EFAULT);
 assert(sce_net_local_ioctl(&td,3,SCE_LOCAL_PEER_PID,NULL)==EFAULT);
 enable=0;assert(sce_net_local_ioctl(&td,3,SCE_LOCAL_PEER_ENABLE,&enable)==EINVAL);
 backend_error=ENOTCONN;assert(sce_net_local_ioctl(&td,3,SCE_LOCAL_PEER_PID,&result.pid)==ENOTCONN && result.pid==9876);backend_error=0;
 assert(sce_net_local_ioctl(&td,3,SCE_LOCAL_PEER_PID^0x10000,&result.pid)==ENOTTY);
 assert(sce_net_local_ioctl(&td,3,SCE_LOCAL_PEER_PID^0x80000000,&result.pid)==ENOTTY);
 domain.dom_family=2;assert(sce_net_local_ioctl(&td,3,SCE_LOCAL_PEER_PID,&result.pid)==EOPNOTSUPP);domain.dom_family=AF_UNIX;
 socket.so_type=2;assert(sce_net_local_ioctl(&td,3,SCE_LOCAL_PEER_PID,&result.pid)==EOPNOTSUPP);socket.so_type=SOCK_STREAM;
 file.f_type=0;assert(sce_net_local_ioctl(&td,3,SCE_LOCAL_PEER_PID,&result.pid)==ENOTSOCK);file.f_type=DTYPE_SOCKET;
 assert(sce_net_local_ioctl(&td,-1,SCE_LOCAL_PEER_PID,&result.pid)==EBADF);
 cap_error=EPERM;assert(sce_net_local_ioctl(&td,3,SCE_LOCAL_PEER_PID,&result.pid)==EPERM);
 assert(!file.refs && !table.locked);puts("local socket host PASS");return 0;
}
'''


class LocalSocket(unittest.TestCase):
    def test_native_peer_credentials_and_error_paths(self):
        source = (REPO / 'kernel/sys/compat/sce/sce_socket.c').read_text()
        source = re.sub(r'^#include .*\n', '', source, flags=re.M)
        with tempfile.TemporaryDirectory(prefix='orbis-peer-') as directory:
            src, exe = Path(directory, 'test.c'), Path(directory, 'test')
            src.write_text(SHIM + source + MAIN)
            compiled = subprocess.run([os.environ.get('CC') or shutil.which('clang'),
                '-O1', '-g', '-Wall', '-Wextra', '-Werror', '-fsanitize=address,undefined',
                str(src), '-o', str(exe)], capture_output=True, text=True)
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
