"""M3t-1 failures from check/20261109-090936, with authored state/PCs.

Only scalar policy/count facts are retained. Optional private replay reads the
original sessions in place; it never copies public-module output into the repo.
"""
from copy import deepcopy
import os
from pathlib import Path
import shlex
import subprocess
import tempfile
import unittest

import test_xlate_trace as traces
import xlate_trace as xl


class FullGate(unittest.TestCase):
    def test_async_native_census_includes_only_the_installed_test_operations(self):
        for image in ('xlate_sig_async', 'xlate_sig_async_public'):
            runs = traces.M3Integrity().runs(image)
            for mode, sleeps in (('interpreter', 105), ('block', 103), ('region', 79)):
                r = runs[image, mode]
                r.native.update(kill=1, clock_nanosleep=sleeps)
                if mode != 'interpreter':
                    r.native['thr_set_name'] = 1
            ok, detail = xl.m3_verdict(traces.evidence(runs), image)
            self.assertTrue(ok, detail)
            for call in ('open', 'fork', 'wait4', 'write'):
                bad = deepcopy(runs)
                bad[image, 'block'].native[call] = 1
                self.assertIn('invalid native syscall census',
                              xl.m3_verdict(traces.evidence(bad), image)[1])
            runs[image, 'block'].native['kill'] = 2
            self.assertIn('unexpected native kill count',
                          xl.m3_verdict(traces.evidence(runs), image)[1])

    def test_test_profile_calls_are_not_general_native_permissions(self):
        for image, mode, call in (('xlate_exact_fault', 'block', 'clock_nanosleep'),
                                  ('xlate_sig_nested', 'region', 'thr_set_name'),
                                  ('xlate_sig_async', 'interpreter', 'thr_set_name')):
            r = traces.M3Integrity().runs(image)[image, mode]
            r.native[call] = 1
            with self.assertRaisesRegex(ValueError, 'unlisted native call'):
                xl._census(r)

    def bus_fetch_runs(self, image):
        runs = traces.M3Integrity().fetch_policy_runs(image, verdict=1)
        # Captured protection refusal: P=0/error20, SIGBUS/T_PAGEFLT.
        # Use the existing authored crossing PCs, never captured addresses.
        for r in runs.values():
            active = None
            for i, (t, s, kind, fields) in enumerate(r.events):
                if kind == 'm3':
                    active = fields[2:4]
                if active != ('exact', 'fetch-straddle'):
                    continue
                f = list(fields)
                if kind == 'signal':
                    f[:3] = [10, 12, 12]
                elif kind == 'xi trap':
                    f[-1] = 10
                elif kind == 'm3' and f[4] == 'admit':
                    f[6] = 10
                elif kind == 'm3' and f[4] == 'state':
                    for field, value in (('signo', 10), ('si-code', 12)):
                        f[8 + xl.M3_STATE_FIELDS.index(field)] = value
                r.events[i] = t, s, kind, tuple(f)
        return runs

    def test_fetch_refusal_preserves_native_sigbus_and_every_error_bit(self):
        for image in ('xlate_exact_fault', 'xlate_exact_fault_public'):
            runs = self.bus_fetch_runs(image)
            rows = []
            ok, detail = xl.m3_verdict(traces.evidence(runs), image, cell_results=rows)
            self.assertTrue(ok, detail)
            self.assertTrue(all(r['status'] == 'PASS' for r in rows))
            # Matching translated refusal/frame errors must still equal native.
            for (name, mode), r in runs.items():
                if mode.startswith('native'):
                    continue
                for i, (t, s, kind, fields) in enumerate(r.events):
                    if kind != 'm3' or fields[2:4] != ('exact', 'fetch-straddle'):
                        continue
                    f = list(fields)
                    if f[4] == 'fetch-refuse':
                        f[10] = 21
                    elif f[4] == 'state':
                        f[8 + xl.M3_STATE_FIELDS.index('err')] = 21
                    r.events[i] = t, s, kind, tuple(f)
            self.assertIn('exact-state divergence: err',
                          xl.m3_verdict(traces.evidence(runs), image)[1])

    def test_fetch_sigbus_does_not_admit_wrong_signal_metadata(self):
        for field, value in (('signo', 11), ('si-code', 2), ('si-trapno', 9)):
            runs = self.bus_fetch_runs('xlate_exact_fault')
            r = runs['xlate_exact_fault', 'interpreter']
            for i, (t, s, kind, f) in enumerate(r.events):
                if kind == 'm3' and f[2:6] == ('exact', 'fetch-straddle', 'state', 'handler'):
                    f = list(f); f[8 + xl.M3_STATE_FIELDS.index(field)] = value
                    r.events[i] = t, s, kind, tuple(f)
            self.assertFalse(xl.m3_verdict(traces.evidence(runs), 'xlate_exact_fault')[0])

    def test_nested_checked_null_requires_real_path_and_the_authored_null_load(self):
        for image in ('xlate_sig_nested', 'xlate_sig_nested_public'):
            runs = traces.M3Integrity().runs(image)
            self.assertTrue(xl.m3_verdict(traces.evidence(runs), image)[0])
            for mode in ('block', 'region'):
                for field, value in (('addr', 1), ('err', 5), ('si-code', 2)):
                    bad = deepcopy(runs)
                    r = bad[image, mode]
                    for i, (t, s, kind, f) in enumerate(r.events):
                        if kind == 'm3' and f[2:6] == ('nested', 'altstack', 'state', 'handler') and f[6] == 3:
                            f = list(f); f[8 + xl.M3_STATE_FIELDS.index(field)] = value
                            r.events[i] = t, s, kind, tuple(f)
                    self.assertIn('nested checked-null fault differs',
                                  xl.m3_verdict(traces.evidence(bad), image)[1])
                for index, value in ((5, 1), (6, 0), (9, 0x110000100), (10, 4)):
                    bad = deepcopy(runs)
                    r = bad[image, mode]
                    for i, (t, s, kind, f) in enumerate(r.events):
                        if kind == 'm3' and f[2:5] == ('nested', 'altstack', 'path'):
                            f = list(f); f[index] = value
                            r.events[i] = t, s, kind, tuple(f)
                    self.assertIn('fault path differs',
                                  xl.m3_verdict(traces.evidence(bad), image)[1])

    def test_public_async_timeout_remains_red_after_census_fix(self):
        image = 'xlate_sig_async_public'
        runs = traces.M3Integrity().runs(image)
        for mode, sleeps in (('interpreter', 2911), ('block', 2570), ('region', 2513)):
            r = runs[image, mode]
            r.stdout, r.status = b'', 124
            r.events = [row for row in r.events if row[2] != 'm3']
            r.native.update(kill=1, clock_nanosleep=sleeps)
            if mode != 'interpreter':
                r.native['thr_set_name'] = 1
        rows = []
        ok, detail = xl.m3_verdict(traces.evidence(runs), image, cell_results=rows)
        self.assertFalse(ok)
        self.assertIn('missing/reordered handler', detail)
        self.assertIn('unexpected status', detail)
        self.assertNotIn('invalid native syscall census', detail)
        self.assertTrue(all(r['status'] == 'FAIL' for r in rows if r['tier'] in xl.m3.TIERS))

    def test_leg_timeout_matches_real_shell_and_active_enclosing_budget(self):
        with tempfile.TemporaryDirectory() as tmp:
            # Execute the real function up to launch to inspect its timeout.
            source = Path(__file__).with_name('m3t1').joinpath('run.sh').read_text()
            prefix = source.split('    ( timeout', 1)[0].replace('/tmp/', tmp + '/')
            script = 'sysctl() { :; }\n' + prefix + '    echo "$xl_timeout"\n}\n'
            for image in ('xlate_sig_async_public', 'xlate_sig_async', 'xlate_sig_nested_public'):
                limits = []
                for mode in xl.m3_modes(image):
                    proc = subprocess.run(['sh', '-c', script + '\nxl_run ' +
                        shlex.quote(image) + ' ' + shlex.quote(mode)],
                        capture_output=True, text=True, check=True)
                    limit = int(proc.stdout)
                    self.assertEqual(limit, xl.m3_leg_timeout(image, mode))
                    self.assertEqual(limit, 300 if image.endswith('_public') else 60)
                    if not xl.m3_skip_reason(image, mode):
                        limits.append(limit)
                self.assertGreater(xl.m3_budget(image), sum(limits) + 20 * (len(limits) - 2))

    @unittest.skipUnless(os.environ.get('S32_M3T1_CAPTURE_LOG'), 'optional private capture replay')
    def test_private_full_gate_sessions_keep_unfixed_coverage_red(self):
        source = Path(os.environ['S32_M3T1_CAPTURE_LOG']).read_text()
        for base in ('xlate_sig_async', 'xlate_exact_fault', 'xlate_sig_nested'):
            for suffix in ('', '_public'):
                image = base + suffix
                marker = 'FAIL  S32 M3t-1: ' + image + ' exact-state matrix\nraw M3t-1 session:\n'
                session = source.split(marker, 1)[1].split('xl-cleanup-rc=0', 1)[0] + 'xl-cleanup-rc=0\n'
                rows = []
                xl.m3_verdict(session, image, cell_results=rows)
                if base != 'xlate_sig_async':
                    cell = 'fetch-straddle' if base == 'xlate_exact_fault' else 'altstack'
                    selected = [r for r in rows if r['cell'] == cell]
                    self.assertTrue(selected)
                    self.assertTrue(all(r['status'] == 'PASS' for r in selected), selected)
                else:
                    for row in rows:
                        self.assertNotIn('M3 invalid native syscall census', row['reasons'])
                        if row['tier'] in xl.m3.TIERS:
                            self.assertNotEqual(row['status'], 'PASS')


class PublicGateCoverage(unittest.TestCase):
    HOLD = ('public startup under the compile hold exceeds the leg budget; '
            'the raw image covers this cell')
    COMPILED = ('public variant runs native and interpreter only; '
                'compiled tiers are covered by the raw image')

    def skipped(self, image):
        if not image.endswith('_public'):
            return {}
        return {mode: self.HOLD if image == 'xlate_sig_async_public' else self.COMPILED
                for mode in xl.m3_modes(image)[2:]
                if image == 'xlate_sig_async_public' or mode != 'interpreter'}

    def capture(self, image):
        runs = traces.M3Integrity().runs(image)
        skipped = self.skipped(image)
        for mode in skipped:
            del runs[image, mode]
        suffix = ''.join(f'XL-M3-NOT-EXERCISED {image} {mode}\n' for mode in skipped)
        return traces.evidence(runs) + suffix

    def test_real_command_body_reports_skips_without_launch_or_profile_setup(self):
        for image in xl.M3_IMAGES:
            with self.subTest(image=image):
                script = xl.m3_command(image).split(
                    'timeout -k 2 20 /root/orbis/m3t1-profile ordinary || exit 1\n', 1)[1]
                script = script.split('\nsleep 1\n', 1)[0].replace('/tmp/m3-symbols', '/dev/null')
                stubs = ('sysctl() { :; }\nnm() { :; }\n'
                         'timeout() { printf "PROFILE %s\\n" "$5" >&2; }\n'
                         'xl_run() { printf "RUN %s %s\\n" "$1" "$2"; }\n')
                proc = subprocess.run(['sh'], input=stubs + script, text=True,
                                      capture_output=True, timeout=5, check=True)
                skipped = self.skipped(image)
                active = [mode for mode in xl.m3_modes(image) if mode not in skipped]
                self.assertEqual(proc.stdout.splitlines(),
                    [f'RUN {image} {mode}' if mode in active else
                     f'XL-M3-NOT-EXERCISED {image} {mode}' for mode in xl.m3_modes(image)])
                self.assertEqual(proc.stderr.splitlines(),
                    ['PROFILE ' + mode + ('_deferral' if image.startswith('xlate_sig_async') else '')
                     for mode in active[2:]])
                self.assertEqual(xl.m3_budget(image),
                                 sum(300 if image.endswith('_public') else 60 for _ in active)
                                 + (len(active) - 2) * 20 + 180)

    def test_skipped_cells_keep_reasons_and_native_calibration_passes(self):
        for image in xl.M3_IMAGES:
            with self.subTest(image=image):
                rows = []
                skipped = self.skipped(image)
                ok, detail = xl.m3_verdict(self.capture(image), image, cell_results=rows)
                self.assertEqual(ok, not skipped, detail)
                for row in rows:
                    mode = row['tier'].replace('-', '_')
                    self.assertEqual(row['status'], 'NOT EXERCISED' if mode in skipped else 'PASS')
                    self.assertEqual(row['reasons'], [skipped[mode]] if mode in skipped else [])
                if skipped:
                    self.assertTrue(detail.startswith('M3 NOT EXERCISED:'), detail)

    def test_matrix_keeps_skips_incomplete_and_checks_later_native_failures(self):
        outputs = {image: self.capture(image) for image in xl.M3_IMAGES}
        ok, detail = xl.m3_matrix_verdict(outputs, staged=True)
        self.assertFalse(ok)
        self.assertTrue(detail.startswith('M3 NOT EXERCISED:'), detail)
        image = 'xlate_sig_wait_public'
        for mode in ('native1', 'native2'):
            bad = dict(outputs)
            bad[image] = bad[image].replace(f'XL-STATUS {image} {mode} 0',
                                          f'XL-STATUS {image} {mode} 1')
            rows = []
            self.assertFalse(xl.m3_verdict(bad[image], image, cell_results=rows)[0])
            self.assertTrue(any(row['status'] == 'FAIL' and row['tier'] == mode for row in rows))
            ok, detail = xl.m3_matrix_verdict(bad, staged=True)
            self.assertFalse(ok)
            self.assertTrue(detail.startswith('M3 cell failures'), detail)
            self.assertIn(image + ': M3 cell failures', detail)

    def test_missing_skip_records_and_missing_native_legs_remain_failures(self):
        image = 'xlate_sig_async_public'
        capture = self.capture(image)
        for mode in xl.m3_modes(image):
            out = (capture.replace(f'XL-M3-NOT-EXERCISED {image} {mode}\n', '')
                   if mode in self.skipped(image) else
                   capture.replace(f'XL-PID {image} {mode} ', f'XL-PID {image} bogus '))
            rows = []
            self.assertFalse(xl.m3_verdict(out, image, cell_results=rows)[0])
            self.assertTrue(any(row['status'] == 'FAIL' for row in rows))
        self.assertIn('malformed unsupported-profile record', xl.m3_verdict(
            capture + f'XL-M3-NOT-EXERCISED {image} native1\n', image)[1])


if __name__ == '__main__':
    unittest.main()
