#!/usr/bin/env python3
"""Metadata-only sequence selection and phase/timestamp summaries."""
import collections
import json
import pathlib
import re
import statistics
import sys


def fields(line):
    return dict(re.findall(r"(\w+)=([^ ]+)", line))


def select(directory, output):
    root = pathlib.Path(directory)
    frames = {}
    metadata = {}
    manifest = root / 'dependency-captures.jsonl'
    if not manifest.is_file():
        raise SystemExit('No dependency manifest at ' + str(manifest) + '; capture with --opgpu-capture-window 1200:12.')
    window = False
    for line in manifest.read_text().splitlines():
        row = json.loads(line)
        if 'dependency_capture' not in row:
            continue
        key = (row['ctx'], row['submit_id'])
        window |= bool(row.get('window'))
        priority = (bool(row.get('window')), row['dependency_capture'].startswith('draw-textures-'))
        if key not in frames or priority > metadata[key][0]:
            frames[key] = root / row['dependency_capture']
            metadata[key] = (priority, row.get('draws', 0))
    if window or (root / 'capture-window.jsonl').is_file():
        status = root / 'capture-window.jsonl'
        if not status.is_file() or json.loads(status.read_text().splitlines()[-1])['status'] != 'complete':
            raise SystemExit('Capture window incomplete/aborted; inspect capture-window.jsonl and opgpu-backend.log before benchmarking.')
    runs = []
    for key, path in sorted(frames.items()):
        if not runs or key != (runs[-1][-1][0][0], runs[-1][-1][0][1] + 1):
            runs.append([])
        runs[-1].append((key, path))
    runs = [r for r in runs if len(r) >= 3]
    if not runs:
        raise SystemExit('No window with an untimed prefix and two consecutive measured admissions. '
                         'Capture with --opgpu-capture-window 1200:12; sparse class captures cannot replace it.')
    run = max(runs, key=lambda r: (any(metadata[k][1] == 24 for k, _ in r[1:]),
                                   max(metadata[k][1] for k, _ in r[1:]), len(r), r[-1][0][1]))
    pathlib.Path(output).write_text(''.join(str(p) + '\n' for _, p in run))
    print('Selected consecutive submit IDs:', ', '.join(str(key[1]) for key, _ in run))
    print('Captured draw counts (prefix first):', [metadata[k][1] for k, _ in run])


def verify_window(log):
    rows = [fields(line) for line in pathlib.Path(log).read_text().splitlines()
            if line.startswith('sequence_inventory ')]
    counts = [int(r['draws']) for r in rows[1:]]
    if len(counts) < 2 or any(int(r['state_mismatches']) for r in rows):
        raise SystemExit('Need a prefix and two state-verified measured admissions.')
    if 24 not in counts:
        raise SystemExit('No measured 24-draw UI submit in the verified window; capture a longer steady-state window.')
    print('Verified measured draw counts:', counts, '; largest:', max(counts))
    if max(counts) == 24:
        print('No submit larger than 24 draws in this window; a separate large-submit comparison is unavailable.')


def parse(path):
    submits, admissions, draws = [], [], []
    active = None
    for line in pathlib.Path(path).read_text().splitlines():
        row = fields(line)
        if line.startswith('sequence_begin '):
            active = row
        elif line.startswith('sequence_submit ') and row['warmup'] == 'false':
            submits.append(row)
        elif line.startswith('sequence_admission '):
            admissions.append(row)
        elif row.get('phase') == 'gpu_draw' and active and active['warmup'] == 'false' and row['recovery'] == 'false':
            draws.append(row)
    return submits, admissions, draws


def mean(rows, key):
    return statistics.mean(float(r[key]) for r in rows)


def publications(path):
    groups = collections.defaultdict(list)
    active = None
    for line in pathlib.Path(path).read_text().splitlines():
        row = fields(line)
        if line.startswith('sequence_begin '):
            active = row
        if not active or active.get('warmup') != 'false':
            continue
        if row.get('phase') == 'attachment_publication':
            # Tuple spaces are intentional in the raw trace; capture complete
            # target metadata instead of splitting that field on whitespace.
            target = re.search(r'colour=(.*?) depth=(.*?) tiling_us=', line)
            key = (active['submit'], row['reason'], target.group(1), target.group(2))
            groups[key].append(row)
    for (submit, reason, colour, depth), rows in groups.items():
        print(' publication submit=' + submit, 'reason=' + reason,
              'N=' + str(len(rows)), 'colour=' + colour, 'depth=' + depth,
              'tile_ms=' + format(sum(float(r['tiling_us']) for r in rows) / 1000, '.3f'),
              'writeback_ms=' + format(sum(float(r['writeback_us']) for r in rows) / 1000, '.3f'),
              'written_MB=' + format(sum(float(r['written_bytes']) for r in rows) / 1e6, '.3f'))


def report(prefix):
    records = {}
    for mode in ['normal', 'timestamps', 'trivial_fs', 'discard']:
        path = prefix + '-' + mode + '.log'
        if not pathlib.Path(path).exists():
            records[mode] = ([], [], [])
            continue
        records[mode] = parse(path)
        submits, admissions, draws = records[mode]
        print('\n' + mode + ':')
        for submit in sorted({r['submit'] for r in submits}, key=int):
            rows = [r for r in submits if r['submit'] == submit]
            keys = ['submit_us', 'staging_us', 'wait_us', 'tiling_us', 'refresh_us', 'writeback_us', 'other_us']
            print(' submit=' + submit, 'draws=' + rows[0]['draws'], 'N=' + str(len(rows)),
                  ' '.join(k.replace('_us', '_ms') + '=' + format(mean(rows, k) / 1000, '.2f') for k in keys),
                  'uploaded_MB=' + format(mean(rows, 'uploaded_bytes') / 1e6, '.2f'),
                  'target_loads=' + format(mean(rows, 'target_loads'), '.1f'))
        details = [fields(line) for line in pathlib.Path(path).read_text().splitlines()
                   if line.startswith('sequence_other ') and fields(line).get('warmup') == 'false']
        for submit in sorted({r['submit'] for r in details}, key=int):
            rows = [r for r in details if r['submit'] == submit]
            keys = [k for k in rows[0] if k.endswith('_us')]
            print(' other submit=' + submit,
                  ' '.join(k.replace('_us', '_ms') + '=' + format(mean(rows, k) / 1000, '.3') for k in keys),
                  'depth_handoffs=' + format(mean(rows, 'depth_handoffs'), '.1f'))
        tiled = [fields(line) for line in pathlib.Path(path).read_text().splitlines()
                 if line.startswith('sequence_tiling ') and fields(line).get('warmup') == 'false']
        for submit in sorted({r['submit'] for r in tiled}, key=int):
            rows = [r for r in tiled if r['submit'] == submit]
            print(' tiling submit=' + submit,
                  ' '.join(k.replace('_us', '_ms') + '=' + format(mean(rows, k) / 1000, '.3f')
                           for k in rows[0] if k.endswith('_us')))
        if mode == 'timestamps':
            publications(prefix + '-' + mode + '.log')
        boundary = [r for r in admissions if int(r['compared_bytes'])]
        if boundary:
            print(' admission compared/matching/patched MB:',
                  '/'.join(format(mean(boundary, k) / 1e6, '.2f') for k in ['compared_bytes', 'matching_bytes', 'written_bytes']))
    phases = ['staging_us', 'wait_us', 'tiling_us', 'refresh_us', 'writeback_us', 'other_us']
    reference = [11, 221, 58, 50, 14, 35]
    rows = [r for r in records['normal'][0] if int(r['draws']) == 24]
    print('\nLive r24b 24-draw reference (ms):', dict(zip(phases, reference)))
    if rows:
        observed = [mean(rows, k) / 1000 for k in phases]
        print('Ordered replay 24-draw means (ms):', dict(zip(phases, map(lambda x: round(x, 2), observed))))
        agrees = all(abs(v - ref) <= .25 * ref for v, ref in zip(observed, reference))
        print('Phase agreement within 25% for EVERY phase:', agrees)
        print('Historical r24b is revision 0ad5057; current exact sampler differs. This comparison reports disagreement, never adjusts timings to fit.')
    else:
        print('FIDELITY UNCONFIRMED: no measured 24-draw submit in this capture window.')
    print('Admission snapshots contain no CPU-write provenance: boundary patches may also correct divergent GPU output. No exact live-fidelity claim follows from chronological IDs alone.')
    groups = {}
    for mode in ['timestamps', 'trivial_fs', 'discard']:
        group = collections.defaultdict(list)
        for d in records[mode][2]:
            group[(d['profile_key'], d['vertices'], d['extent'])].append(int(d['gpu_ns']) / 1e6)
        groups[mode] = group
    print('\nTop original pipelines: total normal GPU ms; mean normal / cheap FS / discard ms per draw; stage estimate')
    ordered = sorted(groups['timestamps'], key=lambda k: sum(groups['timestamps'][k]), reverse=True)
    for key in ordered[:12]:
        vals = [groups[m].get(key, []) for m in ['timestamps', 'trivial_fs', 'discard']]
        means = [statistics.mean(v) if v else float('nan') for v in vals]
        a, b, c = means
        if not vals[1] or not vals[2] or len({len(v) for v in vals}) != 1:
            stage = 'unmatched diagnostic draw counts; no attribution'
        elif b < .4 * a:
            stage = 'FS dominates (diagnostic estimate)'
        elif b > .7 * a and c > .5 * a:
            stage = 'VS/geometry dominates (diagnostic estimate)'
        else:
            stage = 'mixed or raster/depth sensitive; no exclusive attribution'
        print(' key={} vertices={} extent={} draws={} total={:.3f} mean={:.3f}/{:.3f}/{:.3f}: {}'.format(*key, len(vals[0]), sum(vals[0]), *means, stage))
    print('Cheap FS consumes all original user varyings. Discard can still let the driver eliminate VS outputs; it is a lower bound, not an exact VS stopwatch. Diagnostic rendering changes outputs and depth/occlusion within a submit; interpret small differences cautiously.')


if __name__ == '__main__':
    if sys.argv[1] == 'select':
        select(*sys.argv[2:])
    elif sys.argv[1] == 'verify-window':
        verify_window(sys.argv[2])
    elif sys.argv[1] == 'trim':
        path, log = map(pathlib.Path, sys.argv[2:])
        text = log.read_text()
        good = sum(l.startswith('sequence_inventory ') for l in text.splitlines())
        if good < 3 or 'state discontinuity before submit' not in text:
            raise SystemExit('CPU continuity audit failed; see ' + str(log))
        lines = path.read_text().splitlines()
        if good >= len(lines):
            raise SystemExit('Audit failed without a removable suffix')
        path.write_text('\n'.join(lines[:good]) + '\n')
        print('Excluded discontinuous suffix; retained', good, 'consecutive state-verified captures. See', log)
    else:
        report(sys.argv[2])
