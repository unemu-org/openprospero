"""Run the production Sony ftruncate adapter with checked file/rights doubles."""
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
#define SCE_PAGE_SIZE 16384
#define SCE_PAGE_MASK 16383
#define OFF_MAX INT64_MAX
#define FWRITE 2
#define DTYPE_SHM 8
#define AUDIT_ARG_FD(x) ((void)(x))
#define AUDIT_ARG_FILE(p,f) ((void)(p),(void)(f))
#define roundup2(x,y) (((x)+((y)-1))&~((y)-1))
typedef int64_t off_t;
struct thread { void *td_ucred; int *td_proc; };
struct file { unsigned f_flag, f_type; void *f_data; };
struct orbis_ftruncate_args { int fd; off_t length; };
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
        record = next(r for r in records if r['nr'] == 480)
        self.assertEqual(record['class'], 'adapter')
        self.assertIn(tuple(record['test'].split('#')), run.make_plan({'self': {'refused': {}}}).anchors)
