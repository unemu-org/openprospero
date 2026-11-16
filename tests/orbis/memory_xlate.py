"""S32 allocation diagnostics from S24's scalar XI observer; no RSS summation."""
import json
from pathlib import Path
import re

# Stable ABI field IDs; semantics/precision are documented in sce_xi.h.
REPORT_MEM = 59
UNKNOWN = (1 << 64) - 1
FIELDS = dict(enumerate((
    'compiled_units_live', 'compiled_units_total', 'code_bytes_emitted',
    'code_bytes_reserved', 'cache_interpreted_entries', 'cache_compiled_entries',
    'cache_region_entries', 'interpreted_ir_bytes', 'codemap_bytes',
    'background_queue_len', 'background_in_flight', 'vcpu_count',
    'vcpu_state_bytes', 'vcpu_fast_resolve_bytes', 'vcpu_scratch_bytes',
    'vcpu_refill_bytes', 'guest_ram_reserved', 'guest_ram_committed',
    'memory_tracking_bytes',
    'invalidation_calls',
    'invalidation_blocks_dropped',
    'tier_bg_submitted',
    'tier_bg_duplicates_skipped',
    'tier_bg_completed',
    'tier_bg_published',
    'tier_bg_rejected',
    'tier_bg_rejected_generation',
    'tier_bg_rejected_compile_failed',
    'tier_bg_superseded',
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
    'avoided_full_fixed_unknown'), 1))
FIELDS.update(dict(enumerate((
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
), 70)))
PROVIDERS = {0: 'unselected/unknown', 1: 'aliases', 2: 'anonymous-w^x',
             3: 'system', 4: 'map-jit'}
BARRIER_MODES = {0: 'process', 1: 'degraded'}
RECORD = re.compile(
    r'^\s*(?P<time>\d+)\s+(?P<pid>\d+)\s+(?P<name>\S+)\s+xi-report code (?P<kind>\d+) '
    r'a (?P<field>0x[0-9a-fA-F]+) b (?P<value>0x[0-9a-fA-F]+) '
    r'c (?P<sequence>0x[0-9a-fA-F]+)\s*$')


def summarize(trace, *, report_kind=REPORT_MEM, fields=FIELDS, unknown_field=18):
    """Group by pid/lifetime_token/sequence, tolerating interleaved records.

    Every MEM record carries its lifetime; CONFIG and timestamps are irrelevant.
    The last observed token per PID selects the latest lifetime. Within it,
    last means highest complete sequence, or null if none is complete. Maxima
    include partial samples per lifetime and PID; missing/unknown remain null.
    Conflicting duplicates invalidate a sample. Wholly lost records cannot be
    reconstructed, nor can independent categories be compared as a sum.
    """
    processes, samples = {}, {}
    for line in trace.splitlines():
        match = RECORD.fullmatch(line)
        if not match or int(match['kind']) != report_kind:
            continue
        pid, name = match['pid'], match['name']
        field, value, identity = (int(match[key], 16) for key in ('field', 'value', 'sequence'))
        token, sequence = identity >> 32, identity & 0xffffffff
        if not 0 < token <= 0xffffffff or sequence == 0 or value > UNKNOWN:
            continue
        if report_kind == REPORT_MEM and field in (91, 93, 96) and value >= 1 << 63:
            value -= 1 << 64  # sign-extended native i32 errno
        if field == unknown_field and value == UNKNOWN:
            value = None
        process = processes.setdefault(pid, {
            'pid': int(pid), 'name': None, 'last_full_sample': None,
            'latest_lifetime': None, 'lifetimes': {},
            'max': {name: None for name in fields.values()},
            'incomplete_samples': [], 'conflicting_samples': [],
        })
        if name != '-':
            process['name'] = name
        process['latest_lifetime'] = token
        lifetime = process['lifetimes'].setdefault(str(token), {
            'lifetime_token': token, 'last_full_sample': None,
            'max': {name: None for name in fields.values()},
        })
        if field not in fields:
            continue
        field_name = fields[field]
        for peaks in (process['max'], lifetime['max']):
            previous_max = peaks[field_name]
            if value is not None and (previous_max is None or value > previous_max):
                peaks[field_name] = value
        values, conflicts = samples.setdefault((pid, token, sequence), ({}, set()))
        if field_name in values and values[field_name] != value:
            conflicts.add(field_name)
        values[field_name] = value
    for (pid, token, sequence), (values, conflicts) in sorted(samples.items()):
        process = processes[pid]
        identity = {'lifetime_token': token, 'sequence': sequence}
        if conflicts:
            process['conflicting_samples'].append(identity)
        if len(values) != len(fields) or conflicts:
            process['incomplete_samples'].append(identity)
            continue
        process['lifetimes'][str(token)]['last_full_sample'] = {**identity, 'fields': values}
    for process in processes.values():
        process['last_full_sample'] = process['lifetimes'][str(process['latest_lifetime'])]['last_full_sample']
    return {
        'report_kind': report_kind,
        'scope': 'Independent allocation snapshots and cache lifetime counters; categories do not sum to RSS. '
                 'Code reservation is logical capacity, including unused tails; commitment is not residency; '
                 'IR/vCPU bytes are estimates; '
                 'codemap is process-wide; external RAM commitment is unknown. '
                 'Maxima include partial samples per lifetime and PID. '
                 'Every MEM record carries a lifetime token; latest lifetime is '
                 'the last token observed in trace order. Trace loss can hide peaks.',
        'processes': processes,
    }


def table(summary):
    lines = ['Translator memory (bytes; last full sample / observed maximum; not RSS)',
             'PID NAME SEQ CODE_RESERVED IR CODEMAP VCPU_STATE']
    def cell(last, peaks, field):
        return f"{last.get(field) if last.get(field) is not None else '?'}/" + str(
            peaks[field] if peaks[field] is not None else '?')
    for process in sorted(summary['processes'].values(), key=lambda p: p['pid']):
        sample = process['last_full_sample']
        last = sample['fields'] if sample else {}
        cells = ' '.join(cell(last, process['max'], field) for field in (
            'code_bytes_reserved', 'interpreted_ir_bytes', 'codemap_bytes', 'vcpu_state_bytes'))
        provider = last.get('code_provider_kind')
        diagnostics = (f"provider={PROVIDERS.get(provider, str(provider) if provider is not None else '?')} "
                       f"fallbacks={last.get('code_provider_fallback', '?')} "
                       f"first_op/errno={last.get('code_first_failure_op', '?')}/"
                       f"{last.get('code_first_failure_errno', '?')} "
                       f"last_op/errno={last.get('code_last_failure_op', '?')}/"
                       f"{last.get('code_last_failure_errno', '?')} "
                       f"source_barrier={BARRIER_MODES.get(last.get('source_barrier_mode'), '?')} "
                       f"failures={last.get('source_barrier_failures', '?')} "
                       f"errno={last.get('source_barrier_last_errno', '?')} "
                       f"child_retirements={last.get('shared_child_retirements', '?')} "
                       f"not_found={last.get('shared_child_retire_not_found', '?')}")
        lines.append(f"{process['pid']} {process['name'] or '?'} "
                     f"{sample['sequence'] if sample else '?'} {cells} {diagnostics}")
    if not summary['processes']:
        lines.append('(no translator memory records observed)')
    return '\n'.join(lines)


def write_summary(trace, directory):
    summary = summarize(trace)
    (Path(directory) / 'memory-xlate.json').write_text(json.dumps(summary, indent=2) + '\n')
    return table(summary)
