"""Live final diagnostics must not attach a disposable ptrace debugger."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).with_name('syscore_stacks.sh')


class LiveStacks(unittest.TestCase):
    def snapshot(self, processes):
        with tempfile.TemporaryDirectory(prefix='s28-live-stacks-') as tmp:
            root = Path(tmp)
            bindir = root / 'bin'
            bindir.mkdir()
            (root / 'processes').write_text(processes)
            # gcore and both debuggers are installed and observable. The
            # production script must still use the non-attaching collector.
            programs = {
                'ps': 'cat "$R/processes"',
                'procstat': 'echo "procstat $*" >> "$R/calls"; echo thread-inventory',
                'sysctl': 'echo 8',
                'dtrace': 'echo "dtrace $*" >> "$R/calls"; echo STACKS-READY',
                'timeout': 'shift 3; exec "$@"',
                'gcore': 'echo forbidden-gcore >> "$R/calls"; exit 99',
                'gdb': 'echo forbidden-gdb >> "$R/calls"; exit 99',
                'lldb': 'echo forbidden-lldb >> "$R/calls"; exit 99',
            }
            for name, body in programs.items():
                path = bindir / name
                path.write_text('#!/bin/sh\n' + body + '\n')
                path.chmod(0o755)
            env = dict(os.environ, R=tmp, JID='1', PATH=str(bindir) + os.pathsep + os.environ['PATH'])
            result = subprocess.run(['sh', str(SCRIPT)], env=env,
                                    capture_output=True, text=True, timeout=5)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            calls = (root / 'calls').read_text() if (root / 'calls').exists() else ''
            return result.stdout, calls

    def test_live_shellui_uses_bounded_sampling_with_debuggers_installed(self):
        output, calls = self.snapshot('1 2749 eboot.bin\n0 999 eboot.bin\n1 1961 SceSysCore.elf\n')
        self.assertIn('userspace stacks pid=2749', output)
        self.assertIn('thread-inventory', output)
        self.assertIn('scheduled threads only', output)
        self.assertIn('STACKS-READY', output)
        self.assertIn('ustack-rc=0', output)
        self.assertEqual(len(calls.splitlines()), 2)
        self.assertIn('procstat -t 2749', calls)
        self.assertIn('dtrace -Z -s ', calls)
        self.assertTrue(calls.rstrip().endswith('2749 8'))
        self.assertNotIn('forbidden-', calls)

    def test_empty_target_set_does_not_attach_or_sample(self):
        output, calls = self.snapshot('0 2749 eboot.bin\n1 1961 SceSysCore.elf\n')
        self.assertIn('stacks: no target processes alive', output)
        self.assertEqual(calls, '')


if __name__ == '__main__':
    unittest.main()
