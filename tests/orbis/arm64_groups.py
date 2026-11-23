#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""S32 A2 translated-group runner. All execution is explicit supervisor work.

--plan-only is host-only. Normal preparation builds in a private source snapshot;
boot uses run.sh --arch arm64 and sealed captures on a dedicated virtio port.
"""
import argparse
import contextlib
import io
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import platform
import re
import selectors
import shlex
import signal
import subprocess
import sys
import time

import capture_transport
import m3t1_fixtures
import m3t2_observer
import m3t3_observer
import oracle_trace
import run as harness
import xlate_trace as xl

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'tools/s32'))
import a1_hvf

PUBLIC = 'public/original-library legs require staged private firmware; A2 stages authored raw fixtures only'


def selection(selectors_):
    # Use the established group/image alias and dependency closure.
    with contextlib.redirect_stdout(io.StringIO()):
        master = harness.make_plan({'self': {'refused': {}}, 'title': {'staged': True}})
    selected = harness.select_groups(selectors_ or ['xlate', 'm3t2', 'm3t3'], master, [],
                                     xlate_extra=('xlate_rfork_mem',))
    unsupported = selected - {'setup', 'xlate', 'm3t2', 'm3t3'}
    if unsupported:
        raise ValueError('arm64 translated runner does not support groups: ' + ', '.join(sorted(unsupported)))
    return selected


def plan(selectors_):
    selected = selection(selectors_)
    rows = []
    def add(group, image, command=None, reason=None, timeout=2400, **extra):
        rows.append(dict(id=len(rows), group=group, image=image, command=command,
                         reason=reason, timeout=timeout, **extra))
    if 'xlate' in selected:
        focus = selected.xlate_images
        wanted = lambda n: focus is None or n in focus
        add('xlate', 'smoke', xl.SMOKE, timeout=120)
        for image in xl.FIXTURES:
            if not wanted(image):
                continue
            reason = ('fixture asserts the amd64 translator reservation layout; arm64 host reservations are above the guest span'
                      if image in ('xlate_band_exec', 'xlate_hole_exec', 'xlate_va') else None)
            add('xlate', image, None if reason else xl.raw_command(
                [image], selftest=image == 'xlate_min', bench=False, native=False), reason)
        if wanted('xlate_rfork_mem'):
            add('m3t4', 'xlate_rfork_mem', a1_hvf.fixture_command(['xlate_rfork_mem']), timeout=180)
        if wanted('xlate_bench'):
            add('xlate', 'xlate_bench', reason='benchmark requires a contemporaneous native timing leg; arm64 has no native Sony execution')
        for image in xl.SONY_IMAGES:
            if wanted(image):
                add('xlate', image, reason=PUBLIC)
        for image in xl.M3_IMAGES:
            if not wanted(image):
                continue
            reason = (PUBLIC if image.endswith('_public') else
                      'fatal-site witness reads an amd64 host trapframe; no arm64 equivalent witness is established'
                      if xl._m3_cells(image)[0].fatal_signal == 11 else None)
            add('m3t1', image, None if reason else xl.m3_command(image, native=False), reason,
                timeout=xl.m3_budget(image) + 120)
        if focus is None:
            add('m3t1', 'complete-raw-public-exact-state-matrix', reason=
                'partial arm64 matrix: public and amd64 fatal-site witness legs are NOT EXERCISED')
    if 'm3t2' in selected:
        for image in m3t2_observer.AUTOMATIC_IMAGES:
            tiers = ('native', 'interpreter', 'block', 'region')
            if image.removesuffix('_public') == 'xlate_suspend_exact':
                tiers += ('chain',)
            if image.removesuffix('_public') == 'xlate_suspend_rep':
                tiers += ('helper',)
            if image.removesuffix('_public') == 'xlate_suspend_compile':
                tiers += ('compile-deferral',)
            for tier in tiers:
                reason = ('arm64 cannot execute native Sony calibration; stored amd64 capture required'
                          if tier == 'native' else m3t2_observer.SIMPLIFY_GAP
                          if tier not in m3t2_observer.CORE_TIERS else PUBLIC
                          if image.endswith('_public') or image == 'thread_suspend' else None)
                add('m3t2', image, None if reason else m3t2_observer.command(image, tier),
                    reason, tier=tier, replay=tier == 'native',
                    timeout=m3t2_observer.budget(image) + 120)
        add('m3t2', 'controlled-drivers', reason='independent actual-boundary rendezvous/driver capture is required')
        add('m3t2', 'full-original-suite', reason=m3t2_observer.DEPENDENCY + '; ' + PUBLIC)
    if 'm3t3' in selected:
        f = m3t3_observer.fixtures
        for image in dict.fromkeys(c.image for c in f.CELLS):
            for args in dict.fromkeys(c.arguments for c in f.CELLS if c.image == image):
                for tier in f.ALL_TIERS:
                    reason = (f.DEFERRED if not f.leg_required(image, tier, args) else
                              'arm64 cannot execute native Sony calibration; stored amd64 capture required'
                              if tier == 'native' else
                              'default exec matrix explicitly executes a native Sony oracle destination; arm64 refuses that destination'
                              if image == 'xlate_fork_exec' and args != ('unselected',) else None)
                    # Command construction needs fresh artifact bindings after staging.
                    add('m3t3', image, reason=reason, tier=tier, arguments=list(args),
                        pending=reason is None, replay=tier == 'native' and f.leg_required(image, tier, args), timeout=2520)
        for obligation in f.ORIGINAL_OBLIGATIONS:
            add('m3t3', 'original-' + obligation, reason=PUBLIC + '; original lifecycle observer/driver evidence required')
        add('m3t3', 'external-drivers', reason='timed fault/child-rebuild-failure drivers and public callback dispatch remain deferred M3t-3b')
        add('m3t3', 'full-original-suite', reason='Simplify (2026-11-08): original lifecycle suite and private public-library coverage remain accepted gaps')
    return rows


def private_output(path):
    out = Path(path).expanduser().resolve()
    base = Path.home() / 'src/orbkit-dev'
    blocked = [ROOT, base / '.worktrees', base / 'freebsd-src', base / 'obj', base / 'openprospero',
               Path('/Volumes/Dane/orbkit-dev/obj'), Path(os.environ.get('X86JIT_DIR', str(Path.home() / 'src/unemu-org/x86jit-pins/49de806'))).resolve()]
    if any(out == p or out.is_relative_to(p) for p in blocked):
        raise ValueError('output must be outside source, worktrees and shared objects')
    if out.exists() and any(out.iterdir()):
        raise ValueError('output directory must be fresh and empty')
    out.mkdir(mode=0o700, parents=True, exist_ok=True)
    out.chmod(0o700)
    return out


def environment(environ, out):
    env = dict(environ)
    accel = env.get('A1_ACCEL', 'hvf')
    if accel != 'hvf':
        raise ValueError('A2 requires A1_ACCEL=hvf (FullTso in software)')
    for name in ('RESULTS', 'RESULTS_CONTROL', 'RETAIL_FIRMWARE', 'OP_PIN_OVERRIDE', 'PERSIST', 'MEM'):
        env.pop(name, None)
    env.update(ACCEL=accel, CPU='host', SMP='8',
               RESULTS=str(out / 'results.log'),
               TMPDIR=str(out / 'tmp'), CARGO_TARGET_DIR=str(out / 'cargo-target'),
               IMAGE_EXTRA=str(out / 'extra'), IMAGE=str(out / 'image/openprospero.qcow2'),
               JOBS=env.get('JOBS', '4'))
    return env


def commands(source, out):
    return dict(kernel=[str(source / 'tools/build/build.sh'), '--arch', 'arm64', 'kernel'],
                stage=[sys.executable, str(source / 'tests/orbis/arm64_groups.py'), '--stage-only', '--out', str(out)],
                image=[str(source / 'tools/build/mkimage.sh'), '--arch', 'arm64', str(out / 'image')],
                boot=[str(source / 'tools/qemu/run.sh'), '--arch', 'arm64'])


def stage(out):
    """Only in the supervisor's private snapshot; the worker never invokes this."""
    import build
    rows = json.loads((out / 'arm64-plan.json').read_text())
    guest = out / 'extra/root/orbis'
    guest.mkdir(parents=True)
    obj = out / 'fixture-obj'
    obj.mkdir()
    cc, lld = (str(Path(build.llvm_bin()) / n) for n in ('clang', 'ld.lld'))
    needed = {r['image'] for r in rows if r['command'] or r.get('pending')}
    runtime = guest / 'orbis-xlate'
    subprocess.run([str(ROOT / 'runtime/orbis-xlate/build.sh'), '--arch', 'arm64', '--out', str(runtime)], check=True)
    if 'xlate_rfork_mem' in needed:
        a1_hvf.stage_fixtures(['xlate_rfork_mem'], guest, obj)
        (guest / 'a1.d').write_text(a1_hvf.DTRACE)
    for name in needed & xl.FIXTURES.keys():
        exe = build.build_image(cc, lld, name, [str(ROOT / 'tests/orbis/images' / (name + '.S'))], str(obj))
        Path(exe).replace(guest / name)
    build.build_m3t1_signal_fixtures(cc, lld, '', str(obj), str(guest), wanted=lambda n: n in needed)
    if 'signal_frame' in needed:
        exe = build.build_image(cc, lld, 'signal_frame', [str(ROOT / 'tests/orbis/images' / n)
                               for n in ('sce_crt.S', 'signal_frame.c')], str(obj))
        Path(exe).replace(guest / 'signal_frame')
    build.stage_m3t1_witnesses(str(guest))
    # Native replay is bound to freshly built authored x86 fixtures too.
    for name, (source, extras, defines) in m3t2_observer.fixtures.IMAGES.items():
        if not any(r['group'] == 'm3t2' for r in rows):
            break
        units = ('sce_crt.S', source + '.c', *m3t2_observer.fixtures.SUPPORT, *extras)
        exe = build.build_image(cc, lld, name, [str(ROOT / 'tests/orbis/images' / u) for u in units], str(obj), defines)
        Path(exe).replace(guest / name)
    if any(r['group'] == 'm3t2' for r in rows):
        for unit in ('observer.d', 'run.sh', 'profile'):
            target = guest / ('m3t2-' + unit)
            target.write_bytes((ROOT / 'tests/orbis/m3t2' / unit).read_bytes())
            target.chmod(0o755 if unit == 'profile' else 0o644)
    if any(r.get('pending') for r in rows):
        f = m3t3_observer.fixtures
        for name, (source, extras, defines) in f.RAW_IMAGES.items():
            units = ('sce_crt.S', source, *f.SUPPORT, *extras)
            exe = build.build_image(cc, lld, name, [str(ROOT / 'tests/orbis/images' / u) for u in units], str(obj), defines)
            Path(exe).replace(guest / name)
        (guest / 'xlate_fork_invalid').write_bytes(f.INVALID_CONTENT)
        # The native reaper is a FreeBSD host helper, not a native Sony leg.
        flags = [v for v in build.IMAGE_CFLAGS if v != '-mno-red-zone']
        flags[1] = 'aarch64-unknown-freebsd'
        objects = []
        for unit in ('native_arm64_crt.S', 'm3t3_reaper.c'):
            target = obj / (unit + '.o')
            shim = ['-include', str(ROOT / 'tests/orbis/images/freebsd_arm64_test.h')] if unit.endswith('.c') else []
            subprocess.run([cc, *flags, *shim, '-c', str(ROOT / 'tests/orbis/images' / unit), '-o', str(target)], check=True)
            objects.append(str(target))
        subprocess.run([lld, '-static', '-nostdlib', '--no-dynamic-linker', '--build-id=none', '-z', 'noexecstack',
                        '-e', '_start', *objects, '-o', str(guest / 'm3t3_reaper')], check=True)
        for unit in ('observer.d', 'run.sh'):
            (guest / ('m3t3-' + unit)).write_bytes((ROOT / 'tests/orbis/m3t3' / unit).read_bytes())
        artifacts = {n: oracle_trace.sha(guest / n) for n in f.CORE_ARTIFACTS if (guest / n).is_file()}
        header = dict(source=hashlib.sha256(b''.join((ROOT / 'tests/orbis/images' / n).read_bytes()
                          for n in (*f.SOURCE_FILES, 'freebsd_arm64_test.h', 'native_arm64_crt.S'))).hexdigest(),
                      pin=oracle_trace.sha(ROOT / 'tools/pins'), fixtures=hashlib.sha256(json.dumps(artifacts, sort_keys=True).encode()).hexdigest(),
                      observer=m3t3_observer.bundle_hash(), artifacts=artifacts, public_plan='0'*64,
                      binaries={'runtime': oracle_trace.sha(runtime)},
                      plumbing={n: oracle_trace.sha(guest / n) for n in ('m3t3-run.sh', 'm3t3-observer.d', 'm3t3_reaper')})
        for row in rows:
            if row.get('pending'):
                row['expected'] = {k: v for k, v in header.items() if k not in ('binaries', 'plumbing')}
                row['expected'].update(image=row['image'], tier=row['tier'], arguments=row['arguments'])
                row['command'] = m3t3_observer.command(row['image'], row['tier'], header, tuple(row['arguments']))
                # Never install a native Sony destination, even in refusal legs.
                # The run script unconditionally lists it for these exec cases;
                # those legs cannot run until that driver supports a strict arm64 plan.
                if row['image'] == 'xlate_fork_exec' and row['arguments'] != ['unselected']:
                    row['command'] = None
                    row['reason'] = 'exec driver installs a native-oracle Sony destination; requires an arm64-specific destination plan'
    for p in guest.iterdir():
        if p.is_file() and not p.suffix in ('.d', '.sh'):
            p.chmod(0o755)
    nonce = os.urandom(8).hex()
    script = guest_script(rows, nonce)
    etc = out / 'extra/etc'
    etc.mkdir(parents=True)
    (etc / 'rc.local').write_text(script)
    (out / 'arm64-plan.json').write_text(json.dumps(rows, indent=2) + '\n')
    (out / 'arm64-nonce').write_text(nonce)


def guest_script(rows, nonce):
    setup = r'''#!/bin/sh
exec > /dev/console 2>&1
set -eu
trap 'echo A2-JOB-FAILED; /sbin/poweroff' EXIT
[ "$(sysctl -n hw.machine_arch)" = aarch64 ]
[ "$(sysctl -n debug.sce_xlate.exec_strict)" = 1 ]
if sysctl debug.sce_xlate.exec_strict=0 >/dev/null 2>&1; then exit 1; fi
kldstat -n orbis >/dev/null
# Built into OPENPROSPERO_ARM64; allow an older modular kernel too. Never
# create a regular file at this path or fall back to the system console.
kldstat -m virtio_pci/virtio_console >/dev/null 2>&1 || kldload -n virtio_console
a2_wait=0
while [ ! -c /dev/ttyV0.1 ]; do
    [ "$a2_wait" -lt 30 ] || exit 1
    sleep 1; a2_wait=$((a2_wait+1))
done
exec 3> /dev/ttyV0.1
stty -f /dev/ttyV0.1 raw -echo -ixon -ixoff clocal
kldload -n dtraceall systrace_orbis sdt
mkdir -p /jails/sony
mount -t nullfs / /jails/sony
mount -t devfs devfs /jails/sony/dev
jail -c name=sony path=/jails/sony host.hostname=a2 persist securelevel=3
cd /root/orbis
# A failed payload must still reach gzip/sealing and the existing verdict.
set +e
'''
    for row in rows:
        if row['command']:
            bounded = f"timeout -k 20 {row['timeout'] - 30} sh -c " + shlex.quote(row['command'])
            # Frames go to the results channel; fixtures never inherit it.
            setup += '{ ' + harness.framed_command(bounded, row['id'], nonce, capture=True) + '; } >&3 3>&-\n'
    return setup + f"echo A2-{nonce}-JOB-DONE >&3\nexec 3>&-\ntrap - EXIT\n/sbin/poweroff\n"


def boot(command, env, out, timeout):
    # Drain PL011 throughout so a full console pipe cannot stall the guest.
    # QEMU independently writes the virtio port to RESULTS; no console fallback.
    proc = subprocess.Popen(command, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, start_new_session=True)
    sel = selectors.DefaultSelector()
    sel.register(proc.stdout, selectors.EVENT_READ)
    deadline = time.monotonic() + timeout
    raw = bytearray()
    try:
        with (out / 'console.log').open('wb') as log:
            while time.monotonic() < deadline:
                if sel.select(min(1, max(0, deadline-time.monotonic()))):
                    chunk = os.read(proc.stdout.fileno(), 65536)
                    if not chunk:
                        break
                    raw.extend(chunk)
                    log.write(chunk)
                elif proc.poll() is not None:
                    break
            else:
                raise TimeoutError('arm64 serial deadline exceeded')
        proc.wait(timeout=30)
        if proc.returncode:
            raise RuntimeError('arm64 QEMU exited unsuccessfully')
    finally:
        sel.close()
        if proc.poll() is None:
            os.killpg(proc.pid, signal.SIGTERM)
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait()
        proc.stdout.close()
    return (out / 'results.log').read_bytes(), bytes(raw)


def decode_console_capture(body):
    """Historical PL011 replay only: permit syslog outside one strict seal."""
    lines = body.splitlines(keepends=True)
    starts = [i for i, line in enumerate(lines) if line.rstrip('\n') == capture_transport.MAGIC]
    ends = [i for i, line in enumerate(lines) if line.rstrip('\n') == capture_transport.END]
    if len(starts) != 1 or len(ends) != 1 or starts[0] >= ends[0]:
        raise capture_transport.CaptureError('missing or duplicate compressed envelope on PL011')
    start, end = starts[0], ends[0]
    if any(line.strip() and not harness.SYSLOG_COPY.match(line)
           for line in lines[:start] + lines[end + 1:]):
        raise capture_transport.CaptureError('unexpected console output outside compressed envelope')
    return capture_transport.decode(''.join(lines[start:end + 1]))


def evaluate(rows, raw, nonce, out, oracle, *, console=b'', legacy_console=False):
    text = raw.decode('utf-8', 'replace').replace('\r', '')
    console_text = (raw if legacy_console else console).decode('utf-8', 'replace')
    results = []
    guest = out / 'extra/root/orbis'
    def result(row, status, reason, suffix=''):
        name = '/'.join(str(row.get(k, '')) for k in ('group', 'image', 'tier')).rstrip('/') + suffix
        results.append(dict(name=name, status=status, reason=reason))
        print(f'{status} {name}: {reason}')
    if text.splitlines().count(f'A2-{nonce}-JOB-DONE') != 1 or re.search(r'panic:|KDB: enter:|A2-JOB-FAILED', console_text):
        result(dict(group='arm64', image='boot'), 'FAIL', 'missing job completion or kernel panic; inspect private console.log')
    for row in rows:
        # Apply today's acceptance to saved plans too. Strict decoders remain
        # available for later experiments, but excluded tiers earn no verdict.
        if row['group'] in ('m3t2', 'm3t3') and row.get('tier') and row['tier'] not in m3t2_observer.CORE_TIERS:
            result(row, 'NOT EXERCISED', m3t2_observer.SIMPLIFY_GAP
                   if row['group'] == 'm3t2' else m3t3_observer.fixtures.DEFERRED)
            continue
        if row.get('replay'):
            try:
                baseline, expected, reason = oracle.get_leg(row['group'], row['image'], row['tier'], row.get('arguments', []), guest)
                if baseline is None:
                    result(row, 'NOT EXERCISED', reason)
                else:
                    (out / f"oracle-{row['id']}.txt").write_text(baseline)
                    if row['group'] == 'm3t2':
                        core = m3t2_observer.verdict(baseline, row['image'])
                        result(row, core.status, 'replayed amd64 native leg: ' + core.detail)
                    else:
                        ok, detail = m3t3_observer.verdict(baseline, row['image'], expected)
                        result(row, 'NOT EXERCISED' if ok is None else 'PASS' if ok else 'FAIL',
                               'replayed amd64 native leg: ' + detail)
            except (ValueError, RuntimeError, OSError, KeyError, TypeError):
                result(row, 'FAIL', 'invalid native observer replay')
            continue
        if not row['command']:
            result(row, 'NOT EXERCISED', row['reason'])
            continue
        try:
            n = row['id']
            phase = 'sealed results capture'
            if text.splitlines().count(f'F3-{nonce}-STEP-{n}-BEGIN') != 1 or text.splitlines().count(f'F3-{nonce}-STEP-{n}-END') != 1:
                raise capture_transport.CaptureError('missing or duplicate sealed frame on results port')
            body = harness.step_frame(raw, n, nonce)
            # step_frame removes the separator before STEP-END. Legacy
            # console replay is explicit; live results accept no chatter.
            capture = (decode_console_capture(body) if legacy_console
                       else capture_transport.decode(body))
            private = out / f'capture-{n}.txt'
            private.write_bytes(capture)
            phase = 'translated evidence'
            body = (a1_hvf.decode_fixture_capture(capture) if row['group'] == 'm3t4'
                    else capture.decode('utf-8', 'strict')).replace('\r', '')
            if row['image'] == 'smoke':
                ok = harness.rc_of(body).get('xl-smoke-rc') == 0 and 'orbis-xlate smoke: jit ok' in body.splitlines()
                result(row, 'PASS' if ok else 'FAIL', 'static FreeBSD translator JIT smoke')
            elif row['group'] in ('xlate', 'm3t1'):
                if row['group'] == 'xlate':
                    ok, detail = xl.verdict(body, check='translated', fixtures=[row['image']], arch='arm64')
                    result(row, 'PASS' if ok else 'FAIL', detail, '/translated')
                    ok, detail = xl.verdict(body, check='proof', fixtures=[row['image']], arch='arm64')
                    result(row, 'PASS' if ok else 'FAIL', detail, '/runtime-proof')
                    ok, detail = xl.verdict(body, check='census', fixtures=[row['image']], arch='arm64')
                    result(row, 'PASS' if ok else 'FAIL', detail, '/census')
                    if row['image'] == 'xlate_min':
                        ok, detail = xl.verdict(body, check='selftest-local', arch='arm64')
                        result(row, 'PASS' if ok else 'FAIL', detail, '/selftest-local')
                else:
                    cells = []
                    _, detail = xl.m3_verdict(body, row['image'], arch='arm64',
                                            translated_only=True, cell_results=cells)
                    for cell in cells:
                        result(row, cell['status'], '; '.join(cell['reasons']) or
                               'translated delivery, exact state and tier proof checked',
                               '/translated/' + '/'.join(cell[k] for k in ('fixture', 'cell', 'tier')))
                    (out / f'verdict-{n}-translated.txt').write_text(detail + '\n')
                phase = 'native oracle replay'
                baseline, reason = oracle.get(row['image'], guest)
                if row['group'] == 'xlate':
                    for check in ('calibration', row['image'], *(['selftest'] if row['image'] == 'xlate_min' else [])):
                        if baseline is None:
                            result(row, 'NOT EXERCISED', reason, '/' + check)
                        else:
                            ok, detail = xl.verdict(body, check=check, fixtures=[row['image']], arch='arm64', oracle=baseline)
                            result(row, 'PASS' if ok else 'FAIL', 'replayed amd64 oracle: ' + detail, '/' + check)
                else:
                    if baseline is None:
                        result(row, 'NOT EXERCISED', reason, '/native-comparison')
                    else:
                        ok, detail = xl.m3_verdict(body, row['image'], arch='arm64', oracle=baseline)
                        result(row, 'PASS' if ok else 'FAIL', detail, '/native-comparison')
                        (out / f'verdict-{n}.txt').write_text(detail + '\n')
            elif row['group'] == 'm3t2':
                core = m3t2_observer.verdict(body, row['image'])
                result(row, core.status, core.detail)
            elif row['group'] == 'm3t4':
                args = a1_hvf.parse_fixture(body, row['image'])
                try:
                    detail = a1_hvf.check_fixture(row['image'], *args)
                except ValueError as error:
                    result(row, 'FAIL', str(error))
                else:
                    result(row, 'PASS', detail)
            else:
                ok, detail = m3t3_observer.verdict(body, row['image'], row['expected'])
                result(row, 'NOT EXERCISED' if ok is None else 'PASS' if ok else 'FAIL', detail)
        except (ValueError, RuntimeError, KeyError, TypeError, UnicodeError, OSError) as error:
            diagnostic = f'error-{row["id"]}.txt'
            (out / diagnostic).write_text(f'{phase}: {type(error).__name__}: {error}\n')
            reason = str(error) if isinstance(error, capture_transport.CaptureError) else 'invalid or missing evidence'
            result(row, 'FAIL', f'{phase}: {reason}; inspect private {diagnostic}')
    (out / 'checks.json').write_text(json.dumps(results, indent=2) + '\n')
    (out / 'checks.txt').write_text('\n'.join(f"{r['status']} {r['name']}: {r['reason']}" for r in results) + '\n')
    # arm64 translated groups are always a partial platform run, never the full gate.
    return 1 if any(r['status'] == 'FAIL' for r in results) else 5


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--out', required=True, help='fresh private output directory outside source/shared objects')
    ap.add_argument('--only', action='append', default=[], metavar='GROUP|IMAGE')
    ap.add_argument('--oracle', help='private amd64 oracle JSON from oracle_trace.py')
    ap.add_argument('--plan-only', action='store_true', help='host-only selection/command review; no builds or VM')
    ap.add_argument('--prepare-only', action='store_true', help='build and stage in private snapshot; no VM')
    ap.add_argument('--stage-only', action='store_true', help=argparse.SUPPRESS)
    ap.add_argument('--timeout', type=int, help='whole-VM serial deadline in seconds')
    a = ap.parse_args(argv)
    if a.stage_only:
        stage(Path(a.out))
        return 0
    try:
        oracle = oracle_trace.Oracle(a.oracle)
    except (ValueError, RuntimeError, OSError, KeyError, TypeError, AttributeError):
        ap.error('invalid private oracle archive; inspect the supplied file')
    try:
        rows = plan(a.only)
        out_path = Path(a.out).expanduser().resolve()
        env = environment(os.environ, out_path)
        out = private_output(a.out)
    except (ValueError, RuntimeError, OSError, KeyError, TypeError) as error:
        ap.error(str(error))
    os.umask(0o077)
    (out / 'tmp').mkdir()
    (out / 'arm64-plan.json').write_text(json.dumps(rows, indent=2) + '\n')
    (out / 'platform.json').write_text(json.dumps(dict(arch='arm64', accel='hvf', partial=True,
        selectors=a.only, oracle_sha256=oracle_trace.sha(a.oracle) if a.oracle else None), indent=2) + '\n')
    cmds = commands(out / 'source', out)
    (out / 'commands.json').write_text(json.dumps(dict(commands=cmds, environment={k: env[k] for k in
        ('ACCEL', 'CPU', 'SMP', 'RESULTS', 'IMAGE', 'IMAGE_EXTRA', 'TMPDIR', 'CARGO_TARGET_DIR')}), indent=2) + '\n')
    if a.plan_only:
        for row in rows:
            print(('NOT EXERCISED' if row['reason'] else 'PLANNED') + ' ' + row['group'] + '/' + row['image'] + ': ' + (row['reason'] or 'translated under plain HVF'))
        return 0
    if platform.system() != 'Darwin' or platform.machine() != 'arm64':
        ap.error('execution requires an arm64 Mac with HVF; --plan-only is host-only')
    # Snapshot all generated headers, fixture/runtime objects and x86jit links.
    spec = importlib.util.spec_from_file_location('a1_hvf', ROOT / 'tools/s32/a1_hvf.py')
    a1 = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(a1)
    a1.snapshot(ROOT, out / 'source')
    try:
        for phase in ('kernel', 'stage', 'image'):
            with (out / (phase + '.log')).open('wb') as log:
                subprocess.run(cmds[phase], env=env, stdout=log, stderr=subprocess.STDOUT, check=True)
        if a.prepare_only:
            return 0
        rows = json.loads((out / 'arm64-plan.json').read_text())
        env['MEM'] = os.environ.get('MEM', '8G')
        deadline = a.timeout or 900 + sum(r['timeout'] for r in rows if r['command'])
        raw, console = boot(cmds['boot'], env, out, deadline)
        return evaluate(rows, raw, (out / 'arm64-nonce').read_text(), out, oracle, console=console)
    except (OSError, RuntimeError, TimeoutError, subprocess.SubprocessError):
        print('FAIL arm64 supervisor job; inspect private build/console logs', file=sys.stderr)
        return 1


if __name__ == '__main__':
    sys.exit(main())
