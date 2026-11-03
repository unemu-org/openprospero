"""Run the production Orbis shm adapters with COMPAT12 and file/rights doubles."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest
import tomllib
import run

REPO = Path(__file__).resolve().parents[2]


class ShmPages(unittest.TestCase):
    def test_selected_file_rights_rounding_errors_and_native_delegation(self):
        preamble = r'''
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <stdbool.h>
#include <stdio.h>
#define COMPAT_FREEBSD12 1
#define SCE_PAGE_SIZE 16384
#define SCE_PAGE_MASK 16383
#define OFF_MAX INT64_MAX
#define FWRITE 2
#define DTYPE_SHM 8
#define AUDIT_ARG_FD(x) ((void)(x))
#define AUDIT_ARG_FILE(p,f) ((void)(p),(void)(f))
#define roundup2(x,y) (((x)+((y)-1))&~((y)-1))
typedef int64_t off_t;
struct thread { void *td_ucred; int *td_proc; long td_retval[2]; };
struct file { unsigned f_flag, f_type; void *f_data; };
struct orbis_ftruncate_args { int fd; off_t length; };
struct orbis_shm_open_args { const char *path; int flags; unsigned short mode; };
struct freebsd12_shm_open_args { const char *path; int flags; unsigned short mode; };
static struct thread *expected_td;
static const char *expected_path;
static int expected_flags, shm_error, shm_calls;
static unsigned short expected_mode;
static int freebsd12_shm_open(struct thread *td, struct freebsd12_shm_open_args *ap) {
 assert(td==expected_td && ap->path==expected_path && ap->flags==expected_flags && ap->mode==expected_mode);
 shm_calls++;
 if (!shm_error) td->td_retval[0]=42;
 return shm_error;
}
static int cap_ftruncate_rights, held, get_error, truncate_error, calls;
static off_t actual;
static bool large;
static struct file selected;
static int fget(struct thread *td,int fd,const int *rights,struct file **fp) {
 (void)td; assert(rights==&cap_ftruncate_rights);
 if (get_error) return get_error;
 if (fd!=7) return EBADF;
 *fp=&selected;held++;return 0;
}
static void fdrop(struct file *fp,struct thread *td) {
 (void)td;assert(fp==&selected && held==1);held--;
}
static bool shm_largepage(void *data) { assert(data==&selected);return large; }
static int fo_truncate(struct file *fp,off_t len,void *cred,struct thread *td) {
 assert(fp==&selected && held==1 && cred==td->td_ucred);actual=len;calls++;return truncate_error;
}
'''
        checks = r'''
int main(void) {
 struct thread td={0};struct orbis_ftruncate_args a={7,0};
 /* Exercise exact COMPAT12 delegation, including unknown flags and invalid
  * pointers. The adapter must neither validate nor dereference the path. */
 const struct { int input, delegated; } flags[]={
  {0x202,0x202},{0x200202,0x202},{0x200000,0},{0x200002,2},
  {0x200a00,0xa00},{0xa02,0xa02},{0x600202,0x400202},
  {0x10000000,0x10000000},{0,0},{-1,-2097153},{INT32_MIN,INT32_MIN}
 };
 const int errors[]={0,EINVAL,EFAULT,ENOENT,EEXIST,EACCES,EMFILE,ENOSPC};
 const char *paths[]={"/probe-owned",NULL,(const char *)(uintptr_t)1};
 const unsigned short modes[]={0,0600,0666,0xffff};
 expected_td=&td;
 for (unsigned i=0;i<sizeof(flags)/sizeof(flags[0]);i++)
  for (unsigned j=0;j<sizeof(errors)/sizeof(errors[0]);j++)
   for (unsigned k=0;k<sizeof(paths)/sizeof(paths[0]);k++)
    for (unsigned m=0;m<sizeof(modes)/sizeof(modes[0]);m++) {
     struct orbis_shm_open_args ap={paths[k],flags[i].input,modes[m]};
     expected_path=paths[k];expected_flags=flags[i].delegated;expected_mode=modes[m];
     shm_error=errors[j];shm_calls=0;td.td_retval[0]=1234;td.td_retval[1]=5678;
     assert(sys_orbis_shm_open(&td,&ap)==shm_error && shm_calls==1);
     assert(td.td_retval[0]==(shm_error ? 1234 : 42) && td.td_retval[1]==5678);
     assert(ap.path==paths[k] && ap.flags==flags[i].input && ap.mode==modes[m]);
    }
 selected=(struct file){FWRITE,DTYPE_SHM,&selected};
 const off_t values[]={0,1,0xf28,4096,4097,16383,16384,16385,0x10001};
 const off_t sizes[]={0,16384,16384,16384,16384,16384,16384,32768,81920};
 for (unsigned i=0;i<sizeof(values)/sizeof(values[0]);i++) {
  a.length=values[i];assert(!sys_orbis_ftruncate(&td,&a) && actual==sizes[i] && !held);
 }
 selected.f_type=1;
 for (unsigned i=0;i<sizeof(values)/sizeof(values[0]);i++) {
  a.length=values[i];assert(!sys_orbis_ftruncate(&td,&a) && actual==values[i] && !held);
 }
 selected.f_type=DTYPE_SHM;large=true;a.length=4097;
 assert(!sys_orbis_ftruncate(&td,&a) && actual==4097);large=false;
 int prev=calls;selected.f_flag=0;
 assert(sys_orbis_ftruncate(&td,&a)==EINVAL && calls==prev && !held);selected.f_flag=FWRITE;
 a.fd=-1;assert(sys_orbis_ftruncate(&td,&a)==EBADF && !held);
 a.length=-1;assert(sys_orbis_ftruncate(&td,&a)==EINVAL && !held);a.fd=7;
 a.length=INT64_MAX;assert(sys_orbis_ftruncate(&td,&a)==EFBIG && calls==prev && !held);
 a.length=INT64_MAX-16383;assert(!sys_orbis_ftruncate(&td,&a) && actual==a.length && !held);
 a.length=1;get_error=93;assert(sys_orbis_ftruncate(&td,&a)==93 && !held);get_error=0;
 truncate_error=EPERM;assert(sys_orbis_ftruncate(&td,&a)==EPERM && !held);
 truncate_error=ENOMEM;assert(sys_orbis_ftruncate(&td,&a)==ENOMEM && !held);
 puts("Sony shm pages host PASS");return 0;
}
'''
        production = (REPO / 'kernel/sys/compat/sce/sce_shm.c').read_text()
        production = re.sub(r'^#include .*$', '', production, flags=re.M)
        with tempfile.TemporaryDirectory(prefix='orbis-shm-pages-') as tmp:
            path = Path(tmp)
            (path / 'test.c').write_text(preamble + production + checks)
            cc = os.environ.get('CC') or shutil.which('clang')
            result = subprocess.run([cc, '-Wall', '-Wextra', '-Werror',
                                     '-fsanitize=address,undefined', str(path / 'test.c'),
                                     '-o', str(path / 'test')], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            subprocess.run([str(path / 'test')], check=True)

    def test_live_shm_contract_uses_the_focused_guest_anchor(self):
        records = tomllib.loads((REPO / 'contracts/orbis/syscalls.toml').read_text())['syscall']
        anchors = run.make_plan({'self': {'refused': {}}}).anchors
        for nr in (480, 482):
            with self.subTest(nr=nr):
                record = next(r for r in records if r['nr'] == nr)
                self.assertEqual(record['class'], 'adapter')
                self.assertIn(tuple(record['test'].split('#')), anchors)

    def test_shm_open_uses_generated_orbis_entry_and_measured_evidence(self):
        table = (REPO / 'kernel/sys/compat/orbis/orbis_sysent.c').read_text()
        entry = next(line for line in table.splitlines()
                     if line.endswith('/* 482 = orbis_shm_open */'))
        self.assertIn('(sy_call_t *)sys_orbis_shm_open', entry)
        self.assertIn('AS(orbis_shm_open_args)', entry)
        self.assertIn('AUE_SHMOPEN', entry)
        record = (REPO / 'tests/experiments/t6_shm_flag.expected').read_text()
        for phase, raw, cf in (('missing_A_extra', 2, 1),
                               ('missing_A_extra_rdwr', 2, 1),
                               ('existing_B_excl_extra', 17, 1)):
            self.assertRegex(record, rf'call phase {phase} op shm_open .* raw {raw} .* cf {cf} ')
        for phase in ('create_A_plain', 'create_B_extra', 'reopen_A_extra', 'reopen_B_plain'):
            self.assertIn(f'value phase {phase} F_GETFL 00000002', record)
