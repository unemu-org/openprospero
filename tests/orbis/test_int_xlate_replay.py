"""Opt-in host replay of the authored int-xlate-01 captures; no VM or builds.

Raw captures and staged ELF files stay private. Artifact symbols supply entry
metadata only, never replacement runtime, host-abort or guest-state records.
"""
from collections import Counter
from copy import deepcopy
import contextlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

import arm64_groups as arm
import build
import oracle_trace
import xlate_trace as xl


@unittest.skipUnless(os.environ.get('INT_XLATE_01_REPLAY'),
                     'set INT_XLATE_01_REPLAY to private int-xlate-01 directory')
class IntegrationReplay(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.source = Path(os.environ['INT_XLATE_01_REPLAY'])
        cls.plan = json.loads((cls.source / 'arm64-plan.json').read_text())

    def capture(self, image):
        row = next(r for r in self.plan if r['image'] == image and r['command'])
        return (self.source / f'capture-{row["id"]}.txt').read_bytes()

    def runs(self, image):
        _, runs, errors = xl._parse(self.capture(image).decode(), arch='arm64')
        self.assertFalse(errors)
        return runs

    def test_each_exact_cell_in_all_five_profiles_and_both_x87_tokens(self):
        image = 'xlate_exact_fault'
        cells = xl._m3_cells(image)
        runs = self.runs(image)
        self.assertEqual(len(runs), 5)
        for run in runs.values():
            records = xl._m3_records(run)
            with self.subTest(mode=run.mode):
                self.assertEqual(len(xl._m3_signals(run, cells, records)), 11)
                aborts = [r for stream in records.values() for r in stream if r[3] == 'host-abort']
                self.assertEqual(Counter(r[2] for r in aborts),
                    {c.name: 2 if c.name == 'x87-helper' else 1
                     for c in cells if c.name != 'fetch-straddle'})
                for row in aborts:
                    self.assertEqual(xl._number(row[-2]),
                                     0x92000047 if row[2] == 'store' else 0x92000007)
        results = []
        ok, detail = xl.m3_verdict(self.capture(image).decode(), image,
            arch='arm64', translated_only=True, cell_results=results)
        self.assertTrue(ok, detail)
        self.assertEqual(sum(r['cell'] not in ('fixture-selfcheck', 'runtime-proof')
                             for r in results), 55)
        self.assertTrue(all(r['status'] == 'PASS' for r in results))

    def test_real_abort_mutations_still_reject_far_access_status_and_exception(self):
        original = self.runs('xlate_exact_fault')
        for key, run in original.items():
            for i, (_, _, kind, fields) in enumerate(run.events):
                if kind != 'm3' or fields[3] != 'host-abort':
                    continue
                esr, far = map(xl._number, fields[-2:])
                mutations = [(5, 0x96000007), (5, 0x82000007),
                    (5, esr | (1 << 10)), (5, esr | (1 << 7)),
                    (5, (esr & ~63) | 15), (5, esr ^ (1 << 25)),
                    (6, far + 1), (6, far + 4096), (6, far | (0xab << 56))]
                if fields[2] != 'split-store':
                    mutations.append((5, esr ^ (1 << 6)))
                for field, value in mutations:
                    bad = deepcopy(run)
                    tid, stamp, kind, f = bad.events[i]
                    bad.events[i] = tid, stamp, kind, (*f[:field], str(value), *f[field+1:])
                    with self.subTest(mode=key[1], cell=fields[2], field=field, value=value):
                        with self.assertRaisesRegex(ValueError, 'host abort ESR/FAR'):
                            xl._m3_signals(bad, xl._m3_cells(bad.fixture), xl._m3_records(bad))

    def test_async_region_preheader_uses_staged_elf_symbol_and_keeps_deferral_gap(self):
        image = 'xlate_sig_async'
        body = self.capture(image).decode()
        boundaries = xl._m3_async_boundaries(body, image)
        runs = self.runs(image)
        run = runs[image, 'region']
        cell = xl._m3_cells(image)[0]
        reasons = []
        xl._m3_cell(run, cell, 'region', boundaries=boundaries, proof_errors=reasons)
        self.assertIn('M3 interruption outside authored execution unit', reasons)

        # Read the saved authored artifact, independently of delivered RIP and
        # reported entry. If the staged executable was pruned, its saved object
        # still supplies relative symbols; all six captured loop symbols must
        # agree on one link bias before adding function-entry metadata.
        nm = str(Path(build.llvm_bin()) / 'llvm-nm')
        artifact = self.source / 'extra/root/orbis' / image
        if not artifact.is_file():
            artifact = self.source / 'fixture-obj' / f'{image}.{image}.c.o'
        symbols = {name: int(pc, 16) for pc, name in re.findall(
            r'^([0-9a-fA-F]+) \w (m3_async_spin|m3_spin_[a-f])$',
            subprocess.check_output([nm, '-n', str(artifact)], text=True), re.M)}
        self.assertEqual(len(symbols), 7)
        captured = {name: xl._number(pc) for name, pc in re.findall(
            r'^XL-M3-SYMBOL \S+ (m3_spin_[a-f]) (\S+)$', body, re.M)}
        biases = {captured[name] - symbols[name] for name in captured}
        self.assertEqual(len(biases), 1)
        bias = biases.pop()
        symbols = {name: pc + bias for name, pc in symbols.items()}
        self.assertEqual({symbols[f'm3_spin_{c}'] for c in 'abcdef'}, boundaries)
        enriched = body + f'\nXL-M3-SYMBOL {image} m3_async_spin {symbols["m3_async_spin"]}\n'
        entries = xl._m3_async_entries(enriched, image, xl._m3_async_boundaries(enriched, image))
        reasons = []
        xl._m3_cell(run, cell, 'region', boundaries=boundaries, entries=entries, proof_errors=reasons)
        self.assertEqual(reasons, ['M3 NOT EXERCISED: missing compilation critical-section deferral proof'])
        results = []
        xl.m3_verdict(enriched, image, arch='arm64', translated_only=True, cell_results=results)
        self.assertEqual([r['status'] for r in results if r['cell'] == 'spin'],
                         ['NOT EXERCISED'] * 3)
        self.assertIn('m3_async_spin', xl.m3_command(image, native=False))

    def test_full_original_sealed_replay_keeps_failed_rfork_and_missing_entry_red(self):
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()):
            out = Path(tmp)
            code = arm.evaluate(self.plan, (self.source / 'console.log').read_bytes(),
                (self.source / 'arm64-nonce').read_text().strip(), out, oracle_trace.Oracle(), legacy_console=True)
            checks = json.loads((out / 'checks.json').read_text())
            self.assertEqual(code, 1)
            self.assertEqual(Counter(r['status'] for r in checks),
                             {'PASS': 250, 'FAIL': 2, 'NOT EXERCISED': 144})
            failed = {r['name']: r['reason'] for r in checks if r['status'] == 'FAIL'}
            self.assertIn('exit=2, tracer=0', failed['m3t4/xlate_rfork_mem'])
            self.assertIn('outside authored execution unit',
                          failed['m3t1/xlate_sig_async/translated/async/spin/region'])
            row = next(r for r in self.plan if r['image'] == 'xlate_rfork_mem')
            self.assertEqual((out / f'capture-{row["id"]}.txt').read_bytes(),
                             self.capture('xlate_rfork_mem'))
            self.assertFalse((out / f'error-{row["id"]}.txt').exists())
