"""Selection contracts use authored metadata; no private fixture content."""
import contextlib
import io
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest import mock

import sequence_report as report


class SequenceSelection(unittest.TestCase):
    def setUp(self):
        patch = mock.patch.dict(os.environ)
        patch.start()
        self.addCleanup(patch.stop)
        os.environ.pop('OPGPU_SEQUENCE_EXPECT_DRAWS', None)
        os.environ.pop('OPGPU_SEQUENCE_CTX', None)

    def test_context_selects_its_window_and_last_scoped_status(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            rows = [dict(ctx=ctx, submit_id=100+n, window=True, draws=24,
                         dependency_capture=f'window-c{ctx}-{n}.opgpdump')
                    for ctx in [2, 3] for n in range(3)]
            (root / 'dependency-captures.jsonl').write_text('\n'.join(map(json.dumps, rows)))
            statuses = [dict(window_ctx=3, status='armed'),
                        dict(window_ctx=2, status='complete'),
                        dict(window_ctx=3, status='complete'),
                        dict(window_ctx=2, status='aborted_byte_budget')]
            status = root / 'capture-window.jsonl'
            status.write_text('\n'.join(map(json.dumps, statuses)))
            output = root / 'list.txt'
            with mock.patch.dict(os.environ, OPGPU_SEQUENCE_CTX='3'), contextlib.redirect_stdout(io.StringIO()):
                report.select(root, output)
            self.assertEqual(output.read_text().splitlines(),
                             [str(root / f'window-c3-{n}.opgpdump') for n in range(3)])
            with mock.patch.dict(os.environ, OPGPU_SEQUENCE_CTX='2'):
                with self.assertRaisesRegex(SystemExit, 'incomplete/aborted'):
                    report.select(root, output)
            # No filter retains the existing last-status-line contract.
            with self.assertRaisesRegex(SystemExit, 'incomplete/aborted'):
                report.select(root, output)
            with mock.patch.dict(os.environ, OPGPU_SEQUENCE_CTX='4'):
                with self.assertRaisesRegex(SystemExit, 'incomplete/aborted'):
                    report.select(root, output)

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


    def test_expected_draws_controls_selection_and_verification(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            rows = [dict(ctx=3, submit_id=start+n, draws=d,
                         dependency_capture=f'submit-{start+n}.opgpdump')
                    for start, count in [(100, 22), (200, 24)]
                    for n, d in enumerate([0, count, count])]
            (root / 'dependency-captures.jsonl').write_text('\n'.join(map(json.dumps, rows)))
            log = root / 'audit.log'
            log.write_text(''.join(f'sequence_inventory submit={100+n} draws={d} state_mismatches=0\n'
                                   for n, d in enumerate([0, 22, 22])))
            with contextlib.redirect_stdout(io.StringIO()):
                with mock.patch.dict(os.environ, OPGPU_SEQUENCE_EXPECT_DRAWS='22'):
                    report.select(root, root / 'list.txt')
                    selected = (root / 'list.txt').read_text().splitlines()
                    self.assertTrue(selected[0].endswith('submit-100.opgpdump'))
                    report.verify_window(log)
                report.select(root, root / 'list.txt')
                selected = (root / 'list.txt').read_text().splitlines()
                self.assertTrue(selected[0].endswith('submit-200.opgpdump'))
            with self.assertRaisesRegex(SystemExit, 'No measured 24-draw'):
                report.verify_window(log)

    def test_frame_index_medians_and_distribution_from_log(self):
        lines = []
        flips = []

        def submit(window, index, us, token, warmup=False):
            row = dict(window=window, index=index, submit=100+index, warmup=str(warmup).lower(),
                       draws=22, flip_token=token, submit_us=us, uploaded_bytes=0, target_loads=0)
            row.update({k: 0 for k in ['staging_us', 'wait_us', 'tiling_us', 'refresh_us',
                                      'writeback_us', 'other_us']})
            lines.append('sequence_submit ' + ' '.join(f'{k}={v}' for k, v in row.items()))

        submit(0, 0, 900000, 1, warmup=True)
        for window, times in [(1, [1000, 2000, 4000, 5000, 1000]),
                              (2, [3000, 4000, 8000, 11000, 1000])]:
            submit(window, 0, 900000, 1, warmup=True)
            for index, (us, token) in enumerate(zip(times, [0, 1, 2, 0, 3]), 1):
                submit(window, index, us, token)
            for index in [2, 3, 5]:
                flip = dict(window=str(window), submit=str(100+index), flip_us='0')
                flips.append(flip)
                lines.append('sequence_flip ' + ' '.join(f'{k}={v}' for k, v in flip.items()))
            # Incomplete tails must not count or cross a window boundary.
            submit(window, 6, 123456, 0)
        with tempfile.TemporaryDirectory() as directory:
            prefix = str(Path(directory) / 'frames')
            path = Path(prefix + '-normal.log')
            path.write_text('\n'.join(lines))
            submits, _, _ = report.parse(path)
            self.assertEqual(report.frame_medians(submits, flips), {0: 5000, 1: 6000, 2: 9000})
            output = io.StringIO()
            with contextlib.redirect_stdout(output), mock.patch.dict(os.environ, OPGPU_SEQUENCE_EXPECT_DRAWS='22'):
                report.report(prefix)
            text = output.getvalue()
            for index, ms in enumerate([5, 6, 9]):
                self.assertIn(f'frame index={index} median_ms={ms:.3f}', text)
            self.assertIn('frames n=3 median_ms=6.000 iqr_ms=2.000', text)
            self.assertIn('Ordered replay 22-draw means', text)
            self.assertIn('No live phase reference for 22-draw submits', text)
            self.assertNotIn('Phase agreement within 25%', text)

    def test_single_frame_and_legacy_logs(self):
        row = dict(window='1', submit='100', warmup='false', flip_token='1', submit_us='2000')
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            report.report_frames([row], [dict(window='1', submit='100', flip_us='0')])
        self.assertIn('frames n=1 median_ms=2.000 iqr_ms=0.000', output.getvalue())
        self.assertEqual(report.frame_medians([dict(window='1', warmup='false', submit_us='2000')]), {})

    def test_frame_sum_joins_flip_by_window_and_submit(self):
        submits = [dict(window=str(window), submit=str(100+index), warmup='false',
                        flip_token=str(index), submit_us='2000')
                   for window in [1, 2] for index in [0, 1]]
        flips = [dict(window='1', index='2', submit='101', flip_us='300'),
                 dict(window='2', index='2', submit='101', flip_us='700'),
                 dict(window='0', index='2', submit='101', flip_us='99999'),
                 dict(window='1', index='2', submit='102', flip_us='99999')]
        self.assertEqual(report.frame_sum(submits[:2], flips), 4300)
        self.assertEqual(report.frame_medians(submits, flips), {0: 4500})
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            report.report_frames(submits, flips)
        text = output.getvalue()
        self.assertIn('submit_us=4000 flip_us=300 total_us=4300', text)
        self.assertIn('submit_us=4000 flip_us=700 total_us=4700', text)
        self.assertNotIn('missing flip row', text)

    def test_missing_flip_is_submit_only_and_excluded_from_frame_statistics(self):
        rows = [dict(window='1', submit='101', warmup='false', flip_token='1', submit_us='2000')]
        self.assertEqual(report.frame_sum(rows), 2000)
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            report.report_frames(rows)
        self.assertIn('missing flip row window=1 submit=101; excluded from frame statistics', output.getvalue())
        self.assertIn('submit_sample window=1 index=0 submit=101 submit_us=2000', output.getvalue())
        self.assertEqual(report.frame_medians(rows), {})
        self.assertNotIn('frame_sample', output.getvalue())
        self.assertNotIn('frames n=', output.getvalue())
        self.assertNotIn('frame index=', output.getvalue())

    def test_incomplete_tail_cannot_skew_matching_frame_median_or_iqr(self):
        rows = [dict(window=str(window), submit=str(index), warmup='false',
                     flip_token='1', submit_us=str(us))
                for window, times in [(1, [1000, 2000, 3000]), (2, [1000, 2000, 999999])]
                for index, us in enumerate(times)]
        flips = [dict(window=str(window), submit=str(index), flip_us='100')
                 for window, count in [(1, 3), (2, 2)] for index in range(count)]
        self.assertEqual(report.frame_medians(rows, flips), {0: 1100, 1: 2100, 2: 3100})
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            report.report_frames(rows, flips)
        self.assertIn('frames n=3 median_ms=2.100 iqr_ms=1.000', output.getvalue())
        self.assertIn('submit_sample window=2 index=2 submit=2 submit_us=999999', output.getvalue())

    def test_report_joins_flip_rows_from_log(self):
        with tempfile.TemporaryDirectory() as directory:
            prefix = str(Path(directory) / 'frames')
            Path(prefix + '-normal.log').write_text(
                'sequence_submit window=1 index=1 submit=101 warmup=false flip_token=42 '
                'draws=0 submit_us=2000 staging_us=0 wait_us=0 tiling_us=0 refresh_us=0 '
                'writeback_us=0 other_us=2000 uploaded_bytes=0 target_loads=0\n'
                'sequence_flip window=1 index=2 ctx=3 port=0 buffer=1 mode=1 '
                'submit=101 flip_us=300 hash=0123456789abcdef\n')
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                report.report(prefix)
            self.assertIn('submit_us=2000 flip_us=300 total_us=2300', output.getvalue())
            self.assertIn('frame index=0 median_ms=2.300', output.getvalue())
            self.assertNotIn('missing flip row', output.getvalue())

    def test_replay_and_live_counters_share_fields_parser(self):
        counters = ('sync_reasons={htile_visibility:2,submit_completion:1} clean_drops=0 '
                    'immediate_draws=2 reloads_same_surface=1 feedback_retries=0 '
                    'read_set_bytes=4096 read_set_attachment_bytes=2048 batches=1 queued_draws=20 '
                    'mirror_rebuild_missing=1 mirror_rebuild_ctx=0 mirror_rebuild_maps=0 '
                    'mirror_rebuild_layout=0 mirror_changed_entering=3 mirror_changed_revalidated=4 '
                    'fence_waits=3 wait_origins={batch.rs:1358@acquire_mem/i0/d7/status_and_publication/none/r0:1,'
                    'guest_surface.rs:612@host_read_alias/i1/d8/shader_code_window/candidate_alias/r0:2} '
                    'command_buffers=3 sync_points=3 mirror_checked_pieces=7 '
                    'mirror_changed_pieces=7 queue_idle_us=50 target_written_bytes=1024 '
                    'unchanged_publications=1')
        replay = report.fields('sequence_counters window=1 index=2 submit=102 warmup=false '
                               + counters + ' immediate_us=100 immediate_store_us=200')
        live = report.fields('opgpu: phase=draw_batch ctx=3 submit=102 draws=22 ' + counters)
        for key, value in report.fields(counters).items():
            self.assertEqual(replay[key], value)
            self.assertEqual(live[key], value)
        self.assertEqual(replay['sync_reasons'], '{htile_visibility:2,submit_completion:1}')
        self.assertEqual(live['wait_origins'], replay['wait_origins'])
        self.assertIn('@host_read_alias/i1/d8/shader_code_window/candidate_alias/r0:2', live['wait_origins'])
        self.assertEqual(replay['immediate_us'], '100')
        self.assertEqual(replay['immediate_store_us'], '200')


if __name__ == '__main__':
    unittest.main()
