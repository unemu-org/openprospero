"""Synthetic host regressions for recording an existing amd64 gate."""
from copy import deepcopy
from dataclasses import replace
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import capture_transport as transport
import m3t2_observer as m2
import m3t3_observer as m3
import oracle_trace as oracle
import test_m3t2_observer as authored_m2
import test_m3t3_observer as authored_m3
import test_xlate_trace as authored


def frame(body, step=0, *, packed=False):
    if packed:
        body = transport.encode(body.encode())
    return f'F3-abcd-STEP-{step}-BEGIN\n{body}\nF3-abcd-STEP-{step}-END\n'


def gate_capture(runs):
    # Production cleanup runs after the tracer has printed its trace.
    body = authored.evidence(runs).replace('xl-cleanup-rc=0\n', '')
    return body + 'xl-cleanup-rc=0\n'


class GateArchive(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.out = Path(self.tmp.name)
        self.guest = self.out / 'extra/root/orbis'
        self.guest.mkdir(parents=True)
        self.stage('orbis-xlate', b'\x7fELF' + b'\0' * 14 + b'\x3e\0')

    def stage(self, name, content=b'authored executable stand-in'):
        (self.guest / name).write_bytes(content)
        return oracle.sha(self.guest / name)

    def record(self, *bodies):
        (self.out / 'results.log').write_text(''.join(
            frame(body, i, packed=i % 2 == 1) for i, body in enumerate(bodies)))
        return oracle.record(self.out, 'tcg', 'historical-authored-revision')

    def raw(self):
        return {k: v for k, v in authored.authored().items()
                if k[0] in ('xlate_min', 'xlate_regs')}

    def test_gate_tail_cleanup_and_shared_raw_capture_are_lossless(self):
        runs = self.raw()
        for name in ('xlate_min', 'xlate_regs'):
            self.stage(name)
        body = gate_capture(runs)
        # Irrelevant frames need no payload, profile, runs/ or check summaries.
        data = self.record('unrelated gate step\n', body)
        self.assertEqual(data['revision'], 'historical-authored-revision')
        self.assertEqual(data['accel'], 'tcg')
        self.assertEqual(set(data['captures']), {'xlate_min', 'xlate_regs'})
        self.assertEqual(data['captures']['xlate_min'], data['captures']['xlate_regs'])
        replay = oracle.Oracle(data=data)
        selected, reason = replay.get('xlate_min', self.guest)
        self.assertIsNone(reason)
        _, parsed, errors = oracle.xl._parse(selected)
        self.assertFalse(errors)
        for key, original in runs.items():
            if key[1] not in oracle.NATIVE:
                self.assertNotIn(key, parsed)
                continue
            self.assertEqual(parsed[key], original)
            # Check original text too: no PID/TID, payload or row rewriting.
            pid = str(original.pid)
            for line in body.splitlines():
                if line.split() and line.split()[0] == pid:
                    self.assertIn(line + '\n', selected)
        self.stage('xlate_regs', b'changed fixture')
        self.assertIn('SHA256 differs', replay.get('xlate_regs', self.guest)[1])
        self.assertIsNone(replay.get('xlate_min', self.guest)[1])

    def test_lazy_labels_bind_the_shared_authored_executable(self):
        digest = self.stage('xlate_lk_lazy')
        bodies = []
        labels = [f'xlate_lk_lazy_{mode}' for mode in ('observe', 'forged', 'real')]
        for label in labels:
            runs = authored.SonyTrace().runs(label)
            bodies.append(gate_capture(runs) + 'xl-layout 0 1\n')
        data = self.record(*bodies)
        self.assertEqual(data['artifacts'], dict.fromkeys(labels, digest))
        replay = oracle.Oracle(data=data)
        for label in labels:
            body, reason = replay.get(label, self.guest)
            self.assertIsNone(reason)
            self.assertIn('xl-layout 0 1\n', body)
        self.stage('xlate_lk_lazy', b'changed shared executable')
        for label in labels:
            self.assertIn('SHA256 differs', replay.get(label, self.guest)[1])

    def test_cleanup_loss_duplicates_failure_and_native_pair_loss_are_rejected(self):
        self.stage('xlate_min')
        self.stage('xlate_regs')
        body = gate_capture(self.raw())
        for bad in (body.replace('xl-cleanup-rc=0\n', ''),
                    body + 'xl-cleanup-rc=0\n',
                    body.replace('xl-cleanup-rc=0', 'xl-cleanup-rc=1'),
                    body + 'dtrace: 1 drops on CPU 0\n'):
            with self.subTest(bad=bad[-70:]), self.assertRaises(ValueError):
                self.record(bad)
        runs = self.raw()
        del runs['xlate_min', 'native1']
        with self.assertRaisesRegex(ValueError, 'incomplete native calibration pair'):
            self.record(gate_capture(runs))

    def test_missing_artifact_and_wrong_runtime_architecture_are_rejected(self):
        with self.assertRaises(FileNotFoundError):
            self.record(gate_capture(self.raw()))
        self.stage('orbis-xlate', b'\x7fELF' + b'\0' * 14 + b'\xb7\0')
        with self.assertRaisesRegex(ValueError, 'amd64 translator'):
            self.record(gate_capture(self.raw()))

    def test_translated_failure_does_not_discard_intact_native_legs(self):
        runs = self.raw()
        for name in ('xlate_min', 'xlate_regs'):
            self.stage(name)
            runs[name, 'xlate'].status = 70
        data = self.record(gate_capture(runs))
        self.assertIsNone(oracle.Oracle(data=data).get('xlate_min', self.guest)[1])

    def m3(self, arguments=()):
        r = authored_m3.Replay()
        r.h.update(image='xlate_fork_resources', tier='native', arguments=list(arguments))
        r.add('root')
        r.add('death', dict(status=1))
        cells = [c.name for c in m3.fixtures.CELLS
                 if c.image == r.h['image'] and c.arguments == arguments]
        r.s['stdout'] = ''.join(f'M3T3 1 fixture {c} {phase}\n'
                               for c in cells for phase in ('begin', 'pass')).encode().hex()
        r.h['artifacts'] = {r.h['image']: self.stage(r.h['image'])}
        r.h['runtime'] = oracle.sha(self.guest / 'orbis-xlate')
        return r

    def binding(self, r):
        fixture = dict(xi_version=5, observer_sha256=r.h['observer'],
                       destinations={n: dict(sha256=h) for n, h in r.h['artifacts'].items()})
        (self.guest / 'm3t3-fixtures.json').write_text(json.dumps(fixture))
        (self.out / 'payloads.json').write_text(json.dumps(dict(m3t3_fixtures=fixture)))
        r.h['fixtures'] = oracle.sha(self.guest / 'm3t3-fixtures.json')
        binding = {k: r.h[k] for k in ('source', 'pin', 'fixtures', 'observer', 'artifacts', 'public_plan')}
        binding['binaries'] = m3.binary_hashes(self.out)
        binding['plumbing'] = {n: self.stage(n, n.encode()) for n in
                               ('m3t3-observer.d', 'm3t3-run.sh', 'm3t3_reaper')}
        path = self.out / 'm3t3-evidence.json'
        path.write_text(json.dumps(binding))
        return path, binding

    def test_native_argument_legs_stay_distinct_and_duplicates_fail(self):
        normal, busy = self.m3(), self.m3(('busy',))
        replay = oracle.Oracle(data=self.record(normal.dump(), busy.dump()))
        for r in (normal, busy):
            body, _, reason = replay.get_leg('m3t3', r.h['image'], 'native', r.h['arguments'], self.guest)
            self.assertIsNone(reason)
            self.assertEqual(body, r.dump())
        with self.assertRaisesRegex(ValueError, 'duplicate native capture'):
            self.record(normal.dump(), normal.dump())

    def test_historical_manifest_and_m3t3_native_leg_keep_old_identities(self):
        r = self.m3()
        self.binding(r)
        with patch.object(m3, 'bundle_hash', side_effect=AssertionError('current sources consulted')), \
                patch.object(m3, 'source_hash', side_effect=AssertionError('current sources consulted')):
            data = self.record(r.dump())
        replay = oracle.Oracle(data=data)
        body, expected, reason = replay.get_leg('m3t3', r.h['image'], 'native', [], self.guest)
        self.assertIsNone(reason)
        self.assertEqual(body, r.dump())
        self.assertEqual(expected['pin'], r.h['pin'])
        self.assertTrue(m3.verdict(body, r.h['image'], expected)[0])
        self.stage(r.h['image'], b'changed fixture')
        self.assertIn('SHA256 differs', replay.get_leg('m3t3', r.h['image'], 'native', [], self.guest)[2])

    def test_historical_manifest_corruption_and_capture_rebinding_are_rejected(self):
        for field in ('source', 'pin', 'fixtures', 'observer', 'artifacts', 'binaries', 'plumbing'):
            r = self.m3()
            path, binding = self.binding(r)
            bad = deepcopy(binding)
            if isinstance(bad[field], dict):
                first = next(iter(bad[field]))
                bad[field][first] = 'f' * 64
            else:
                bad[field] = 'f' * 64
            path.write_text(json.dumps(bad))
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.record(r.dump())
        r = self.m3()
        self.binding(r)
        (self.guest / 'm3t3-run.sh').unlink()
        with self.assertRaises(FileNotFoundError):
            self.record(r.dump())

    def test_m3t2_native_leg_is_lossless_and_artifact_bound(self):
        s = authored_m2.Stream(True)
        s.image, s.tier = 'xlate_suspend_rep', 'native'
        s.symbols = dict(sf_copy=0x140000000, sf_rep_copy=0x140000003, sf_rep_done=0x140000005)
        s.find('admit')['data']['cell'] = m2.fixtures.CELL_IDS['rep-progress']
        s.find('ready')['data']['source'] = 3
        s.add(10, 'exec')
        digest = self.stage(s.image)
        lines = s.text().splitlines(keepends=True)
        header = lines[0].split()
        header[10] = digest
        body = ' '.join(header) + '\n' + ''.join(lines[1:])
        # One synthetic causal request; lower only the synthetic stress floor.
        cells = tuple(replace(c, iterations=0) for c in m2.fixtures.CELLS)
        with patch.object(m2.fixtures, 'CELLS', cells):
            data = self.record(body)
            replay = oracle.Oracle(data=data)
            selected, _, reason = replay.get_leg('m3t2', s.image, 'native', [], self.guest)
            self.assertIsNone(reason)
            self.assertEqual(selected, body)
            self.assertEqual(m2.verdict(selected, s.image).status, 'PASS')
            self.stage(s.image, b'changed fixture')
            self.assertIn('SHA256 differs', replay.get_leg('m3t2', s.image, 'native', [], self.guest)[2])
            with self.assertRaisesRegex(ValueError, 'artifact differs'):
                self.record(body)


class Frames(unittest.TestCase):
    def test_mixed_frames_and_invalid_structure(self):
        raw = frame('typed output\n') + frame('sealed output\n', 1, packed=True)
        self.assertEqual(list(oracle.frames(raw.encode())), ['typed output\n', 'sealed output\n'])
        for bad in (frame('ok') + frame('duplicate'),
                    'F3-abcd-STEP-0-END\n',
                    'F3-abcd-STEP-0-BEGIN\nunfinished\n',
                    'F3-abcd-STEP-0-BEGIN\nF3-abcd-STEP-1-BEGIN\n',
                    frame('ok').replace('STEP-0-END', 'STEP-1-END'),
                    frame('ok') + 'F3-abcd-STEP-0-END\n',
                    frame('sealed\n', packed=True).replace(transport.END, 'truncated')):
            with self.subTest(bad=bad[:50]), self.assertRaises((ValueError, transport.CaptureError)):
                list(oracle.frames(bad.encode()))


if __name__ == '__main__':
    unittest.main()
