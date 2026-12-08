"""TemporaryData production adapter with checked VFS doubles and real headers."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib
import unittest

from test_metadbg import KERNEL_WARNINGS
from host_c import run_host_c

REPO = Path(__file__).resolve().parents[2]
SOURCE = REPO / 'kernel/sys/compat/sce/sce_tempdata.c'
DEVFS_SOURCE = REPO / 'kernel/sys/fs/devfs/sce_tempdata_devfs.c'
FREEBSD = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()


class TemporaryData(unittest.TestCase):
    def test_open_authority_lifetime_and_errors(self):
        production = re.sub(r'^#include .*\n', '', SOURCE.read_text(), flags=re.M)
        devfs = re.sub(r'^#include .*\n', '', DEVFS_SOURCE.read_text(), flags=re.M)
        harness = (REPO / 'tests/orbis/host/tempdata.c').read_text()
        with tempfile.TemporaryDirectory(prefix='orbis-tempdata-') as tmp:
            source = Path(tmp, 'test.c')
            source.write_text(harness.replace('/* PRODUCTION */', production)
                              .replace('/* DEVFS PRODUCTION */', devfs))
            result = run_host_c(source, tmp, extra=('-pthread',))
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('authority, alias race, lifetime and errors PASS', result.stdout)
            self.assertIn('native read-only mounts, raw cdev, dup and concurrent open/mount PASS', result.stdout)
            self.assertIn('registered class, candidate pin and unload admission PASS', result.stdout)
            self.assertIn('final-close, destruction and failed-open cleanup PASS', result.stdout)
            self.assertIn('native devfs drain waits through callback return PASS', result.stdout)

    def test_real_kernel_headers(self):
        for arch, target in (('amd64', 'x86_64'), ('arm64', 'aarch64')):
            with tempfile.TemporaryDirectory(prefix='orbis-tempdata-headers-') as tmp:
                Path(tmp, 'machine').symlink_to(FREEBSD / f'sys/{arch}/include')
                Path(tmp, 'x86').symlink_to(FREEBSD / 'sys/x86/include')
                Path(tmp, 'opt_capsicum.h').write_text('#define CAPABILITY_MODE 1\n#define CAPABILITIES 1\n')
                subprocess.run(['awk', '-f', str(FREEBSD / 'sys/tools/vnode_if.awk'),
                                str(FREEBSD / 'sys/kern/vnode_if.src'), '-h', '-p', '-q'],
                               cwd=tmp, check=True)
                for source in (SOURCE, DEVFS_SOURCE, SOURCE.with_name('imgact_sce.c'), SOURCE.with_name('sce_mount.c')):
                    result = subprocess.run([
                        os.environ.get('CC') or shutil.which('clang'), '-target', target + '-unknown-freebsd15',
                        '-ffreestanding', '-fsyntax-only', '-std=gnu17', '-nostdinc', *KERNEL_WARNINGS,
                        '-I', tmp, '-I', str(FREEBSD / 'sys'), '-I', str(FREEBSD / 'include'),
                        '-I', str(REPO / 'kernel/sys'), '-D_KERNEL', '-DKLD_MODULE', '-DWITNESS',
                        '-DINVARIANTS', '-DDIAGNOSTIC',
                        '-D__printf__=__freebsd_kprintf__', str(source)], capture_output=True, text=True)
                    self.assertEqual(result.returncode, 0, result.stderr)

    def test_open_contract_and_module(self):
        records = tomllib.loads((REPO / 'contracts/orbis/syscalls.toml').read_text())['syscall']
        record = next(r for r in records if r['nr'] == 5)
        self.assertEqual(record['class'], 'freebsd')
        self.assertEqual(record['test'], 'tests/orbis/test_tempdata.py')
        self.assertIn('orbis_sysent[5].sy_call = sce_tempdata_open;',
                      (REPO / 'kernel/sys/compat/orbis/orbis_sysvec.c').read_text())
        self.assertIn('sce_tempdata.c', (REPO / 'kernel/sys/modules/orbis/Makefile').read_text())
        self.assertIn('sce_tempdata_busy()', SOURCE.with_name('imgact_sce.c').read_text())

    def test_unload_drains_native_destructor_completion(self):
        source = SOURCE.read_text()
        drain = DEVFS_SOURCE.read_text()
        self.assertNotIn('sce_tempdata_refs', source)
        unload = source.split('sce_tempdata_unload(module_t mod)', 1)[1].split('static int', 1)[0]
        self.assertLess(unload.index('sce_tempdata_ready = false;'),
                        unload.index('sce_tempdata_devfs_drain(device->dev);'))
        self.assertLess(unload.index('g_topology_unlock();', unload.index('sce_tempdata_ready = false;')),
                        unload.index('sce_tempdata_devfs_drain(device->dev);'))
        self.assertLess(unload.index('sce_tempdata_devfs_drain(device->dev);'),
                        unload.index('dev_rel(device->dev);'))
        self.assertLess(unload.index('dev_rel(device->dev);'), unload.index('g_modevent('))
        self.assertIn('dev_ref(dev);', source)
        self.assertIn('mtx_lock(&cdevpriv_mtx);', drain)
        self.assertIn('while (cdp->cdp_fdpriv_dtrc != 0)', drain)
        self.assertIn('msleep(&cdp->cdp_fdpriv_dtrc, &cdevpriv_mtx,', drain)
        self.assertIn('sce_tempdata_devfs.c', (REPO / 'kernel/sys/modules/orbis/Makefile').read_text())

    def test_native_devfs_returns_before_completion_signal(self):
        native_source = FREEBSD / 'sys/fs/devfs/devfs_vnops.c'
        if not native_source.is_file():
            self.skipTest('FreeBSD sources unavailable')
        native = native_source.read_text().split(
            'devfs_destroy_cdevpriv(struct cdev_privdata *p)', 1)[1].split('\n}\n', 1)[0]
        # This is the kernel-owned return barrier used by destroy_devl().
        call = native.index('(p->cdpd_dtr)(p->cdpd_data);')
        self.assertLess(native.index('cdp->cdp_fdpriv_dtrc++;'), call)
        self.assertLess(native.index('fp->f_cdevpriv = NULL;'), call)
        self.assertLess(call, native.index('mtx_lock(&cdevpriv_mtx);', call))
        self.assertLess(call, native.index('cdp->cdp_fdpriv_dtrc--;'))
        self.assertLess(native.index('cdp->cdp_fdpriv_dtrc--;'),
                        native.index('wakeup(&cdp->cdp_fdpriv_dtrc);'))
        conf = (FREEBSD / 'sys/kern/kern_conf.c').read_text()
        self.assertIn('while (cdp->cdp_fdpriv_dtrc != 0)', conf)
        self.assertIn('msleep(&cdp->cdp_fdpriv_dtrc, &cdevpriv_mtx,', conf)

    def test_existing_dtrace_scripts_keep_native_open_name(self):
        names = (REPO / 'kernel/sys/compat/orbis/orbis_syscalls.c').read_text()
        syscall_name = re.search(r'"([^"]+)",\s*/\* 5 =', names).group(1)
        self.assertEqual(syscall_name, 'open')
        for name in ('pad_trace.py', 'dev_title_quiet.d', 'dev_title_launch.d',
                     'dev_audio.d', 'dev_cloud_startup.d', 'syscore_guest.sh'):
            text = (REPO / 'tests/orbis' / name).read_text()
            for probe in re.findall(r'syscall:orbis:((?:orbis_)?open):', text):
                self.assertEqual(probe, syscall_name, name)
            for probe in re.findall(r'probefunc == "((?:orbis_)?open)"', text):
                self.assertEqual(probe, syscall_name, name)


if __name__ == '__main__':
    unittest.main()
