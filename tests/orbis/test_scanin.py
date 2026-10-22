"""Execute scanin plus production dmem/VM handlers; no firmware or console."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib
import unittest

import build
import run
import test_dmem
from test_metadbg import KERNEL_WARNINGS

REPO = Path(__file__).resolve().parents[2]
SCE = REPO / 'kernel/sys/compat/sce'


def program():
    text = test_dmem.program()
    text = text.replace('struct cdevsw {', 'struct uio; struct knote;\nstruct cdevsw {')
    text = text.replace(' int d_version; const char *d_name;', ''' int d_version; const char *d_name;
 int (*d_read)(struct cdev *, struct uio *, int);
 int (*d_write)(struct cdev *, struct uio *, int);
 int (*d_poll)(struct cdev *, int, struct thread *);
 int (*d_kqfilter)(struct cdev *, struct knote *);''')
    text = text.replace('const char *fmt, int i)', 'const char *fmt, ...)')
    text = text.replace('(void)fmt; if(i==fail_node)', '(void)fmt; if(a->mda_unit==fail_node)')
    text += r'''
#include <poll.h>
#include <stdio.h>
#define M_SCESCANIN 0
#define FIONBIO 0x8004667eUL
#define FIOASYNC 0x8004667dUL
#define IOCPARM_LEN(c) (((c)>>16)&0x1fff)
#define SX_SYSINIT(name,lock,label)
struct uio { struct thread *uio_td; };
struct knote { int unused; };
struct scan_handle { void *data; void (*destroy)(void *); };
static struct scan_handle scan_handles[2];
static int scan_current, scan_fail_priv;
static int devfs_set_cdevpriv(void *p, void (*destroy)(void *)) {
 if(scan_fail_priv) return ENOMEM;
 assert(!scan_handles[scan_current].data);
 scan_handles[scan_current]=(struct scan_handle){p,destroy};return 0;
}
static int devfs_get_cdevpriv(void **out) {
 *out=scan_handles[scan_current].data;return *out ? 0 : ENOENT;
}
static u_int atomic_load_acq_int(u_int *p) { return *p; }
static void atomic_add_acq_int(u_int *p,u_int n) { *p+=n; }
static void atomic_subtract_rel_int(u_int *p,u_int n) { assert(*p>=n);*p-=n; }
static int atomic_testandset_int(volatile u_int *p,u_int bit) {
 unsigned old=*p;*p|=1U<<bit;return (old&(1U<<bit))!=0;
}
#include <compat/sce/sce_scanin.h>
'''
    source = (SCE / 'sce_scanin.c').read_text()
    text += source[source.index('/* Start of the handlers'):source.index('/* End of the handlers')]
    text += (REPO / 'tests/orbis/host/scanin.c').read_text()
    return text


class Scanin(unittest.TestCase):
    def test_exec_handshake_and_live_parent_syscalls(self):
        # A native syscall number need not be live in the Sony personality.
        records = {r['nr']: r for r in tomllib.loads(
            (REPO / 'contracts/orbis/syscalls.toml').read_text())['syscall']}
        guest = (REPO / 'tests/orbis/images/scanin.c').read_text()
        for nr in map(int, re.findall(r'\b[SC]\(\s*(\d+)\s*,', guest)):
            self.assertIn(records[nr]['status'], ('partial', 'implemented'),
                          f'scanin parent uses unavailable Sony syscall {nr}')
        native = (REPO / 'tests/orbis/images/av_devices_native.c').read_text()
        native = native.replace('#include "sce_test.h"', '')
        native = native.replace('int main(long *ap)', 'static int native_main(long *ap)')
        shim = r'''
#include <assert.h>
#include <errno.h>
#include <poll.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <sys/socket.h>
#include <unistd.h>
typedef long i64;
static int inject_timeout;
static atomic_int done;
static void out(const char *s) { (void)s; }
static i64 sc6(i64 nr,i64 a,i64 b,i64 c,i64 d,i64 e,i64 g,int *failed) {
 (void)d;(void)e;(void)g;
 *failed=0;
 switch(nr) {
 case 5: *failed=1;return 1; /* Native device access: EPERM. */
 case 3: return read((int)a,(void *)b,(size_t)c);
 case 4: return write((int)a,(const void *)b,(size_t)c);
 case 209:
  assert(c==5000); /* Handshake failure must have a bounded wait. */
  return inject_timeout ? 0 : poll((struct pollfd *)a,(nfds_t)b,(int)c);
 default: assert(0 && "unexpected native syscall (including kill)");return -1;
 }
}
'''
        harness = r'''
struct job { long args[4]; int result; };
static void *execute(void *p) {
 struct job *job=p;job->result=native_main(job->args);
 atomic_store(&done,1);return NULL;
}
int main(void) {
 for(int wrong=0;wrong<2;wrong++) {
  int pair[2];assert(socketpair(AF_UNIX,SOCK_STREAM,0,pair)==0);
  char number[24];snprintf(number,sizeof(number),"%d",pair[1]);
  struct job job={{3,0,0,(long)number},-1};pthread_t thread;
  atomic_store(&done,0);assert(!pthread_create(&thread,NULL,execute,&job));
  struct pollfd p={pair[0],POLLIN,0};char byte=0;
  assert(poll(&p,1,2000)==1 && read(pair[0],&byte,1)==1 && byte=='R');
  assert(!atomic_load(&done)); /* Exec helper cannot exit before hold checks. */
  assert(write(pair[0],wrong ? "X" : "G",1)==1);
  assert(!pthread_join(thread,NULL) && job.result==wrong);
  close(pair[0]);close(pair[1]);
 }
 int pair[2];assert(socketpair(AF_UNIX,SOCK_STREAM,0,pair)==0);
 char number[24];snprintf(number,sizeof(number),"%d",pair[1]);
 long args[]={3,0,0,(long)number};inject_timeout=1;
 assert(native_main(args)==1); /* Missing ack fails, never succeeds or hangs. */
 close(pair[0]);close(pair[1]);return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='orbis-scanin-exec-') as directory:
            src, exe = Path(directory, 'test.c'), Path(directory, 'test')
            src.write_text(shim + native + harness)
            subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-pthread',
                            '-Wall', '-Wextra', '-Werror', '-fsanitize=address,undefined',
                            str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True, timeout=10)

    def test_backing_layout_validation_lifetime_and_isolation_with_sanitizers(self):
        with tempfile.TemporaryDirectory(prefix='orbis-scanin-') as directory:
            src, exe = Path(directory, 'test.c'), Path(directory, 'test')
            src.write_text(program())
            subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-O1', '-g',
                            '-Wall', '-Wextra', '-Werror', '-Wno-unused-function',
                            '-fsanitize=address,undefined', '-I', str(REPO / 'kernel/sys'),
                            str(src), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=15)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('scanin host: backing checksum permissions cleanup isolation PASS', result.stdout)

    def test_freebsd_headers_with_real_module_warning_flags(self):
        freebsd = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        with tempfile.TemporaryDirectory(prefix='orbis-scanin-headers-') as directory:
            Path(directory, 'machine').symlink_to(freebsd / 'sys/amd64/include')
            Path(directory, 'x86').symlink_to(freebsd / 'sys/x86/include')
            result = subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-target',
                                     'x86_64-unknown-freebsd15', '-ffreestanding', '-fsyntax-only',
                                     '-std=gnu17', '-nostdinc', *KERNEL_WARNINGS, '-I', directory,
                                     '-I', str(freebsd / 'sys'), '-I', str(freebsd / 'include'),
                                     '-I', str(REPO / 'kernel/sys'), '-D_KERNEL', '-DKLD_MODULE',
                                     '-DWITNESS', '-DINVARIANTS', '-D__printf__=__freebsd_kprintf__',
                                     str(SCE / 'sce_scanin.c')], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_contract_runner_devfs_and_guest_build(self):
        record = next(d for d in tomllib.loads((REPO / 'contracts/orbis/devices.toml').read_text())['device']
                      if d['name'] == 'scanin')
        self.assertEqual(record['status'], 'partial')
        self.assertIn(tuple(record['test'].split('#')), run.make_plan({'self': {'refused': {}}}).anchors)
        self.assertIn('add path scanin unhide', (REPO / 'config/devfs.orbis.rules').read_text())
        with tempfile.TemporaryDirectory(prefix='orbis-scanin-image-') as directory:
            build.build_image(os.environ.get('CC') or shutil.which('clang'),
                              shutil.which('ld.lld') or '/opt/homebrew/opt/lld/bin/ld.lld',
                              'scanin', [str(Path(build.IMAGES, name)) for name in ('sce_crt.S', 'fork_child.S', 'scanin.c')],
                              directory)


if __name__ == '__main__':
    unittest.main()
