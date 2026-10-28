"""Selection contracts use authored metadata; no private fixture content."""
import contextlib
import io
import json
from pathlib import Path
import tempfile
import unittest

import sequence_report as report


class SequenceSelection(unittest.TestCase):
    def test_sparse_captures_are_never_called_consecutive(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            rows = [dict(ctx=2, submit_id=s, dependency_capture=f'draw-textures-{n:02}.opgpdump')
                    for n, s in enumerate([730, 874, 979, 993, 998, 1005, 1039, 1067])]
            (root / 'dependency-captures.jsonl').write_text('\n'.join(map(json.dumps, rows)))
            with self.assertRaisesRegex(SystemExit, '1200:12'):
                report.select(root, root / 'list.txt')
            self.assertFalse((root / 'list.txt').exists())

    def test_window_preserves_empty_submit_and_prefers_complete_window_files(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            rows = [dict(ctx=2, submit_id=1200+n, window=True, draws=d,
                         dependency_capture=f'window-{n:03}-submit-{1200+n}.opgpdump')
                    for n, d in enumerate([24, 0, 24, 72])]
            rows.append(dict(ctx=2, submit_id=1202, dependency_capture='draw-textures-00.opgpdump'))
            (root / 'dependency-captures.jsonl').write_text('\n'.join(map(json.dumps, rows)))
            status = root / 'capture-window.jsonl'
            status.write_text(json.dumps(dict(status='aborted_byte_budget')))
            with self.assertRaisesRegex(SystemExit, 'incomplete/aborted'):
                report.select(root, root / 'list.txt')
            status.write_text(json.dumps(dict(status='complete')))
            with contextlib.redirect_stdout(io.StringIO()):
                report.select(root, root / 'list.txt')
            selected = (root / 'list.txt').read_text().splitlines()
            self.assertEqual(len(selected), 4)
            self.assertTrue(all('/window-' in p for p in selected))
            log = root / 'audit.log'
            log.write_text(''.join(f'sequence_inventory submit={1200+n} draws={d} state_mismatches=0\n'
                                   for n, d in enumerate([24, 0, 24, 72])))
            with contextlib.redirect_stdout(io.StringIO()):
                report.verify_window(log)
            log.write_text('sequence_inventory submit=1 draws=24 state_mismatches=0\n'
                           'sequence_inventory submit=2 draws=12 state_mismatches=0\n'
                           'sequence_inventory submit=3 draws=72 state_mismatches=0\n')
            with self.assertRaisesRegex(SystemExit, 'No measured 24-draw'):
                report.verify_window(log)


if __name__ == '__main__':
    unittest.main()
