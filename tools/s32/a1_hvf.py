#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""A1 own-fixture staging and bounded serial-console transport (stdlib only)."""
from pathlib import Path
import os
import selectors
import shutil
import signal
import struct
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'tests/orbis'))
import m3t1_fixtures as m3

THREADS = ('xlate_thr', 'xlate_thr_churn', 'xlate_thr_last')
PREFLIGHT = ('xlate_rfork_mem', *THREADS, 'xlate_sig_async', 'xlate_sig_wait')
DEFAULT = ('xlate_min', 'xlate_regs', 'xlate_rfork_mem', *THREADS, *[n for n in m3.IMAGES if '_shadow_' not in n])


def selection(names):
    if not names or len(set(names)) != len(names) or any(n not in DEFAULT for n in names):
        raise ValueError('select distinct own raw fixtures: ' + ', '.join(DEFAULT))
    # Regardless of input order, reach the smallest milestones first.
    return sorted(names, key=DEFAULT.index)


def snapshot(source, dest):
    # build.sh also reads runtime/policies (regmgr.toml), so snapshot all of runtime.
    # Library contracts cite their behaviour notes under docs/ (build.py checks them).
    for name in ('kernel', 'tools', 'config', 'contracts', 'tests', 'runtime', 'graphics/protocol', 'docs'):
        shutil.copytree(source / name, dest / name,
                        ignore=shutil.ignore_patterns('target', 'x86jit', '__pycache__', '.git'))
    # The snapshot has no .git; tests/experiments/host/stamp.cmake reads this
    # instead, with the same short HEAD and -dirty rule for tests/experiments.
    head = subprocess.run(['git', '-C', str(source), 'rev-parse', '--short', 'HEAD'],
                          check=True, capture_output=True, text=True).stdout.strip()
    dirty = subprocess.run(['git', '-C', str(source), 'status', '--porcelain',
                            '--untracked-files=all', '--', 'tests/experiments'],
                           check=True, capture_output=True, text=True).stdout
    (dest / '.op-source-commit').write_text(head + ('-dirty' if dirty else '') + '\n')


DTRACE = r'''#pragma D option quiet
#pragma D option bufsize=8m
#pragma D option switchrate=10hz
BEGIN { printf("A1-READY\n"); }
sce:xi::report { printf("A1-XI %d %u %u %u %u\n", pid, (uint64_t)arg0, (uint64_t)arg1, (uint64_t)arg2, (uint64_t)arg3); }
sce:xi::m3-context /arg1 == 1/ { printf("A1-417 %d\n", pid); }
sce:xi::m3-frame /arg4 == 1/ { printf("A1-FRAME %d\n", pid); }
sce:xi::m3-hostreturn { printf("A1-HOSTRETURN %d %d\n", pid, arg1); }
ERROR { printf("A1-TRACE-ERROR\n"); }
'''

GUEST = r'''#!/bin/sh
# Runs once through rc.local, after native init captured the static sysvec.
exec > /dev/console 2>&1
# rc prints 'Starting local daemons:' without a newline; frames must start a line.
echo
set -eu
trap 'echo "A1-JOB-FAIL setup"; /sbin/poweroff' EXIT
[ "$(sysctl -n hw.machine_arch)" = aarch64 ]
[ "$(sysctl -n debug.sce_xlate.exec_strict)" = 1 ]
# Both attempts must fail before any Sony execution can be selected.
if sysctl debug.sce_xlate.exec_strict=0 >/dev/null 2>&1; then exit 1; fi
kldload dtraceall
mkdir -p /jails/sony
mount -t nullfs / /jails/sony
mount -t devfs devfs /jails/sony/dev
jail -c name=sony path=/jails/sony host.hostname=a1 persist securelevel=3
sysctl debug.sce_xlate.translator=/root/orbis/orbis-xlate >/dev/null
sysctl debug.sce_xlate.guest_signals=1 debug.sce_xlate.start_flags=0 >/dev/null
while read -r fixture; do
    row=$(printf 'translated\t/jails/sony/root/orbis/%s' "$fixture")
    sysctl "debug.sce_xlate.exec_manifest=$row" >/dev/null
    rm -f /tmp/a1.trace /tmp/a1.trace.err
    dtrace -s /root/orbis/a1.d -o /tmp/a1.trace 2>/tmp/a1.trace.err & tracer=$!
    n=0
    until grep -q '^A1-READY$' /tmp/a1.trace 2>/dev/null; do
        if ! kill -0 "$tracer" 2>/dev/null || [ "$n" -ge 100 ]; then
            echo "A1-TRACER-FAILED $fixture"; cat /tmp/a1.trace.err; exit 1
        fi
        n=$((n+1)); sleep 0.1
    done
    # A1 uses ordinary eager blocks, no test STOP or amd64 oracle leg.
    if timeout -k 2 120 proccontrol -m aslr -s disable \
        jexec sony "/root/orbis/$fixture" > /tmp/a1.stdout 2>/tmp/a1.stderr; then
        status=0
    else
        status=$?
    fi
    kill -TERM "$tracer"
    if wait "$tracer"; then trace_status=0; else trace_status=$?; fi
    echo "A1-BEGIN $fixture $status $trace_status"
    echo A1-STDOUT
    od -An -tx1 -v /tmp/a1.stdout
    echo A1-TRACE
    cat /tmp/a1.trace
    echo A1-DIAGNOSTICS
    cat /tmp/a1.stderr /tmp/a1.trace.err
    echo "A1-END $fixture"
done < /root/orbis/a1-fixtures.txt
echo A1-JOB-DONE
trap - EXIT
/sbin/poweroff
'''


def stage(out):
    names = selection((out / 'fixtures.txt').read_text().split())
    dest = out / 'extra/root/orbis'
    obj = out / 'fixture-obj'
    dest.mkdir(parents=True)
    obj.mkdir()
    stage_fixtures(names, dest, obj)
    shutil.copyfile(out / 'orbis-xlate', dest / 'orbis-xlate')
    (dest / 'orbis-xlate').chmod(0o755)
    (dest / 'a1-fixtures.txt').write_text('\n'.join(names) + '\n')
    (dest / 'a1.d').write_text(DTRACE)
    (out / 'extra/etc').mkdir()
    (out / 'extra/etc/rc.local').write_text(GUEST)


def fixture_command(names):
    """Reuse the bounded A1 capture for authored preflights and A2 M3t-4."""
    names = selection(names)
    loop = GUEST[GUEST.index('while read -r fixture; do'):GUEST.index('\necho A1-JOB-DONE')]
    # A2's XL commands restore the previous translator (which may be empty).
    # This standalone preflight must establish its own exec prerequisites.
    setup = ('sysctl debug.sce_xlate.translator=/root/orbis/orbis-xlate '
             'debug.sce_xlate.guest_signals=1 debug.sce_xlate.start_flags=0 '
             'kern.coredump=0 >/dev/null || exit 1\n')
    return setup + loop.replace('done < /root/orbis/a1-fixtures.txt',
                        "done <<'A1_FIXTURES'\n" + '\n'.join(names) + '\nA1_FIXTURES\n')


def stage_fixtures(names, dest, obj):
    import build
    cc = str(Path(build.llvm_bin()) / 'clang')
    lld = str(Path(build.llvm_bin()) / 'ld.lld')
    for name in selection(names):
        if name in m3.IMAGES:
            build.build_m3t1_signal_fixtures(cc, lld, '', str(obj), str(dest),
                                           wanted=lambda n: n == name)
        elif name == 'xlate_rfork_mem':
            result = build.build_image(cc, lld, name,
                [str(ROOT / 'tests/orbis/images' / unit) for unit in
                 ('sce_crt.S', 'xlate_rfork_mem.c')], str(obj))
            shutil.copyfile(result, dest / name)
            (dest / name).chmod(0o755)
        else:
            result = build.build_image(cc, lld, name,
                                       [str(ROOT / 'tests/orbis/images' / (name + '.S'))], str(obj))
            shutil.copyfile(result, dest / name)
            (dest / name).chmod(0o755)


def check_fixture(name, status, trace_status, data, trace):
    if status or trace_status or 'A1-TRACE-ERROR' in trace or 'drop' in trace.lower():
        raise ValueError(f'exit={status}, tracer={trace_status}; see private console')
    reports = [line.split() for line in trace.splitlines() if line.startswith('A1-XI ')]
    if any(len(r) != 6 or not all(v.isdecimal() for v in r[1:]) for r in reports):
        raise ValueError('malformed XI report')
    configs = [r for r in reports if r[2] == '5']
    stats = [r for r in reports if r[2] == '7']
    if any(line.startswith('A1-HOSTRETURN ') and line.split()[-1] != '0'
           for line in trace.splitlines()):
        raise ValueError('failed native host signal return')
    if len(configs) != 1 or len(stats) != 1 or configs[0][1] != stats[0][1]:
        raise ValueError('missing/duplicate CONFIG/STATS for one translated process')
    pid = configs[0][1]
    if int(configs[0][4]) != 0x979ba5381ed94098 or int(configs[0][3]) != 1 << 47:
        raise ValueError('CONFIG pin/span mismatch')
    if name == 'xlate_min':
        if data != b'xlate_min: write ok\n' or int(stats[0][4]) != 3:
            raise ValueError('integer syscall completion or STATS count mismatch')
    elif name == 'xlate_rfork_mem':
        if data != b'xlate_rfork_mem: shared child ok\n' or any(r[2] == '58' for r in reports):
            raise ValueError('shared child self-check or named runtime failure')
    elif name in THREADS:
        if any(r[2] == '58' for r in reports):
            raise ValueError('named runtime failure')
        if name == 'xlate_thr':
            if len(data) != 1344:
                raise ValueError('incomplete child register/TLS records')
            for i in range(8):
                record = struct.unpack_from('<20Q', data, i * 160)
                if record[12:16] != (0xcccc, 0xdddd, 0xeeee, 0xffff) or record[18:] != (0x12340000 + i, 0):
                    raise ValueError('child callee-saved registers/TLS/sentinel mismatch')
            tids = struct.unpack_from('<8Q', data, 1280)
            if len(set(tids)) != 8 or not all(tids):
                raise ValueError('missing or duplicate child TIDs')
        elif data != (b'RSS\n' * 3 if name == 'xlate_thr_churn' else b''):
            raise ValueError('thread completion output mismatch')
    elif name == 'xlate_regs':
        if len(data) != 1620 or data[:20] != b'xlate_regs: call ok\n':
            raise ValueError('register fixture output shape')
        regs = [struct.unpack_from('<18Q', data, 20 + i * 144) for i in range(11)]
        if regs[0][16:] != (0x200, 1):
            raise ValueError('initial flags')
        slots = (1, 2, 3, 4, 5, 6, 8, 9, 10)
        flags = (0xe97, 0xe96, 0x646, 0x646, 0x647, 0x646, 0x646, 0x646, 0x646)
        returns = (20, 9, 0, 78, 0, 0, 0, regs[9][0], 0)
        secondary = (20, 20, 0, 0, 0, 0, 0, 3, 0)
        for slot, entry_flags, result, rdx in zip(slots, flags, returns, secondary):
            record = regs[slot]
            error = slot in (2, 4)
            final_flags = (entry_flags & ~1) | error
            packed = (((final_flags & 0xd5) | 2) << 8) | ((final_flags >> 11) & 1)
            if (record[1] != record[10] or record[11] != entry_flags or
                record[0] != result or record[2] != rdx or
                record[16:] != (packed, (1 << 64) - 1)):
                raise ValueError(f'register/flags completion at record {slot}')
        for slot, record in enumerate(regs[1:], 1):
            if (record[4] != regs[0][4] or record[5] != 0x5555 or
                record[12:16] != (0xcccc, 0xdddd, 0xeeee, 0xffff)):
                raise ValueError(f'callee-saved registers at record {slot}')
            if slot <= 6 and (record[3] != 0x3333 or record[8:11] != (0x8888, 0x9999, 0xaaaa)):
                raise ValueError(f'preserved syscall registers at record {slot}')
        if not 0 < regs[9][0] < (1 << 47) or regs[9][0] & 0x3fff:
            raise ValueError('guest mmap result')
        # Own fixture's TLS loads and GET_FSBASE before/after SET_FSBASE.
        if regs[7][0] != 0x123456789abcdef0 or regs[7][3] != 0x76543210fedcba98:
            raise ValueError('guest FS/TLS loads')
        if struct.unpack_from('<2Q', data, 1604) != (0, 0x404018):
            raise ValueError('guest GET_FSBASE results')
        if int(stats[0][4]) != 11:
            raise ValueError('register fixture STATS count')
    else:
        rows = [m3.parse_marker(line) for line in data.decode('ascii').splitlines()]
        required = set(m3.IMAGE_CELLS[name])
        passed = {(f, c) for f, c, phase in rows if phase == 'pass'}
        if passed != required or any(phase == 'fail' for _, _, phase in rows):
            raise ValueError('M3t-1 fixture self-checks incomplete')
        returned = sum(phase == 'return417' for _, _, phase in rows)
        if trace.splitlines().count('A1-417 ' + pid) != returned:
            raise ValueError('missing successful guest 417 evidence')
        if trace.splitlines().count('A1-FRAME ' + pid) != returned:
            raise ValueError('missing XI guest frame builds')
    return 'CONFIG/STATS, translated completion' if name == 'xlate_min' else 'own fixture checks'


def decode_fixture_capture(capture):
    """Only diagnostic bytes are opaque; fixture/trace/framing stay strict.

    jexec's shell fallback can put ELF bytes in stderr after ENOEXEC. Retain
    these in the private capture and escape them for diagnostic inspection.
    Never escape malformed bytes in stdout hex or observer records.
    """
    evidence, marker, tail = capture.partition(b'\nA1-DIAGNOSTICS\n')
    if not marker:
        return capture.decode('utf-8', 'strict')
    diagnostics, end, seal = (b'\n' + tail).rpartition(b'\nA1-END ')
    if not end:
        raise ValueError('missing fixture end after diagnostics')
    return (evidence.decode('utf-8', 'strict') + marker[:-1].decode('ascii')
            + diagnostics.decode('utf-8', 'backslashreplace')
            + end.decode('ascii') + seal.decode('utf-8', 'strict'))


def parse_fixture(console, name):
    if sum(line.startswith('A1-BEGIN ' + name + ' ') for line in console.splitlines()) != 1 or console.splitlines().count('A1-END ' + name) != 1:
        raise ValueError('missing or duplicate fixture frame')
    start = console.index('A1-BEGIN ' + name + ' ')
    end = console.index('A1-END ' + name, start)
    block = console[start:end]
    header, block = block.split('\n', 1)
    _, _, status, traced = header.split()
    raw, trace = block.split('A1-TRACE\n', 1)
    raw = raw.split('A1-STDOUT\n', 1)[1]
    data = bytes.fromhex(raw)
    return int(status), int(traced), data, trace


def verdict(console, names, out):
    failures = 0
    for name in names:
        try:
            status, traced, data, trace = parse_fixture(console, name)
            (out / (name + '.stdout')).write_bytes(data)
            (out / (name + '.trace')).write_text(trace)
            detail = check_fixture(name, int(status), int(traced), data, trace)
            print(f'PASS {name}: {detail}', flush=True)
        except (ValueError, IndexError, UnicodeError) as error:
            print(f'FAIL {name}: {error}', flush=True)
            failures += 1
    return failures


def boot(out, runner, boot_probe=False):
    extra_args = []
    if boot_probe:
        import json
        import a1_boot_probe as probe
        from syscore_explore import retail_drives
        names = json.loads((out / 'boot-probe-cases.json').read_text())
        if names not in [list(probe.CASES), [probe.CASES[0], probe.CASES[2]]]:
            raise ValueError('invalid boot-probe order')
        extra_args = retail_drives(out / 'image/retail')
    else:
        names = selection((out / 'fixtures.txt').read_text().split())
    timeout = int(os.environ.get('A1_TIMEOUT', '1800'))
    run_env = os.environ.copy()
    if boot_probe:
        run_env['RESULTS'] = str(out / 'results.log')
    # Pipe the PL011 output; no interactive commands, network or second UART.
    proc = subprocess.Popen([str(runner), '--arch', 'arm64', *extra_args], stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, start_new_session=True, env=run_env)
    chunks = []
    deadline = time.monotonic() + timeout
    sel = selectors.DefaultSelector()
    sel.register(proc.stdout, selectors.EVENT_READ)
    try:
        with (out / 'console.log').open('wb') as log:
            while time.monotonic() < deadline:
                events = sel.select(min(1, max(0, deadline - time.monotonic())))
                if events:
                    chunk = os.read(proc.stdout.fileno(), 65536)
                    if not chunk:
                        break
                    chunks.append(chunk)
                    log.write(chunk)
                    log.flush()
                elif proc.poll() is not None:
                    break
            else:
                print('FAIL boot: serial deadline exceeded', flush=True)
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
    console = b''.join(chunks).decode('ascii', errors='replace').replace('\r', '')
    results = ((out / 'results.log').read_text(errors='replace').replace('\r', '')
               if boot_probe and (out / 'results.log').exists() else '')
    failed = probe.verdict(results, names, out) if boot_probe else verdict(console, names, out)
    if boot_probe:
        failed += verdict(console, list(PREFLIGHT), out)
    done = 'A1BP-JOB-DONE\n' if boot_probe else 'A1-JOB-DONE\n'
    if done not in (results if boot_probe else console) or proc.returncode != 0:
        message = f'FAIL boot: incomplete job or QEMU exit {proc.returncode}'
        print(message, flush=True)
        if boot_probe:
            with (out / 'boot-probe-summary.txt').open('a') as summary:
                summary.write(message + '\n')
        failed += 1
    return bool(failed)


if __name__ == '__main__':
    op, *args = sys.argv[1:]
    if op == 'select':
        print('\n'.join(selection(args)))
    elif op == 'snapshot':
        snapshot(*map(Path, args))
    elif op == 'stage':
        stage(Path(args[0]))
    elif op == 'boot':
        sys.exit(boot(*map(Path, args)))
    elif op == 'boot-probe':
        sys.exit(boot(*map(Path, args), boot_probe=True))
    else:
        raise SystemExit('unknown A1 operation')
