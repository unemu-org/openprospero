#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Summarize backend submit/flip cadence records, without private inputs.

Records are emitted with or without OPGPU_PROFILE_SYNC. Durations measure host
execution/enqueue time; synchronous GPU profiling is optional.
"""
import argparse
import math
from pathlib import Path
import re
import statistics


RECORD = re.compile(
    r"\bopgpu: phase=(?:"
    r"(?P<submit>submit) ctx=(?P<submit_ctx>[0-9]{1,10}) "
    r"submit=(?P<submit_id>[0-9]{1,20}) flip_token=(?P<token>[0-9]{1,20}) "
    r"t_us=(?P<submit_time>[0-9]{1,39}) execute_us=(?P<execute>[0-9]{1,39})"
    r"|(?P<flip>flip) ctx=(?P<flip_ctx>[0-9]{1,10}) port=(?P<port>[0-9]{1,10}) "
    r"index=(?P<index>[0-9]{1,10}) mode=(?P<mode>[0-9]{1,10}) "
    r"submit=(?P<flip_id>[0-9]{1,20}) t_us=(?P<flip_time>[0-9]{1,39}) "
    r"flip_us=(?P<duration>[0-9]{1,39})) "
    r"result=(?P<result>ok|error)(?=\s|$)"
)
# READ (graphics/runtime/src/vhost.rs:25): identifiers use u32/u64; times use u128.
FIELD_BITS = dict(submit_ctx=32, submit_id=64, token=64, submit_time=128,
                  execute=128, flip_ctx=32, port=32, index=32, mode=32,
                  flip_id=64, flip_time=128, duration=128)


def summarize(lines, from_us=None, to_us=None, ctx=None):
    """Inclusive common window; FPS = successful flips / window seconds.

    Missing bounds use the first/last recognized record, before ctx filtering.
    Intervals use only successful flips within the window, in timestamp order.
    Execute median includes failed submits; errors count both record types.
    """
    if (from_us is not None and from_us < 0) or (to_us is not None and to_us < 0):
        raise ValueError("time bounds must be nonnegative")
    if from_us is not None and to_us is not None and to_us < from_us:
        raise ValueError("--to-us must be at least --from-us")
    records = []
    for line in lines:
        match = RECORD.search(line)
        if match is None:
            continue
        numbers = {field: int(match[field]) for field in FIELD_BITS
                   if match[field] is not None}
        if any(value >= 1 << FIELD_BITS[field] for field, value in numbers.items()):
            continue
        phase = 'submit' if match['submit'] else 'flip'
        records.append((numbers[phase + '_time'], numbers[phase + '_ctx'],
                        phase, match['result'], numbers.get('execute', 0)))
    if not records:
        return []
    start = min(r[0] for r in records) if from_us is None else from_us
    end = max(r[0] for r in records) if to_us is None else to_us
    groups = {}
    for timestamp, context, phase, result, execute in records:
        if not start <= timestamp <= end or (ctx is not None and context != ctx):
            continue
        group = groups.setdefault(context, dict(flips=[], executes=[], errors=0))
        group['errors'] += result == 'error'
        if phase == 'flip' and result == 'ok':
            group['flips'].append(timestamp)
        elif phase == 'submit':
            group['executes'].append(execute)
    rows = []
    for context, group in sorted(groups.items()):
        times = sorted(group['flips'])
        intervals = sorted(b - a for a, b in zip(times, times[1:]))
        rows.append(dict(
            ctx=context, from_us=start, to_us=end, flips=len(times),
            flips_per_second=len(times) * 1_000_000 / (end - start) if end > start else None,
            median_flip_interval_us=statistics.median(intervals) if intervals else None,
            p90_flip_interval_us=intervals[math.ceil(len(intervals) * .9) - 1] if intervals else None,
            median_execute_us=statistics.median(group['executes']) if group['executes'] else None,
            errors=group['errors'],
        ))
    return rows


def nonnegative(value):
    number = int(value)
    if number < 0:
        raise argparse.ArgumentTypeError("must be nonnegative")
    return number


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('log', type=Path)
    parser.add_argument('--from-us', type=nonnegative)
    parser.add_argument('--to-us', type=nonnegative)
    parser.add_argument('--ctx', type=nonnegative)
    args = parser.parse_args()
    try:
        with args.log.open(errors='replace') as log:
            rows = summarize(log, args.from_us, args.to_us, args.ctx)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    if not rows:
        print('No cadence records in the selected window/context.')
    for row in rows:
        print(' '.join(f'{key}={value:.3f}' if isinstance(value, float)
                       else f'{key}={value if value is not None else "n/a"}'
                       for key, value in row.items()))


if __name__ == '__main__':
    main()
