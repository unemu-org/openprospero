"""Production LVD validation/lifecycle with checked native md and GEOM doubles."""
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
from test_metadbg import KERNEL_WARNINGS

REPO = Path(__file__).resolve().parents[2]
SCE = REPO / "kernel/sys/compat/sce"
FREEBSD = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()


class Lvd(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-lvd-")
        cls.addClassCleanup(cls.tmp.cleanup)
        production = re.sub(r'^#include .*\n', '', (SCE / 'sce_lvd.c').read_text(), flags=re.M)
        image = (SCE / 'imgact_sce.c').read_text()
        inuse = image[image.index('static bool\nsce_inuse('):image.index('/*\n * EXEC_SET')]
        others = '''
static struct sx allproc_lock;
#define FOREACH_PROC_IN_SYSTEM(p) for ((p)=NULL; (p)!=NULL; (p)=NULL)
'''
        for device in ('sce_av', 'sce_scanin', 'sce_npdrm', 'sce_rng', 'sce_sbl_srv', 'sce_pfsctl',
                       'sce_icc', 'sce_devact', 'sce_hid', 'sce_mbus', 'sce_sshot',
                       'sce_hmd', 'orbis_graphics', 'orbis_codec'):
            others += f'#define {device}_busy() false\n'
        source = Path(cls.tmp.name, 'test.c')
        source.write_text((REPO / 'tests/orbis/host/lvd_shim.h').read_text() + production
                          + others + inuse
                          + (REPO / 'tests/orbis/host/lvd.c').read_text())
        cls.exe = Path(cls.tmp.name, 'test')
        subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-O1', '-g',
                        *KERNEL_WARNINGS, '-fsanitize=address,undefined',
                        '-I', str(REPO / 'kernel/sys'), str(source), '-o', str(cls.exe)], check=True)

    def scenario(self, name):
        result = subprocess.run([str(self.exe), name], capture_output=True, text=True, timeout=15)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('lvd host PASS', result.stdout)

    def test_envelope_descriptor_sizes_alignment_and_file_bounds(self):
        self.scenario('validation')

    def test_nested_user_copies_paths_and_descriptor_admission(self):
        self.scenario('copies')

    def test_mount_lookup_ownership_states_and_pin_lifetime(self):
        self.scenario('mount')

    def test_prison_remove_during_pending_mount_defers_cleanup_without_registry_lock(self):
        self.scenario('mount-remove')

    def test_registry_duplicate_writers_prison_ownership_busy_and_detach(self):
        self.scenario('registry')

    def test_rollback_md_slice_identity_publication_and_copyout(self):
        self.scenario('rollback')

    def test_cleanup_retained_for_nonforced_detach_and_drain_retry(self):
        self.scenario('retry')

    def test_registry_capacity_returns_reservation_and_vnode_references(self):
        self.scenario('capacity')

    def test_native_title_credentials_roots_streams_and_open_lifetime(self):
        self.scenario('admission')

    def test_trusted_control_vnode_load_failure_and_unload(self):
        self.scenario('lifecycle')

    def test_orphan_spoil_retained_read_and_reused_md_identity(self):
        self.scenario('orphan')

    def test_retaste_busy_retry_live_restore_and_withdrawal_failure(self):
        self.scenario('busy')

    def test_dying_prison_deferred_cleanup_bounded_retry_host_fallback_and_unload(self):
        self.scenario('prison')

    def test_md_null_stat_attach_detach_and_wait_for_consumerless_geom(self):
        self.scenario('nullstat')

    def test_two_sided_writer_reservation_in_all_transitional_states(self):
        self.scenario('reservations')

    def test_real_kernel_headers(self):
        with tempfile.TemporaryDirectory(prefix='orbis-lvd-headers-') as tmp:
            Path(tmp, 'machine').symlink_to(FREEBSD / 'sys/amd64/include')
            Path(tmp, 'x86').symlink_to(FREEBSD / 'sys/x86/include')
            subprocess.run(['awk', '-f', str(FREEBSD / 'sys/tools/vnode_if.awk'),
                            str(FREEBSD / 'sys/kern/vnode_if.src'), '-h', '-p', '-q'],
                           cwd=tmp, check=True)
            result = subprocess.run([
                os.environ.get('CC') or shutil.which('clang'), '-target', 'x86_64-unknown-freebsd15',
                '-ffreestanding', '-fsyntax-only', '-std=gnu17', '-nostdinc', *KERNEL_WARNINGS,
                '-I', tmp, '-I', str(FREEBSD / 'sys'), '-I', str(FREEBSD / 'include'),
                '-I', str(REPO / 'kernel/sys'), '-D_KERNEL', '-DKLD_MODULE', '-DWITNESS', '-DINVARIANTS',
                '-D__printf__=__freebsd_kprintf__', str(SCE / 'sce_lvd.c')], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_guest_probes_compile(self):
        cc = os.environ.get('CC') or shutil.which('clang')
        lld = shutil.which('ld.lld') or '/opt/homebrew/opt/lld/bin/ld.lld'
        with tempfile.TemporaryDirectory(prefix='orbis-lvd-images-') as tmp:
            build.build_image(cc, lld, 'lvd', [str(Path(build.IMAGES, name)) for name in
                              ('sce_crt.S', 'lvd.c')], tmp)
            build.build_native(cc, lld, 'lvd_native', [str(Path(build.IMAGES, name)) for name in
                               ('native_crt.S', 'lvd_native.c')], tmp)

    def test_guest_open_and_read_failures_diagnose_and_detach(self):
        probe = (REPO / 'tests/orbis/images/lvd.c').read_text().replace(
            '#include "freebsd_test.h"', '')
        harness = r'''
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <compat/sce/sce_lvd.h>
typedef unsigned long u64;
typedef long i64;
static int failed, failures, read_failure, reads, detaches, stats, closes;
static i64 guest_call(int, i64, i64, i64);
#define S(n,a,b,c) guest_call(n,(i64)(a),(i64)(b),(i64)(c))
static int success(i64 r) { return !failed && r>=0; }
static int error(i64 r,int e) { return failed && r==e; }
static void out(const char *s) { fputs(s,stdout); }
static void check(int ok,const char *s) { if(!ok)failures=1;out(s);out("\n"); }
static int same(const void *a,const void *b,u64 n) { return !memcmp(a,b,n); }
static void close_fd(i64 fd) { if(fd>=0)S(6,fd,0,0); }
#define main guest_main
#undef memcpy
#define memcpy probe_memcpy
@PROBE@
#undef main
static i64 guest_call(int nr,i64 a,i64 b,i64 c) {
    failed=0;
    if(nr==5) {
        const char *name=(const char *)a;
        if(!strcmp(name,"/dev/lvdctl"))return 3;
        if(!strcmp(name,path))return 4;
        if(!strcmp(name,unitpath))return 5;
        assert(!strcmp(name,"/dev/lvd7"));
        if(b==2){failed=1;return 1;}
        assert(b==0);
        if(read_failure)return 6;
        failed=1;return 13;
    }
    if(nr==54) {
        if(a==4)return 0; /* allocation */
        assert(a==3);
        struct sce_lvd_request *r=(void *)c;
        if((u64)b==SCE_LVD_ATTACH) {
            if(r->flags==0x1c){failed=1;return 16;}
            r->unit=7;return 0;
        }
        assert((u64)b==SCE_LVD_DETACH && r->unit==7);detaches++;return 0;
    }
    if(nr==188) {
        struct node_stat *st=(void *)b;
        st->mode=0020640;st->rdev=123;stats++;return 0;
    }
    if(nr==3){assert(read_failure && a==6);reads++;failed=1;return 5;}
    if(nr==4){assert(a==4 || a==5);return c;}
    if(nr==6){assert(a>=3 && a<=6);if(a==6)closes++;return 0;}
    assert(nr==10);return 0;
}
int main(int argc,char **argv) {
    (void)argv;read_failure=argc>1;
    u64 stack[]={2,(u64)"lvd",(u64)"roundtrip"};
    assert(guest_main(stack)==1 && failures && detaches==1);
    assert(reads==read_failure && closes==read_failure && stats==2-read_failure);
    return 0;
}
'''.replace('@PROBE@', probe)
        with tempfile.TemporaryDirectory(prefix='orbis-lvd-guest-failure-') as tmp:
            source, exe = Path(tmp, 'probe.c'), Path(tmp, 'probe')
            source.write_text(harness)
            subprocess.run([os.environ.get('CC') or shutil.which('clang'),
                            '-Wall', '-Wextra', '-Werror', '-I', str(REPO / 'kernel/sys'),
                            str(source), '-o', str(exe)], check=True)
            for args in ([], ['read-failure']):
                result = subprocess.run([str(exe), *args], capture_output=True,
                                        text=True, timeout=5)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn('flags=2 raw=1 errno=1', result.stdout)
                self.assertIn('mode=020640 type=020000 rdev=123', result.stdout)
                if not args:
                    self.assertIn('flags=0 raw=13 errno=13', result.stdout)

    def test_contract_and_devfs_boundary(self):
        records = tomllib.loads((REPO / 'contracts/orbis/devices.toml').read_text())['device']
        record = next(r for r in records if r['name'] == 'lvdctl')
        self.assertEqual(record['status'], 'partial')
        self.assertEqual({(r['command'], r['direction'], r['size']) for r in record['ioctl']},
                         {(0xc0286d00, 'inout', 40), (0xc0286d01, 'inout', 40)})
        plan = run.make_plan({'self': {'refused': {}}})
        self.assertIn(tuple(record['test'].split('#')), plan.anchors)
        for selector in ('lvd', 'lvd.c', 'lvd_native.c'):
            self.assertEqual(run.select_groups([selector], plan, []), {'setup', 'lvd'})
        rules = (REPO / 'config/devfs.orbis.rules').read_text()
        self.assertIn('add path lvdctl unhide', rules.splitlines())
        self.assertIn("add path 'lvd[0-9]*' unhide", rules.splitlines())
        self.assertFalse(any(re.match(r"add path ['\"]?md", line) and 'unhide' in line
                             for line in rules.splitlines()))


if __name__ == '__main__':
    unittest.main()
