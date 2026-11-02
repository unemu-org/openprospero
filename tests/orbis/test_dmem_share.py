"""Production dmem/477/548/572 with two isolated VM/aspace host contexts.
Guest dmem_share reproduces the retail sequence against real VM objects.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

import build
import run
import test_dmem

REPO = test_dmem.REPO


def source():
    s = test_dmem.program()
    s = s.replace('static struct vmspace space;', '''static struct vmspace spaces[2];
static struct vmspace *active_space=&spaces[0];
#define space (*active_space)
''').replace('.p_vmspace=&space', '.p_vmspace=&spaces[0]')
    s = s.replace('unsigned eflags;', 'unsigned eflags; int protection;')
    s += '''
#include <stdio.h>
#define MAP_ENTRY_GUARD 0x10000
struct orbis_virtual_query_args { const void *addr; int flags; void *info; size_t size; };
'''
    s += (REPO/'kernel/sys/compat/sce/sce_vm_query.h').read_text()
    for name in ('sce_dmem_batch.c', 'sce_vm_query.c'):
        s += re.sub(r'^#include .*\n', '', (REPO/'kernel/sys/compat/sce'/name).read_text(), flags=re.M)
    # Execute the actual guest query helper against the production dispatcher.
    # The small host allocation keeps this test independent of guest VM sizing.
    guest = (REPO / 'tests/orbis/images/dmem_share.c').read_text()
    query = guest[guest.index('static int query('):guest.index('static i64 batch(')]
    query = query.replace('static int query(', 'static int guest_query(')
    query = query.replace('i64', 'int64_t').replace('u64', 'uint64_t')
    s += '#define S(n,fd,cmd,data) dio(fd,cmd,data)\n#define L 0x8000\n'
    s += '#define success(n) ((n)==0)\n#define error(n,e) ((n)==(e))\n' + query
    s += '#undef S\n#undef L\n#undef success\n#undef error\n'
    return s + (REPO/'tests/orbis/host/dmem_share.c').read_text()


class DirectSharing(unittest.TestCase):
    def test_production_two_domains_grants_lifetime_and_negative_cases(self):
        with tempfile.TemporaryDirectory(prefix='orbis-dmem-share-') as directory:
            src, exe = Path(directory,'test.c'), Path(directory,'test')
            src.write_text(source())
            p = subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-O1', '-g',
                '-Wall', '-Wextra', '-Werror', '-Wno-unused-function', '-Wno-unused-variable',
                '-fsanitize=address,undefined', str(src), '-o', str(exe)], capture_output=True,text=True)
            self.assertEqual(p.returncode,0,p.stderr)
            p = subprocess.run([str(exe)],capture_output=True,text=True,timeout=20)
            self.assertEqual(p.returncode,0,p.stdout+p.stderr)
            self.assertIn('dmem share host PASS',p.stdout)

    def test_available_fragmented_peer_timing_at_o2(self):
        with tempfile.TemporaryDirectory(prefix='orbis-dmem-timing-') as directory:
            src, exe = Path(directory, 'test.c'), Path(directory, 'test')
            src.write_text(source())
            subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-O2',
                '-Wall', '-Wextra', '-Werror', '-Wno-unused-function', '-Wno-unused-variable',
                str(src), '-o', str(exe)], check=True)
            p = subprocess.run([str(exe), 'timing'], capture_output=True, text=True, timeout=30)
            self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
            self.assertIn('8192 fragmented peer allocations:', p.stdout)
            print(p.stdout.strip())

    def test_guest_build_and_runner_selection(self):
        with tempfile.TemporaryDirectory(prefix='orbis-dmem-share-guest-') as directory:
            build.build_image(os.environ.get('CC') or shutil.which('clang'),
                shutil.which('ld.lld') or '/opt/homebrew/opt/lld/bin/ld.lld', 'dmem_share',
                [str(Path(build.IMAGES,n)) for n in ('sce_crt.S','fork_child.S','dmem_share.c')],directory)
        plan=run.make_plan({'self':{'refused':{}}})
        self.assertEqual(run.select_groups(['dmem_share.c'],plan,[]),{'setup','dmem_share'})
