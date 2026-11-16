"""Host diagnostics and narrow containment comparison; no guest execution."""
from copy import deepcopy
from dataclasses import replace
from pathlib import Path
import os
import struct
import unittest

import a2_guest_diff as diff
import xlate_trace as xl
from test_xlate_trace import authored, evidence
import test_xlate_trace as trace_fixtures


class GuestDiff(unittest.TestCase):
    def test_aux_pairs_are_compared_by_type_not_position(self):
        def output(entries):
            return (struct.pack('<Q', 1) + b'./authored\0' +
                    b''.join(struct.pack('<QQ', *row) for row in [*entries, (0, 0)]) + b'check')
        native = xl.Run('xlate_auxv', 'native1', 10, output([(20, 100), (21, 24), (22, 300), (30, 16)]))
        arm = replace(native, mode='xlate', stdout=output([(20, 92), (21, 32), (30, 13)]))
        rows = diff.mapping_differences(diff.auxv(native), diff.auxv(arm))
        self.assertEqual({r['field'] for r in rows},
                         {'AT_PAGESIZES', 'AT_PAGESIZESLEN', 'AT_TIMEKEEP', 'AT_ENVC', 'order'})
        self.assertEqual(next(r for r in rows if r['field'] == 'AT_ENVC')['delta'], -3)
        self.assertIsNone(next(r for r in rows if r['field'] == 'AT_TIMEKEEP')['translated'])

    def test_sigaction_queries_decode_mask_and_flags_independently(self):
        raw = bytearray(4216)
        struct.pack_into('<QI4I', raw, 13*32, 1, 2, 3, 4, 5, 6)
        fields = diff.stdout_fields(xl.Run('xlate_sig', 'native1', 10, bytes(raw)))
        self.assertEqual(fields['action[14].handler'], 1)
        self.assertEqual(fields['action[14].flags'], 2)
        self.assertEqual(fields['action[14].mask[3]'], 6)

    def test_containment_host_ec_is_the_only_exempted_signal_word(self):
        runs = authored()
        for name in xl.ARM64_CONTAINMENT_FAULTS:
            n, t = runs[name, 'native1'], deepcopy(runs[name, 'xlate'])
            t.host_arch = 'arm64'
            i = next(i for i, row in enumerate(t.events) if row[2] == 'signal')
            tid, stamp, kind, fields = t.events[i]
            t.events[i] = tid, stamp, kind, (*fields[:2], 0x24, fields[3])
            xl._equal(n, t)
            # The diagnostic still exposes the raw host EC; it never rewrites evidence.
            self.assertIn('trapno', {r['field'] for r in diff.streams(n, t)})
            for slot in range(4):
                changed = deepcopy(t)
                f = list(changed.events[i][3]); f[slot] += 1
                changed.events[i] = tid, stamp, kind, tuple(f)
                with self.subTest(image=name, field=slot), self.assertRaises(ValueError):
                    xl._equal(n, changed)
            for wrong in (replace(t, host_arch='amd64'), replace(t, mode='block')):
                with self.assertRaises(ValueError):
                    xl._equal(n, wrong)
            guest = deepcopy(t)
            guest.events.append((tid, stamp+1, 'xi trap', (5, 1, 0x400000, 11)))
            with self.assertRaisesRegex(ValueError, 'unexpectedly raised a guest trap'):
                xl._equal(n, guest)

    def test_m3_guest_projection_retains_host_identity(self):
        original = xl.Run('xlate_sig_edit', 'block', 1, host_arch='arm64')
        projected = xl._m3_guest_run(original, 0)
        self.assertEqual(projected.host_arch, 'arm64')
        self.assertEqual(original.events, [])

    def test_saved_rf_is_part_of_arm64_parity_even_outside_condition_flags(self):
        image = 'xlate_sig_edit'
        _, runs, errors = xl._parse(evidence(trace_fixtures.M3Integrity().runs(image)))
        self.assertFalse(errors)
        original = runs[image, 'native1']
        changed = deepcopy(original)
        offset = 7 + xl.M3_STATE_FIELDS.index('rflags')
        changed.events = [(tid, stamp, kind,
                           (*fields[:offset], hex(xl._number(fields[offset]) ^ 0x10000), *fields[offset+1:])
                           if kind == 'm3' and fields[3] == 'state' else fields)
                          for tid, stamp, kind, fields in changed.events]
        cell = xl._m3_cells(image)[0]
        self.assertEqual(xl._m3_cell(original, cell), xl._m3_cell(changed, cell))
        self.assertNotEqual(xl._m3_cell(original, cell, exact_flags=True),
                            xl._m3_cell(changed, cell, exact_flags=True))

    @unittest.skipUnless(os.environ.get('A2_PRIVATE_RUN') and os.environ.get('A2_PRIVATE_ORACLE'),
                         'optional private A2 replay')
    def test_private_replay_covers_all_18_failures_without_changing_evidence(self):
        run = Path(os.environ['A2_PRIVATE_RUN'])
        rows = diff.diagnose(run, os.environ['A2_PRIVATE_ORACLE'])
        by_image = {r['image'] for r in rows}
        expected = {'xlate_regs', 'xlate_sig', 'xlate_auxv', 'xlate_fault_rd', 'xlate_fault_wr',
                    'xlate_fault_ro', 'xlate_fault_none', 'xlate_fault_high', 'xlate_code_signal',
                    'xlate_exact_fault', 'xlate_sig_async', 'xlate_sig_edit', 'xlate_sig_nested',
                    'xlate_sig_shadow', 'xlate_sig_shadow_reset', 'xlate_sig_wait', 'signal_frame',
                    'xlate_suspend_rep'}
        self.assertTrue(expected <= by_image)
        rep = next(r for r in rows if r['image'] == 'xlate_suspend_rep' and r['mode'] == 'block')
        frozen = [r for r in rep['requests'].values() if r.get('ready')]
        self.assertEqual(sorted(r['copies'] for r in frozen), [1] + [3]*30)
        miss = next(r for r in frozen if r['copies'] == 1)
        self.assertEqual(miss['rcx'], 0)


if __name__ == '__main__':
    unittest.main()
