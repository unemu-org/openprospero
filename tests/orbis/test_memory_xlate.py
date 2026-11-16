"""Authored scalar memory records only; no guest or firmware input."""
import json
from pathlib import Path
import re
import tempfile
import unittest

import memory_xlate as mem


def row(pid=10, name='fixture', field=1, value=0, sequence=1, kind=59,
        lifetime_token=1, time=123):
    identity = (lifetime_token << 32) | sequence
    return (f' {time} {pid} {name} xi-report code {kind} '
            f'a 0x{field:x} b 0x{value:x} c 0x{identity:x}\n')


def sample(pid=10, sequence=1, scale=1, lifetime_token=1, time=123):
    return ''.join(row(pid=pid, field=f, value=f * scale, sequence=sequence,
                       lifetime_token=lifetime_token, time=time) for f in mem.FIELDS)


class MemoryXlate(unittest.TestCase):
    def test_stable_fields_and_kind_match_kernel_abi(self):
        header = (Path(__file__).resolve().parents[2] / 'kernel/sys/compat/sce/sce_xi.h').read_text()
        self.assertRegex(header, rf'#define XI_REPORT_MEM {mem.REPORT_MEM}\b')
        fields = {int(value): name.lower() for name, value in re.findall(
            r'XI_MEM_([A-Z_]+) = (\d+)', header)}
        self.assertEqual(fields, mem.FIELDS)

    def test_cache_activity_fields_are_appended_with_stable_ids(self):
        original = (
            'compiled_units_live', 'compiled_units_total', 'code_bytes_emitted',
            'code_bytes_reserved', 'cache_interpreted_entries', 'cache_compiled_entries',
            'cache_region_entries', 'interpreted_ir_bytes', 'codemap_bytes',
            'background_queue_len', 'background_in_flight', 'vcpu_count',
            'vcpu_state_bytes', 'vcpu_fast_resolve_bytes', 'vcpu_scratch_bytes',
            'vcpu_refill_bytes', 'guest_ram_reserved', 'guest_ram_committed',
            'memory_tracking_bytes')
        activity = (
            'invalidation_calls', 'invalidation_blocks_dropped', 'tier_bg_submitted',
            'tier_bg_duplicates_skipped', 'tier_bg_completed', 'tier_bg_published',
            'tier_bg_rejected', 'tier_bg_rejected_generation',
            'tier_bg_rejected_compile_failed', 'tier_bg_superseded',
            'local_full_invalidations', 'local_range_invalidations',
            'local_range_bytes_invalidated',
            'local_full_dynlib_load',
            'local_full_dynlib_unload',
            'local_full_dynlib_relocate',
            'local_full_batch',
            'local_full_truncate',
            'local_full_ftruncate',
            'local_full_open_trunc',
            'local_full_dmem_release',
            'local_full_shared_mapping',
            'local_full_unknown_mapping',
            'local_full_fixed_shared',
            'local_full_fixed_unknown',
            'local_full_bad_args_or_partial',
            'local_full_stack_limit', 'dynlib_records_used',
            'release_failed',
            'release_concurrent',
            'release_history_incomplete',
            'release_missing_range',
            'release_blocking_interval',
            'dynlib_error_without_record',
            'dynlib_restart',
            'dynlib_overflow',
            'dynlib_mismatch',
            'dynlib_missing_record',
            'dynlib_concurrent',
            'dynlib_backing',
            'shared_exec_ever',
            'avoided_full_dynlib_load',
            'avoided_full_dynlib_unload',
            'avoided_full_truncate',
            'avoided_full_ftruncate',
            'avoided_full_open_trunc',
            'avoided_full_shared_mapping',
            'avoided_full_unknown_mapping',
            'avoided_full_fixed_shared',
            'avoided_full_fixed_unknown')
        self.assertEqual({k: v for k, v in mem.FIELDS.items() if k <= 69}, dict(enumerate(original + activity, 1)))
        appended = (
            'code_regions',
            'code_mapping_views',
            'code_process_reservation_bytes',
            'code_bytes_committed',
            'code_bytes_used',
            'code_bytes_free',
            'code_largest_free_extent',
            'code_allocation_failures',
            'code_allocation_metadata_bytes',
            'tier_bg_failed_descriptor_limit',
            'tier_bg_failed_code_space',
            'tier_bg_failed_other_backend',
            'tier_bg_interpreter_only',
            'tier_bg_interpreter_only_skipped',
            'compile_failed_descriptor_limit',
            'compile_failed_code_space',
            'compile_failed_other_backend',
            'compile_failed_unclassified',
            'code_provider_kind',
            'code_provider_fallback',
            'code_first_failure_op',
            'code_first_failure_errno',
            'code_last_failure_op',
            'code_last_failure_errno',
            'source_barrier_mode',
            'source_barrier_failures',
            'source_barrier_last_errno',
            'shared_child_retirements',
            'shared_child_retire_not_found',
        )
        self.assertEqual({k: v for k, v in mem.FIELDS.items() if k >= 70},
                         dict(enumerate(appended, 70)))
        trace = sample()
        for field in range(20, 70):
            trace = trace.replace(row(field=field, value=field),
                                  row(field=field, value=mem.UNKNOWN))
        process = mem.summarize(trace + sample(sequence=2, scale=0))['processes']['10']
        for name in activity:
            # Activity counts have no unknown sentinel, even at UINT64_MAX.
            self.assertEqual(process['last_full_sample']['fields'][name], 0)
            self.assertEqual(process['max'][name], mem.UNKNOWN)

    def test_provider_diagnostics_are_printed_and_errno_is_signed(self):
        values = {88: 2, 89: 1, 90: 1, 91: 1, 92: 16, 93: (1 << 64) - 5}
        trace = ''.join(row(field=f, value=values.get(f, 0)) for f in mem.FIELDS)
        result = mem.summarize(trace)
        fields = result['processes']['10']['last_full_sample']['fields']
        self.assertEqual(fields['code_last_failure_errno'], -5)
        text = mem.table(result)
        self.assertIn('provider=anonymous-w^x fallbacks=1', text)
        self.assertIn('first_op/errno=1/1 last_op/errno=16/-5', text)
        self.assertIn('provider=?', mem.table(mem.summarize(row())))

    def test_source_barrier_and_retirement_diagnostics(self):
        for mode, label in ((0, 'process'), (1, 'degraded')):
            values = {94: mode, 95: 7, 96: (1 << 64) - 22, 97: 1030, 98: 2}
            trace = ''.join(row(field=f, value=values.get(f, 0)) for f in mem.FIELDS)
            result = mem.summarize(trace)
            fields = result['processes']['10']['last_full_sample']['fields']
            self.assertEqual(fields['source_barrier_last_errno'], -22)
            self.assertEqual(fields['shared_child_retirements'], 1030)
            text = mem.table(result)
            self.assertIn(f'source_barrier={label} failures=7 errno=-22', text)
            self.assertIn('child_retirements=1030 not_found=2', text)
        self.assertIn('source_barrier=?', mem.table(mem.summarize(row())))

    def test_last_complete_sample_and_maxima_include_partial_samples(self):
        trace = sample(sequence=2, scale=3) + sample(sequence=1, scale=10)
        trace += row(field=4, value=999, sequence=3)
        process = mem.summarize(trace)['processes']['10']
        self.assertEqual(process['last_full_sample']['sequence'], 2)
        self.assertEqual(process['last_full_sample']['fields']['code_bytes_reserved'], 12)
        self.assertEqual(process['max']['code_bytes_reserved'], 999)
        self.assertEqual(process['max']['vcpu_count'], 120)
        self.assertEqual(process['incomplete_samples'], [{'lifetime_token': 1, 'sequence': 3}])

    def test_interleaved_processes_and_sequences(self):
        records = [sample(pid=10, sequence=2).splitlines(True),
                   sample(pid=20, sequence=1, scale=2).splitlines(True),
                   sample(pid=10, sequence=1, scale=3).splitlines(True)]
        trace = ''.join(line for group in zip(*records) for line in group)
        processes = mem.summarize(trace)['processes']
        self.assertEqual(processes['10']['last_full_sample']['sequence'], 2)
        self.assertEqual(processes['20']['last_full_sample']['sequence'], 1)
        self.assertEqual(processes['20']['max']['code_bytes_reserved'], 8)
        self.assertEqual(processes['10']['name'], 'fixture')

    def test_unknown_commitment_is_null_and_zero_is_measured(self):
        trace = sample().replace(row(field=18, value=18), row(field=18, value=mem.UNKNOWN))
        process = mem.summarize(trace)['processes']['10']
        self.assertIsNone(process['last_full_sample']['fields']['guest_ram_committed'])
        self.assertIsNone(process['max']['guest_ram_committed'])
        process = mem.summarize(trace + row(field=18, value=0, sequence=2))['processes']['10']
        self.assertEqual(process['max']['guest_ram_committed'], 0)

    def test_noise_unknown_fields_duplicates_and_truncation(self):
        trace = 'dtrace: drops on CPU 1\nmalformed xi-report\n'
        trace += row(kind=20) + row(sequence=0) + row(lifetime_token=0)
        self.assertEqual(mem.summarize(trace)['processes'], {})
        trace += row(field=99)
        trace += sample() + row(field=1, value=1)  # identical duplicate is harmless
        trace += sample(sequence=2) + row(field=1, value=9, sequence=2)
        trace += row(field=4, value=100, sequence=3).rstrip()[:-2]
        process = mem.summarize(trace)['processes']['10']
        self.assertEqual(process['last_full_sample']['sequence'], 1)
        self.assertEqual(process['conflicting_samples'], [{'lifetime_token': 1, 'sequence': 2}])

    def test_pid_reuse_without_config_cannot_merge_partial_samples(self):
        # Complementary halves of sequence 1 would previously form a full
        # sample under a reused PID if CONFIG was lost. No timestamp boundary.
        trace = ''.join(row(field=f, value=f, lifetime_token=90 if f < 10 else 3)
                        for f in mem.FIELDS)
        process = mem.summarize(trace)['processes']['10']
        self.assertIsNone(process['last_full_sample'])
        self.assertEqual(process['latest_lifetime'], 3)
        self.assertEqual(process['incomplete_samples'], [
            {'lifetime_token': 3, 'sequence': 1}, {'lifetime_token': 90, 'sequence': 1}])
        self.assertEqual(process['lifetimes']['90']['max']['compiled_units_live'], 1)
        self.assertIsNone(process['lifetimes']['3']['max']['compiled_units_live'])
        self.assertIsNone(process['lifetimes']['90']['max']['vcpu_count'])
        self.assertEqual(process['lifetimes']['3']['max']['vcpu_count'], 12)
        self.assertEqual(process['max']['vcpu_count'], 12)

    def test_config_at_same_millisecond_cannot_split_a_sample(self):
        records = sample(lifetime_token=5).splitlines(True)
        trace = ''.join(records[:8]) + row(kind=5) + ''.join(records[8:])
        process = mem.summarize(trace)['processes']['10']
        self.assertEqual(process['last_full_sample']['lifetime_token'], 5)
        self.assertEqual(process['last_full_sample']['sequence'], 1)
        self.assertEqual(process['incomplete_samples'], [])

    def test_latest_lifetime_with_only_partial_sample_has_no_last_full(self):
        trace = sample(lifetime_token=90, sequence=7, scale=10, time=500)
        # The last observed token selects lifetime, even with an older timestamp
        # and smaller numeric token. An old complete sample must not leak through.
        trace += row(lifetime_token=3, field=4, value=999, time=100)
        process = mem.summarize(trace)['processes']['10']
        self.assertEqual(process['latest_lifetime'], 3)
        self.assertIsNone(process['last_full_sample'])
        self.assertEqual(process['lifetimes']['90']['last_full_sample']['sequence'], 7)
        self.assertIsNone(process['lifetimes']['3']['last_full_sample'])
        self.assertEqual(process['lifetimes']['90']['max']['code_bytes_reserved'], 40)
        self.assertEqual(process['lifetimes']['3']['max']['code_bytes_reserved'], 999)
        self.assertEqual(process['max']['code_bytes_reserved'], 999)

    def test_latest_token_follows_trace_order_and_highest_complete_sequence(self):
        trace = sample(lifetime_token=90, sequence=7, scale=10, time=500)
        trace += sample(lifetime_token=3, sequence=2, scale=2, time=100)
        trace += sample(lifetime_token=3, sequence=1, scale=3, time=50)
        process = mem.summarize(trace)['processes']['10']
        self.assertEqual(process['last_full_sample']['lifetime_token'], 3)
        self.assertEqual(process['last_full_sample']['sequence'], 2)
        self.assertEqual(process['last_full_sample']['fields']['code_bytes_reserved'], 8)
        self.assertEqual(process['lifetimes']['3']['max']['code_bytes_reserved'], 12)
        self.assertEqual(process['max']['code_bytes_reserved'], 40)
        # A late-flushed record from another token makes that token latest.
        process = mem.summarize(trace + row(lifetime_token=90, sequence=1))['processes']['10']
        self.assertEqual(process['latest_lifetime'], 90)
        self.assertEqual(process['last_full_sample']['sequence'], 7)

    def test_artifact_and_terminal_table(self):
        with tempfile.TemporaryDirectory() as tmp:
            table = mem.write_summary(sample() + row(pid=20, name='-', field=4, value=500), tmp)
            summary = json.loads((Path(tmp) / 'memory-xlate.json').read_text())
        self.assertIn('not RSS', table)
        self.assertIn('10 fixture 1 4/4 8/8 9/9 13/13', table)
        self.assertIn('20 ? ? ?/500', table)
        self.assertIsNone(summary['processes']['20']['last_full_sample'])
        self.assertIn('no translator memory records', mem.table(mem.summarize('')))


if __name__ == '__main__':
    unittest.main()
