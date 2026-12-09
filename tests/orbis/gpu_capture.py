"""Bounded S24 tracemem extraction and host PM4 listing (no guest execution)."""
import json
from pathlib import Path
import re
import subprocess

IB_LIMIT = 65536
RUN_LIMIT = 524288
RECORD_LIMIT = 4096
IB = re.compile(
    r'^\s*\d+ (?P<pid>\d+) .+? ib-capture tid (?P<tid>\d+) seq (?P<seq>\d+) '
    r'queue (?P<queue>\d+) index (?P<index>\d+) address (?P<address>0x[\da-fA-F]+) '
    r'size (?P<size>\d+) captured (?P<captured>\d+) flip-seq (?P<flip_seq>\d+) '
    r'flip-token-out (?P<flip_token_out>0x[\da-fA-F]+) '
    r'flip-token-known (?P<flip_token_known>[01]) flip-token (?P<flip_token>0x[\da-fA-F]+)$')
DCE = re.compile(
    r'^\s*\d+ (?P<pid>\d+) .+? dce-payload tid (?P<tid>\d+) seq (?P<seq>\d+) '
    r'request (?P<request>0x[\da-fA-F]+) pc (?P<pc>0x[\da-fA-F]+) captured (?P<captured>\d+)$')
GC_DESCRIPTORS = re.compile(
    r'^\s*(?P<time_ms>\d+) (?P<pid>\d+) .+? gc-descriptors tid (?P<tid>\d+) seq (?P<seq>\d+) '
    r'request (?P<request>0x[\da-fA-F]+) queue (?P<queue>\d+) count (?P<count>\d+) '
    r'address (?P<address>0x[\da-fA-F]+) captured (?P<captured>\d+)$')
GC_TAIL = re.compile(
    r'^\s*(?P<time_ms>\d+) (?P<pid>\d+) .+? gc-ib-tail tid (?P<tid>\d+) seq (?P<seq>\d+) '
    r'index (?P<index>\d+) header (?P<header>0x[\da-fA-F]+) '
    r'address (?P<address>0x[\da-fA-F]+) size (?P<size>\d+) '
    r'offset (?P<offset>\d+) captured (?P<captured>\d+)$')
GC_ENTRY_TAIL = re.compile(GC_TAIL.pattern.replace('gc-ib-tail', 'gc-entry-tail'))
# DTrace renders 16 bytes then two spaces and an ASCII column. Never parse
# that column as bytes, including ASCII that happens to look hexadecimal.
HEX = re.compile(r'^\s*([\da-fA-F]+): ((?:[\da-fA-F]{2}(?: |$)){1,16})')


def parse(text):
    """Return captures and diagnostics; keep contiguous prefixes of damaged dumps.

    A missing suffix remains missing, never zero-filled. Reservations, rather
    than bytes recovered, consume the budget so drops cannot increase it.
    """
    records, diagnostics = [], []
    current = None
    ib_reserved = dce_reserved = 0
    counts = dict(ib=0, dce=0, gc_descriptors=0, gc_tail=0, gc_entry_tail=0)
    for line in text.replace('\r', '').splitlines():
        match = (IB.fullmatch(line) or DCE.fullmatch(line) or
                 GC_DESCRIPTORS.fullmatch(line) or GC_TAIL.fullmatch(line) or
                 GC_ENTRY_TAIL.fullmatch(line))
        if match:
            current = None
            meta = {k: int(v, 16 if v.startswith('0x') else 10)
                    for k, v in match.groupdict().items()}
            kind = ('gc_descriptors' if match.re is GC_DESCRIPTORS else
                    'gc_tail' if match.re is GC_TAIL else
                    'gc_entry_tail' if match.re is GC_ENTRY_TAIL else
                    'ib' if match.re is IB else 'dce')
            n = meta['captured']
            limit = (32768 if kind in ('gc_tail', 'gc_entry_tail') else
                     8192 if kind == 'gc_descriptors' else RECORD_LIMIT)
            valid = dict(
                ib=lambda: n <= min(meta['size'], IB_LIMIT) and ib_reserved + n <= RUN_LIMIT,
                dce=lambda: n <= 64 and dce_reserved + n <= 64 * RECORD_LIMIT,
                gc_descriptors=lambda: n == min(meta['count'], 256) * 16,
                gc_tail=lambda: (n == min(meta['size'], 64) and
                                 meta['offset'] == meta['size'] - n and
                                 meta['size'] > 0 and meta['size'] % 4 == 0),
                gc_entry_tail=lambda: (n == min(meta['size'], 64) and
                                       meta['offset'] == meta['size'] - n and
                                       meta['size'] % 4 == 0 and meta['index'] < 16),
            )[kind]()
            if counts[kind] >= limit or not valid:
                diagnostics.append('invalid or over-budget capture: ' + line)
                continue
            if kind == 'ib':
                ib_reserved += n
            elif kind == 'dce':
                dce_reserved += n
            counts[kind] += 1
            current = dict(kind=kind, **meta, data=bytearray())
            records.append(current)
            continue
        row = HEX.match(line)
        if row and current is not None:
            data = bytes.fromhex(row[2])
            offset = int(row[1], 16)
            if offset != len(current['data']) or offset + len(data) > current['captured']:
                diagnostics.append(f"invalid hex offset/length for seq {current['seq']}: {line}")
                current = None
            else:
                current['data'].extend(data)
        elif line.strip() and not re.fullmatch(r'\s*0  1  2  3  4  5  6  7  8  9  a  b  c  d  e  f  0123456789abcdef\s*', line):
            current = None
        if re.search(r'dtrace:.*(error|drop|fault|failed|invalid)', line, re.I):
            diagnostics.append(line)
    for record in records:
        record['data'] = bytes(record['data'])
        record['recovered'] = len(record['data'])
        record['complete'] = record['recovered'] == record['captured']
        if record['kind'] == 'ib':
            record['truncated'] = record['captured'] < record['size']
        if not record['complete']:
            diagnostics.append(f"incomplete {record['kind']} seq {record['seq']}: "
                               f"{record['recovered']}/{record['captured']} bytes")
    return records, diagnostics


def runtime_records(directory):
    """Import bounded runtime MAP reads into the usual S24 artifact schema."""
    root = Path(directory) / 'opgpu-ibs'
    manifest = root / 'captures.jsonl'
    if not manifest.exists():
        return [], []
    records, diagnostics, reserved = [], [], 0
    for index, line in enumerate(manifest.read_text().splitlines()):
        try:
            meta = json.loads(line)
            ring = meta.get('ring') is True
            n, size = meta['captured'], meta['size']
            if index >= RECORD_LIMIT or not 0 <= n <= min(size, IB_LIMIT) or reserved + n > RUN_LIMIT:
                raise ValueError('capture exceeds budget')
            reserved += n
            name = meta['file']
            if name is not None and not re.fullmatch(r'ib-\d{4}\.bin', name):
                raise ValueError('invalid binary name')
            data = (root / name).read_bytes() if name else b''
            # Ring snapshots are written in full after reserving n bytes; they
            # have no SUBMIT sequence, descriptor kind or flip association.
            if len(data) != (n if ring else meta['recovered']) or len(data) > n:
                raise ValueError('binary length disagrees with manifest')
            records.append(dict(meta, kind='ib', ib_kind=None if ring else meta['kind'], data=data,
                                seq=None if ring else meta['request_seq'], tid=None,
                                capture_source='opgpu-ring' if ring else 'opgpu-maps',
                                recovered=len(data),
                                complete=bool(data) and len(data) == n,
                                truncated=n < size, flip_token_known=not ring))
            if len(data) != n:
                diagnostics.append(f'incomplete runtime IB record {index}: {len(data)}/{n} bytes')
        except (OSError, ValueError, KeyError, TypeError) as error:
            diagnostics.append(f'invalid runtime IB record {index}: {error}')
    return records, diagnostics


def write_artifacts(text, directory, repo, decoder=None):
    """Save raw IBs plus metadata; decode only bytes actually recovered."""
    directory = Path(directory)
    records, diagnostics = parse(text)
    mapped, errors = runtime_records(directory)
    records.extend(mapped)
    diagnostics.extend(errors)
    ibs = directory / 'gpu-ibs'
    ibs.mkdir(exist_ok=True)
    manifest = []
    for index, record in enumerate(records):
        meta = {k: v for k, v in record.items() if k != 'data'}
        if record['kind'] == 'ib':
            meta['flip_relation'] = ('compute ring; no SUBMIT flip association'
                                     if record.get('capture_source') == 'opgpu-ring' else
                                     'protocol SUBMIT flip_token; 0 means no association'
                                     if record.get('capture_source') == 'opgpu-maps' else
                                     'latest observed DCE flip in submitting pid; absent from GC ABI')
            if not meta['flip_token_known']:
                meta['flip_token'] = None
            name = f'gpu-ibs/ib-{index:04d}.bin'
            if record['data']:
                (directory / name).write_bytes(record['data'])
                meta['file'] = name
            else:
                meta['file'] = None
        else:
            meta['hex'] = record['data'].hex()
            if record['kind'] == 'gc_descriptors':
                meta['capture_source'] = 'cpu-before-graphics-lock'
                meta['truncated'] = meta['captured'] < meta['count'] * 16
                meta['entry_tail_limit'] = 16
                meta['entry_tail_prefix_truncated'] = meta['count'] > 16
            elif record['kind'] == 'gc_entry_tail':
                meta['capture_source'] = 'cpu-before-graphics-lock'
            elif record['kind'] == 'gc_tail':
                meta['capture_source'] = 'cpu-after-descriptor-copy-before-export'
        manifest.append(meta)
    (directory / 'gpu-captures.json').write_text(json.dumps(
        dict(records=manifest, diagnostics=diagnostics), indent=2) + '\n')
    (directory / 'kevents.txt').write_text('\n'.join(line for line in text.splitlines()
        if re.match(r'^\s*\d+ \d+ .+? kevent-(?:register|deliver) ', line)) + '\n')
    (directory / 'gpu-phases.txt').write_text('\n'.join(line for line in text.splitlines()
        if re.match(r'^\s*\d+ \d+ .+? gpu-phase ', line) or
        re.match(r'^gpu-phase-(?:count|us|max-us) ', line)) + '\n')
    with (directory / 'gpu-ib-decoded.txt').open('w') as output:
        if not any(r['kind'] == 'ib' for r in records):
            output.write('No IB capture records. Inspect trace.txt and gpu-captures.json for faults/drops.\n')
            return
        if decoder is None:
            # This standalone crate has no dependencies; build once per run.
            target = directory / 'pm4-target'
            command = ['cargo', 'build', '--offline', '--manifest-path',
                       str(Path(repo) / 'graphics/pm4/Cargo.toml'), '--bin', 'pm4-list',
                       '--target-dir', str(target)]
            try:
                built = subprocess.run(command, capture_output=True, text=True, timeout=120)
                if built.returncode:
                    output.write('PM4 decoder build failed:\n' + built.stdout + built.stderr)
                    return
            except (OSError, subprocess.TimeoutExpired) as error:
                output.write(f'PM4 decoder unavailable: {error}\n')
                return
            decoder = target / 'debug/pm4-list'
        for record in manifest:
            if record['kind'] != 'ib':
                continue
            output.write(json.dumps(record, sort_keys=True) + '\n')
            output.flush()
            if not record['file']:
                output.write('No recovered bytes; capture unavailable.\n')
                continue
            try:
                result = subprocess.run([str(decoder), str(directory / record['file']),
                                         hex(record['address'])], stdout=output,
                                        stderr=subprocess.STDOUT, timeout=10)
                if result.returncode:
                    output.write(f'decoder-exit={result.returncode}\n')
            except (OSError, subprocess.TimeoutExpired) as error:
                output.write(f'decoder failed: {error}\n')
