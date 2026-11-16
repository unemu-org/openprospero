"""Host-only A2 selection, archive replay and command/transport construction."""
import contextlib
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import arm64_groups as arm
import build
import capture_transport as transport
import oracle_trace
import test_xlate_trace as authored
import xlate_trace as xl


def split_runs(image='xlate_min'):
    runs = {k: v for k, v in authored.authored().items() if k[0] == image}
    native = {k: v for k, v in runs.items() if k[1].startswith('native')}
    live = {k: v for k, v in runs.items() if k not in native}
    # Real cross-host PID collisions are allowed: parsers keep each host's
    # namespace separately. Native payloads are never rewritten to avoid them.
    live[image, 'xlate'].pid = native[image, 'native1'].pid
    for run in live.values():
        run.events = [(t, s, k, ((arm_base + f[0] - xl.XI_AMD64_BAND_LO, f[1])
                      if k == 'mmap' and f[1] == 0 else f)) for t, s, k, f in run.events]
    selftest = live.get((image, 'selftest'))
    if selftest is not None:
        selftest.events = [(t, s, k, tuple(0x800000000000 + v - xl.XI_AMD64_HOLE_LO
                           if isinstance(v, int) and xl.XI_AMD64_HOLE_LO <= v < xl.XI_AMD64_HOLE_HI else v
                           for v in f) if k in ('entry', 'return') else f)
                           for t, s, k, f in selftest.events]
    return native, live


arm_base = 0x810000000000


def sealed(rows, bodies):
    return (''.join('\nF3-abcd-STEP-%d-BEGIN\n%s\nF3-abcd-STEP-%d-END\n' %
                   (row['id'], transport.encode(body.encode()), row['id'])
                   for row, body in zip(rows, bodies)) + 'A2-abcd-JOB-DONE\n').encode()


def m3_split(image):
    runs = authored.M3Integrity().runs(image)
    native = {k: r for k, r in runs.items() if k[1] in oracle_trace.NATIVE}
    live = {k: r for k, r in runs.items() if k not in native}
    for run in live.values():
        run.events = [(t, s, k, ((arm_base + f[0] - xl.XI_AMD64_BAND_LO, f[1])
                       if k == 'mmap' and f[1] == 0 else f)) for t, s, k, f in run.events]
    return native, live


@contextlib.contextmanager
def output_policy_test_roots():
    # Exercise private-output policy with authored roots even when the host's
    # TMPDIR is inside this worktree. Production source/worktree guards stay on.
    with patch.object(arm, 'ROOT', Path('/authored/a2/source')), \
            patch.object(Path, 'home', return_value=Path('/authored/a2/home')):
        yield


class Selection(unittest.TestCase):
    def test_existing_group_and_focused_image_selection(self):
        rows = arm.plan(['xlate_min'])
        self.assertEqual([(r['group'], r['image']) for r in rows], [('xlate', 'smoke'), ('xlate', 'xlate_min')])
        self.assertEqual(arm.selection(['xlate_min']).xlate_images, frozenset({'xlate_min'}))
        for selector in ('does-not-exist', 'syscalls', 'events'):
            with self.subTest(selector=selector), self.assertRaises(ValueError):
                arm.plan([selector])

    def test_full_tso_dispatches_ordering_dependent_raw_legs(self):
        rows = arm.plan([])
        names = {'xlate_thr', 'xlate_thr_churn', 'xlate_thr_last',
                 'xlate_sig_async', 'xlate_sig_wait', 'xlate_rfork_mem'}
        dispatched = {r['image'] for r in rows if r['command']}
        self.assertTrue(names <= dispatched)
        for row in rows:
            if row.get('tier') == 'native':
                self.assertIsNone(row['command'])
                self.assertFalse(row.get('pending'))
                self.assertTrue(row['reason'])
            if row['group'] == 'm3t2' and row['image'] in arm.m3t2_observer.fixtures.IMAGES:
                if row.get('tier') in ('interpreter', 'block'):
                    self.assertIn('m2_main ' + row['image'] + ' ' + row['tier'], row['command'])
                    self.assertIsNone(row['reason'])
                elif row.get('tier') != 'native':
                    self.assertIsNone(row['command'])
                    self.assertIn('Simplify', row['reason'])
            if row['command']:
                subprocess.run(['sh', '-n'], input=row['command'], text=True, check=True)
        peers = [r for r in rows if r['image'] == 'xlate_fork_peers' and r.get('pending')]
        self.assertTrue(peers)
        self.assertTrue(all(r['reason'] is None for r in peers))
        self.assertFalse(any('xj-0w3.6' in (r['reason'] or '') for r in rows))

    def test_shared_child_focused_selection_uses_a1_bounded_capture(self):
        for selector in ('xlate_rfork_mem', 'tests/orbis/images/xlate_rfork_mem.c'):
            rows = arm.plan([selector])
            self.assertEqual([r['image'] for r in rows], ['smoke', 'xlate_rfork_mem'])
            self.assertEqual(rows[-1]['group'], 'm3t4')
            self.assertIn('timeout -k 2 120', rows[-1]['command'])
            self.assertNotIn('native-oracle', rows[-1]['command'])

    def test_signal_group_uses_existing_commands_without_native_calls(self):
        row = arm.plan(['xlate_sig_edit'])[-1]
        self.assertEqual(row['group'], 'm3t1')
        self.assertIn('xl_run xlate_sig_edit interpreter', row['command'])
        self.assertNotIn('xl_run xlate_sig_edit native', row['command'])
        for rows in (arm.plan(['xlate_regs']), arm.plan(['xlate_sig_edit'])):
            for r in rows:
                if r['command']:
                    subprocess.run(['sh', '-n'], input=r['command'], text=True, check=True)

    def test_staging_installs_shared_child_and_suspend_observer_plumbing(self):
        rows = [arm.plan(['xlate_rfork_mem'])[-1], next(
            r for r in arm.plan(['m3t2'])
            if r['image'] == 'xlate_suspend_wait' and r['tier'] == 'interpreter')]
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            (out / 'arm64-plan.json').write_text(json.dumps(rows))
            calls = {}
            def image(cc, lld, name, sources, obj, *args):
                calls[name] = sources
                result = Path(obj) / name
                result.write_bytes(b'authored executable placeholder')
                return result
            def runtime(command, **kwargs):
                Path(command[command.index('--out') + 1]).write_bytes(b'authored runtime placeholder')
            with patch.object(build, 'llvm_bin', return_value='/test/llvm'), \
                    patch.object(build, 'build_image', side_effect=image), \
                    patch.object(build, 'build_m3t1_signal_fixtures'), \
                    patch.object(build, 'stage_m3t1_witnesses'), \
                    patch.object(arm.subprocess, 'run', side_effect=runtime) as invoked:
                arm.stage(out)
            self.assertEqual(invoked.call_count, 1)
            self.assertEqual([Path(p).name for p in calls['xlate_rfork_mem']],
                             ['sce_crt.S', 'xlate_rfork_mem.c'])
            guest = out / 'extra/root/orbis'
            self.assertEqual((guest / 'a1.d').read_text(), arm.a1_hvf.DTRACE)
            for unit in ('observer.d', 'run.sh', 'profile'):
                self.assertEqual((guest / ('m3t2-' + unit)).read_bytes(),
                                 (arm.ROOT / 'tests/orbis/m3t2' / unit).read_bytes())
            self.assertEqual((guest / 'm3t2-profile').stat().st_mode & 0o777, 0o755)
            subprocess.run(['sh', '-n'], input=(out / 'extra/etc/rc.local').read_text(),
                           text=True, check=True)

    def test_exec_oracle_matrix_omitted_before_staging(self):
        rows = arm.plan(['m3t3'])
        for r in rows:
            if r['image'] == 'xlate_fork_exec' and r.get('arguments') != ['unselected']:
                self.assertFalse(r.get('pending'))
                self.assertIsNone(r['command'])


class Replay(unittest.TestCase):
    def evaluate(self, rows, bodies, oracle=None):
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()):
            out = Path(tmp)
            code = arm.evaluate(rows, sealed(rows, bodies), 'abcd', out, oracle or oracle_trace.Oracle())
            return code, {r['name']: r for r in json.loads((out / 'checks.json').read_text())}

    def test_valid_suspend_core_live_and_native_replay_pass_with_separate_suite_gap(self):
        from dataclasses import replace
        import test_m3t2_observer as m2
        import run
        native=m2.Stream(True)
        native.image,native.tier='xlate_suspend_rep','native'
        native.symbols=dict(sf_copy=0x140000000,sf_rep_copy=0x140000003,sf_rep_done=0x140000005)
        native.find('admit')['data']['cell']=m2.f.CELL_IDS['rep-progress']
        native.find('ready')['data']['source']=3
        native.add(10,'exec')
        live=m2.Observer().rep_stream('block')
        planned=arm.plan(['m3t2'])
        rows=[next(r for r in planned if r['image']==native.image and r.get('tier')==tier)
              for tier in ('native','block')]
        rows.append(next(r for r in planned if r['image']=='full-original-suite'))
        oracle=oracle_trace.Oracle()
        floors=tuple(replace(c,iterations=0) for c in m2.f.CELLS)
        with patch.object(m2.f,'CELLS',floors), \
                patch.object(oracle,'get_leg',return_value=(native.text(),{},None)):
            code,results=self.evaluate(rows,[native.text(),live.text(),''],oracle)
        self.assertEqual(code,5)
        self.assertEqual(results['m3t2/xlate_suspend_rep/native']['status'],'PASS')
        self.assertEqual(results['m3t2/xlate_suspend_rep/block']['status'],'PASS')
        self.assertEqual(results['m3t2/full-original-suite']['status'],'NOT EXERCISED')
        # The amd64 path consumes the same structured result and records full
        # original acceptance separately even when all collected core legs pass.
        runner=run.Run(None,selected={'m3t2'})
        with contextlib.redirect_stdout(io.StringIO()), \
                patch.object(runner,'sh',return_value=live.text()), \
                patch.object(m2.f,'CELLS',floors), \
                patch.object(m2.h,'verdict',return_value=m2.h.verdict(live.text(),live.image)):
            run.guest_checks(runner,{'title':{'staged':False}})
        self.assertTrue(runner.results)
        self.assertTrue(all(ok for _,ok,_ in runner.results))
        self.assertIn(('S32 M3t-2: full original suite',m2.h.DEPENDENCY),runner.deferred)

    def test_saved_noncore_plans_never_parse_or_fail_excluded_captures(self):
        for group in ('m3t2','m3t3'):
            for tier in ('region','chain','helper','compile-deferral','background'):
                row=dict(id=0,group=group,image='authored',tier=tier,command='old command')
                with patch.object(arm.m3t2_observer,'verdict') as m2, \
                        patch.object(arm.m3t3_observer,'verdict') as m3:
                    code,results=self.evaluate([row],['malformed historical evidence'])
                self.assertEqual(code,5)
                self.assertEqual(next(iter(results.values()))['status'],'NOT EXERCISED')
                m2.assert_not_called();m3.assert_not_called()

    def test_shared_child_verdict_requires_sealed_selfcheck_and_pin(self):
        row = arm.plan(['xlate_rfork_mem'])[-1]
        pin = int((arm.ROOT / 'runtime/orbis-xlate/X86JIT_COMMIT').read_text()[:16], 16)
        trace = f'A1-XI 4 5 {1 << 47} {pin} 3\nA1-XI 4 7 99 8 0\n'
        body = ('A1-BEGIN xlate_rfork_mem 0 0\nA1-STDOUT\n' +
                b'xlate_rfork_mem: shared child ok\n'.hex() + '\nA1-TRACE\n' + trace +
                'A1-DIAGNOSTICS\nA1-END xlate_rfork_mem\n')
        code, rows = self.evaluate([row], [body])
        self.assertEqual(code, 5)
        self.assertEqual(rows['m3t4/xlate_rfork_mem']['status'], 'PASS')
        for bad in (body.replace(str(pin), '1'), body.replace(' 0 0\n', ' 124 0\n'),
                    body.replace('A1-DIAGNOSTICS', 'A1-XI 5 58 4 10 0\nA1-DIAGNOSTICS'), body + body, body.replace('A1-XI 4 5 ', 'A1-XI ')):
            code, rows = self.evaluate([row], [bad])
            self.assertEqual(code, 1)
            self.assertEqual(rows['m3t4/xlate_rfork_mem']['status'], 'FAIL')

    def test_suspend_verdict_uses_existing_independent_observer(self):
        row = next(r for r in arm.plan(['m3t2'])
                   if r['image'] == 'xlate_suspend_wait' and r['tier'] == 'interpreter')
        with patch.object(arm.m3t2_observer, 'verdict', return_value=arm.m3t2_observer.CoreResult(False, 'missing actual request witness')) as verdict:
            code, rows = self.evaluate([row], ['authored malformed capture'])
        verdict.assert_called_once_with('authored malformed capture', 'xlate_suspend_wait')
        self.assertEqual(code, 1)
        self.assertEqual(rows['m3t2/xlate_suspend_wait/interpreter']['reason'], 'missing actual request witness')

    def test_console_syslog_outside_envelope_only(self):
        envelope = transport.encode(b'authored fixture output\n')
        syslog = 'Nov  9 13:08:06 a2 kernel: authored diagnostic\n'
        self.assertEqual(arm.decode_console_capture(syslog + envelope + syslog), b'authored fixture output\n')
        for bad in (syslog, envelope + envelope, envelope.replace(transport.END, ''),
                    'unknown console chatter\n' + envelope,
                    envelope.replace('begin-base64', syslog + 'begin-base64')):
            with self.subTest(bad=bad[:40]), self.assertRaises(transport.CaptureError):
                arm.decode_console_capture(bad)

    def test_results_channel_rejects_console_chatter_and_checks_console_health(self):
        row = arm.plan(['xlate_min'])[0]
        raw = sealed([row], ['orbis-xlate smoke: jit ok\nxl-smoke-rc=0\n'])
        syslog = b'Nov  9 13:08:06 a2 kernel: authored diagnostic\n'
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()):
            out = Path(tmp)
            self.assertEqual(arm.evaluate([row], raw, 'abcd', out, oracle_trace.Oracle(),
                                          console=syslog), 5)
            # Chatter before/inside/after the seal is never filtered on RESULTS.
            for token in (transport.MAGIC, 'begin-base64 600 capture.gz', transport.END):
                bad = raw.replace(token.encode() + b'\n', token.encode() + b'\n' + syslog, 1)
                self.assertEqual(arm.evaluate([row], bad, 'abcd', out, oracle_trace.Oracle(),
                                              console=b''), 1)
            for console in (b'panic: authored panic\n', b'KDB: enter: panic\n', b'A2-JOB-FAILED\n'):
                self.assertEqual(arm.evaluate([row], raw, 'abcd', out, oracle_trace.Oracle(),
                                              console=console), 1)
            # Console markers cannot replace absent result frames/completion.
            self.assertEqual(arm.evaluate([row], b'', 'abcd', out, oracle_trace.Oracle(), console=raw), 1)
            for marker in (b'F3-abcd-STEP-0-BEGIN\n', b'F3-abcd-STEP-0-END\n'):
                self.assertEqual(arm.evaluate([row], raw.replace(marker, marker * 2), 'abcd', out,
                                              oracle_trace.Oracle()), 1)

    def test_explicit_suspend_evidence_gap_is_not_exercised_but_malformed_data_fails(self):
        row = next(r for r in arm.plan(['m3t2']) if r['command'])
        detail = 'M3t-2 NOT EXERCISED: no owned interruption execution witness for suspend request'
        with patch.object(arm.m3t2_observer, 'verdict', return_value=arm.m3t2_observer.CoreResult(None, detail)):
            code, results = self.evaluate([row], ['authored partial capture'])
        self.assertEqual(code, 5)
        self.assertEqual(next(iter(results.values()))['status'], 'NOT EXERCISED')
        with patch.object(arm.m3t2_observer, 'verdict', return_value=arm.m3t2_observer.CoreResult(False, 'M3t-2 FAIL: malformed private evidence')):
            code, results = self.evaluate([row], ['authored malformed capture'])
        self.assertEqual(code, 1)
        self.assertEqual(next(iter(results.values()))['status'], 'FAIL')

    def test_local_failures_are_not_hidden_by_missing_oracle(self):
        row = arm.plan(['xlate_regs'])[-1]
        for change in ('stdout', 'status', 'CONFIG', 'missing', 'drops'):
            _, live = split_runs('xlate_regs')
            run = live['xlate_regs', 'xlate']
            if change == 'stdout':
                run.stdout = b'wrong'
            elif change == 'status':
                run.status = 124
            elif change == 'CONFIG':
                run.events = [(t, s, k, (5, 1, 0, 3) if k == 'xi report' and f[0] == 5 else f)
                              for t, s, k, f in run.events]
            elif change == 'missing':
                live.clear()
            body = authored.evidence(live)
            if change == 'drops':
                body += 'dtrace: 42 drops on CPU 0\n'
            code, results = self.evaluate([row], [body])
            self.assertEqual(code, 1, change)
            base = 'xlate/xlate_regs/'
            self.assertEqual(results[base + 'translated']['status'], 'FAIL', change)
            for check in ('calibration', 'xlate_regs'):
                self.assertEqual(results[base + check]['status'], 'NOT EXERCISED')

    def test_arm64_raw_host_abort_metadata_is_checked_without_native_data(self):
        _, live = split_runs('xlate_fault_rd')
        run = live['xlate_fault_rd', 'xlate']
        run.events = [(t, s, k, (*f[:2], 0x24, f[3]) if k == 'signal' else f)
                      for t, s, k, f in run.events]
        ok, detail = xl.verdict(authored.evidence(live), check='translated',
                                fixtures=['xlate_fault_rd'], arch='arm64')
        self.assertTrue(ok, detail)
        for field, value in ((0, 10), (1, 2), (2, 0x25), (3, 0)):
            original = run.events
            run.events = [(t, s, k, (*f[:field], value, *f[field+1:]) if k == 'signal' else f)
                          for t, s, k, f in original]
            self.assertFalse(xl.verdict(authored.evidence(live), check='translated',
                                        fixtures=['xlate_fault_rd'], arch='arm64')[0])
            run.events = original

    def test_native_execution_in_live_capture_is_rejected_without_an_oracle(self):
        for image in ('xlate_min', 'xlate_sig_edit'):
            row = arm.plan([image])[-1]
            native, live = m3_split(image) if row['group'] == 'm3t1' else split_runs(image)
            # Avoid a within-capture PID collision obscuring this check.
            if image == 'xlate_min':
                live[image, 'xlate'].pid = 999999
            code, results = self.evaluate([row], [authored.evidence({**native, **live})])
            self.assertEqual(code, 1)
            self.assertTrue(any(r['status'] == 'FAIL' and 'contains native execution' in r['reason']
                                for r in results.values()), results)

    def test_no_oracle_keeps_selftest_and_m3_local_state_checks(self):
        _, live = split_runs()
        row = arm.plan(['xlate_min'])[-1]
        code, results = self.evaluate([row], [authored.evidence(live)])
        self.assertEqual(code, 5)
        self.assertEqual(results['xlate/xlate_min/selftest-local']['status'], 'PASS')
        del live['xlate_min', 'selftest']
        code, results = self.evaluate([row], [authored.evidence(live)])
        self.assertEqual(code, 1)
        self.assertEqual(results['xlate/xlate_min/selftest-local']['status'], 'FAIL')
        self.assertEqual(results['xlate/xlate_min/translated']['status'], 'PASS')

        row = arm.plan(['xlate_sig_edit'])[-1]
        _, live = m3_split(row['image'])
        code, results = self.evaluate([row], [authored.evidence(live)])
        self.assertEqual(code, 5)
        self.assertTrue(all(r['status'] == 'PASS' for n, r in results.items() if '/translated/' in n))
        self.assertEqual(results['m3t1/xlate_sig_edit/native-comparison']['status'], 'NOT EXERCISED')
        run = live['xlate_sig_edit', 'block']
        run.events = [(t, s, k, (*f[:-1], '0') if k == 'm3' and len(f) > 4 and f[4] == 'return417' else f)
                      for t, s, k, f in run.events]
        code, results = self.evaluate([row], [authored.evidence(live)])
        self.assertEqual(code, 1)
        self.assertEqual(results['m3t1/xlate_sig_edit/translated/edit/state/block']['status'], 'FAIL')
        self.assertEqual(results['m3t1/xlate_sig_edit/translated/edit/fixture-selfcheck/block']['status'], 'PASS')

    def test_m3_local_checks_do_not_certify_a_malformed_trace(self):
        image = 'xlate_sig_edit'
        _, live = m3_split(image)
        run = live[image, 'block']
        body = authored.evidence(live).replace('XL-TRACE-END',
            f'{run.pid} {run.pid + 10000} 999 m3 invalid\nXL-TRACE-END')
        rows = []
        self.assertFalse(xl.m3_verdict(body, image, arch='arm64', translated_only=True, cell_results=rows)[0])
        for check in ('fixture-selfcheck', 'runtime-proof', 'state'):
            row = next(r for r in rows if r['cell'] == check and r['tier'] == 'block')
            self.assertEqual(row['status'], 'FAIL')
            self.assertTrue(any('malformed/truncated trace' in why for why in row['reasons']))

    def test_matching_archive_evaluates_local_and_native_checks(self):
        for image in ('xlate_min', 'xlate_regs', 'xlate_sig_edit'):
            row = arm.plan([image])[-1]
            native, live = m3_split(image) if row['group'] == 'm3t1' else split_runs(image)
            with self.subTest(image=image), tempfile.TemporaryDirectory() as tmp:
                out = Path(tmp)
                guest = out / 'extra/root/orbis'
                guest.mkdir(parents=True)
                (guest / image).write_bytes(b'authored fixture stand-in')
                archive = out / 'oracle.json'
                archive.write_text(json.dumps(dict(schema=oracle_trace.SCHEMA, arch='amd64', accel='tcg',
                    revision='authored-recording', recorded_at='2026-11-09T00:00:00Z',
                    artifacts={image: oracle_trace.sha(guest / image)},
                    captures={image: transport.encode(authored.evidence(native).encode())})))
                oracle = oracle_trace.Oracle(archive)
                with contextlib.redirect_stdout(io.StringIO()):
                    code = arm.evaluate([row], sealed([row], [authored.evidence(live)]), 'abcd', out, oracle)
                results = json.loads((out / 'checks.json').read_text())
                self.assertEqual(code, 5, results)
                self.assertTrue(all(r['status'] == 'PASS' for r in results), results)
                (guest / image).write_bytes(b'stale authored fixture')
                with contextlib.redirect_stdout(io.StringIO()):
                    self.assertEqual(arm.evaluate([row], sealed([row], [authored.evidence(live)]),
                                                  'abcd', out, oracle), 5)
                results = json.loads((out / 'checks.json').read_text())
                self.assertTrue(any(r['status'] == 'NOT EXERCISED' and 'SHA256 differs' in r['reason'] for r in results))
                self.assertTrue(all(r['status'] == 'PASS' for r in results if '/translated' in r['name']))

    @unittest.skipUnless(os.environ.get('A2_XLATE_REPLAY'), 'set A2_XLATE_REPLAY to private a2-xlate-01 directory')
    def test_a2_xlate_01_min_and_regs_replay(self):
        source = Path(os.environ['A2_XLATE_REPLAY'])
        rows = [r for r in json.loads((source / 'arm64-plan.json').read_text())
                if r['image'] in ('xlate_min', 'xlate_regs')]
        self.assertEqual({r['image'] for r in rows}, {'xlate_min', 'xlate_regs'})
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()):
            out = Path(tmp)
            code = arm.evaluate(rows, (source / 'console.log').read_bytes(),
                                (source / 'arm64-nonce').read_text(), out, oracle_trace.Oracle(), legacy_console=True)
            results = {r['name']: r for r in json.loads((out / 'checks.json').read_text())}
            self.assertEqual(code, 5, results)
            for row in rows:
                self.assertTrue((out / f'capture-{row["id"]}.txt').is_file())
                base = 'xlate/' + row['image'] + '/'
                for check in ('translated', 'runtime-proof', 'census', *(['selftest-local'] if row['image'] == 'xlate_min' else [])):
                    self.assertEqual(results[base + check]['status'], 'PASS')
                for check in ('calibration', row['image'], *(['selftest'] if row['image'] == 'xlate_min' else [])):
                    self.assertEqual(results[base + check]['status'], 'NOT EXERCISED')
                    self.assertIn('no stored amd64 oracle', results[base + check]['reason'])

    @unittest.skipUnless(os.environ.get('A2_XLATE_02_REPLAY'),
                         'set A2_XLATE_02_REPLAY to private a2-xlate-02 directory')
    def test_a2_xlate_02_failure_classes_remain_strict_on_old_evidence(self):
        from collections import Counter
        source = Path(os.environ['A2_XLATE_02_REPLAY'])
        plan = json.loads((source / 'arm64-plan.json').read_text())
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()):
            out = Path(tmp)
            code = arm.evaluate(plan, (source / 'console.log').read_bytes(),
                                (source / 'arm64-nonce').read_text(), out, oracle_trace.Oracle(), legacy_console=True)
            checks = json.loads((out / 'checks.json').read_text())
            results = {r['name']: r for r in checks}
            self.assertEqual(code, 1)
            self.assertEqual(Counter(r['status'] for r in checks),
                             {'PASS': 154, 'FAIL': 84, 'NOT EXERCISED': 121})
            # None of the newly emitted reports exist in this historical run.
            # Replaying it must keep failing; never manufacture replacement
            # deliver/resume/path/recover records from successful stdout/417.
            reasons = Counter(r['reason'] for r in checks if r['status'] == 'FAIL')
            self.assertEqual(reasons, {
                'xlate_rdtsc xlate: inconclusive: RDRAND exhausted 10 retries': 1,
                'M3 missing runtime delivery import before 417': 19,
                'M3 build before prior delivery import': 9,
                'M3 unexpected/missing guest signal or recovery boundary; '
                'M3 missing runtime delivery import before 417': 55,
            })
            representatives = (
                ('xlate/xlate_rdtsc/translated', 'RDRAND exhausted'),
                ('m3t1/xlate_sig_edit/translated/edit/state/interpreter', 'delivery import'),
                ('m3t1/xlate_sig_nested/translated/nested/altstack/interpreter', 'prior delivery'),
                ('m3t1/xlate_exact_fault/translated/exact/load/interpreter', 'recovery boundary'),
            )
            for name, reason in representatives:
                self.assertEqual(results[name]['status'], 'FAIL')
                self.assertIn(reason, results[name]['reason'])
            for image in ('xlate_sig_edit', 'xlate_sig_nested', 'xlate_exact_fault'):
                prefix = f'm3t1/{image}/translated/'
                for name, row in results.items():
                    if name.startswith(prefix) and any(c in name for c in ('/fixture-selfcheck/', '/runtime-proof/')):
                        self.assertEqual(row['status'], 'PASS', name)

            row = next(r for r in plan if r['image'] == 'xlate_exact_fault' and r['command'])
            _, runs, errors = xl._parse((out / f'capture-{row["id"]}.txt').read_text(), arch='arm64')
            self.assertFalse(errors)
            for run in runs.values():
                records = xl._m3_records(run)
                stream = next(iter(records.values()))
                self.assertFalse(any(r[3] in ('deliver', 'recover', 'path', 'fetch-refuse')
                                     or (r[3] == 'state' and r[4] == 'resume') for r in stream))
                self.assertEqual(Counter(f[:3] for _, _, f in run.rows('signal')),
                                 {(10, 12, 0x24): 11, (10, 12, 12): 11})
                # A decode probe can fault before the actual x87 access. The
                # fetch-straddle cell instead refuses via the map policy.
                for cell, hosts in (('load', 1), ('x87-helper', 2), ('fetch-straddle', 0)):
                    selected = [r for r in stream if r[2] == cell]
                    self.assertEqual(sum(r[3] == 'host' for r in selected), hosts)
                    handler = next(r for r in selected if r[3:5] == ('state', 'handler'))
                    state = dict(zip(xl.M3_STATE_FIELDS, xl._m3_state(handler[4:], (1 << 64)-1)[2]))
                    self.assertEqual((state['trapno'], state['err']),
                                     (12, 20 if cell == 'fetch-straddle' else 4))

    @unittest.skipUnless(os.environ.get('A2_XLATE_03_REPLAY'), 'set A2_XLATE_03_REPLAY to private a2-xlate-03 directory')
    def test_a2_xlate_03_host_recovery_classes_and_s28_evidence_gap(self):
        from collections import Counter
        source = Path(os.environ['A2_XLATE_03_REPLAY'])
        plan = json.loads((source / 'arm64-plan.json').read_text())
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()):
            out = Path(tmp)
            code = arm.evaluate(plan, (source / 'console.log').read_bytes(),
                                (source / 'arm64-nonce').read_text().strip(), out, oracle_trace.Oracle(), legacy_console=True)
            results = {r['name']: r for r in json.loads((out / 'checks.json').read_text())}
            self.assertEqual(code, 1)  # Historical S28 is still missing its path.
            self.assertEqual(Counter(r['status'] for r in results.values()),
                             {'PASS': 175, 'FAIL': 1, 'NOT EXERCISED': 183})
            prefix = 'm3t1/xlate_exact_fault/translated/exact/'
            exact = {n: r for n, r in results.items() if n.startswith(prefix)
                     and '/fixture-selfcheck/' not in n and '/runtime-proof/' not in n}
            self.assertEqual(len(exact), 55)
            for name, row in exact.items():
                if '/fetch-straddle/' in name:
                    self.assertEqual(row['status'], 'PASS')
                else:
                    self.assertEqual(row['status'], 'NOT EXERCISED')
                    self.assertEqual(row['reason'], 'M3 NOT EXERCISED: missing raw host ESR/FAR evidence')
            self.assertIn('missing required fault path witness',
                results['m3t1/signal_frame/translated/s28/frame/block']['reason'])

            # Replay all real read/write/RMW/vector/helper/progress/retry/fetch
            # cells in all five profiles through both host signal observers.
            # The saved arm64 evidence is never relabelled as an amd64 capture.
            row = next(r for r in plan if r['image'] == 'xlate_exact_fault' and r['command'])
            _, runs, errors = xl._parse((out / f'capture-{row["id"]}.txt').read_text(), arch='arm64')
            self.assertFalse(errors)
            for run in runs.values():
                records = xl._m3_records(run)
                self.assertEqual(len(xl._m3_signals(run, xl._m3_cells(run.fixture), records)), 11)
                run.host_arch = 'amd64'
                with self.assertRaisesRegex(ValueError, 'unexpected recovery host signal'):
                    xl._m3_signals(run, xl._m3_cells(run.fixture), records)

    def test_identical_verdict_with_separate_native_namespace(self):
        native, live = split_runs()
        baseline = authored.evidence(native)
        out = authored.evidence(live)
        for check in ('xlate_min', 'calibration', 'selftest', 'census'):
            ok, detail = xl.verdict(out, check=check, fixtures=['xlate_min'], arch='arm64', oracle=baseline)
            self.assertTrue(ok, detail)
        live['xlate_min', 'xlate'].stdout = b'wrong'
        self.assertFalse(xl.verdict(authored.evidence(live), check='xlate_min', arch='arm64', oracle=baseline)[0])

    def test_m3t1_replay_uses_same_exact_state_verdict(self):
        runs = authored.M3Integrity().runs('xlate_sig_edit')
        native = {k: r for k, r in runs.items() if k[1].startswith('native')}
        live = {k: r for k, r in runs.items() if k not in native}
        for r in live.values():
            r.events = [(t, s, k, ((arm_base + f[0] - xl.XI_AMD64_BAND_LO, f[1])
                        if k == 'mmap' and f[1] == 0 else f)) for t, s, k, f in r.events]
        ok, detail = xl.m3_verdict(authored.evidence(live), 'xlate_sig_edit', arch='arm64', oracle=authored.evidence(native))
        self.assertTrue(ok, detail)

    def test_native_replay_does_not_accept_translated_archive(self):
        native, live = split_runs()
        ok, reason = xl.verdict(authored.evidence(live), check='calibration', fixtures=['xlate_min'],
                                arch='arm64', oracle=authored.evidence(live))
        self.assertFalse(ok)
        self.assertIn('only recorded native', reason)
        missing = dict(native)
        del missing['xlate_min', 'native2']
        self.assertFalse(xl.verdict(authored.evidence(live), check='calibration', fixtures=['xlate_min'],
                                  arch='arm64', oracle=authored.evidence(missing))[0])

    def test_extraction_retains_native_payloads_exactly(self):
        native, live = split_runs()
        # Use the original distinct PIDs within the recording session.
        live['xlate_min', 'xlate'].pid = 999999
        body = authored.evidence({**native, **live})
        selected = oracle_trace.native_capture(body)
        _, parsed, errors = xl._parse(selected)
        self.assertFalse(errors)
        self.assertEqual(set(parsed), set(native))
        for key in native:
            self.assertEqual(parsed[key].stdout, native[key].stdout)
            self.assertEqual(parsed[key].events, native[key].events)
        self.assertNotIn('XL-PID xlate_min xlate ', selected)

    def test_record_replay_identity_and_crc(self):
        native, _ = split_runs()
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            guest = out / 'extra/root/orbis'
            guest.mkdir(parents=True)
            (guest / 'orbis-xlate').write_bytes(b'\x7fELF' + b'\0'*14 + b'\x3e\0')
            (guest / 'xlate_min').write_bytes(b'authored fixture stand-in')
            frame = '\nF3-abcd-STEP-1-BEGIN\n' + transport.encode(authored.evidence(native).encode()) + '\nF3-abcd-STEP-1-END\n'
            (out / 'results.log').write_text(frame)
            data = oracle_trace.record(out, 'kvm', 'recorded-revision')
            path = out / 'oracle.json'
            path.write_text(json.dumps(data))
            oracle = oracle_trace.Oracle(path)
            self.assertEqual(oracle.get('xlate_min', guest)[1], None)
            (guest / 'xlate_min').write_bytes(b'stale artifact')
            self.assertIn('SHA256', oracle.get('xlate_min', guest)[1])
            data['captures']['xlate_min'] = data['captures']['xlate_min'][:-5]
            path.write_text(json.dumps(data))
            with self.assertRaises(transport.CaptureError):
                oracle_trace.Oracle(path)

    def test_m3t3_native_observer_archive_replays_existing_verdict(self):
        from test_m3t3_observer import Replay
        import m3t3_observer as observer
        r = Replay()
        r.h.update(image='xlate_fork_resources', tier='native')
        r.add('root')
        r.add('death', dict(status=1))
        cells = [c.name for c in observer.fixtures.CELLS if c.image == r.h['image'] and not c.arguments]
        r.s['stdout'] = ''.join(f'M3T3 1 fixture {c} {phase}\n' for c in cells for phase in ('begin', 'pass')).encode().hex()
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            guest = out / 'extra/root/orbis'
            guest.mkdir(parents=True)
            (guest / 'orbis-xlate').write_bytes(b'\x7fELF' + b'\0'*14 + b'\x3e\0')
            (guest / r.h['image']).write_bytes(b'authored resources stand-in')
            r.h['artifacts'] = {r.h['image']: oracle_trace.sha(guest / r.h['image'])}
            frame = '\nF3-abcd-STEP-1-BEGIN\n' + transport.encode(r.dump().encode()) + '\nF3-abcd-STEP-1-END\n'
            (out / 'results.log').write_text(frame)
            path = out / 'oracle.json'
            path.write_text(json.dumps(oracle_trace.record(out, 'tcg', 'recorded-revision')))
            oracle = oracle_trace.Oracle(path)
            body, expected, reason = oracle.get_leg('m3t3', r.h['image'], 'native', [], guest)
            self.assertIsNone(reason)
            self.assertTrue(observer.verdict(body, r.h['image'], expected)[0])
            rows = [dict(id=0, group='m3t3', image=r.h['image'], tier='native', arguments=[], replay=True, command=None)]
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(arm.evaluate(rows, b'A2-abcd-JOB-DONE\n', 'abcd', out, oracle), 5)
            checks = json.loads((out / 'checks.json').read_text())
            self.assertEqual(checks[0]['status'], 'PASS')
            self.assertIn('replayed amd64 native leg', checks[0]['reason'])

    def test_failed_native_observer_is_never_replayed_as_success(self):
        native, live = split_runs()
        oracle = authored.evidence(native).replace('XL-PID', 'xl-m3-observer-rc=1\nXL-PID', 1)
        self.assertFalse(xl.verdict(authored.evidence(live), check='calibration', fixtures=['xlate_min'],
                                  arch='arm64', oracle=oracle)[0])

    def test_arm64_census_and_guest_placement_use_actual_host_ranges(self):
        native, live = split_runs()
        out = authored.evidence(live).replace(str(arm_base), str(xl.XI_AMD64_BAND_LO))
        self.assertFalse(xl.verdict(out, check='census', fixtures=['xlate_min'], arch='arm64')[0])
        r = xl.Run('xlate_min', 'xlate', 1, host_arch='arm64')
        authored.call(r, 'orbis_mmap', result=xl.XI_AMD64_HOLE_LO)
        xl._placement(r)  # This guest address is not reserved for the arm64 host.
        r.host_arch = 'amd64'
        with self.assertRaises(ValueError):
            xl._placement(r)

    def test_frame_truncation_and_duplicates_rejected(self):
        for frame in ('F3-ab-STEP-0-BEGIN\ntext\n',
                      'F3-ab-STEP-0-BEGIN\nF3-ab-STEP-0-BEGIN\nF3-ab-STEP-0-END\n'):
            with self.subTest(frame=frame), self.assertRaises(ValueError):
                list(oracle_trace.frames(frame.encode()))

    def test_no_oracle_is_an_explicit_unavailable_result(self):
        self.assertIn('no stored amd64 oracle', oracle_trace.Oracle().get('xlate_min', Path('/unused'))[1])
        rows = arm.plan(['xlate_min'])
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            (out / 'extra/root/orbis').mkdir(parents=True)
            _, live = split_runs()
            bodies = ['orbis-xlate smoke: jit ok\nxl-smoke-rc=0\n', authored.evidence(live)]
            raw = ''.join('\nF3-abcd-STEP-%d-BEGIN\n%s\nF3-abcd-STEP-%d-END\n' %
                          (r['id'], transport.encode(body.encode()), r['id']) for r, body in zip(rows, bodies))
            raw += 'A2-abcd-JOB-DONE\n'
            with contextlib.redirect_stdout(io.StringIO()):
                code = arm.evaluate(rows, raw.encode(), 'abcd', out, oracle_trace.Oracle())
            self.assertEqual(code, 5)
            results = json.loads((out / 'checks.json').read_text())
            self.assertTrue(any(r['status'] == 'NOT EXERCISED' and 'no stored' in r['reason'] for r in results))
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(arm.evaluate(rows, raw.replace('A2-abcd-JOB-DONE', 'truncated').encode(), 'abcd', out,
                                             oracle_trace.Oracle()), 1)


class Construction(unittest.TestCase):
    def test_boot_drains_console_and_returns_only_dedicated_results(self):
        import sys
        # A host writer stands in for QEMU. More than a pipe of console output
        # verifies drainage while the separate backend writes its own file.
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            script = "import os; from pathlib import Path; os.write(1, b'console only\\n' * 100000); Path(os.environ['RESULTS']).write_bytes(b'results only\\n')"
            raw, console = arm.boot([sys.executable, '-c', script], arm.environment(os.environ, out), out, 10)
            self.assertEqual(raw, b'results only\n')
            self.assertEqual(console, (out / 'console.log').read_bytes())
            self.assertEqual(console, b'console only\n' * 100000)
            (out / 'results.log').unlink()
            with self.assertRaises(FileNotFoundError):
                arm.boot([sys.executable, '-c', "print('A2-abcd-JOB-DONE')"],
                         arm.environment(os.environ, out), out, 10)

    def test_arch_and_private_environment(self):
        out = Path('/private/tmp/own-a2')
        env = arm.environment(dict(ACCEL='tcg', RESULTS='/bad', RESULTS_CONTROL='/bad', RETAIL_FIRMWARE='/bad',
                                   PERSIST='1', MEM='4G'), out)
        self.assertEqual((env['ACCEL'], env['CPU'], env['SMP']), ('hvf', 'host', '8'))
        self.assertEqual(env['RESULTS'], '/private/tmp/own-a2/results.log')
        for key in ('RESULTS_CONTROL', 'RETAIL_FIRMWARE', 'PERSIST', 'MEM'):
            self.assertNotIn(key, env)
        self.assertEqual(env['CARGO_TARGET_DIR'], '/private/tmp/own-a2/cargo-target')
        for accel in ('tcg', 'kvm', 'hvf,tso=on'):
            with self.assertRaises(ValueError):
                arm.environment({'A1_ACCEL': accel}, out)
        commands = arm.commands(out / 'source', out)
        self.assertEqual(commands['kernel'][-3:], ['--arch', 'arm64', 'kernel'])
        self.assertEqual(commands['image'][-3:], ['--arch', 'arm64', str(out / 'image')])
        self.assertEqual(commands['boot'][-2:], ['--arch', 'arm64'])

    def test_only_sealed_envelopes_on_virtio_results_port(self):
        script = arm.guest_script(arm.plan(['xlate_min']), 'abcd')
        self.assertIn(transport.MAGIC, script)
        self.assertIn('A2-abcd-JOB-DONE', script)
        self.assertNotIn('/dev/cuau1', script)
        self.assertIn('[ ! -c /dev/ttyV0.1 ]', script)
        self.assertIn('stty -f /dev/ttyV0.1 raw -echo -ixon -ixoff clocal', script)
        self.assertIn('exec 3> /dev/ttyV0.1', script)
        self.assertLess(script.index('exec 3>'), script.index('stty -f /dev/ttyV0.1'))
        self.assertIn('kldstat -m virtio_pci/virtio_console', script)
        self.assertIn('; } >&3', script)
        self.assertIn('echo A2-abcd-JOB-DONE >&3', script)
        self.assertIn('exec > /dev/console 2>&1', script)
        self.assertNotIn('xl_run "$xl_fixture" native1', script)
        subprocess.run(['sh', '-n'], input=script, text=True, check=True)

    def test_private_output_freshness_and_location(self):
        with output_policy_test_roots(), tempfile.TemporaryDirectory() as tmp:
            out = arm.private_output(Path(tmp) / 'new')
            self.assertEqual(out.stat().st_mode & 0o777, 0o700)
            (out / 'stale').write_text('stale')
            with self.assertRaisesRegex(ValueError, 'fresh'):
                arm.private_output(out)
        with self.assertRaisesRegex(ValueError, 'outside'):
            arm.private_output(arm.ROOT / 'a2-output')

    def test_plan_only_never_builds_or_boots(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(arm.subprocess, 'run') as runner, \
                patch.object(arm, 'boot') as boot, contextlib.redirect_stdout(io.StringIO()), output_policy_test_roots():
            self.assertEqual(arm.main(['--out', str(Path(tmp) / 'job'), '--only', 'xlate_min', '--plan-only']), 0)
            runner.assert_not_called()
            boot.assert_not_called()

    def test_staging_binds_lifecycle_commands_in_private_tree_without_building(self):
        # Replace compilation/launch with file-producing fakes; exercise the
        # complete staging/binding/packing orchestration without any build.
        def image(cc, lld, name, sources, out, defines=()):
            exe = Path(out) / name
            exe.write_bytes(('authored-' + name).encode())
            return str(exe)
        calls = []
        def command(cmd, **kwargs):
            calls.append(cmd)
            option = '--out' if '--out' in cmd else '-o'
            Path(cmd[cmd.index(option) + 1]).write_bytes(b'host build stand-in')
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            (out / 'arm64-plan.json').write_text(json.dumps(arm.plan(['xlate_min', 'm3t2', 'm3t3'])))
            with patch.object(build, 'build_image', side_effect=image), patch.object(build, 'llvm_bin', return_value='/toolchain'), \
                    patch.object(arm.subprocess, 'run', side_effect=command):
                arm.stage(out)
            rows = json.loads((out / 'arm64-plan.json').read_text())
            active = [r for r in rows if r['command'] and r['group'] == 'm3t3']
            self.assertTrue(active)
            self.assertTrue(all(r['tier'] in ('interpreter', 'block') for r in active))
            self.assertTrue(all(r['expected']['artifacts'] for r in active))
            self.assertTrue(any('--arch' in c and 'arm64' in c for c in calls))
            reaper = next(c for c in calls if any(str(a).endswith('m3t3_reaper.c') for a in c))
            self.assertIn('aarch64-unknown-freebsd', reaper)
            self.assertIn('-include', reaper)
            self.assertFalse(any('mkimage.sh' in ' '.join(c) for c in calls))
            self.assertEqual((out / 'extra/root/orbis/m3t1-run.sh').read_bytes(),
                             (arm.ROOT / 'tests/orbis/m3t1/run.sh').read_bytes())
            script = (out / 'extra/etc/rc.local').read_text()
            subprocess.run(['sh', '-n'], input=script, text=True, check=True)

    def test_run_py_arch_dispatch_is_host_only_with_plan_only(self):
        import sys
        with tempfile.TemporaryDirectory() as tmp, output_policy_test_roots(), \
                contextlib.redirect_stdout(io.StringIO()) as stdout, \
                patch.object(sys, 'argv', ['run.py', '--arch', 'arm64', '--only', 'xlate_sig_edit',
                                          '--out', str(Path(tmp) / 'job'), '--plan-only']):
            self.assertEqual(arm.harness.main(), 0)
            self.assertIn('PLANNED m3t1/xlate_sig_edit', stdout.getvalue())
            data = json.loads((Path(tmp) / 'job/platform.json').read_text())
            self.assertEqual(data['accel'], 'hvf')

    def test_reaper_cross_compiles_without_a_sysroot_or_vm(self):
        try:
            clang = str(Path(build.llvm_bin()) / 'clang')
        except SystemExit:
            self.skipTest('pinned LLVM unavailable')
        with tempfile.TemporaryDirectory() as tmp:
            for unit in ('m3t3_reaper.c', 'native_arm64_crt.S'):
                shim = ['-include', str(arm.ROOT / 'tests/orbis/images/freebsd_arm64_test.h')] if unit.endswith('.c') else []
                subprocess.run([clang, '--target=aarch64-unknown-freebsd', '-ffreestanding', '-fno-builtin',
                                '-fno-stack-protector', '-O2', '-Wall', '-Wextra', '-Werror', *shim,
                                '-c', str(arm.ROOT / 'tests/orbis/images' / unit), '-o', str(Path(tmp) / (unit + '.o'))], check=True)
                elf = (Path(tmp) / (unit + '.o')).read_bytes()
                self.assertEqual(elf[:4], b'\x7fELF')
                self.assertEqual(elf[18:20], b'\xb7\x00')
                if unit.endswith('.c'):
                    undefined = subprocess.check_output([str(Path(clang).with_name('llvm-nm')), '-u',
                        str(Path(tmp) / (unit + '.o'))], text=True)
                    self.assertEqual(undefined.strip(), '', 'freestanding reaper must not require libc')


if __name__ == '__main__':
    unittest.main()
