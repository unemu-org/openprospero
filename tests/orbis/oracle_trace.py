#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Private amd64 oracle archives, retaining the existing lossless capture grammar."""
import argparse
import datetime
import hashlib
import json
import os
from pathlib import Path
import re
import sys

import capture_transport
import xlate_trace as xl
import m3t2_observer
import m3t3_observer

SCHEMA = 'orbis-native-oracle-1'
NATIVE = ('native1', 'native2')


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def executable(image):
    """Resolve an XL command label to its authored executable, never a mode."""
    return xl.SONY_COMMANDS.get(image, (image,))[0]


def native_capture(text):
    """Select original native records, without reconstructing observed payloads."""
    _, runs, errors = xl._parse(text)
    if any(key == (None, None) or key[1] in NATIVE for key in errors):
        raise ValueError('cannot archive malformed native capture')
    natives = {key: value for key, value in runs.items() if key[1] in NATIVE}
    if not natives:
        return None
    for image in {name for name, _ in natives} - {'xlate_bench'}:
        if any((image, mode) not in natives for mode in NATIVE):
            raise ValueError('incomplete native calibration pair')
    before, trace = text.split('XL-TRACE-BEGIN\n')
    trace, after = trace.split('XL-TRACE-END')
    # Real run.py captures put cleanup status after the trace. Synthetic and
    # older captures may put it before it; xl._parse validates uniqueness in
    # both places before selection. Keep the original metadata either way.
    metadata = before + after
    head = [line for line in metadata.splitlines() if re.fullmatch(
        r'xl-(?:v3=[01]|waited=\d+|dtrace-rc=\d+|cleanup-rc=\d+)|xl-layout \d+ \d+|XL-M3-SYMBOL .*', line)]
    for name, mode in natives:
        pattern = (rf'^(?:xl-m3-observer-rc=\d+\n)?XL-PID {name} {mode} \d+\n'
                   rf'XL-OUT-BEGIN {name} {mode}\n[\s\S]*?^XL-OUT-END {name} {mode}\n'
                   rf'XL-STATUS {name} {mode} \d+\n')
        blocks = re.findall(pattern, metadata, re.M)
        if len(blocks) != 1:
            raise ValueError('incomplete native output block')
        head.append(blocks[0].rstrip('\n'))
        head.extend(line for line in metadata.splitlines()
                    if line.startswith(f'XL-RSS {name} {mode} '))
    pids = {str(r.pid) for r in natives.values()}
    rows = [line for line in trace.splitlines() if line.split() and line.split()[0] in pids]
    result = '\n'.join([*head, 'XL-TRACE-BEGIN', 'XL-READY', *rows, 'XL-TRACE-END', ''])
    _, selected, errors = xl._parse(result)
    if errors or set(selected) != set(natives):
        raise ValueError('incomplete native trace selection')
    return result


def frames(raw):
    """Read packed or typed results.log frames; never accept an unfinished frame."""
    text = raw.decode('utf-8', 'strict').replace('\r', '')
    seen = set()
    pending = None
    # Scan once: a full check.sh gate has hundreds of frames and a large XL
    # trace. Searching that whole log again for each frame is quadratic.
    for marker in re.finditer(r'^F3-([a-f0-9]+)-STEP-(\d+)-(BEGIN|END)$', text, re.M):
        key = marker[1], marker[2]
        if marker[3] == 'BEGIN':
            if pending is not None:
                raise ValueError('incomplete result frame')
            if key in seen:
                raise ValueError('duplicate result frame')
            seen.add(key)
            pending = key, marker.end() + 1
            continue
        if pending is None or pending[0] != key:
            raise ValueError('unmatched result frame end')
        body = text[pending[1]:marker.start()].removesuffix('\n')
        pending = None
        if body.startswith(capture_transport.MAGIC + '\n'):
            body = capture_transport.decode(body).decode('utf-8', 'strict').replace('\r', '')
        yield body
    if pending is not None:
        raise ValueError('incomplete result frame')


def historical_binding(run_dir):
    """Check a preserved M3t-3 binding against its run, not today's sources.

    validate_binding is for launching a new VM with current sources. An archive
    instead retains the historical identities already sealed into each capture.
    """
    path = run_dir / 'm3t3-evidence.json'
    if not path.exists():
        return None
    evidence = m3t3_observer.decode(path.read_text())
    guest = run_dir / 'extra/root/orbis'
    def need(ok, reason):
        if not ok:
            raise ValueError('historical M3t-3 binding: ' + reason)
    for key in ('source', 'pin', 'fixtures', 'observer', 'public_plan'):
        need(isinstance(evidence.get(key), str) and
             m3t3_observer.HASH.fullmatch(evidence[key]), 'invalid identity ' + key)
    need(evidence['binaries'] == m3t3_observer.binary_hashes(run_dir), 'runtime/libkernel identity')
    need(evidence['fixtures'] == sha(guest / 'm3t3-fixtures.json'), 'fixture manifest hash')
    fixture = json.loads((run_dir / 'payloads.json').read_text())['m3t3_fixtures']
    need(fixture == json.loads((guest / 'm3t3-fixtures.json').read_text()), 'fixture manifests differ')
    inventory = {name: row['sha256'] for name, row in fixture['destinations'].items()
                 if name in m3t3_observer.fixtures.CORE_ARTIFACTS and row['sha256']}
    need(fixture['xi_version'] == 5 and fixture['observer_sha256'] == evidence['observer'],
         'fixture/observer identity')
    need(inventory == evidence['artifacts'], 'fixture inventory')
    need(set(evidence['plumbing']) == {'m3t3-observer.d', 'm3t3-run.sh', 'm3t3_reaper'},
         'observer plumbing inventory')
    for name, digest in {**inventory, **evidence['plumbing']}.items():
        need(re.fullmatch(r'[a-zA-Z0-9_.-]+', name) is not None, 'invalid artifact name')
        need(sha(guest / name) == digest, 'fixture/plumbing artifact hash')
    if evidence['public_plan'] != '0' * 64:
        need(evidence['public_delta'] == sha(guest / 'm3t3-public.delta'), 'public delta hash')
    return evidence


def record(run_dir, accel, revision):
    """Record native legs from an existing private amd64 run."""
    run_dir = Path(run_dir)
    captures = {}
    artifacts = {}
    binding = historical_binding(run_dir)
    runtime = (run_dir / 'extra/root/orbis/orbis-xlate').read_bytes()
    if runtime[:4] != b'\x7fELF' or runtime[18:20] != b'\x3e\x00':
        raise ValueError('oracle recording requires an amd64 translator artifact')
    for body in frames((run_dir / 'results.log').read_bytes()):
        entry = native_leg(body)
        if entry is not None:
            key, image, expected = entry
            if expected is not None and binding is not None:
                if any(expected[k] != binding[k] for k in
                       ('source', 'pin', 'fixtures', 'observer', 'artifacts', 'public_plan')):
                    raise ValueError('native M3t-3 capture differs from historical binding')
                header = m3t3_observer.decode(body.splitlines()[0].removeprefix('M3T3-CAPTURE 1 '))
                if header['runtime'] != binding['binaries']['runtime']:
                    raise ValueError('native M3t-3 runtime differs from historical binding')
            if key in captures:
                raise ValueError('duplicate native capture')
            captures[key] = capture_transport.encode(body.encode())
            artifacts[image] = sha(run_dir / 'extra/root/orbis' / executable(image))
            if artifacts[image] != observer_artifact(body, image):
                raise ValueError('native observer artifact differs from preserved run directory')
            continue
        if not re.search(r'^XL-PID ', body, re.M):
            continue
        baseline = native_capture(body)
        if baseline is None:
            continue
        _, runs, _ = xl._parse(baseline)
        envelope = capture_transport.encode(baseline.encode())
        for image in dict.fromkeys(name for name, mode in runs if mode == "native2"):
            # The regular raw group is one large capture; keep it whole under
            # each key so real PID/TID/stream relationships stay intact.
            if image in captures:
                raise ValueError('duplicate native image capture')
            captures[image] = envelope
            artifacts[image] = sha(run_dir / 'extra/root/orbis' / executable(image))
    if not captures:
        raise ValueError('no complete native captures in results.log')
    return dict(schema=SCHEMA, arch='amd64', accel=accel, revision=revision,
                recorded_at=datetime.datetime.now(datetime.timezone.utc).isoformat(),
                artifacts=artifacts, captures=captures)


def leg_key(group, image, tier, arguments=()):
    return ':'.join((group, image, tier, *arguments))


def native_leg(body):
    """Identify native observer captures and validate through the same oracles."""
    if body.startswith('M3T2-CAPTURE '):
        header = body.splitlines()[0].split()
        if len(header) == 13 and header[5] != 'native':
            return None
        c = m3t2_observer.Capture(body)
        core = m3t2_observer.verdict(body, c.image)
        if core.core_success is not True:
            raise ValueError('invalid M3t-2 native capture')
        return leg_key('m3t2', c.image, c.tier), c.image, None
    if body.startswith('M3T3-CAPTURE '):
        header = m3t3_observer.decode(body.splitlines()[0].removeprefix('M3T3-CAPTURE 1 '))
        if header['tier'] != 'native':
            return None
        expected = {k: header[k] for k in ('source', 'pin', 'fixtures', 'observer', 'artifacts',
                                          'public_plan', 'image', 'tier', 'arguments')}
        ok, _ = m3t3_observer.verdict(body, header['image'], expected)
        if not ok:
            raise ValueError('invalid M3t-3 native capture')
        return leg_key('m3t3', header['image'], header['tier'], header['arguments']), header['image'], expected
    return None


def observer_artifact(body, image):
    if body.startswith('M3T2-CAPTURE '):
        return m3t2_observer.Capture(body).image_hash
    header = m3t3_observer.decode(body.splitlines()[0].removeprefix('M3T3-CAPTURE 1 '))
    return header['artifacts'][image]


class Oracle:
    def __init__(self, path=None, *, data=None):
        self.data = None
        if path is not None and data is not None:
            raise ValueError('supply an oracle path or data, not both')
        if path is None and data is None:
            return
        self.data = data if data is not None else json.loads(Path(path).read_text())
        d = self.data
        if (d.get('schema') != SCHEMA or d.get('arch') != 'amd64' or
                d.get('accel') not in ('kvm', 'tcg') or not d.get('revision') or
                not d.get('recorded_at') or not isinstance(d.get('captures'), dict) or
                not isinstance(d.get('artifacts'), dict) or
                {k.split(':')[1] if ':' in k else k for k in d['captures']} != set(d['artifacts'])):
            raise ValueError('invalid amd64 oracle archive metadata')
        for name, digest in d['artifacts'].items():
            if re.fullmatch(r'[a-zA-Z0-9_]+', name) is None or re.fullmatch('[a-f0-9]{64}', digest) is None:
                raise ValueError('invalid oracle artifact identity')
        self.decoded = {}
        self.expected = {}
        for image, envelope in d['captures'].items():
            body = capture_transport.decode(envelope).decode('utf-8', 'strict')
            if ':' in image:
                entry = native_leg(body)
                if entry is None or entry[0] != image:
                    raise ValueError('native observer capture identity mismatch')
                if d['artifacts'][entry[1]] != observer_artifact(body, entry[1]):
                    raise ValueError('native observer artifact binding mismatch')
                self.expected[image] = entry[2]
                self.decoded[image] = body
                continue
            _, runs, errors = xl._parse(body)
            if (errors or not runs or any(mode not in NATIVE for _, mode in runs) or
                    (image, 'native1') not in runs or (image, 'native2') not in runs):
                raise ValueError('invalid native-only oracle capture')
            self.decoded[image] = body

    def get(self, image, guest_dir):
        if self.data is None:
            return None, 'no --oracle supplied; no stored amd64 oracle for ' + image + '; native calibration/comparison requires recorded amd64 evidence'
        if image not in self.data['captures']:
            return None, 'supplied archive has no stored amd64 oracle for ' + image
        if not (Path(guest_dir) / executable(image)).is_file():
            return None, 'stored oracle cannot bind an unstaged authored artifact: ' + image
        if sha(Path(guest_dir) / executable(image)) != self.data['artifacts'][image]:
            return None, 'stored amd64 oracle artifact SHA256 differs for ' + image
        # A group capture can contain other native fixtures. Keep only this
        # image at the parsed-object boundary when replaying it.
        return self.decoded[image], None


    def get_leg(self, group, image, tier, arguments, guest_dir):
        key = leg_key(group, image, tier, arguments)
        if self.data is None:
            return None, None, 'no --oracle supplied; no stored amd64 oracle for ' + key
        if key not in self.decoded:
            return None, None, 'supplied archive has no stored amd64 oracle for ' + key
        if not (Path(guest_dir) / executable(image)).is_file():
            return None, None, 'stored oracle cannot bind an unstaged authored artifact: ' + image
        if sha(Path(guest_dir) / executable(image)) != self.data['artifacts'][image]:
            return None, None, 'stored amd64 oracle artifact SHA256 differs for ' + image
        return self.decoded[key], self.expected[key], None


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--run', required=True, help='existing private amd64 run directory')
    ap.add_argument('--accel', required=True, choices=('kvm', 'tcg'))
    ap.add_argument('--revision', required=True, help='revision actually used for the recorded run')
    ap.add_argument('--out', required=True, help='new private oracle JSON outside the checkout')
    a = ap.parse_args(argv)
    out = Path(a.out).resolve()
    root = Path(__file__).resolve().parents[2]
    base = Path.home() / 'src/orbkit-dev'
    blocked = (root, base / '.worktrees', base / 'freebsd-src', base / 'obj', base / 'openprospero')
    if any(out == p or out.is_relative_to(p) for p in blocked):
        ap.error('oracle archive must be outside source, worktrees and shared objects')
    try:
        data = record(a.run, a.accel, a.revision)
    except (ValueError, RuntimeError, KeyError, TypeError, OSError):
        ap.error('cannot record native oracle: invalid evidence or artifact binding; inspect the private source run')
    with os.fdopen(os.open(out, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), 'w') as f:
        json.dump(data, f, indent=2)
        f.write('\n')
    return 0


if __name__ == '__main__':
    sys.exit(main())
