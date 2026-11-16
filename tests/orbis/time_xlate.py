"""Per-VM elapsed timing and dispatch diagnostics from scalar XI REPORT records."""
import json
from pathlib import Path
import memory_xlate

REPORT_TIME = 60
FIELDS = dict(enumerate((
    'interpreter_ns',
    'compiled_ns',
    'foreground_compile_ns',
    'background_compile_ns',
    'helpers_calls',
    'helpers_samples',
    'helpers_sample_ns',
    'fetch_translate_calls',
    'fetch_translate_samples',
    'fetch_translate_sample_ns',
    'exit_syscall_count',
    'exit_syscall_outside_ns',
    'exit_fault_count',
    'exit_fault_outside_ns',
    'exit_interrupted_count',
    'exit_interrupted_outside_ns',
    'exit_port_io_count',
    'exit_port_io_outside_ns',
    'exit_mmio_count',
    'exit_mmio_outside_ns',
    'exit_hlt_count',
    'exit_hlt_outside_ns',
    'exit_budget_count',
    'exit_budget_outside_ns',
    'exit_other_count',
    'exit_other_outside_ns',
    'block_lookups',
    'block_misses',
    'indirect_branch_resolves',
    'chain_hits',
    'tier_up_latency_ns',
    'tier_up_latency_count',
    'fetch_hits_calls',
    'fetch_hits_samples',
    'fetch_hits_sample_ns',
    'fetch_misses',
    'fetch_approval_ns',
    'fetch_lift_ns',
    'fetch_miss_approval_ns',
    'fetch_miss_lift_ns',
    'fetch_miss_other_ns',
), 1))


def summarize(trace):
    summary = memory_xlate.summarize(trace, report_kind=REPORT_TIME,
                                     fields=FIELDS, unknown_field=None)
    summary['scope'] = (
        'Per-VM cumulative elapsed host time, including descheduling, not thread CPU time. '
        'Detailed timing is opt-in; zeros do not prove no execution. Dispatch and exit '
        'counts are always on. Running vCPU/worker totals can lag. Helper and '
        'fetch/translate sample_ns are overlapping subsets, not additive totals; '
        'calls/samples describe deterministic 1-in-64 samples, not all-call duration. '
        'Fetch hit calls and misses are exact enabled resolves (private fast-cache hits '
        'and chains excluded); hit sample time is 1-in-64. Approval and lift totals '
        'are exact elapsed ns, overlapping hit samples. Miss approval counts outermost '
        'FetchPages callbacks; miss lift excludes callbacks; miss other includes policy '
        'waits, bookkeeping, publication and retries. These miss times exclude foreground '
        'compilation and are cumulative totals, not averages or extrapolated samples. '
        'Outside time excludes the outstanding interval. Restricted children and '
        'standalone step_one are excluded. MEM lifetime/sequence and trace-loss rules apply.')
    return summary


def table(summary):
    lines = ['Translator time (elapsed ns; last full sample; detailed timing opt-in)',
             'PID NAME SEQ INTERPRETER COMPILED FG_COMPILE BG_COMPILE LOOKUPS MISSES CHAINS '
             'FETCH_HITS FETCH_MISSES APPROVAL_NS LIFT_NS '
             'MISS_APPROVAL_NS MISS_LIFT_NS MISS_OTHER_NS']
    for process in sorted(summary['processes'].values(), key=lambda p: p['pid']):
        sample = process['last_full_sample']
        last = sample['fields'] if sample else {}
        cells = ' '.join(str(last.get(field, '?')) for field in (
            'interpreter_ns', 'compiled_ns', 'foreground_compile_ns',
            'background_compile_ns', 'block_lookups', 'block_misses', 'chain_hits',
            'fetch_hits_calls', 'fetch_misses', 'fetch_approval_ns', 'fetch_lift_ns',
            'fetch_miss_approval_ns', 'fetch_miss_lift_ns', 'fetch_miss_other_ns'))
        lines.append(f"{process['pid']} {process['name'] or '?'} "
                     f"{sample['sequence'] if sample else '?'} {cells}")
    if not summary['processes']:
        lines.append('(no translator time records observed)')
    return '\n'.join(lines)


def write_summary(trace, directory):
    summary = summarize(trace)
    (Path(directory) / 'time-xlate.json').write_text(json.dumps(summary, indent=2) + '\n')
    return table(summary)
