"""Execute the real open-only handlers under sanitizers; build VM fixtures."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

import build

REPO = Path(__file__).resolve().parents[2]


class ScreenShot(unittest.TestCase):
    def test_admission_rollback_native_exec_hold_refusal_and_reload(self):
        # Reuse the device/descriptor doubles, not NPDRM's implementation.
        shim = (REPO / 'tests/orbis/host/npdrm_shim.h').read_text().replace('npdrm', 'sshot')
        source = (REPO / 'kernel/sys/compat/sce/sce_sshot.c').read_text()
        source = source[source.index('/* Start of the handlers'):source.index('/* End of the handlers')]
        cases = r'''
int main(void) {
 struct handle a={0},b={0};curthread=&td;current_file=&a;
 fail_make=1;assert(sce_sshot_load()==EEXIST && !sce_sshot_dev);sce_sshot_unload();
 fail_make=0;assert(!sce_sshot_load());
 assert(sce_sshot_open(&node,2,0,&native_td)==EPERM);
 assert(sce_sshot_open(&node,2,0,&prospero_td)==EPERM && !sce_sshot_busy());
 fail_priv=1;assert(sce_sshot_open(&node,2,0,&td)==ENOMEM && !sce_sshot_busy());
 fail_priv=0;assert(!sce_sshot_open(&node,2,0,&td) && sce_sshot_busy());
 current_file=&b;assert(!sce_sshot_open(&node,2,0,&td) && sce_sshot_refs==2);
 unsigned char payload[112],before[112];memset(payload,0xa5,sizeof payload);memcpy(before,payload,sizeof payload);
 unsigned long cmds[]={0xc0709d01,0xc0719d01,0x80709d01,0x20009dff};
 for(unsigned i=0;i<sizeof cmds/sizeof *cmds;i++)
  assert(sce_sshot_ioctl(&node,cmds[i],(char *)payload,0,&td)==ENOTTY && !memcmp(payload,before,sizeof payload));
 struct uio uio={&td,112};
 assert(sce_sshot_stream(&node,&uio,0)==ENODEV && uio.uio_resid==112);
 assert(sce_sshot_mmap(&node,NULL,0,NULL,0)==EINVAL);
 /* Inherited/passed descriptors retain the unload hold after native exec. */
 assert(sce_sshot_ioctl(&node,cmds[0],(char *)payload,0,&native_td)==EPERM);
 curthread=&native_td;uio.uio_td=&native_td;
 assert(sce_sshot_stream(&node,&uio,0)==EPERM && sce_sshot_mmap(&node,NULL,0,NULL,0)==EPERM);
 a.dtor(a.data);assert(sce_sshot_busy() && sce_sshot_refs==1);
 b.dtor(b.data);assert(!sce_sshot_busy());sce_sshot_unload();assert(destroyed==1);
 assert(!sce_sshot_load());sce_sshot_unload();assert(destroyed==2);
 sce_exec_sysvec=NULL;assert(sce_sshot_open(&node,2,0,&td)==EPERM);
 assert(!mutexes && !logs);puts("sshot handlers PASS");return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='orbis-sshot-') as tmp:
            src, exe = Path(tmp, 'test.c'), Path(tmp, 'test')
            src.write_text(shim + source + cases)
            subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-std=gnu17',
                            '-Wall', '-Wextra', '-Werror', '-Wno-unused-function', '-Wno-unused-variable',
                            '-fsanitize=address,undefined', '-pthread', str(src), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('sshot handlers PASS', result.stdout)

    def test_guest_builds(self):
        with tempfile.TemporaryDirectory(prefix='orbis-sshot-images-') as tmp:
            llvm = build.llvm_bin()
            for name, crt, builder in (('sshot', 'sce_crt.S', build.build_image),
                                       ('sshot_native', 'native_crt.S', build.build_native)):
                builder(llvm+'/clang', llvm+'/ld.lld', name,
                        [str(REPO/'tests/orbis/images'/n) for n in (crt, name+'.c')], tmp)


if __name__ == '__main__':
    unittest.main()
