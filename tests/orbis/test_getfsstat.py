"""Execute the production 395 adapter; mock only native VFS and user copyout."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]


class Getfsstat(unittest.TestCase):
    def test_conversion_capacity_faults_and_native_errors(self):
        source = Path(os.environ.get('FREEBSD_SRC',
                      Path.home() / 'src/orbkit-dev/freebsd-src'))
        header = (source / 'sys/sys/mount.h').read_text()
        # Actual pinned native/compat declarations, including every field/padding.
        structs = '\n'.join(re.search(r'struct ' + name + r' \{.*?\n\};',
                                     header, re.S)[0]
                            for name in ('statfs', 'freebsd11_statfs'))
        structs = structs.replace('uid_t', 'uint32_t').replace('fsid_t', 'test_fsid_t')
        preamble = r'''
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define MFSNAMELEN 16
#define MNAMELEN 1024
#define FREEBSD11_STATFS_VERSION 0x20030518
#define MIN(a,b) ((a)<(b)?(a):(b))
#define UIO_SYSSPACE 1
#define M_STATFS 2
typedef struct { int32_t val[2]; } test_fsid_t;
struct thread { long td_retval[2]; };
'''
        doubles = r'''
struct orbis_getfsstat_args { struct freebsd11_statfs *buf; long bufsize; int mode; };
static size_t asked, allocations, frees;
static int native_error;
static struct statfs records[2];
static int kern_getfsstat(struct thread *td, struct statfs **buf, size_t size,
                         size_t *count, int seg, int mode) {
 (void)td; assert(seg == UIO_SYSSPACE); asked=size; *buf=NULL;
 if (mode != 1 && mode != 2) return EINVAL;
 if (native_error) return native_error;
 if (!size) { *count=2; return 0; }
 *count=MIN(size/sizeof(**buf),2);
 *buf=malloc(*count*sizeof(**buf)); assert(*buf); allocations++;
 memcpy(*buf,records,*count*sizeof(**buf)); return 0;
}
static void release(void *buf, int kind) {
 assert(kind==M_STATFS); if(buf) { frees++; free(buf); }
}
#define free release
static int copyout(const void *from, void *to, size_t n) {
 if ((uintptr_t)to < 4096) return EFAULT;
 memcpy(to,from,n); return 0;
}
#undef strlcpy
#define strlcpy test_strlcpy
static size_t strlcpy(char *dst, const char *src, size_t cap) {
 size_t n=strlen(src), copy=MIN(n,cap-1);
 memcpy(dst,src,copy); dst[copy]=0; return n;
}
'''
        checks = r'''
int main(void) {
 struct thread td={{-1,0}};
 struct { struct freebsd11_statfs entries[2]; unsigned char guard[472]; } out;
 struct orbis_getfsstat_args ap={out.entries,sizeof(out.entries),2};
 memset(records,0xa5,sizeof(records));
 for (int i=0;i<2;i++) {
  records[i].f_type=42+i; records[i].f_flags=0x1234+i;
  records[i].f_bsize=16384; records[i].f_bavail=-31-i;
  records[i].f_ffree=-7; records[i].f_owner=123;
  memset(records[i].f_fstypename,'t',15); records[i].f_fstypename[15]=0;
  memset(records[i].f_mntfromname,'f',1023); records[i].f_mntfromname[1023]=0;
  memset(records[i].f_mntonname,'m',1023); records[i].f_mntonname[1023]=0;
 }
 for (long size=0;size<=1417;size++) {
  memset(&out,0xcc,sizeof(out)); ap.buf=out.entries; ap.bufsize=size;
  assert(sys_orbis_getfsstat(&td,&ap)==0);
  size_t n=MIN((size_t)size/472,2);
  assert(td.td_retval[0]==(long)n);
  assert(asked==((size_t)size/472)*sizeof(struct statfs));
  for (size_t i=n*472;i<sizeof(out);i++) assert(((unsigned char *)&out)[i]==0xcc);
  for (size_t i=0;i<n;i++) {
   struct freebsd11_statfs *p=&out.entries[i]; struct statfs *s=&records[i];
   assert(p->f_version==FREEBSD11_STATFS_VERSION);
#define SAME(field) assert(p->field==s->field)
   SAME(f_type); SAME(f_flags); SAME(f_bsize); SAME(f_iosize);
   SAME(f_blocks); SAME(f_bfree); SAME(f_bavail); SAME(f_files); SAME(f_ffree);
   SAME(f_syncwrites); SAME(f_asyncwrites); SAME(f_syncreads); SAME(f_asyncreads);
   SAME(f_namemax); SAME(f_owner);
   assert(!memcmp(&p->f_fsid,&s->f_fsid,sizeof(p->f_fsid)));
   for (int j=0;j<10;j++) assert(!p->f_spare[j]);
   for (int j=0;j<80;j++) assert(!p->f_charspare[j]);
   assert(!strcmp(p->f_fstypename,s->f_fstypename));
   assert(strlen(p->f_mntfromname)==87 && strlen(p->f_mntonname)==87);
   assert(!memcmp(p->f_mntonname,s->f_mntonname,87));
   assert(!memcmp(p->f_mntfromname,s->f_mntfromname,87));
  }
 }
 ap.buf=NULL; ap.bufsize=LONG_MAX;
 assert(sys_orbis_getfsstat(&td,&ap)==0 && td.td_retval[0]==2 && asked==0);
 ap.buf=out.entries;
 assert(sys_orbis_getfsstat(&td,&ap)==EINVAL); /* multiplication overflow */
 ap.bufsize=-1; assert(sys_orbis_getfsstat(&td,&ap)==EINVAL);
 ap.bufsize=472; ap.mode=99; assert(sys_orbis_getfsstat(&td,&ap)==EINVAL);
 ap.mode=1; ap.buf=(void *)1; assert(sys_orbis_getfsstat(&td,&ap)==EFAULT);
 ap.buf=out.entries; native_error=EIO;
 assert(sys_orbis_getfsstat(&td,&ap)==EIO);
 assert(allocations==frees);
 return 0;
}
'''
        production = (REPO / 'kernel/sys/compat/sce/sce_fs.c').read_text()
        production = re.sub(r'^#include .*$', '', production, flags=re.M)
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            (path / 'test.c').write_text(preamble + '\n#include <limits.h>\n' +
                                       structs + doubles + production + checks)
            cc = os.environ.get('CC') or shutil.which('clang')
            result = subprocess.run([cc, '-Wall', '-Wextra', '-Werror', str(path / 'test.c'),
                                     '-o', str(path / 'test')], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            subprocess.run([str(path / 'test')], check=True)


if __name__ == '__main__':
    unittest.main()
