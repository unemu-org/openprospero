"""Run the production Prospero table/fetch/nosys code against kernel doubles."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
PRO = REPO / 'kernel/sys/compat/prospero'


class ProsperoSysvec(unittest.TestCase):
    def test_admission_unknown_logging_and_argument_fetch(self):
        shim = r'''
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <errno.h>
#include <stdarg.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define AUE_NULL 0
#define SY_THR_STATIC 1
#define LOG_WARNING 4
#define SV_SIGSYS 8
#define nitems(a) (sizeof(a)/sizeof((a)[0]))
struct thread;
struct sysent { int sy_narg; int (*sy_call)(struct thread *,void *); int sy_auevent,sy_entry,sy_return,sy_thrcnt; };
struct sysentvec {
 int sv_size,sv_flags;
 struct sysent *sv_table;
 const char **sv_syscallnames;
 int (*sv_fetch_syscall_args)(struct thread *);
 void (*sv_set_syscall_retval)(struct thread *,int);
 const char *sv_name;
 void *sv_onexit;
};
struct sce_proc { uint64_t prospero_nosys[17]; };
struct proc { int p_pid; const char *p_comm; struct sce_proc data; };
struct frame { uint64_t tf_rip,tf_r10,tf_r11,tf_rcx,tf_rflags,tf_trapno,tf_addr,tf_rax,tf_rdx; };
struct thread { struct proc *td_proc; struct frame *td_frame;
 long td_retval[2];
 struct { unsigned code,original_code; struct sysent *callp; uint64_t args[8]; } td_sa; };
static struct sce_proc *sce_proc_get(struct proc *p) { return &p->data; }
#define PROC_LOCK(p) ((void)(p))
#define PROC_UNLOCK(p) ((void)(p))
struct sysent orbis_sysent[1024], nosys_sysent;
const char *orbis_syscallnames[1024];
static struct sysentvec *sce_prospero_sysvec;
static int lines, last_pid; static unsigned last_code; static uintmax_t last_rip;
static void kernel_log(int level,const char *fmt,...) {
 va_list ap;va_start(ap,fmt);last_pid=va_arg(ap,int);
 assert(strcmp(va_arg(ap,const char *),"fixture")==0);
 last_code=va_arg(ap,unsigned);last_rip=va_arg(ap,uintmax_t);va_end(ap);lines++;
}
#define log kernel_log
static int fetch_error,fetch_calls;
static void cpu_set_syscall_retval(struct thread *td,int error) { (void)td;(void)error; }
static int cpu_fetch_syscall_args(struct thread *td) {
 fetch_calls++; unsigned nr=td->td_frame->tf_rax;
 td->td_sa.code=td->td_sa.original_code=nr;
 td->td_sa.callp=nr<1024 ? &sce_prospero_sysvec->sv_table[nr] : &nosys_sysent;
 return fetch_error;
}
static int known(struct thread *td,void *a) { return 73; }
'''
        header = (PRO / 'prospero.h').read_text()
        code = '\n'.join(re.sub(r'^#include[^\n]*', '', (PRO / name).read_text(), flags=re.M)
                         for name in ('prospero_sysent.c', 'prospero_sysvec.c'))
        main = r'''
int main(void) {
 struct sysentvec shared={.sv_flags=SV_SIGSYS|1,.sv_onexit=(void *)0x1234};
 for(int i=0;i<1024;i++) {
  orbis_sysent[i]=(struct sysent){.sy_call=known,.sy_narg=6,.sy_entry=91,.sy_return=92,.sy_thrcnt=SY_THR_STATIC};
  orbis_syscallnames[i]="orbis-known";
 }
 orbis_sysent[4].sy_narg=3;orbis_sysent[20].sy_narg=0;
 prospero_sysvec_install(&shared);
 assert(!strcmp(sce_prospero_sysvec->sv_name,"Prospero ELF64"));
 assert(sce_prospero_sysvec->sv_onexit==shared.sv_onexit);
 assert(!(sce_prospero_sysvec->sv_flags & SV_SIGSYS));
 assert(shared.sv_flags & SV_SIGSYS);
 for(int i=0;i<1024;i++) {
  bool admitted=i==4 || i==20;
  assert(prospero_sysent[i].sy_call==(admitted ? known : prospero_nosys));
  assert(prospero_sysent[i].sy_thrcnt==SY_THR_STATIC);
  assert(prospero_sysent[i].sy_narg==(i==4 ? 3:0));
  assert(prospero_sysent[i].sy_entry==0 && prospero_sysent[i].sy_return==0);
  assert(orbis_sysent[i].sy_entry==91 && orbis_sysent[i].sy_return==92);
 }
 struct proc p={.p_pid=11,.p_comm="fixture"},p2={.p_pid=12,.p_comm="fixture"};
 struct frame f={.tf_rip=0x456,.tf_rcx=7,.tf_rflags=8,.tf_trapno=99,.tf_addr=99};
 struct thread t={.td_proc=&p,.td_frame=&f};
 unsigned numbers[]={599,599,725,725,1023,1024,99999,0,198};
 for(unsigned i=0;i<nitems(numbers);i++) {
  f.tf_rax=numbers[i];
  assert(prospero_fetch_syscall_args(&t)==0);
  assert(f.tf_r10==7 && f.tf_r11==8 && f.tf_trapno==0 && f.tf_addr==0);
  assert(t.td_sa.callp->sy_narg==0);
  assert(t.td_sa.callp->sy_call(&t,NULL)==ENOSYS);
 }
 assert(lines==6 && last_pid==11 && last_code==198 && last_rip==0x456);
 assert(fetch_calls==0);
 t.td_proc=&p2;t.td_sa.original_code=599;assert(prospero_nosys(&t,NULL)==ENOSYS);
 assert(lines==7 && last_pid==12);
 memset(&p2.data,0,sizeof(p2.data)); /* new image/new process state */
 assert(prospero_nosys(&t,NULL)==ENOSYS && lines==8);
 f.tf_rax=4;fetch_error=EFAULT;assert(prospero_fetch_syscall_args(&t)==EFAULT);
 puts("prospero table/fetch/nosys PASS");return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='prospero-sysvec-') as tmp:
            src, exe = Path(tmp, 'probe.c'), Path(tmp, 'probe')
            src.write_text(shim + header + code + main)
            subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-O1', '-g',
                            '-Wall', '-Werror', '-Wno-unused-function',
                            '-fsanitize=address,undefined', '-fno-sanitize-recover=all',
                            str(src), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=60)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('prospero table/fetch/nosys PASS', result.stdout)


if __name__ == '__main__':
    unittest.main()
