"""Opt-in host diagnosis of private int-m3t-01 artifacts; no guest execution.

Keep captured payloads private. Assertions expose symbolic fixture names and
failure classes only; historical evidence is never repaired or overwritten.
"""
import json
import os
from pathlib import Path
import unittest

import m3t2_observer
import m3t3_observer


@unittest.skipUnless(os.environ.get('INT_M3T_01_REPLAY'),
                     'set INT_M3T_01_REPLAY to private int-m3t-01 directory')
class IntegrationReplay(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.source = Path(os.environ['INT_M3T_01_REPLAY'])
        cls.plan = json.loads((cls.source / 'arm64-plan.json').read_text())

    def capture(self, n):
        return (self.source / f'capture-{n}.txt').read_text()

    def test_three_guest_status_failures_retain_original_selfchecks(self):
        expected = {
            52: 'M3T3 1 fixture setup fail\n',
            67: 'M3T3 1 fixture shared-vm-refused begin\nM3T3 1 fixture shared-vm-refused fail\n',
            95: 'M3T3 1 fixture exec-unselected begin\nM3T3 1 fixture setup fail\n',
        }
        for n, stdout in expected.items():
            row, text = self.plan[n], self.capture(n)
            seal = json.loads(next(l for l in text.splitlines() if l.startswith('M3T3-END 1 ')).split(' ', 2)[2])
            self.assertEqual(seal['guest'], 256)
            self.assertEqual(bytes.fromhex(seal['stdout']).decode(), stdout)
            ok, reason = m3t3_observer.verdict(text, row['image'], row['expected'])
            self.assertIs(ok, False)
            self.assertIn('guest wait status 256', reason)
            self.assertIn('fixture assertion failure', reason)

    def test_obsolete_rfork_refusal_actually_created_three_children(self):
        events = [json.loads(l.split(' ', 2)[2]) for l in self.capture(67).splitlines()
                  if l.startswith('m3t3 1 ')]
        self.assertEqual(sum(e['k'] == 'spawn' for e in events), 3)
        self.assertEqual(sum(e['k'] == 'runtime' and e['d']['stage'] == 19 for e in events), 3)

    def test_two_suspend_cells_lack_owned_interruption_execution_evidence(self):
        rows = [r for r in self.plan if r['image'] == 'xlate_suspend_wait' and r.get('tier') in ('block', 'region')]
        self.assertEqual({r['tier'] for r in rows}, {'block', 'region'})
        for row in rows:
            result = m3t2_observer.verdict(self.capture(row['id']), row['image'])
            self.assertEqual(result.status, 'NOT EXERCISED')
            self.assertIn('Simplify' if row['tier'] == 'region' else
                          'no owned interruption execution witness', result.detail)


@unittest.skipUnless(os.environ.get('INT_M3T_02_REPLAY'),
                     'set INT_M3T_02_REPLAY to private int-m3t-02 directory')
class SecondIntegrationReplay(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.source = Path(os.environ['INT_M3T_02_REPLAY'])
        cls.plan = json.loads((cls.source/'arm64-plan.json').read_text())

    def test_valid_required_suspend_legs_pass_and_excluded_tiers_are_gaps(self):
        for row in self.plan:
            if row['group'] != 'm3t2' or row['image'] not in (
                    'xlate_suspend_exact', 'xlate_suspend_rep', 'xlate_suspend_compile'):
                continue
            if row['tier'] == 'native':
                continue
            text = (self.source/f"capture-{row['id']}.txt").read_text()
            result = m3t2_observer.verdict(text, row['image'])
            self.assertEqual(result.status, 'PASS' if row['tier'] in ('interpreter', 'block')
                             else 'NOT EXERCISED', row['image']+'/'+row['tier'])

    def test_old_marker_attribution_failure_is_not_repaired_by_relabelling(self):
        row = next(r for r in self.plan if r['image'] == 'xlate_suspend_wait' and r.get('tier') == 'interpreter')
        result = m3t2_observer.verdict((self.source/f"capture-{row['id']}.txt").read_text(), row['image'])
        self.assertEqual(result.status, 'FAIL')
        self.assertIn('missing authored loop symbols', result.detail)

    def test_exit70_legacy_reports_preserve_unknown_cause_and_private_output(self):
        found = 0
        for row in self.plan:
            if (row['image'], row.get('arguments')) not in (
                    ('xlate_fork_resources', []), ('xlate_fork_exec', ['unselected'])) or row.get('tier') not in ('interpreter', 'block'):
                continue
            text = (self.source/f"capture-{row['id']}.txt").read_text()
            private = []
            ok, reason = m3t3_observer.verdict(text, row['image'], row['expected'], private_details=private)
            if ok:
                continue
            found += 1
            self.assertIn('exit 70', reason)
            self.assertIn('report kind/arguments unavailable in v1 capture', reason)
            self.assertIn('fixture_stdout', '\n'.join(private))
            if row['image'] == 'xlate_fork_resources':
                self.assertIn('before first fixture marker', reason)
        self.assertEqual(found, 3)


if __name__ == '__main__':
    unittest.main()
