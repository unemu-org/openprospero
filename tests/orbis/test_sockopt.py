"""Replay the retail scalar sockopt record on production Orbis/native paths.

Compile whole native FreeBSD option handlers too: the native control really
returns ENOPROTOOPT, rather than testing an invented native stub. Allocation,
bind, references, capability checks, copies and locks are host doubles. No
traffic or native FreeBSD runtime is exercised by these host checks.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from test_metadbg import KERNEL_WARNINGS

REPO = Path(__file__).resolve().parents[2]
FREEBSD = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
SOURCE = REPO / 'kernel/sys/compat/orbis/orbis_socket.c'


def function(text, name):
    """Extract a whole top-level C function, without changing its body."""
    start = re.search(r'\nint\n' + name + r'\(', text).start() + 1
    end = text.index('\n}\n', start) + 3
    return text[start:end]


class Sockopt(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = tempfile.TemporaryDirectory(prefix='orbis-sockopt-')
        cls.addClassCleanup(tmp.cleanup)
        socket = (FREEBSD / 'sys/kern/uipc_socket.c').read_text()
        syscalls = (FREEBSD / 'sys/kern/uipc_syscalls.c').read_text()
        # Copy native constants verbatim, avoiding the host OS's socket ABI.
        constants = '\n'.join(line for line in (FREEBSD / 'sys/sys/socket.h').read_text().splitlines()
                              if re.match(r'#define\s+(SO_\w+|SOL_SOCKET)\s+', line))
        parts = [constants, (REPO / 'tests/orbis/host/sockopt_shim.h').read_text()]
        names = ('sooptcopyin', 'sooptcopyout', 'sosetopt', 'sogetopt')
        for name in names:
            body = function(socket, name)
            parts.append(body[:body.index('\n{')] + ';\n')
        for name in ('kern_setsockopt', 'kern_getsockopt'):
            body = function(syscalls, name)
            parts.append(body[:body.index('\n{')] + ';\n')
        parts.extend(function(socket, name) for name in names)
        parts.extend(function(syscalls, name) for name in
                     ('sys_setsockopt', 'kern_setsockopt', 'sys_getsockopt', 'kern_getsockopt'))
        parts.append(re.sub(r'^#include .*\n', '', SOURCE.read_text(), flags=re.M))
        # Dispatch targets come from the actual tables, not a parallel test map.
        orbis = (REPO / 'kernel/sys/compat/orbis/orbis_sysent.c').read_text()
        native = (FREEBSD / 'sys/kern/init_sysent.c').read_text()
        for nr, name in ((105, 'setsockopt'), (118, 'getsockopt')):
            for personality, table in (('orbis', orbis), ('native', native)):
                line = next(line for line in table.splitlines() if f'/* {nr} = ' in line)
                target = re.search(r'\.sy_call = \(sy_call_t \*\)(\w+)', line).group(1)
                expected = ('sys_orbis_' if personality == 'orbis' else 'sys_') + name
                if target != expected:
                    raise AssertionError(line)
                parts.append(f'#define {personality}_{name} {target}\n')
        parts.append((REPO / 'tests/orbis/host/sockopt.c').read_text())
        src, cls.exe = Path(tmp.name, 'test.c'), Path(tmp.name, 'test')
        src.write_text('\n'.join(parts))
        result = subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-O1', '-g',
                                 '-Wall', '-Wextra', '-Werror', '-fsanitize=address,undefined',
                                 str(src), '-o', str(cls.exe)], capture_output=True, text=True)
        if result.returncode:
            raise RuntimeError(result.stderr)

    def invoke(self, mode):
        result = subprocess.run([str(self.exe), mode], capture_output=True, text=True, timeout=20)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return result.stdout

    def test_every_retail_record_line(self):
        expected = (REPO / 'tests/experiments/t8_rpd_sockopt.expected').read_text()
        expected = '\n'.join(line for line in expected.splitlines() if line.startswith('sce.')) + '\n'
        self.assertEqual(self.invoke('retail'), expected)
        observer = (REPO / 'tests/orbis/dev_rpd_memory.d').read_text()
        self.assertIn('syscall::setsockopt:entry, syscall::orbis_setsockopt:entry', observer)

    def test_native_personality_and_orbis_fallback_are_unchanged(self):
        self.assertIn('native PASS', self.invoke('native'))

    def test_socket_isolation_dup_boolean_sizes_faults_and_capabilities(self):
        self.assertIn('errors PASS', self.invoke('errors'))

    def test_changed_kernel_sources_on_both_architectures(self):
        with tempfile.TemporaryDirectory(prefix='sockopt-kernel-') as tmp:
            flags = [os.environ.get('CC') or shutil.which('clang'), '-ffreestanding',
                     '-fsyntax-only', '-std=gnu17', '-nostdinc', *KERNEL_WARNINGS,
                     '-I', tmp, '-I', str(REPO / 'kernel/sys'), '-I', str(FREEBSD / 'sys'),
                     '-I', str(FREEBSD / 'include'), '-D_KERNEL', '-DKLD_MODULE', '-DWITNESS',
                     '-DINVARIANTS', '-D__printf__=__freebsd_kprintf__']
            systrace = Path(tmp, 'systrace_args.c')
            systrace.write_text('#include <sys/param.h>\n#include <sys/systm.h>\n'
                                '#include <sys/sysproto.h>\n'
                                '#include <compat/orbis/orbis_proto.h>\n'
                                '#include <compat/orbis/orbis_systrace_args.c>\n')
            for arch, target in (('amd64', 'x86_64'), ('arm64', 'aarch64')):
                includes = Path(tmp, arch)
                includes.mkdir()
                (includes / 'machine').symlink_to(FREEBSD / f'sys/{arch}/include')
                if arch == 'amd64':
                    (includes / 'x86').symlink_to(FREEBSD / 'sys/x86/include')
                # Generated systrace requires its includer's kernel/proto headers.
                for path in (SOURCE, SOURCE.with_name('orbis_sysent.c'),
                             SOURCE.with_name('orbis_syscalls.c'),
                             systrace):
                    with self.subTest(arch=arch, source=path.name):
                        result = subprocess.run([*flags, '-target', f'{target}-unknown-freebsd15',
                                                 '-I', str(includes), str(path)],
                                                capture_output=True, text=True)
                        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == '__main__':
    unittest.main()
