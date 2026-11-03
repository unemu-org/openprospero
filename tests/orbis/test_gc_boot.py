"""TARGET boot drivers with production VM/dmem and checked host doubles."""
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


def program():
    source = test_dmem.program()
    source = source.replace('struct sce_aspace {', 'struct sce_aspace { bool gpu_failed, gc_status_mapped;')
    # The status query uses the same native mapping boundary as blockpool,
    # with an anonymous read-only ceiling rather than a supplied RWX object.
    source = source.replace('maxprot==7 && !writecounted',
        '(maxprot==7 || (maxprot==1 && prot==1 && object==NULL && offset==0 && '
        'flags==(MAP_ANON|MAP_PRIVATE|MAP_FIXED|MAP_EXCL) && size==0x4000)) && !writecounted')
    # Native FIXED|EXCL inserts at the requested address and rejects any
    # overlap atomically. In particular it must not run the double's delete.
    source = source.replace('*addr=placed;vm_delete(*addr,*addr+size);vm_insert(*addr,*addr+size);', '''
 if(maxprot==1 && (flags&MAP_FIXED)) {
  assert(flags&MAP_EXCL);
  vm_map_lock_read(map);
  bool overlap=false;
  for(vm_map_entry_t e=vm_map_entry_first(map);e!=&map->header;e=vm_map_entry_succ(e))
   if(e->start<*addr+size && e->end>*addr) overlap=true;
  vm_map_unlock_read(map);
  if(overlap) return ENOMEM;
 } else *addr=placed;
 vm_delete(*addr,*addr+size);vm_insert(*addr,*addr+size);''')
    source = source.replace('t->td_retval[0]=*addr;return 0;',
                            'if(maxprot==7) t->td_retval[0]=*addr;return 0;')
    source = source.replace('|| !state.aspace->lock.locked) abort();\n if(fail_pager)',
                            ') abort();\n if(fail_pager)')
    source = source.replace('const char *fmt, int i)', 'const char *fmt, ...)')
    source = source.replace('(void)fmt; if(i==fail_node)', '(void)fmt; if(a->mda_unit==fail_node)')
    source = source.replace('unsigned eflags;', 'unsigned eflags; int protection;')
    source = source.replace('static void sce_unsupported(struct thread *t,',
                            'static bool sce_unsupported(struct thread *t,')
    source = source.replace('(void)t; (void)name; (void)fmt; logs++;',
                            '(void)t; (void)name; (void)fmt; logs++; return true;')
    source = source.replace('bool orbis_graphics_device(struct file *fp) { (void)fp; return false; }',
                            'bool orbis_graphics_device(struct file *fp);')
    source = source.replace('static struct cdev devices[3]',
                            'static struct cdevsw graphics_cdevsw;\nstatic struct cdev devices[3]')
    source = source.replace('return vn->unit>=0 && vn->unit<3 ? &sce_dmem_cdevsw : &other;',
                            'return vn->unit>=3 && vn->unit<6 ? &graphics_cdevsw : '
                            'vn->unit>=0 && vn->unit<3 ? &sce_dmem_cdevsw : &other;')
    source += (REPO / 'tests/orbis/host/gc_boot_shim.h').read_text()
    source += '\n#include <compat/orbis/dev/ajm/ajm.h>\n#include <compat/orbis/dev/uvd/codec.h>\n#define M_ORBIS_CODEC 0\n'
    for name in ('orbis/dev/gc/graphics.c', 'orbis/dev/gc/gc.c', 'orbis/dev/gc/gbase.c',
                 'orbis/dev/dce/dce.c', 'sce/sce_vm_query.c',
                 'orbis/dev/ajm/ajm.c', 'orbis/dev/uvd/codec.c', 'orbis/dev/uvd/uvd.c', 'orbis/dev/vce/vce.c'):
        text = (REPO / 'kernel/sys/compat' / name).read_text()
        text = re.sub(r'^#include .*\n', '', text, flags=re.M)
        text = re.sub(r'^static MALLOC_DEFINE.*\n', '', text, flags=re.M)
        source += text
    return source + (REPO / 'tests/orbis/host/gc_boot.c').read_text()


class GraphicsBoot(unittest.TestCase):
    def test_production_admission_memory_state_failure_atomicity_and_lifetime(self):
        with tempfile.TemporaryDirectory(prefix='orbis-gcboot-') as directory:
            src, exe = Path(directory, 'test.c'), Path(directory, 'test')
            src.write_text(program())
            compiled = subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-O1', '-g',
                *KERNEL_WARNINGS, '-Wno-missing-prototypes', '-Wno-unused-function', '-Wno-unused-variable',
                '-fsanitize=address,undefined', '-I', str(REPO / 'kernel/sys'), str(src), '-o', str(exe)],
                capture_output=True, text=True)
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('graphics boot host PASS', result.stdout)

    def test_guest_build_and_contract_anchors(self):
        with tempfile.TemporaryDirectory(prefix='orbis-gcboot-guest-') as directory:
            cc = os.environ.get('CC') or shutil.which('clang')
            lld = shutil.which('ld.lld') or '/opt/homebrew/opt/lld/bin/ld.lld'
            build.build_image(cc, lld, 'gc_boot', [str(Path(build.IMAGES, n)) for n in
                              ('sce_crt.S', 'fork_child.S', 'gc_boot.c')], directory)
            build.build_image(cc, lld, 'gc_exec', [str(Path(build.IMAGES, n)) for n in
                              ('sce_crt.S', 'fork_child.S', 'gc_exec.c')], directory)
            build.build_native(cc, lld, 'gc_boot_native', [str(Path(build.IMAGES, n)) for n in
                               ('native_crt.S', 'gc_boot_native.c')], directory)
        records = tomllib.loads((REPO / 'contracts/orbis/devices.toml').read_text())['device']
        plan = run.make_plan({'self': {'refused': {}}})
        for name in ('gc', 'gbase', 'dce'):
            record = next(r for r in records if r['name'] == name)
            self.assertIn(tuple(record['test'].split('#')), plan.anchors)
        self.assertEqual(run.select_groups(['gc_boot.c'], plan, []), {'setup', 'gc_boot'})


if __name__ == '__main__':
    unittest.main()
