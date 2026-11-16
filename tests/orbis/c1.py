#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Opt-in sparse C1 oracle collector and portable parser. No automatic verdict.

Only own fixtures are captured. R/G outputs have separate, labelled boundaries.
All raw inputs, errors and invalid attempts belong in the private run directory.
The supervisor supplies a frozen plan; a source-only fixture manifest is refused.
"""
import argparse
from collections import defaultdict
from copy import deepcopy
import hashlib
import json
import math
from pathlib import Path
import random
import re
import shlex
import statistics
import struct
import sys

import c1_fixtures as fixtures

SCHEMA = 'openprospero.c1-plan.v1'
UNMEASURED = 'UNMEASURED'
UNKNOWN = 'UNKNOWN'
SENTINEL = (1 << 64) - 1
MODES = {'E0': 0, 'E1': 0x10, 'T': 0x30, 'R': 0x70}
C1, FP, COUNT, OBSERVER, DIAGNOSTIC = 8, 4, 128, 256, 512
CELLS = ('publication_off', 'publication_on', 'native_getpid', 'combined_off', 'combined_on')
HASH = re.compile(r'[0-9a-f]{64}')


def require(ok, message):
    if not ok:
        raise ValueError(message)


def integer(value, label, minimum=0):
    require(type(value) is int and minimum <= value < (1 << 64), 'invalid ' + label)
    return value


def flags(config):
    require(set(config) == {'mode', 'count', 'observer', 'timing', 'fp'}, 'unknown/missing config knob')
    require(config['mode'] in MODES, 'invalid mode')
    for name in ('count', 'observer', 'fp'):
        require(type(config[name]) is bool, 'invalid ' + name)
    require(config['timing'] in ('primary', 'diagnostic'), 'invalid timing mode')
    primary = config['timing'] == 'primary'
    require(not primary or (not config['count'] and not config['observer'] and config['fp']),
            'primary requires count/observer off and FP on')
    return (C1 | MODES[config['mode']] | (FP if config['fp'] else 0)
            | (COUNT if config['count'] else 0) | (OBSERVER if config['observer'] else 0)
            | (0 if primary else DIAGNOSTIC))


def json_object(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, 'duplicate JSON key: ' + key)
        result[key] = value
    return result


def read_json(path):
    return json.loads(Path(path).read_text(), object_pairs_hook=json_object)


def load_plan(path):
    plan = read_json(path)
    manifest_path = Path(plan['fixture_manifest_path'])
    if not manifest_path.is_absolute():
        manifest_path = Path(path).parent / manifest_path
    raw = manifest_path.read_bytes()
    require(hashlib.sha256(raw).hexdigest() == plan['fixture_manifest_sha256'], 'fixture input hash mismatch')
    manifest = json.loads(raw, object_pairs_hook=json_object)
    require('fixtures' not in plan or plan['fixtures'] == manifest, 'embedded fixture manifest mismatch')
    plan['fixtures'] = manifest
    validate_plan(plan)
    return plan


def validate_plan(plan):
    require(plan.get('schema') == SCHEMA, 'unsupported plan schema')
    require(plan.get('oracle_profile') == 'EPYC-Rome-v1', 'oracle profile must be EPYC-Rome-v1')
    require(plan.get('environment') == 'mac-tcg-amd64', 'oracle collector is Mac TCG amd64 only')
    require(isinstance(plan.get('calibration'), str) and bool(plan['calibration'].strip()),
            'fresh full differential calibration evidence required')
    for key in ('invocation_manifest_sha256', 'fixture_manifest_sha256', 'translator_sha256', 'kernel_sha256'):
        require(bool(HASH.fullmatch(plan.get(key, ''))), 'missing frozen ' + key)
    require(bool(re.fullmatch('[0-9a-f]{40}', plan.get('x86jit_pin', ''))), 'invalid x86jit pin')
    require(plan.get('ordering') == 'full-tso', 'oracle ordering must be full-tso')
    # Limits are sourced worksheet inputs, not constants or inferred measurements.
    require(isinstance(plan.get('owner_limits'), dict), 'sourced owner_limits required')
    for term in plan['owner_limits'].values():
        require(isinstance(term, dict) and bool(term.get('source')) and bool(term.get('unit')),
                'owner limit needs source and unit')
    manifest = plan.get('fixtures', {})
    require(manifest.get('schema') == 'openprospero.c1-fixtures.v1'
            and manifest.get('artifact_state') == 'BUILT_NOT_RUN', 'built fixture manifest required')
    for key, value in fixtures.source_contract().items():
        require(type(manifest.get(key)) is type(value) and manifest[key] == value, 'fixture protocol mismatch: ' + key)
    # Hash the exact input file separately when preparing the plan. Embedded copy
    # is for deterministic dispatch; run.py checks the staged manifest hash too.
    require(isinstance(plan.get('attempts'), list) and bool(plan['attempts']), 'empty attempts')
    ids = set()
    for attempt in plan['attempts']:
        require(set(attempt) == {'id', 'session', 'repetition', 'pair', 'order', 'image',
                                'leg', 'config', 'timeout_s'}, 'unknown/missing attempt field')
        require(re.fullmatch(r'[A-Za-z0-9_-]+', attempt['id']) and attempt['id'] not in ids,
                'duplicate/invalid attempt id')
        ids.add(attempt['id'])
        for key in ('session', 'pair'):
            require(isinstance(attempt[key], str) and bool(re.fullmatch(r'[A-Za-z0-9_-]+', attempt[key])),
                    'invalid ' + key)
        integer(attempt['repetition'], 'repetition', 1)
        require(attempt['order'] in ('AB', 'BA'), 'invalid pair order')
        require(attempt['leg'] in ('native', 'translated'), 'invalid oracle leg')
        require(type(attempt['timeout_s']) is int and 1 <= attempt['timeout_s'] <= 300,
                'timeout must be pilot-selected, at most 300s')
        flags(attempt['config'])  # Reject bad combinations before any launch/build.
        image_spec(plan, attempt)
    return plan


def image_spec(plan, attempt):
    name = attempt['image']
    require(isinstance(name, str) and bool(re.fullmatch(r'xlate_[a-z0-9_]+', name)), 'invalid image')
    matches = []
    for spec in plan['fixtures'].get('fixtures', []):
        for variant, image in spec.get('images', {}).items():
            if Path(image['path']).name == name:
                require(spec.get('threads', 1) == 1, 'two-thread workload requires c1run shared-VM diagnostic protocol')
                reference = fixtures.fixture_spec(spec['workload'], spec['iterations'], spec['warmup'])
                require(all(type(spec.get(k)) is type(v) and spec[k] == v for k, v in reference.items()), 'fixture work/reference mismatch')
                matches.append(dict(reference, variant=variant, image_sha256=image['sha256'], exit_status=0))
    for image, spec in plan['fixtures'].get('init_images', {}).items():
        if image == name:
            require((spec['workload_id'], spec['iterations'], spec['warmup'], spec['success_exit_status'])
                    == ((7, 0, 0, 7) if image == 'xlate_lk_empty_timing' else (8, 0, 0, 0))
                    and image in ('xlate_lk_empty_timing', 'xlate_lk_thr_timing'), 'bad init spec')
            matches.append(dict(spec, variant='init', image_sha256=spec['sha256'],
                                exit_status=spec['success_exit_status']))
    require(len(matches) == 1, 'image absent or duplicated in manifest')
    require(bool(HASH.fullmatch(matches[0]['image_sha256'])), 'image is not built/hashed')
    return matches[0]


def sparse_program(image):
    require(bool(re.fullmatch(r'xlate_[a-z0-9_]+', image)), 'unsafe image')
    return Path(__file__).with_name('c1.d').read_text().replace('@IMAGE@', image[:19])


def command(plan, attempt):
    """One framed guest command. EXIT trap restores every knob after all exits.

    The inner timeout is shorter than the transport deadline; interruption kills
    the tracked timeout job before stopping DTrace and restoring debug sysctls.
    SIGKILL/VM loss cannot run shell traps and invalidates the whole VM session.
    """
    spec = image_spec(plan, attempt)
    bits = flags(attempt['config'])
    image = attempt['image']
    preflight = '\n'.join(
        f'test "$(sha256 -q {shlex.quote(path)})" = {shlex.quote(value)} || exit 1'
        for path, value in ((f'/root/orbis/{image}', spec['image_sha256']),
                            ('/root/orbis/c1-fixtures.json', plan['fixture_manifest_sha256']),
                            ('/root/orbis/orbis-xlate', plan['translator_sha256']),
                            ('/boot/kernel/kernel', plan['kernel_sha256'])))
    program = shlex.quote(sparse_program(image))
    # Keep the legacy launch label; only the manifest authorizes execution.
    destination = 'translated' if attempt['leg'] == 'translated' else 'native-oracle'
    manifest = destination + '\t/jails/sony/root/orbis/' + image
    match = image if attempt['leg'] == 'translated' else ''
    return f'''(
set +e
set -u
cd /root/orbis || exit 1
{preflight}
kldload -n fbt || exit 1
c1_core=$(sysctl -n kern.coredump) || exit 1
c1_manifest=$(sysctl -n debug.sce_xlate.exec_manifest && printf '.') || exit 1
c1_manifest=${{c1_manifest%.}}; c1_manifest=${{c1_manifest%?}}
c1_match=$(sysctl -n debug.sce_xlate.match) || exit 1
c1_translator=$(sysctl -n debug.sce_xlate.translator) || exit 1
c1_flags=$(sysctl -n debug.sce_xlate.start_flags) || exit 1
c1_dt=; c1_runner=; c1_dir=
c1_cleanup() {{
    c1_clean=0
    if [ -n "$c1_runner" ]; then kill -TERM "$c1_runner" 2>/dev/null || :; wait "$c1_runner" || :; c1_runner=; fi
    if [ -n "$c1_dt" ]; then kill -TERM "$c1_dt" 2>/dev/null || :; wait "$c1_dt" || :; c1_dt=; fi
    sysctl "debug.sce_xlate.exec_manifest=$c1_manifest" >/dev/null || c1_clean=1
    sysctl "debug.sce_xlate.match=$c1_match" >/dev/null || c1_clean=1
    sysctl "debug.sce_xlate.translator=$c1_translator" >/dev/null || c1_clean=1
    sysctl "debug.sce_xlate.start_flags=$c1_flags" >/dev/null || c1_clean=1
    sysctl "kern.coredump=$c1_core" >/dev/null || c1_clean=1
    if [ -n "$c1_dir" ]; then rm -rf "$c1_dir" || c1_clean=1; fi
    echo "C1-CLEANUP $c1_clean" || :
}}
trap 'c1_cleanup' EXIT
trap 'exit 1' HUP INT TERM
umask 077
c1_dir=$(mktemp -d /tmp/c1-h.XXXXXXXX) || exit 1
sysctl {shlex.quote("debug.sce_xlate.exec_manifest=" + manifest)} >/dev/null || exit 1
sysctl kern.coredump=0 debug.sce_xlate.match={shlex.quote(match)} debug.sce_xlate.start_flags={bits} debug.sce_xlate.translator=/root/orbis/orbis-xlate >/dev/null || exit 1
printf '%s\\n' {program} > "$c1_dir/probes.d" || exit 1
dtrace -q -o "$c1_dir/trace" -s "$c1_dir/probes.d" 2>"$c1_dir/errors" & c1_dt=$!
c1_i=0
until grep -q 'C1|1|BEGIN|' "$c1_dir/trace" 2>/dev/null; do
    c1_i=$((c1_i+1)); [ "$c1_i" -le 30 ] || exit 1
    kill -0 "$c1_dt" 2>/dev/null || exit 1
    sleep 1
done
timeout -k 2 {attempt['timeout_s']} proccontrol -m aslr -s disable jexec -d /root/orbis sony ./{image} >"$c1_dir/stdout" 2>"$c1_dir/stderr" & c1_runner=$!
wait "$c1_runner"; c1_rc=$?; c1_runner=
kill -TERM "$c1_dt" 2>/dev/null
wait "$c1_dt"; c1_trace_rc=$?; c1_dt=
echo "C1-RUN-RC $c1_rc"
echo "C1-TRACE-RC $c1_trace_rc"
echo "C1-IMAGE-SHA256 $(sha256 -q ./{image})"
echo "C1-FIXTURES-SHA256 $(sha256 -q ./c1-fixtures.json)"
cat "$c1_dir/trace"
echo C1-STDERR-BEGIN
cat "$c1_dir/errors" "$c1_dir/stderr"
echo C1-STDERR-END
printf 'C1-RESULT '
od -An -v -tx1 "$c1_dir/stdout" | tr -d ' \\n'
printf '\\n'
)'''


def only(values, name):
    require(len(values) == 1, 'missing/duplicate ' + name)
    return values[0]


def checksum_record(data, spec):
    require(len(data) == 80, 'checksum record must be exactly 80 bytes')
    fields = struct.unpack('<10Q', data)
    expected = (fixtures.MAGIC, fixtures.VERSION, spec['workload_id'], spec['iterations'],
                spec['warmup'], spec['expected_checksum'], spec['expected_checksum'],
                0, spec['work_items'], 0)
    require(fields == expected, 'checksum/work/status mismatch')
    return fields[5]


def lock_telemetry(record=None):
    """Legacy prospective v1 JSON interchange, independent of XI kind numbers.

    v1 histogram buckets are noncumulative, inclusive upper bounds in ns,
    final bound null for overflow; quantiles are bounds, never exact durations.
    The adopted upstream numeric transport is parsed separately as v2.
    """
    if record is None:
        return {'status': UNMEASURED, 'hold': UNMEASURED, 'wait': UNMEASURED,
                'reason': 'no diagnostic backend lock snapshot', 'schema': 'openprospero.c1-lock.v2'}
    require(record.get('schema') == 'openprospero.c1-lock.v1', 'unsupported lock schema')
    require(record.get('status') in ('UNMEASURED', 'MEASURED'), 'invalid lock status')
    if record['status'] == UNMEASURED:
        require(record.get('hold') == record.get('wait') == UNMEASURED, 'fabricated unavailable lock values')
        return deepcopy(record)
    require(record.get('scope') == 'process-cumulative' and record.get('source')
            and re.fullmatch('[0-9a-f]{40}', record.get('pin', '')), 'lock provenance required')
    require(record.get('drained') is True, 'incomplete lock snapshot')
    groups = record.get('groups')
    require(isinstance(groups, list) and bool(groups), 'missing lock groups (empty != zero)')
    seen = set()
    for group in groups:
        require(isinstance(group, dict) and isinstance(group.get('hold'), dict)
                and isinstance(group.get('wait'), dict), 'missing hold/wait distributions')
        identity = (group.get('lock'), group.get('worker'), group.get('mxcsr'))
        require(identity[0] in ('compile-serial', 'module', 'lazy-module')
                and identity[1] in ('foreground', 'background')
                and identity[2] in ('default', 'nondefault', 'all') and identity not in seen,
                'invalid/duplicate lock group')
        seen.add(identity)
        integer(group.get('failures'), 'lock failures')
        for kind in ('hold', 'wait'):
            dist = group.get(kind, {})
            n = integer(dist.get('count'), 'sample count')
            total = integer(dist.get('sum_ns'), 'sample sum')
            maximum = integer(dist.get('max_ns'), 'sample max')
            bounds, counts = dist.get('upper_ns', []), dist.get('buckets', [])
            require(bool(bounds) and len(bounds) == len(counts) and bounds[-1] is None,
                    'missing histogram overflow bucket')
            require(all(type(b) is int and b >= 0 for b in bounds[:-1])
                    and all(a < b for a, b in zip(bounds[:-2], bounds[1:-1])), 'unordered histogram')
            require(all(type(c) is int and c >= 0 for c in counts) and sum(counts) == n,
                    'histogram/sample mismatch')
            require((n == 0 and total == maximum == 0 and not any(counts))
                    or (n > 0 and maximum <= total <= n * maximum), 'inconsistent histogram totals')
            if n:
                lower_total = upper_total = 0
                previous_bound = -1
                populated = []
                for index, (bound, count) in enumerate(zip(bounds, counts)):
                    if count:
                        require(maximum > previous_bound, 'histogram exceeds observed maximum')
                        lower_total += count * (previous_bound + 1)
                        upper_total += count * min(maximum, bound if bound is not None else maximum)
                        populated.append(index)
                    if bound is not None:
                        previous_bound = bound
                max_bucket = next(i for i, b in enumerate(bounds) if b is None or maximum <= b)
                require(populated[-1] == max_bucket and lower_total <= total <= upper_total,
                        'histogram sum/max mismatch')
            require(group['hold']['count'] == group['wait']['count'], 'wait/hold acquisition mismatch')
            dist['quantile_upper_ns'] = {}
            for p in (50, 95, 99):
                cumulative = 0
                value = UNMEASURED
                if n:
                    for bound, count in zip(bounds, counts):
                        cumulative += count
                        if cumulative >= math.ceil(n * p / 100):
                            value = bound if bound is not None else 'UNBOUNDED'
                            break
                dist['quantile_upper_ns'][str(p)] = value
    return deepcopy(record)


def lock_distribution(n, total, maximum, counts):
    """Upstream's saturating log2 histogram; bounds here are inclusive ns."""
    bounds = [0] + [(1 << i) - 1 for i in range(1, 31)] + [None]
    require(len(counts) == 32 and min(sum(counts), SENTINEL) == n, 'lock histogram/sample mismatch')
    saturated = SENTINEL in (n, total, maximum, *counts)
    if n == 0:
        require(total == maximum == 0 and not any(counts), 'nonzero empty lock entry')
    else:
        require(maximum <= total, 'lock maximum exceeds total')
        max_bucket = next(i for i, b in enumerate(bounds) if b is None or maximum <= b)
        populated = [i for i, count in enumerate(counts) if count]
        require(populated and populated[-1] == max_bucket, 'lock histogram/max mismatch')
        lower = [0] + [1 << i for i in range(31)]
        minimum = sum(count * lo for count, lo in zip(counts, lower))
        upper = sum(count * min(maximum, hi if hi is not None else maximum)
                    for count, hi in zip(counts, bounds))
        require(min(minimum, SENTINEL) <= total, 'lock histogram/total mismatch')
        unbounded_upper = any(count == SENTINEL and min(maximum, hi if hi is not None else maximum) > 0
                              for count, hi in zip(counts, bounds))
        if not unbounded_upper:
            require(total <= min(upper, SENTINEL), 'lock histogram/total mismatch')
    quantiles = {}
    for p in (50, 95, 99):
        value = UNMEASURED
        if n and n != SENTINEL:
            cumulative = 0
            for bound, count in zip(bounds, counts):
                cumulative += count
                if cumulative >= (n * p + 99) // 100:
                    value = bound if bound is not None else 'UNBOUNDED'
                    break
        quantiles[str(p)] = value
    return dict(count=n, sum_ns=total, max_ns=maximum, upper_ns=bounds, buckets=counts,
                saturated=saturated, quantile_upper_ns=quantiles)


def parse_lock_snapshots(events, phases, marks, stats, pin):
    if not events:
        return lock_telemetry()
    by_thread = defaultdict(list)
    for event in events:
        by_thread[event[2]].append(event)
    snapshots = {}
    for tid, stream in by_thread.items():
        require(len(stream) == 106 and [e[4][1] for e in stream] == list(range(106)),
                'missing/duplicate/reordered lock snapshot')
        _, _, version, empty = stream[0][4]
        require(version == 1 and empty in (0, 1), 'unsupported lock snapshot schema')
        exit_phase = only([s for s in phases if s['tid'] == tid and s['phase'] == 4], 'lock exit phase')
        require(stream[0][0] >= exit_phase['report_end_ns'], 'lock snapshot precedes exit phase')
        if tid == marks[0][2]:
            main_stats = only([e for e in stats if e[2] == tid], 'main lock STATS')
            require(stream[-1][0] <= main_stats[0], 'lock snapshot follows exit STATS')
        groups = []
        for index, name in enumerate(('compile_serial', 'default_module', 'nondefault_module')):
            rows = [e[4][2:] for e in stream[1 + index*35:1 + (index+1)*35]]
            n, reserved = rows[0]
            require(reserved == 0, 'unknown lock entry flags')
            group = dict(lock=name, worker='all', failures=UNMEASURED)
            for k, kind in enumerate(('hold', 'wait')):
                group[kind] = lock_distribution(n, rows[1][k], rows[2][k], [r[k] for r in rows[3:]])
            groups.append(group)
        require(bool(empty) == all(g[k]['count'] == 0 for g in groups for k in ('hold', 'wait')),
                'lock empty flag mismatch')
        snapshots[tid] = dict(schema='openprospero.c1-lock.v2', status='MEASURED', empty=bool(empty),
                scope='process-cumulative-completed-acquisitions-not-drained',
                source='x86jit-cranelift::JitBackend::lock_telemetry', pin=pin, tid=tid,
                header_ns=stream[0][0], groups=groups,
                hold={g['lock']: g['hold']['sum_ns'] for g in groups},
                wait={g['lock']: g['wait']['sum_ns'] for g in groups},
                aggregation='nested-intervals-never-add-lock-groups-or-thread-snapshots')
    require(marks[0][2] in snapshots, 'missing main exit lock snapshot')
    # Shared backend scope: retain the main sample, never sum worker samples.
    return snapshots[marks[0][2]]


def parse_sparse(output, plan, attempt):
    spec = image_spec(plan, attempt)
    expected_flags = flags(attempt['config'])
    lines = output.splitlines()
    def field(prefix):
        return only([line[len(prefix):] for line in lines if line.startswith(prefix)], prefix)
    require(field('C1-RUN-RC ') == str(spec['exit_status']), 'exit failure/timeout')
    require(field('C1-TRACE-RC ') == '0', 'DTrace failure')
    require(field('C1-CLEANUP ') == '0', 'sysctl restore failure')
    require(field('C1-IMAGE-SHA256 ') == spec['image_sha256'], 'image hash mismatch')
    require(field('C1-FIXTURES-SHA256 ') == plan['fixture_manifest_sha256'], 'fixture manifest hash mismatch')
    start = only([i for i, line in enumerate(lines) if line == 'C1-STDERR-BEGIN'], 'stderr begin')
    end = only([i for i, line in enumerate(lines) if line == 'C1-STDERR-END'], 'stderr end')
    require(end == start + 1, 'trace drop/error or guest stderr')
    # Reject drop/error diagnostics even if a transport misplaced them.
    require(not re.search(r'(?i)\b(drops?|dropped|invalid|error|timeout)\b', output), 'invalid trace diagnostic')
    record = field('C1-RESULT ')
    require(bool(re.fullmatch(r'(?:[0-9a-f]{2})*', record)), 'invalid result encoding')
    checksum = (checksum_record(bytes.fromhex(record), spec) if spec['variant'] != 'init' else None)
    events, limits = [], defaultdict(list)
    sizes = {'EXEC': 6, 'REGISTER': 7, 'REPORT': 10, 'MARK': 12, 'EXIT': 6}
    for line in lines:
        if not line.startswith('C1|'):
            continue
        parts = line.split('|')
        require(parts[:2] == ['C1', '1'], 'unsupported trace schema')
        kind = parts[2]
        if kind in ('BEGIN', 'END'):
            require(len(parts) == 4 and parts[3].isdigit(), 'malformed trace sentinel')
            limits[kind].append(int(parts[3]))
            continue
        require(kind in sizes and len(parts) == sizes[kind], 'unknown/malformed trace record')
        require(all(v.isdigit() and 0 <= int(v) <= SENTINEL for v in parts[3:]), 'invalid trace integer')
        pid, tid, ns = map(int, parts[3:6])
        require(pid > 0 and tid > 0, 'invalid process/thread')
        events.append((ns, pid, tid, kind, tuple(map(int, parts[6:]))))
    begin, end_ns = only(limits['BEGIN'], 'BEGIN'), only(limits['END'], 'END')
    require(begin <= end_ns and bool(events), 'negative/empty capture')
    require(len({e[1] for e in events}) == 1, 'mixed processes')
    require(all(begin <= e[0] <= end_ns for e in events), 'record outside trace bounds')
    events.sort(key=lambda e: e[0])
    exec_event = only([e for e in events if e[3] == 'EXEC'], 'EXEC')
    exit_event = only([e for e in events if e[3] == 'EXIT'], 'EXIT')
    require(exec_event[0] <= exit_event[0], 'negative exec interval')
    require(all(exec_event[0] <= e[0] <= exit_event[0] for e in events), 'record outside process lifetime')
    marks = [e for e in events if e[3] == 'MARK']
    require(len(marks) == 3 and len({e[2] for e in marks}) == 1, 'missing/duplicate or mixed-thread markers')
    for sequence, event in enumerate(marks, 1):
        require(event[4] == (fixtures.MAGIC, sequence, spec['workload_id'], spec['iterations'],
                              spec['warmup'], fixtures.VERSION), 'marker sequence/config mismatch')
    require(marks[0][2] == exec_event[2], 'markers are not on main thread')
    reports = [e for e in events if e[3] == 'REPORT']
    require(all(e[4][0] in (5, 7, 8, 9, 10, 11) for e in reports), 'failure/unknown XI report')
    regs = [e for e in events if e[3] == 'REGISTER']
    configs = [e for e in reports if e[4][0] == 5]
    compile_ns = UNMEASURED
    phases = []
    locks = lock_telemetry()
    if attempt['leg'] == 'native':
        require(not regs and not reports, 'native leg translated unexpectedly')
        registration = None
    else:
        reg = only(regs, 'REGISTER')
        config = only(configs, 'CONFIG')
        require(reg[4] == (2,) and exec_event[0] <= reg[0] <= config[0] <= marks[0][0],
                'registration/config ordering or XI version mismatch')
        require(config[4][2] == int(plan['x86jit_pin'][:16], 16)
                and config[4][3] == ((expected_flags & ~FP) | (1 if expected_flags & FP else 0) | 2),
                'CONFIG/pin mismatch')
        stats = [e for e in reports if e[4][0] == 7]
        require(bool(stats) and all(e[4][3] == 0 for e in stats), 'missing/malformed STATS')
        require(len({e[2] for e in stats}) == len(stats), 'duplicate per-thread STATS')
        main_stats = only([e for e in stats if e[2] == marks[0][2]], 'main exit STATS')
        require(main_stats[0] >= marks[2][0], 'STATS precedes main END')
        # Backend scope is shared. These are alternative samples, never addends.
        compile_ns = (UNMEASURED if any(e[4][1] == SENTINEL for e in stats)
                      else max(e[4][1] for e in stats))
        registration = reg[0]
        diagnostic = [e for e in reports if e[4][0] in (8, 9, 10)]
        lock_events = [e for e in reports if e[4][0] == 11]
        if attempt['config']['timing'] == 'primary':
            require(not diagnostic and not lock_events, 'instrumented primary timing')
        else:
            phases = parse_phases(diagnostic, marks, attempt['config'])
            locks = parse_lock_snapshots(lock_events, phases, marks, stats, plan['x86jit_pin'])
    main_phases = {s['phase']: s for s in phases if s['tid'] == marks[0][2]}
    def phase_delta(key):
        if not main_phases or UNMEASURED in (main_phases[2][key], main_phases[3][key]):
            return UNMEASURED
        return main_phases[3][key] - main_phases[2][key]
    t = lambda event: event[0]
    result = dict(attempt, valid=True, boundary='amd64-orbis-entry', checksum=checksum,
                  image_sha256=spec['image_sha256'], workload_id=spec['workload_id'],
                  iterations=spec['iterations'], warmup=spec['warmup'],
                  invocation_manifest_sha256=plan['invocation_manifest_sha256'],
                  fixture_manifest_sha256=plan['fixture_manifest_sha256'],
                  x86jit_pin=plan['x86jit_pin'], ordering=plan['ordering'],
                  environment=plan['environment'], marker_boundary='kernel-entry-to-entry',
                  raw_ns=t(marks[2]) - t(marks[1]), exec_to_main_ns=t(marks[0])-t(exec_event),
                  exec_to_exit_ns=t(exit_event)-t(exec_event), main_to_exit_ns=t(exit_event)-t(marks[0]),
                  exec_to_registration_ns=(registration-t(exec_event) if registration is not None else UNMEASURED),
                  registration_to_main_ns=(t(marks[0])-registration if registration is not None else UNMEASURED),
                  compile_ns=compile_ns, compile_scope='max-process-cumulative-sample-not-final-or-additive',
                  phases=phases, locks=locks, compile_failures=UNMEASURED,
                  timed_compile_ns=phase_delta('compile_ns'), timed_blocks=phase_delta('blocks'),
                  timed_regions=phase_delta('regions'), timed_host_bytes=phase_delta('host_bytes'),
                  timed_instructions=phase_delta('instructions'),
                  instruction_scope='per-vcpu-interpreter-plus-compiled-entry-helpers-included-faults-invalid',
                  compile_units_scope='process-shared-successful-publications-recompiles-counted')
    return result


def parse_phases(events, marks, config):
    by_thread = defaultdict(list)
    for event in events:
        by_thread[event[2]].append(event)
    snapshots = []
    for tid, stream in by_thread.items():
        require(len(stream) % 3 == 0, 'incomplete diagnostic snapshot')
        previous = None
        for i in range(0, len(stream), 3):
            head, compile_row, jit = stream[i:i+3]
            require([e[4][0] for e in (head, compile_row, jit)] == [9, 10, 8], 'reordered phase reports')
            _, version, phase, calls = head[4]
            require(version == 1 and phase in (1, 2, 3, 4), 'unsupported phase schema')
            _, compile_ns, blocks, regions = compile_row[4]
            _, units, host_bytes, instructions = jit[4]
            require((instructions != SENTINEL) == config['count'], 'count configuration mismatch')
            require(all((v != SENTINEL) == config['observer'] for v in (blocks, regions, units, host_bytes)),
                    'observer configuration mismatch')
            require(not config['observer'] or units == blocks + regions, 'unit accounting mismatch')
            values = [calls, compile_ns, blocks, regions, host_bytes, instructions]
            if previous:
                require(phase > previous['phase'] and all(a >= b for a, b in zip(values, previous['values'])
                                                         if SENTINEL not in (a, b)),
                        'phase/counter reversal')
            if phase != 4:
                marker = marks[phase-1]
                require(tid == marker[2] and jit[0] <= marker[0], 'phase/marker mismatch')
                if phase > 1:
                    require(head[0] >= marks[phase-2][0], 'phase precedes previous marker')
            elif tid == marks[0][2]:
                require(head[0] >= marks[2][0], 'main exit phase precedes END')
            snap = dict(tid=tid, phase=phase, header_ns=head[0], report_end_ns=jit[0], values=values, compile_ns=compile_ns,
                        blocks=blocks, regions=regions, host_bytes=host_bytes, instructions=instructions)
            snapshots.append(snap)
            previous = snap
    main = [s for s in snapshots if s['tid'] == marks[0][2]]
    require([s['phase'] for s in main] == [1, 2, 3, 4], 'missing main phase snapshots')
    for snap in snapshots:
        snap.pop('values')
        for key in ('compile_ns', 'blocks', 'regions', 'host_bytes', 'instructions'):
            if snap[key] == SENTINEL:
                snap[key] = UNMEASURED
    return snapshots


def parse_runner_locks(data):
    prefixes = ('locks_at_exit', 'locks_after_drain')
    if data['primary'] == 'true':
        require(data.get('lock_hold') == data.get('lock_wait') == UNMEASURED
                and not any(k.startswith('locks_') for k in data), 'instrumented primary locks')
        return lock_telemetry()
    require(data.get('lock_hold') == data.get('lock_wait') == 'VERSIONED',
            'diagnostic requires versioned lock snapshots')
    snapshots = []
    for prefix, drained in zip(prefixes, ('false', 'true')):
        require(data.get(prefix + '_schema') == 'openprospero.c1-lock.v2'
                and data.get(prefix + '_scope') == 'process-cumulative-completed-acquisitions'
                and data.get(prefix + '_drained') == drained, 'invalid runner lock scope/schema')
        rows = []
        for tag in range(106):
            value = data.get(f'{prefix}_row_{tag}', '')
            require(re.fullmatch(r'[0-9]+,[0-9]+', value), 'missing/invalid lock row')
            row = tuple(map(int, value.split(',')))
            require(all(0 <= v <= SENTINEL for v in row), 'lock counter outside u64')
            rows.append(row)
        allowed = {f'{prefix}_row_{tag}' for tag in range(106)} | {
            prefix + '_' + k for k in ('schema', 'scope', 'drained', 'empty', 'saturated')}
        require(not (set(k for k in data if k.startswith(prefix + '_')) - allowed), 'extra lock row/field')
        require(rows[0][0] == 1 and rows[0][1] in (0, 1), 'unsupported lock payload')
        groups = []
        for index, name in enumerate(('compile_serial', 'default_module', 'nondefault_module')):
            group_rows = rows[1 + index * 35:1 + (index + 1) * 35]
            n, reserved = group_rows[0]
            require(reserved == 0, 'unknown lock flags')
            group = dict(lock=name, worker='all', failures=UNMEASURED)
            for k, kind in enumerate(('hold', 'wait')):
                group[kind] = lock_distribution(n, group_rows[1][k], group_rows[2][k],
                                                [r[k] for r in group_rows[3:]])
            groups.append(group)
        empty = all(g['hold']['count'] == 0 for g in groups)
        saturated = any(g[k]['saturated'] for g in groups for k in ('hold', 'wait'))
        require(rows[0][1] == int(empty) and data.get(prefix + '_empty') == str(empty).lower(),
                'lock empty flag mismatch')
        require(data.get(prefix + '_saturated') == str(saturated).lower(), 'lock saturation flag mismatch')
        snapshots.append(dict(schema='openprospero.c1-lock.v2', status='MEASURED', empty=empty,
            saturated=saturated, drained=drained == 'true', scope='process-cumulative-completed-acquisitions',
            source='x86jit-cranelift::JitBackend::lock_telemetry', pin=data['x86jit_pin'], groups=groups,
            hold={g['lock']: g['hold']['sum_ns'] for g in groups},
            wait={g['lock']: g['wait']['sum_ns'] for g in groups},
            aggregation='nested-intervals-never-add-lock-groups-or-thread-snapshots'))
    for before, after in zip(snapshots[0]['groups'], snapshots[1]['groups']):
        for kind in ('hold', 'wait'):
            for key in ('count', 'sum_ns', 'max_ns'):
                require(after[kind][key] >= before[kind][key], 'lock counter reversal')
            require(all(b >= a for a, b in zip(before[kind]['buckets'], after[kind]['buckets'])),
                    'lock histogram reversal')
    return dict(snapshots[0], after_drain=snapshots[1])


def parse_runner_threads(data, number):
    contention = data['c1run_schema'] == '2'
    threads = 2 if contention else 1
    require(data.get('threads', '1') == str(threads), 'unapproved runner thread count')
    if contention:
        require(data['primary'] == 'false' and number('workload') == fixtures.CONTENTION_ID
                and data.get('snapshot_scope') == 'process-cumulative-shared-vm', 'invalid contention scope/config')
    else:
        require(number('workload') != fixtures.CONTENTION_ID
                and not any(k.startswith('thread_') for k in data), 'missing contention thread streams')
    names = {spec[0]: name for name, spec in fixtures.WORKLOADS.items()}
    names[fixtures.CONTENTION_ID] = fixtures.CONTENTION
    require(number('workload') in names, 'unknown runner workload')
    reference = fixtures.fixture_spec(names[number('workload')], number('iterations'),
                                      int(data['temperature'] == 'warm'))
    require(data['temperature'] in ('warm', 'cold')
            and number('checksum') == reference['expected_checksum']
            and number('work') == reference['work_items']
            and number('payload_source_instructions_per_invocation') == reference['payload_guest_instructions'],
            'runner source work mismatch')
    counters = ('calls', 'compile_ns', 'blocks', 'regions', 'host_bytes', 'instructions')
    def snapshot(prefix):
        result = {}
        for counter in counters:
            key = prefix + '_' + counter
            enabled = (data['count'] == 'true' if counter == 'instructions' else
                       data['observer'] == 'true' if counter in ('blocks', 'regions', 'host_bytes') else True)
            if enabled:
                result[counter] = number(key)
                require(0 <= result[counter] <= SENTINEL, 'runner counter outside u64')
            else:
                require(data.get(key) == UNMEASURED, 'disabled runner counter was measured')
        return result
    at_exit, after_drain = [snapshot(p) for p in ('process_at_exit', 'process_after_drain')]
    require(all(after_drain[k] >= v for k, v in at_exit.items()), 'runner counter reversal')
    calls = 6 if contention else 5
    require(at_exit['calls'] == after_drain['calls'] == calls * threads, 'runner exit calls mismatch')
    require(after_drain.get('instructions') == at_exit.get('instructions'), 'drain changed executed count')
    barriers, starts, ends = [], [], []
    for thread in range(threads):
        prefix = f'thread_{thread}_' if contention else ''
        if contention:
            require(number(prefix + 'id') == thread and number(prefix + 'calls') == calls
                    and number(prefix + 'checksum') == number('checksum')
                    and number(prefix + 'work') == number('work')
                    and data.get(prefix + 'barrier') == 'released-before-start', 'thread identity/work/barrier mismatch')
        times = [number(prefix + f'phase_{i}_ns') for i in (1, 2, 3)]
        exit_ns = number(prefix + 'run_to_exit_ns') if contention else number('run_to_exit_ns')
        require(0 <= times[0] <= times[1] <= times[2] <= exit_ns <= number('run_to_exit_ns')
                and number(prefix + 'timed_raw_ns') == times[2] - times[1], 'runner interval mismatch')
        if contention:
            barrier_ns = number(prefix + 'barrier_ns')
            require(times[0] <= barrier_ns <= times[1], 'barrier/marker order mismatch')
            barriers.append(barrier_ns); starts.append(times[1]); ends.append(times[2])
        phases = [snapshot(prefix + f'phase_{i}_process') for i in (1, 2, 3)]
        timed = snapshot(prefix + 'timed')
        require([p['calls'] for p in phases] == ([1, 3, 4] if contention else [1, 2, 3]),
                'runner phase call mismatch')
        for earlier, later in zip(phases, phases[1:]):
            require(all(later[k] >= v for k, v in earlier.items()), 'runner counter reversal')
        require(all(timed[k] == phases[2][k] - phases[1][k] for k in timed), 'runner phase delta mismatch')
        require(all(at_exit[k] >= v for k, v in phases[2].items()), 'runner counter reversal')
    if contention:
        require(max(barriers) <= min(starts), 'START precedes peer barrier')
        require(number('contention_raw_ns') == max(ends) - min(starts), 'additive contention interval')
        require(not any(k.startswith('thread_') and not k.startswith(('thread_0_', 'thread_1_')) for k in data),
                'unapproved extra runner thread')


def parse_key_values(output, expected, *, kind, status=0, stderr=''):
    """Read R/G's existing strict key=value transport. Never guess its boundary.

    expected comes from the frozen invocation, including hashes/configuration.
    Malformed/duplicate/extra non-record stdout and any failed status invalidate
    the attempt. Unknown fields may be retained for forward-compatible metadata.
    """
    require(status == 0 and not stderr.strip(), 'runner failed/stderr/timeout')
    data = {}
    for line in output.splitlines():
        require('=' in line, 'non-record runner stdout')
        key, value = line.split('=', 1)
        require(bool(re.fullmatch('[a-zA-Z0-9_]+', key)) and key not in data and bool(value),
                'malformed/duplicate runner field')
        data[key] = value
    require(data.get('valid') == 'true', 'runner did not validate')
    require(all(data.get(key) == str(value) for key, value in expected.items()), 'runner config/hash mismatch')
    def number(key):
        value = data.get(key, '')
        require(bool(re.fullmatch(r'-?[0-9]+', value)), 'missing/invalid numeric ' + key)
        return int(value)
    if kind == 'c1run':
        require(data.get('c1run_schema') in ('1', '2')
                and data.get('boundary') == 'compute-only-runner-dispatch'
                and data.get('marker_boundary') == 'runner-syscall-exit-receive'
                and data.get('publication') == 'not-applicable'
                and data.get('address_mode') == 'flat-offset-owned', 'unlabelled runner boundary')
        required = ('elf_sha256', 'runner_manifest_sha256', 'fixture_manifest_sha256', 'cpuid_sha256',
                    'x86jit_pin', 'mode', 'ordering', 'primary', 'count', 'observer', 'checksum',
                    'iterations', 'workload', 'work', 'temperature')
        require(all(key in expected for key in required), 'runner expectation missing provenance/work/config')
        require(all(HASH.fullmatch(data[k]) for k in ('elf_sha256', 'runner_manifest_sha256',
                    'fixture_manifest_sha256', 'cpuid_sha256'))
                and re.fullmatch('[0-9a-f]{40}', data['x86jit_pin']), 'malformed runner hashes')
        for key in ('primary', 'count', 'observer'):
            require(data[key] in ('true', 'false'), 'invalid runner configuration')
        require(data['primary'] != 'true' or data['count'] == data['observer'] == 'false',
                'instrumented primary timing')
        if data['c1run_schema'] == '2':
            require(all(k in expected for k in ('c1run_schema', 'threads', 'snapshot_scope')),
                    'contention expectation missing thread scope')
        locks = parse_runner_locks(data)
        parse_runner_threads(data, number)
    elif kind == 'c1gate':
        require(data.get('schema') == 'openprospero.c1gate.v1'
                and data.get('boundary') == 'publication-native-proxy'
                and data.get('native_call_tag') == 'untagged'
                and data.get('kernel_handler') == 'included-in-native-roundtrip'
                and data.get('real_xi_ns') == data.get('additional_xi_cost_ns') == UNKNOWN
                and data.get('hvf_exit_cost_ns') == UNMEASURED, 'unlabelled/invalid proxy data')
        require(all(k in expected for k in ('iterations', 'environment_asserted', 'mode', 'ordering_requested',
                    'count', 'observer', 'timing', 'x86jit_commit', 'fp_state_sha256',
                    'target_os', 'target_arch', 'pair_order', 'fp_order')), 'proxy expectation missing provenance/config')
        require(HASH.fullmatch(data['fp_state_sha256']) and re.fullmatch('[0-9a-f]{40}', data['x86jit_commit']),
                'malformed proxy hashes')
        require(data['mode'] == 'E0' and data['count'] == data['observer'] == 'off', 'invalid proxy config')
        require(data['target_os'] == 'freebsd' and (data['environment_asserted'], data['target_arch'])
                in (('hvf', 'aarch64'), ('tcg', 'x86_64')), 'proxy target mismatch')
        require(data.get('timing') in ('primary', 'diagnostic')
                and data.get('ordering_requested') in ('full-tso', 'entso-verified')
                and (data['ordering_requested'] != 'entso-verified' or data['environment_asserted'] == 'hvf')
                and data.get('ordering_action') == 'none-no-guest-execution'
                and data.get('mode_applies') == 'false', 'invalid proxy ordering/timing')
        require(number('xi_version') == 2 and number('ctx_bytes') == 960
                and number('fp_bytes_validated') == 768, 'missing proxy validation coverage')
        require(number('pid') > 0 and number('success_ret0') == number('pid')
                and data.get('success_carry') == 'false'
                and number('error_ret0') == 9 and data.get('error_carry') == 'true', 'proxy return-state mismatch')
        number('success_ret1_raw')
        number('error_ret1_raw')
        require(data.get('pair_order') in ('control-ops', 'ops-control')
                and data.get('fp_order') in ('off-on', 'on-off'), 'missing proxy pair order')
        n = number('iterations')
        require(n > 0, 'invalid batch count')
        def display(key, value):
            try:
                actual = float(data[key])
            except (KeyError, ValueError):
                raise ValueError('missing/invalid display field ' + key) from None
            require(math.isfinite(actual) and math.isclose(actual, value, abs_tol=0.0000006, rel_tol=1e-12),
                    'inconsistent display field ' + key)
        for cell in CELLS:
            raw, empty, corrected = [number(cell + '_' + k) for k in ('raw_ns', 'empty_ns', 'corrected_ns')]
            require(min(raw, empty) >= 0 and corrected == raw - empty, 'proxy interval mismatch')
            display(cell + '_per_operation_ns', corrected / n)
        for prefix, a, b in (('publication', 'publication_on', 'publication_off'),
                             ('combined', 'combined_on', 'combined_off')):
            require(number(prefix + '_fp_delta_batch_ns') == number(a + '_corrected_ns')
                    - number(b + '_corrected_ns'), 'proxy FP delta mismatch')
            display(prefix + '_fp_delta_per_operation_ns', number(prefix + '_fp_delta_batch_ns') / n)
    else:
        raise ValueError('unknown runner schema')
    return dict(data, locks=locks if kind == 'c1run' else lock_telemetry())


def corrected_pair(work, empty):
    """Subtract one *matched* empty bracket; retain noisy negative values."""
    keys = ('session', 'repetition', 'pair', 'order', 'leg', 'config', 'iterations', 'warmup',
            'invocation_manifest_sha256', 'fixture_manifest_sha256', 'x86jit_pin', 'ordering',
            'environment', 'boundary', 'marker_boundary')
    require(work.get('valid') is True and empty.get('valid') is True, 'cannot pair invalid attempts')
    require(all(key in work and work[key] == empty.get(key) for key in keys), 'empty control mismatch')
    require(empty['workload_id'] == 6 and work['workload_id'] != 6, 'invalid empty control')
    require(type(work['raw_ns']) is int and type(empty['raw_ns']) is int
            and min(work['raw_ns'], empty['raw_ns']) >= 0, 'negative raw interval')
    return dict(work, empty_id=empty['id'], empty_ns=empty['raw_ns'],
                corrected_ns=work['raw_ns']-empty['raw_ns'])


def percentile(values, fraction):
    values = sorted(values)
    index = (len(values)-1) * fraction
    lo, hi = math.floor(index), math.ceil(index)
    return values[lo] + (values[hi]-values[lo]) * (index-lo)


def summarize(rows, key='corrected_ns', seed=0):
    """One cell only; bootstrap sessions, preserving each session's observations.

    Three sessions have limited inferential stability. Drift is an alarm, never
    an outlier-deletion rule. No automatic C1/ADR stop or complete status here.
    """
    require(bool(rows), 'empty summary')
    identity = ('leg', 'config', 'iterations', 'warmup', 'invocation_manifest_sha256',
                'fixture_manifest_sha256', 'x86jit_pin', 'ordering', 'environment',
                'boundary', 'marker_boundary', 'image_sha256', 'workload_id')
    groups = defaultdict(list)
    attempts = set()
    for row in rows:
        require(row.get('valid') is True and all(k in row and row[k] == rows[0].get(k) for k in identity),
                'mixed/invalid summary cell')
        require(type(row.get(key)) is int, 'missing summary value')
        require(row['id'] not in attempts, 'duplicate retained attempt')
        attempts.add(row['id'])
        groups[row['session']].append(row)
    sessions, medians, values = {}, [], []
    balanced = True
    for name, group in sorted(groups.items()):
        require(len({r['repetition'] for r in group}) == len(group), 'duplicate session repetition')
        v = [r[key] for r in group]
        median = statistics.median(v)
        medians.append(median)
        values.extend(v)
        sessions[name] = dict(n=len(v), median=median, minimum=min(v), maximum=max(v),
                              mad=statistics.median(abs(x-median) for x in v))
        balanced &= (len(group) == 10 and sum(r['order'] == 'AB' for r in group) == 5)
    rng = random.Random(seed)
    clusters = list(groups.values())
    samples = []
    for _ in range(2000):
        selected = [rng.choice(clusters) for _ in clusters]
        samples.append(statistics.median(r[key] for cluster in selected for r in cluster))
    central = statistics.median(medians)
    drift = ((max(medians)-min(medians))/abs(central) > .10 if central else len(set(medians)) > 1)
    return dict(n=len(values), sessions=sessions, p50=statistics.median(values), p95=percentile(values, .95),
                session_cluster_95=[percentile(samples, .025), percentile(samples, .975)],
                bootstrap_seed=seed, drift_alarm=drift, limited_stability=len(groups) <= 3,
                repetition_protocol_met=len(groups) >= 3 and balanced,
                state='SUMMARY ONLY; NOT C1 MEASUREMENT COMPLETE',
                budgets_ns=[33_300_000, 16_700_000], early_stop_threshold=UNKNOWN)


def execute(runner, plan):
    """Run's Plan traversal and real Run use the same commands; no default group."""
    for attempt in plan['attempts']:
        script = command(plan, attempt)
        if image_spec(plan, attempt)['variant'] in ('cpu', 'init'):
            import ipmi_guest
            script = ipmi_guest.staged_system(script)
        transport_error = None
        try:
            output = runner.sh(script, attempt['timeout_s'] + 90)
        except (TimeoutError, EOFError, RuntimeError, OSError) as error:
            output = ''
            transport_error = error
        if hasattr(runner, 'anchor'):  # command packing, no oracle evaluation
            runner.check('C1 sparse ' + attempt['id'], False)
            continue
        try:
            require(transport_error is None, f'transport failure: {transport_error}')
            result = parse_sparse(output, plan, attempt)
            ok, detail = True, f"raw {result['raw_ns']} ns; lock hold/wait {result.get('locks', {}).get('status', UNMEASURED)}"
        except ValueError as error:
            result = dict(attempt, valid=False, reason=str(error))
            ok, detail = False, str(error)
        if runner.out is not None:
            path = Path(runner.out, 'c1-attempts.jsonl')
            # Private raw diagnostics, even when validation fails.
            import os
            fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
            os.fchmod(fd, 0o600)
            with os.fdopen(fd, 'a') as stream:
                stream.write(json.dumps(dict(result=result, raw=output)) + '\n')
        runner.check('C1 sparse ' + attempt['id'], ok, detail)
        if transport_error is not None or 'C1-CLEANUP 0' not in output.splitlines():
            raise RuntimeError('C1 cleanup unconfirmed; discard/reboot this VM session')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--plan', required=True)
    parser.add_argument('--attempt', help='attempt ID for parsing one captured frame')
    parser.add_argument('--parse', metavar='RAW_LOG')
    parser.add_argument('--program', action='store_true', help='print one guest command; never execute it')
    args = parser.parse_args()
    try:
        plan = load_plan(args.plan)
        if args.attempt:
            attempt = only([a for a in plan['attempts'] if a['id'] == args.attempt], 'attempt ID')
            if args.program:
                print(command(plan, attempt))
            elif args.parse:
                print(json.dumps(parse_sparse(Path(args.parse).read_text(), plan, attempt), indent=2))
            else:
                parser.error('--attempt needs --program or --parse')
        else:
            require(not args.program and not args.parse, 'select --attempt')
            print('C1 plan valid; no build/VM/run executed')
    except (ValueError, OSError, KeyError, TypeError) as error:
        parser.exit(1, f'C1 invalid: {error}\n')


if __name__ == '__main__':
    main()
