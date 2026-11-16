"""Host contracts for 36/37/55: native routing and an unconditional reboot refusal.

Native permission, process lookup, signalling and I/O boundaries are doubled;
no host signal, filesystem sync, reboot, kernel build or VM is executed.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib
import unittest

from test_xi_skeleton import function

ROOT = Path(__file__).resolve().parents[2]
FREEBSD = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()


class ProcessControl(unittest.TestCase):
    def compile_run(self, source):
        with tempfile.TemporaryDirectory(prefix='orbis-process-control-') as tmp:
            src, exe = Path(tmp, 'control.c'), Path(tmp, 'control')
            src.write_text(source)
            subprocess.run([shutil.which('clang'), '-std=gnu17', '-Wall', '-Wextra',
                            '-Werror', '-Wno-unused-parameter',
                            '-fsanitize=address,undefined', '-fno-sanitize-recover=all',
                            str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True)

    def test_contracts_and_generated_dispatch(self):
        records = {r['nr']: r for r in tomllib.loads(
            (ROOT / 'contracts/orbis/syscalls.toml').read_text())['syscall']}
        master = (ROOT / 'kernel/sys/compat/orbis/syscalls.master').read_text()
        table = (ROOT / 'kernel/sys/compat/orbis/orbis_sysent.c').read_text()
        for nr, name, handler, kind in ((36, 'sync', 'sys_sync', 'NOPROTO'),
                                        (37, 'kill', 'sys_kill', 'NOPROTO'),
                                        (55, 'reboot', 'sys_orbis_reboot', 'STD')):
            with self.subTest(nr=nr):
                self.assertEqual(records[nr]['status'], 'implemented')
                self.assertEqual(records[nr]['test'], 'tests/orbis/test_process_control.py')
                self.assertNotIn('withheld', records[nr])
                self.assertRegex(master, rf'(?m)^{nr}\s+AUE_\w+\s+{kind}\s+\{{')
                row = next(line for line in table.splitlines()
                           if re.search(rf'/\* {nr} = ', line))
                self.assertIn('(sy_call_t *)' + handler, row)
                if nr != 55:
                    self.assertEqual(records[nr]['class'], 'freebsd')
                    self.assertIn('= ' + name + ' */', row)
                else:
                    self.assertEqual(records[nr]['class'], 'adapter')
                    self.assertTrue(records[nr]['overrides_freebsd'])
                    self.assertNotRegex(row, r'\bsys_reboot\b')

    def test_native_kill_preserves_permissions_probes_groups_and_errors(self):
        native = (FREEBSD / 'sys/kern/kern_sig.c').read_text()
        source = r'''
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <stddef.h>
typedef int pid_t;
typedef unsigned u_int;
#define _SIG_MAXSIG 128
#define SI_USER 1
#define ECAPMODE 900
#define CAP_TRACING(td) 0
#define IN_CAPABILITY_MODE(td) 0
#define CAPFAIL_SIGNAL 1
#define ktrcapfail(...) ((void)0)
#define AUDIT_ARG_SIGNUM(...) ((void)0)
#define AUDIT_ARG_PID(...) ((void)0)
#define AUDIT_ARG_PROCESS(...) ((void)0)
struct proc { int p_pid, jail, locked; };
struct ucred { int cr_ruid, jail; };
struct thread { struct proc *td_proc; struct ucred *td_ucred; };
struct kill_args { int pid, signum; };
typedef struct { int ksi_signo, ksi_code, ksi_pid, ksi_uid; } ksiginfo_t;
#define ksiginfo_init(k) (*(k)=(ksiginfo_t){0})
static struct proc self={17,1,0}, target={23,1,0};
static struct ucred cred={1000,1};
static struct thread caller={&self,&cred};
static int permission, signals, checks, groups, group, broadcast, group_error;
static struct proc *pfind_any(int pid) {
 assert(!target.locked); if(pid!=target.p_pid)return 0;
 target.locked=1; return &target;
}
/* Model the native permission boundary, including jail visibility. */
static int p_cansignal(struct thread *td, struct proc *p, int sig) {
 assert(p->locked); checks++;
 return p->jail!=td->td_ucred->jail?ESRCH:permission;
}
static void pksignal(struct proc *p,int sig,ksiginfo_t *k) {
 assert(p->locked && sig && k->ksi_signo==sig && k->ksi_code==SI_USER);
 assert(k->ksi_pid==self.p_pid && k->ksi_uid==cred.cr_ruid); signals++;
}
#define PROC_UNLOCK(p) do {assert((p)->locked);(p)->locked=0;} while(0)
static int killpg1(struct thread *td,int sig,int pg,int all,ksiginfo_t *k) {
 assert(td==&caller && sig==k->ksi_signo);
 groups++;group=pg;broadcast=all;return group_error;
}
'''
        source += function(native, 'kern_kill') + function(native, 'sys_kill')
        source += r'''
static int call(int pid,int sig) {
 struct kill_args a={pid,sig};int error=sys_kill(&caller,&a);
 assert(!target.locked);return error;
}
int main(void) {
 assert(!call(23,0) && checks==1 && !signals); /* existence/permission probe */
 assert(!call(23,9) && signals==1);
 permission=EPERM;assert(call(23,9)==EPERM && signals==1);
 assert(call(23,0)==EPERM && signals==1);
 permission=0;target.jail=2;
 assert(call(23,9)==ESRCH && call(23,0)==ESRCH && signals==1);
 target.jail=1;assert(call(99,9)==ESRCH);
 int before=checks;
 assert(call(23,-1)==EINVAL && call(23,129)==EINVAL && checks==before);
 assert(!call(0,0) && group==0 && !broadcast && groups==1);
 assert(!call(-1,9) && group==0 && broadcast && groups==2);
 assert(!call(-23,9) && group==23 && !broadcast && groups==3);
 group_error=ESRCH;assert(call(-23,0)==ESRCH);
 group_error=EPERM;assert(call(0,9)==EPERM);
 return 0;
}
'''
        self.compile_run(source)

    def test_native_sync_delegates_and_reboot_always_refuses(self):
        native = (FREEBSD / 'sys/kern/vfs_syscalls.c').read_text()
        owner = (ROOT / 'kernel/sys/compat/orbis/orbis_misc.c').read_text()
        source = r'''
#include <assert.h>
#include <errno.h>
#include <limits.h>
#include <stdarg.h>
#include <string.h>
struct thread { long td_retval[2]; };
struct sync_args { int dummy; };
struct orbis_reboot_args { int opt; };
static int calls, error, refusals;
static struct thread caller={{123,456}};
static int kern_sync(struct thread *td) {
 assert(td==&caller);calls++;return error;
}
static void sce_unsupported(struct thread *td,const char *name,const char *fmt,...) {
 assert(td==&caller && !strcmp(name,"reboot") && strstr(fmt,"host reboot refused"));
 refusals++;
}
'''
        source += function(native, 'sys_sync') + function(owner, 'sys_orbis_reboot')
        source += r'''
int main(void) {
 struct sync_args s={0};
 assert(!sys_sync(&caller,&s) && calls==1);
 error=EIO;assert(sys_sync(&caller,&s)==EIO && calls==2);
 int flags[]={0,1,2,4,8,0x100,-1,INT_MIN,INT_MAX};
 for(unsigned i=0;i<sizeof(flags)/sizeof(*flags);i++) {
  struct orbis_reboot_args r={flags[i]};
  assert(sys_orbis_reboot(&caller,&r)==EPERM && refusals==(int)i+1);
  assert(calls==2 && caller.td_retval[0]==123 && caller.td_retval[1]==456);
 }
 return 0;
}
'''
        # Any unexpected call to native reboot fails compilation/linking.
        self.compile_run(source)


if __name__ == '__main__':
    unittest.main()
