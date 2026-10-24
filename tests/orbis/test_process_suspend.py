"""Production lifecycle errors/locking and strict guest acceptance, not retail simulation."""
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

import build
import process_suspend_guest as guest
import run

ROOT = Path(__file__).resolve().parents[2]


class ProcessSuspend(unittest.TestCase):
    def test_retail_fixture_is_complete_and_records_the_claimed_errors(self):
        text = (ROOT / 'tests/experiments/t2_process_suspend.expected').read_text()
        rows = {(stage, int(nr)): (int(rc), int(cf)) for stage, nr, rc, cf in
                re.findall(r'sce.suspend (\S+) nr (\d+) pid \d+ rc (\d+) carry (\d+)', text)}
        for nr in (561, 562, 614, 651):
            self.assertEqual(rows['bad_pid', nr], (3, 1))
        for stage, nr in (('resume_running', 562), ('resume_again', 562), ('suspend_again', 561)):
            self.assertEqual(rows[stage, nr], (16, 1))
        for stage, nr in (('prepare_suspend', 614), ('prepare_suspend_again', 614),
                          ('prepare_resume_running', 651), ('prepare_resume', 651),
                          ('prepare_resume_again', 651), ('suspend', 561), ('resume', 562)):
            self.assertEqual(rows[stage, nr], (0, 0))
        samples = {stage: (int(a), int(b)) for stage, a, b in
                   re.findall(r'sce.suspend (\S+) heartbeat_before (\d+) after (\d+)', text)}
        for stage in ('after_suspend', 'after_suspend_again', 'after_prepare_resume'):
            self.assertEqual(*samples[stage])
        for stage in ('after_prepare_suspend', 'after_prepare_resume_running', 'after_resume'):
            self.assertLess(*samples[stage])
        self.assertIn('target_reaped 1 sequence_complete 1', text)
        self.assertIn('caller_ptype nr 610 pid 206 rc 2 carry 0', text)

    def test_production_adapters_with_sanitizers(self):
        source = (ROOT / 'kernel/sys/compat/sce/sce_process.c').read_text()
        source = re.sub(r'^#include[^\n]*\n', '', source, flags=re.M)
        text = ((ROOT / 'tests/orbis/host/process_suspend.c').read_text() + source +
                (ROOT / 'tests/orbis/host/process_suspend_cases.c').read_text())
        with tempfile.TemporaryDirectory(prefix='sce-process-') as tmp:
            src, exe = Path(tmp, 'test.c'), Path(tmp, 'test')
            src.write_text(text)
            subprocess.run([shutil.which('clang'), '-std=c11', '-Wall', '-Wextra', '-Werror',
                            '-fsanitize=address,undefined', str(src), '-o', str(exe)], check=True)
            p = subprocess.run([str(exe)], capture_output=True, text=True, timeout=10)
            self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
            self.assertIn('exit cleanup PASS', p.stdout)
            for result in ('exec admission interlock',
                           'exec replacement during suspend remains runnable',
                           'exec during suspend unwinds Sony stop',
                           'concurrent native single-threading retains its stop and can finish',
                           'native continue exec and replacement native or Sony stop retain ownership',
                           'ptrace takeover continue exec and replacement native or Sony stop retain ownership',
                           'same image native continue and restop retain native ownership'):
                self.assertIn(result + ' PASS', p.stdout)

    def test_guest_images_build(self):
        with tempfile.TemporaryDirectory(prefix='process-images-') as tmp:
            llvm = Path(build.llvm_bin())
            build.build_image(str(llvm / 'clang'), str(llvm / 'ld.lld'), 'process_suspend',
                              [str(Path(build.IMAGES, n)) for n in
                               ('sce_crt.S', 'process_suspend.c')], tmp)
            build.build_native(str(llvm / 'clang'), str(llvm / 'ld.lld'), 'process_signal_native',
                               [str(Path(build.IMAGES, n)) for n in
                                ('native_crt.S', 'process_signal_native.c')], tmp)

    def test_guest_oracle_requires_every_result(self):
        good = ''.join('ok   ' + name + '\n' for name in guest.required())
        good += 'suspend-system-rc=0\nsuspend-title-rc=0\n'
        self.assertTrue(guest.ok(good, run.rc_of))
        for line in good.splitlines(keepends=True):
            self.assertFalse(guest.ok(good.replace(line, ''), run.rc_of))
        for bad in ('', good + 'FAIL late\n', good.replace('system-rc=0', 'system-rc=124')):
            self.assertFalse(guest.ok(bad, run.rc_of))
        subprocess.run(['sh', '-n'], input=guest.command(run.J), text=True, check=True)
        plan = run.make_plan({'self': {'refused': {}}})
        records = run.contracts.load_toml(str(ROOT / 'contracts/orbis/syscalls.toml'), 'syscall')
        for nr in (561, 562, 614, 651):
            self.assertEqual(run.select_groups([str(nr)], plan, records), {'setup', 'process_suspend'})


if __name__ == '__main__':
    unittest.main()
