"""Reporting budget policy, production lifetime/syscalls, real headers and guest oracle."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

import build
import budget_guest
import run
from test_metadbg import KERNEL_WARNINGS
import budgets

REPO = Path(__file__).resolve().parents[2]
SCE = REPO / 'kernel/sys/compat/sce'


class Budget(unittest.TestCase):
    def test_seed_policy_is_fully_checked_against_measurement(self):
        text = (REPO / budgets.POLICY).read_text()
        tables = budgets.load(text, REPO)
        self.assertEqual((REPO / budgets.HEADER).read_text(), budgets.gen(tables))
        for bad in (text.replace('0x11424000', '0x11424001'),
                    text.replace('ptype = 2', 'ptype = 0', 1),
                    text.replace('id = -5', 'id = -4'),
                    text.replace('#570 id 0', '#570 id 1'),
                    text + '\nunknown = 1\n',
                    text.replace('"0x1a800000"', '"0x10000000000000000"', 1)):
            with self.assertRaises(run.contracts.ContractError):
                budgets.load(bad, REPO)
        self.assertEqual(tables[0][3], [0x600000004, 0xc0, 0])

    def test_production_domains_queries_and_lifetime_with_sanitizers(self):
        source = re.sub(r'^#include[^\n]*\n', '', (SCE / 'sce_budget.c').read_text(), flags=re.M)
        text = ((REPO / 'tests/orbis/host/budget_shim.h').read_text() +
                '\n#include "compat/sce/sce_budget_policy.h"\n' + source +
                (REPO / 'tests/orbis/host/budget.c').read_text())
        header = (SCE / 'sce_dynlib.h').read_text()
        record = header[header.index('struct sce_launch_record {'):header.index('struct sce_proc {')]
        text = text.replace('/* LAUNCH_RECORD */', record)
        with tempfile.TemporaryDirectory(prefix='orbis-budget-') as tmp:
            src, exe = Path(tmp, 'budget.c'), Path(tmp, 'budget')
            src.write_text(text)
            subprocess.run([shutil.which('clang'), '-pthread', '-O1', '-g', *KERNEL_WARNINGS,
                            '-fsanitize=address,undefined', '-fno-sanitize-recover=undefined',
                            '-I', str(REPO / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('exec holds lifetime PASS', result.stdout)
            self.assertIn('created validation aliasing capacity races teardown PASS', result.stdout)
            self.assertIn('title getid refusal independent of ptype and membership PASS', result.stdout)

    def test_kernel_headers_with_actual_warning_flags(self):
        fb = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        with tempfile.TemporaryDirectory(prefix='budget-kernel-headers-') as tmp:
            Path(tmp, 'machine').symlink_to(fb / 'sys/amd64/include')
            Path(tmp, 'x86').symlink_to(fb / 'sys/x86/include')
            flags = [shutil.which('clang'), '-target', 'x86_64-unknown-freebsd15',
                     '-ffreestanding', '-fsyntax-only', '-std=gnu17', '-nostdinc', *KERNEL_WARNINGS,
                     '-I', tmp, '-I', str(fb / 'sys'), '-I', str(fb / 'include'),
                     '-I', str(REPO / 'kernel/sys'), '-D_KERNEL', '-DKLD_MODULE',
                     '-DWITNESS', '-DINVARIANTS', '-D__printf__=__freebsd_kprintf__']
            for name in ('sce_budget.c', 'sce_fork.c'):
                result = subprocess.run([*flags, str(SCE / name)], capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)

    def test_guest_images_build(self):
        with tempfile.TemporaryDirectory(prefix='budget-images-') as tmp:
            cc, lld = shutil.which('clang'), shutil.which('ld.lld')
            build.build_image(cc, lld, 'budget', [str(Path(build.IMAGES, n)) for n in
                              ('sce_crt.S', 'fork_child.S', 'budget.c')], tmp)
            build.build_native(cc, lld, 'budget_native', [str(Path(build.IMAGES, n)) for n in
                               ('native_crt.S', 'budget_native.c')], tmp)

    def test_guest_oracle_rejects_empty_partial_failed_and_timed_out_runs(self):
        self.assertIn('609 title returns ENOSYS and process survives', budget_guest.required())
        good = ''.join('ok   ' + x + '\n' for x in budget_guest.required())
        good += ''.join('budget-' + k + '-rc=0\n'
                        for k in ('system', 'title', 'native-host', 'native-jail'))
        self.assertTrue(budget_guest.ok(good, run.rc_of))
        for line in good.splitlines(keepends=True):
            self.assertFalse(budget_guest.ok(good.replace(line, ''), run.rc_of))
        for bad in ('', good + 'FAIL late\n', good.replace('system-rc=0', 'system-rc=124')):
            self.assertFalse(budget_guest.ok(bad, run.rc_of))
        subprocess.run(['sh', '-n'], input=budget_guest.command(run.J), text=True, check=True)
        plan = run.make_plan({'self': {'refused': {}}})
        records = run.contracts.load_toml(str(REPO / 'contracts/orbis/syscalls.toml'), 'syscall')
        for nr in (568, 569, 570, 571, 609, 650):
            self.assertEqual(run.select_groups([str(nr)], plan, records), {'setup', 'budget'})
        self.assertEqual(run.select_groups(['budget_native.c'], plan, records), {'setup', 'budget'})


if __name__ == '__main__':
    unittest.main()
