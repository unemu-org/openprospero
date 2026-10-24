"""Execute production fork admission, gate, clone, handler and lifetime on host.

Kernel scheduling/VM and signals are doubles; guest tests cover their real behavior.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

import test_namedobj

REPO = Path(__file__).resolve().parents[2]
SCE = REPO / 'kernel/sys/compat/sce'


def source():
    header = (SCE / 'sce_dynlib.h').read_text()
    shim = test_namedobj.SHIM.replace('assert(!(flags & M_WAITOK) || !sce_locked);', '')
    shim = shim.replace('struct sce_obj { TAILQ_ENTRY(sce_obj) link; char *dynlib; void *plt_rela, *plt_cont, *plt_compact, *lazy_miss_logged; };',
                        'typedef uintptr_t vm_offset_t; typedef size_t vm_size_t;\n'
                        'typedef struct { uint64_t w[3]; } Elf64_Sym;\n'
                        'typedef struct { uint64_t w[3]; } Elf64_Rela;\n' +
                        header[header.index('/* A library or module name'):header.index('#include <compat/sce/sce_sysctl.h>')])
    shim = shim.replace('#define _KERNEL', '#ifndef __offsetof\n#define __offsetof(s,f) offsetof(s,f)\n#endif\n#define MAXPATHLEN 1024\n'
                        '#include "compat/sce/sce_dynlib.h"\n#define _KERNEL')
    shim = shim.replace('struct sx { pthread_mutex_t mutex; };',
                        'struct sx { pthread_mutex_t mutex; pthread_cond_t cv; };')
    shim = shim.replace('(void)name; assert(!pthread_mutex_init(&s->mutex,NULL));',
                        '(void)name; assert(!pthread_mutex_init(&s->mutex,NULL)); assert(!pthread_cond_init(&s->cv,NULL));')
    shim = shim.replace('assert(!pthread_mutex_destroy(&s->mutex));',
                        'assert(!pthread_cond_destroy(&s->cv)); assert(!pthread_mutex_destroy(&s->mutex));')
    shim = shim.replace('struct proc { pthread_mutex_t mutex; void *p_emuldata; void *p_sysent; };',
                        'struct vm_map { int readers; }; /* macOS sys/types.h has segsz_t */\n'
                        'struct vmspace { struct vm_map vm_map; segsz_t vm_ssize; unsigned long snapshot; };\n'
                        'struct proc { pthread_mutex_t mutex; void *p_emuldata; void *p_sysent; struct vmspace *p_vmspace; };')
    state = header[header.index('struct sce_mmap_attr {'):header.index('struct sce_proc\t*')]
    # The state slice now includes allocator/helper declarations; keep definitions only.
    state = state[:state.index('/* Allocation transfers')]
    dynlib = (SCE / 'sce_dynlib.c').read_text()
    lifecycle = dynlib[dynlib.index('void\nsce_dynlib_obj_free('):
                       dynlib.index('struct sce_obj *\nsce_dynlib_find_handle(')]
    dmem = (SCE / 'sce_dmem.c').read_text()
    pool = dmem[dmem.index('void\nsce_dmem_init('):dmem.index('/* No fd owns a domain:')]
    named = re.sub(r'^#include[^\n]*\n', '', (SCE / 'sce_namedobj.c').read_text(), flags=re.M)
    fork = re.sub(r'^#include[^\n]*\n', '', (SCE / 'sce_fork.c').read_text(), flags=re.M)
    return shim + state + pool + lifecycle + named + (REPO / 'tests/orbis/host/fork_shim.c').read_text() + fork + (REPO / 'tests/orbis/host/fork.c').read_text()


class Fork(unittest.TestCase):
    def test_production_fork_gate_copy_share_and_lifetime_with_sanitizers(self):
        cc = os.environ.get('CC') or shutil.which('clang')
        self.assertIsNotNone(cc, 'host clang required')
        with tempfile.TemporaryDirectory(prefix='orbis-fork-') as directory:
            src = Path(directory, 'fork.c')
            exe = Path(directory, 'fork')
            src.write_text(source())
            subprocess.run([cc, '-pthread', '-O1', '-g', '-Wall', '-Wextra', '-Werror',
                            '-Wno-unused-function', '-fsanitize=address,undefined',
                            '-I', str(REPO / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('fork host: copy share identity errors gate lifetime PASS', result.stdout)

    def test_guest_images_build_with_freestanding_toolchain(self):
        import build
        cc = os.environ.get('CC') or shutil.which('clang')
        lld = shutil.which('ld.lld') or '/opt/homebrew/opt/lld/bin/ld.lld'
        with tempfile.TemporaryDirectory(prefix='orbis-fork-images-') as directory:
            build.build_image(cc, lld, 'fork_orbis', [str(Path(build.IMAGES, x)) for x in
                              ('sce_crt.S', 'fork_child.S', 'fork_orbis.c')], directory)
            for name in ('fork_native', 'fork_driver'):
                build.build_native(cc, lld, name, [str(Path(build.IMAGES, x)) for x in
                                   ('native_crt.S', name + '.c')], directory)


if __name__ == '__main__':
    unittest.main()
