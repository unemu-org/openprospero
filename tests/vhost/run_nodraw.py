#!/usr/bin/env python3
"""Focused real-vhost no-draw test, without changing the gate or S24.

Build current modules with existing pinned headers, create a scratch qcow2
overlay, install own probes/modules via a read-only payload disk, then boot
custom QEMU through tools/qemu/run.sh (QEMU_VHOST=1). The test starts opgpu.
No source tree, shared image, shared obj or pin is written.
MEM selects guest and shared-RAM size (default 4G for the 1.25 GiB pin probe).
"""
import argparse
import importlib.util
import json
import os
import re
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import time

from build_nodraw import build as build_modules

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / 'tests/orbis'))
import build
import gpu_capture
import gpu_ipc_trace
import syscore_trace
from run import Console


def verify_display_order(path):
    """Check the actual vhost event stream, independently of guest kevent checks."""
    streams, checked = {}, 0
    for line in Path(path).read_text().splitlines():
        match = re.search(r'event_seq=\d+ (Label|SubmitComplete|FlipDone) \{ ctx: (\d+),', line)
        if not match:
            continue
        kind, ctx = match.groups()
        history = streams.setdefault(ctx, [])
        if kind == 'FlipDone' and 'flip_arg: 123 }' in line:
            if (len(history) < 3 or 'value: 1, width: 4, int_sel: 0' not in history[-3]
                    or 'width: 8, int_sel: 2' not in history[-2]
                    or 'SubmitComplete' not in history[-1]):
                raise RuntimeError(f'vhost display completion order violated: {history[-3:]} {line}')
            checked += 1
        history.append(line)
    if checked != 2:
        raise RuntimeError(f'expected two independent LABEL/COMPLETE/FLIP_DONE sequences, got {checked}')


def verify_quiet_log(path):
    text = Path(path).read_text()
    # A bounded Error detail is intentional, including when an unmap race
    # refuses a submit. Routine successful events must stay off stdout.
    if re.search(r'event_seq=\d+ (Label|SubmitComplete|FlipDone) ', text) or 'Log {' in text:
        raise RuntimeError('default backend emitted verbose packet/event logs')
    if len(text.splitlines()) > 256:
        raise RuntimeError('default backend logging exceeded fixture budget')


def validate_budget_wire(text):
    """Count frames, not batches; reject missing/dropped observer output."""
    if re.search(r'dtrace:.*(error|drop|fault|failed|invalid)', text, re.I):
        raise RuntimeError('budget observer diagnostics: ' + text[-6000:])
    counts = re.findall(r'^BUDGET-WIRE maps (\d+) submits (\d+)$', text, re.M)
    if len(counts) != 1:
        raise RuntimeError(f'expected one budget wire summary: {text[-6000:]}')
    maps, submits = map(int, counts[0])
    # 1280 MiB spans 640 reservations of 2 MiB. Allow fragmentation, while
    # rejecting the old one-frame-per-4-KiB-page export (327680 frames).
    if submits != 1 or not 0 < maps <= 4096:
        raise RuntimeError(f'1280 MiB export: MAP frames={maps} (limit 4096), submits={submits}')
    print(f'1280 MiB export: MAP frames={maps} (limit 4096)')
    return maps


def validate_lifetimes(text, directory):
    if re.search(r'dtrace:.*(error|drop|fault|failed|invalid)', text, re.I):
        raise RuntimeError('observer diagnostics: ' + text[-6000:])
    ibs = [json.loads(line) for line in (directory / 'opgpu-ibs/captures.jsonl').read_text().splitlines()]
    errors = []
    if errors or not ibs or any(not r['complete'] or not r['file'] for r in ibs):
        raise RuntimeError(f'IB capture failed: {errors}, records={len(ibs)}')
    if (directory / 'opgpu-ibs' / ibs[0]['file']).read_bytes()[:4] != bytes.fromhex('003703c0'):
        raise RuntimeError('IB capture does not contain the submitted WRITE_DATA')
    streams = {}
    for line in text.splitlines():
        match = re.match(r'wire pid (\d+) ctx (\d+) type (0x[0-9a-f]+)$', line)
        if match:
            streams.setdefault((match[1], match[2]), []).append(int(match[3], 16))
    # The 18-dword marker/WAIT/EOP IB identifies the lifetime fixture even if
    # the separate unmap race admits a varying number of ordinary submits.
    contexts = {(str(r['pid']), str(r['ctx'])) for r in ibs if r['size'] == 72}
    if len(contexts) != 1:
        raise RuntimeError(f'expected one marker/WAIT context: {contexts}')
    stream = streams.get(contexts.pop(), [])
    submits = [i for i, ty in enumerate(stream) if ty == 0x30]
    if len(submits) != 4 or stream.count(0x20) != 1:
        raise RuntimeError(f'expected one initial MAP and four submits: {stream}')
    between = stream[submits[0]+1:submits[-1]]
    if 0x20 in between or 0x21 in between:
        raise RuntimeError(f'unchanged mapping re-exported: {stream}')
    for phase in ('export', 'transport', 'execute', 'complete'):
        if f'gpu-phase phase {phase} ' not in text:
            raise RuntimeError(f'missing phase {phase}')
    if not re.search(r'\d+ gc_exec kevent-deliver tid \d+ filter -14 ident 0x41', text):
        raise RuntimeError('missing real EOP kevent copyout')
    gpu_capture.write_artifacts(text, directory, REPO)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out', required=True, type=Path)
    parser.add_argument('--image', type=Path, default=Path.home() / 'src/orbkit-dev/obj/image/openprospero.raw')
    parser.add_argument('--qemu', type=Path, default=Path.home() / 'src/orbkit-dev/qemu-vhost/bin/qemu-system-x86_64')
    parser.add_argument('--backend', type=Path, default=REPO / 'graphics/runtime/target/debug/opgpu')
    parser.add_argument('--skip-build', action='store_true')
    parser.add_argument('--poll', action='store_true')
    parser.add_argument('--expect-map-batch', type=int, default=16, choices=(1, 16),
                        help='expected publication size (1 for a baseline module comparison)')
    parser.add_argument('--verbose', action='store_true', help='enable backend event stream checks')
    parser.add_argument('--socketpair', action='store_true', help='pass inherited connected sockets instead of binding a listener')
    parser.add_argument('--execute-only', action='store_true', help='reuse this test directory\'s already installed scratch overlay')
    parser.add_argument('--lifetime-tests', action='store_true', help='test-only extended WAIT budget, real threads and S24 observers')
    parser.add_argument('--pad-tests', action='store_true', help='headless input queue and exact-jail HID observer; test-only authored host state')
    a = parser.parse_args()
    if a.pad_tests and a.lifetime_tests:
        parser.error('choose --pad-tests or --lifetime-tests')
    a.out = a.out.resolve()
    a.out.mkdir(parents=True, exist_ok=True)
    if not a.skip_build:
        build_modules(a.out / 'modules')
        env = dict(os.environ, RUSTC_WRAPPER='', CARGO_BUILD_JOBS='4')
        subprocess.run(['cargo', 'build', '--offline', '--examples', '--bins', '--manifest-path',
                        str(REPO / 'graphics/runtime/Cargo.toml')], env=env, check=True)
    if a.lifetime_tests:
        a.backend = REPO / 'graphics/runtime/target/debug/examples/lifetime_probe'
    if a.pad_tests:
        a.backend = REPO / 'graphics/runtime/target/debug/examples/pad_probe'
    guest = a.out / 'guest'
    guest.mkdir(exist_ok=True)
    llvm = Path(build.llvm_bin())
    for name, sources in [('gc_exec', ['sce_crt.S', 'fork_child.S', 'gc_exec.c']),
                          ('dce_exec', ['sce_crt.S', 'fork_child.S', 'dce_exec.c']),
                          ('gc_boot', ['sce_crt.S', 'fork_child.S', 'gc_boot.c']),
                          ('events', ['sce_crt.S', 'events.c'])]:
        build.build_image(str(llvm / 'clang'), str(llvm / 'ld.lld'), name,
                          [str(Path(build.IMAGES) / n) for n in sources], str(guest))
    build.build_native(str(llvm / 'clang'), str(llvm / 'ld.lld'), 'gc_boot_native',
                       [str(Path(build.IMAGES) / n) for n in ['native_crt.S', 'gc_boot_native.c']], str(guest))
    if a.pad_tests:
        build.build_hid_state_module(str(llvm / 'clang'), str(llvm / 'ld.lld'), str(guest), name='opgpu_pad_test')
    stage = a.out / 'payload'
    (stage / 'boot/kernel').mkdir(parents=True, exist_ok=True)
    (stage / 'root/orbis').mkdir(parents=True, exist_ok=True)
    for name in ('orbis', 'opgpu'):
        shutil.copyfile(a.out / f'modules/{name}/{name}.ko', stage / f'boot/kernel/{name}.ko')
    for name in ('gc_exec', 'gc_boot', 'gc_boot_native', 'events', 'dce_exec'):
        shutil.copyfile(guest / name, stage / 'root/orbis' / name)
    if a.pad_tests:
        shutil.copyfile(guest / 'opgpu_pad_test.ko', stage / 'root/orbis/opgpu_pad_test.ko')
    # -c scopes $target to this budget process, independently of the optional
    # lifetime observer. Aggregate in-kernel so even a regression cannot flood
    # the trace buffer with hundreds of thousands of individual MAP lines.
    (stage / 'root/orbis/budget.d').write_text(r'''
#pragma D option quiet
BEGIN { maps = 0; submits = 0; }
sce:::gpu-wire /pid == $target && arg1 == 0x10/ { owner_ctx = arg0; }
sce:::gpu-wire /owner_ctx != 0 && arg0 == owner_ctx && arg1 == 0x20/ { maps++; }
sce:::gpu-wire /owner_ctx != 0 && arg0 == owner_ctx && arg1 == 0x30/ { submits++; }
END { printf("BUDGET-WIRE maps %d submits %d\n", maps, submits); }
''')
    if a.lifetime_tests:
        root = stage / 'root/orbis'
        for enabled in (False, True):
            (root / f'full-trace-{int(enabled)}.d').write_text(syscore_trace.compose(enabled))
        (root / 'lifetime.d').write_text(
            '#pragma D option quiet\n#pragma D option bufsize=32m\n' +
            '#pragma D option switchrate=100hz\n' +
            'BEGIN { t0=timestamp; printf("LIFETIME-READY\\n"); }\n' +
            gpu_ipc_trace.GPU + gpu_ipc_trace.CAPTURE + r'''
BEGIN { runtime_capture = 1; }
sce:::gpu-wire /arg1 == 0x10/ { context_pid[arg0] = pid; }
sce:::gpu-wire {
 printf("wire pid %d ctx %d type 0x%x\n", context_pid[arg0], arg0, arg1);
}
''')
    obj = Path.home() / 'src/orbkit-dev/obj' / Path.home().relative_to('/') / 'src/orbkit-dev/freebsd-src/amd64.amd64'
    makefs = obj / 'tmp/legacy/bin/makefs'
    subprocess.run([str(makefs), '-Z', '-t', 'ffs', '-B', 'little', '-s', '128m', '-o', 'version=2',
                    str(a.out / 'payload.ufs'), str(stage)], check=True)
    overlay = a.out / 'test.qcow2'
    if not overlay.exists():
        subprocess.run(['qemu-img', 'create', '-f', 'qcow2', '-F',
                        'qcow2' if a.image.suffix == '.qcow2' else 'raw', '-b', str(a.image.resolve()), str(overlay)], check=True)
    # run.sh's default user network needs host sockets, unnecessary for this
    # offline probe. Keep run.sh and the selected *custom* QEMU, remove network
    # arguments in a scratch wrapper; never modify the repository launcher.
    wrapper = a.out / 'qemu-offline.py'
    wrapper.write_text('#!/usr/bin/env python3\nimport os,sys\na=[];i=1\n'
        'while i<len(sys.argv):\n'
        ' if sys.argv[i]=="-netdev" or (sys.argv[i]=="-device" and sys.argv[i+1].startswith("virtio-net")):i+=2\n'
        ' else:a.append(sys.argv[i]);i+=1\n'
        f'os.execv({str(a.qemu)!r},[{str(a.qemu)!r},*a,"-nic","none"])\n')
    wrapper.chmod(0o755)
    memory = os.environ.get('MEM', '4G')
    env = dict(os.environ, IMAGE=str(overlay), QEMU=str(wrapper), QEMU_VHOST='1', PERSIST='1', MEM=memory)
    rows = []

    def boot(tag, extras, pass_fds=()):
        log = (a.out / f'{tag}.log').open('wb')
        console = Console([str(REPO / 'tools/qemu/run.sh'), *extras], log, env=env, pass_fds=pass_fds)
        console.expect(r'login: ', 900)
        console.send('root\r')
        console.expect(r'root@[^ ]+:~ # ', 120)
        return console, log

    def shell(c, command, timeout=180):
        marker = f'NODRAW-{len(rows)}'
        start = len(c.buf)
        c.send(command + f'; echo {marker}-$?\r')
        c.expect(rf'\n{marker}-(\d+)\r?\n', timeout)
        text = c.buf[start:].decode('utf-8', 'replace').replace('\r', '')
        rows.append(dict(command=command, output=text))
        if f'\n{marker}-0\n' not in text:
            raise RuntimeError(text)
        return text

    if not a.execute_only:
        c, log = boot('install', ['-drive', f'file={a.out}/payload.ufs,format=raw,if=virtio,readonly=on'])
        try:
            shell(c, 'mount -r /dev/vtbd1 /mnt && cp -f /mnt/boot/kernel/*.ko /boot/kernel/ && '
                  'mkdir -p /root/orbis && cp -f /mnt/root/orbis/* /root/orbis/ && chmod 755 /root/orbis/gc* /root/orbis/events /root/orbis/dce_exec && umount /mnt')
            c.send('sync; poweroff\r')
            c.expect(r'Powering system off', 180)
            c.p.wait(timeout=120)
        finally:
            c.quit()
            log.close()
    sock = a.out / 'v.sock'
    if sock.exists():
        sock.unlink()
    blog = (a.out / 'backend.log').open('w')
    pair = socket.socketpair() if a.socketpair else None
    endpoint = ['--fd', str(pair[0].fileno())] if pair else ['--socket', str(sock)]
    command = [str(a.backend), 'vhost', '--no-draw', *endpoint] + (['--poll'] if a.poll else [])
    command += (['--verbose'] if a.verbose else []) + ['--capture', str(a.out / 'opgpu-ibs')]
    backend = subprocess.Popen(command, stdout=blog, stderr=subprocess.STDOUT,
                               pass_fds=(pair[0].fileno(),) if pair else ())
    try:
        for _ in range(0 if pair else 100):
            if sock.exists():
                break
            if backend.poll() is not None:
                raise RuntimeError('opgpu backend exited before listening')
            time.sleep(0.05)
        # A regular MAP_SHARED file exposes the identical guest-RAM aperture;
        # unlike POSIX shm_open it also works in restricted host environments.
        ram_file = a.out / 'guest-ram'
        extras = ['-object', f'memory-backend-file,id=mem0,size={memory},mem-path={ram_file},share=on', '-machine', 'memory-backend=mem0',
                  '-chardev', f'socket,id=vhu0,fd={pair[1].fileno()}' if pair else f'socket,id=vhu0,path={sock}', '-device',
                  f'vhost-user-test-device-pci,chardev=vhu0,virtio-id=6,num_vqs={2 if a.pad_tests else 1},config_size=8']
        c, log = boot('execute', extras, pass_fds=(pair[1].fileno(),) if pair else ())
        try:
            shell(c, 'jexec sony /root/orbis/gc_boot')
            shell(c, 'jexec sony /root/orbis/events')
            shell(c, 'kldload /boot/kernel/opgpu.ko && sysctl dev.opgpu.0.ping=8 && sysctl -n dev.opgpu.0.result')
            if a.pad_tests:
                # Observe before any GC/DCE submit: the graphics queue is idle.
                shell(c, 'jail -c name=opgpu-pad-sibling path=/ persist && '
                      'kldload /root/orbis/opgpu_pad_test.ko && '
                      'kldunload opgpu_pad_test && jail -r opgpu-pad-sibling')
                observed = shell(c, 'dmesg | grep "opgpu pad VM PASS"')
                if 'opgpu pad VM PASS' not in observed:
                    raise RuntimeError('missing production input observer result')
            if a.lifetime_tests:
                shell(c, 'sysctl dev.opgpu.0.timeout_ms=30000 && kldload -n sdt dtraceall && '
                      'dtrace -e -Z -s /root/orbis/full-trace-0.d $(sysctl -n hw.ncpu) $(jls -j sony jid) && '
                      'dtrace -e -Z -s /root/orbis/full-trace-1.d $(sysctl -n hw.ncpu) $(jls -j sony jid)')
                shell(c, 'dtrace -Z -s /root/orbis/lifetime.d -o /tmp/lifetime.trace $(sysctl -n hw.ncpu) '
                      '2>/tmp/lifetime.err & echo $! >/tmp/lifetime.pid; '
                      'i=0; until grep -q LIFETIME-READY /tmp/lifetime.trace; do '
                      'sleep 1; i=$((i+1)); test $i -lt 30 || exit 1; done')
            shell(c, 'jexec sony /root/orbis/gc_exec bench', 240)
            batch = shell(c, 'sysctl -n dev.opgpu.0.live_max_batch')
            if not re.search(rf'\n{a.expect_map_batch}\n', batch):
                raise RuntimeError(f'MAP batch did not fill {a.expect_map_batch} slots: ' + batch)
            shell(c, 'jexec sony /root/orbis/gc_exec', 240)
            shell(c, 'jexec sony /root/orbis/gc_exec', 240)  # fresh process/context, old events cannot leak
            shell(c, 'kldload -n sdt dtraceall')
            budget = shell(c, "dtrace -s /root/orbis/budget.d -o /tmp/budget.trace "
                           "-c 'jexec sony /root/orbis/gc_exec budget' 2>/tmp/budget.err", 600)
            observed = shell(c, 'cat /tmp/budget.trace /tmp/budget.err')
            (a.out / 'budget-trace.txt').write_text(observed)
            if 'gc_exec budget PASS' not in budget:
                raise RuntimeError('budget child did not pass: ' + budget[-6000:])
            validate_budget_wire(observed)
            if a.lifetime_tests:
                shell(c, 'jexec sony /root/orbis/gc_exec early', 240)
                shell(c, 'jexec sony /root/orbis/gc_exec lifetime', 240)
            shell(c, 'jexec sony /root/orbis/dce_exec', 240)
            shell(c, 'jexec sony /root/orbis/dce_exec', 240)
            shell(c, 'sysctl dev.opgpu.0.ping=8 && sysctl -n dev.opgpu.0.dead dev.opgpu.0.result')
            if a.lifetime_tests:
                observed = shell(c, 'kill $(cat /tmp/lifetime.pid); sleep 2; '
                                 'cat /tmp/lifetime.trace /tmp/lifetime.err')
                (a.out / 'lifetime-trace.txt').write_text(observed)
                validate_lifetimes(observed, a.out)
            c.send('poweroff\r')
            c.expect(r'Powering system off', 180)
            c.p.wait(timeout=120)
        finally:
            c.quit()
            log.close()
    finally:
        backend.terminate()
        backend.wait(timeout=10)
        blog.close()
        if pair:
            pair[0].close()
            pair[1].close()
        (a.out / 'results.json').write_text(json.dumps(dict(qemu=str(a.qemu), backend=command, rows=rows), indent=2))
    if a.verbose:
        verify_display_order(a.out / 'backend.log')
    else:
        verify_quiet_log(a.out / 'backend.log')
    print('no-draw vhost guest PASS')


if __name__ == '__main__':
    main()
