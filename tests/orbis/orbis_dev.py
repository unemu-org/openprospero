"""Private persistent VM plumbing for run.py; all test verdicts remain in run.py.

The detached worker owns Console/Channel. A locked, atomic file mailbox carries
one operation at a time; it contains no second test protocol or oracle. QEMU
exports only the private staging directory, read-only, through stock virtio-9p.
"""
from contextlib import contextmanager, redirect_stdout, redirect_stderr
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import secrets
import shutil
import signal
import subprocess
import sys
import tarfile
import time
import tomllib

import run as harness
from syscore_dev import poweroff, SHUTDOWN_SECONDS, SHUTDOWN_DIAGNOSTIC_SECONDS
from syscore_explore import lstart, owner_alive

RELOAD_ENV = ('MAKEOBJDIRPREFIX', 'IMAGE', 'ACCEL', 'CPU', 'MEM', 'SMP', 'QEMU',
              'QEMU_PREFIX', 'QEMU_VHOST', 'QEMU_MACHINE', 'LLVM_BIN', 'FREEBSD_SRC',
              'ORBSDK', 'PS4ABI_CONSOLE_RUN', 'OP_PS4_FW', 'OP_TITLE_APP',
              'ORBIS_KIT_DIR', 'OP_TITLE_REQUIRED', 'PATH')
# All host sysctls written by the shared runners. Jail-only writes (openpsid)
# are refused by the normal privilege oracle. Missing optional XI knobs are
# recorded as absent, never invented. Restore strings, including empty values.
SYSCTLS = ('kern.coredump', 'kern.corefile', 'kern.logsigexit',
           'kern.dtrace.bufsize_max', 'kern.sce.mount_lifecycle',
           'debug.sce_xlate.match', 'debug.sce_xlate.translator',
           'debug.sce_xlate.start_flags', 'debug.sce_xlate.guest_signals',
           'debug.sce_xlate.exec_manifest', 'debug.sce_xlate.exec_strict')
SNAPSHOT = ('( set -e; rm -rf /tmp/f3-dev-state; mkdir /tmp/f3-dev-state; for key in ' + ' '.join(SYSCTLS) +
            '; do sysctl -n "$key" > "/tmp/f3-dev-state/$key" 2>/dev/null || '
            'rm -f "/tmp/f3-dev-state/$key"; done; '
            'test -f /tmp/f3-dev-state/kern.coredump; '
            'pgrep -x dtrace | sort > /tmp/f3-dev-state/dtrace; '
            'ps -J sony -o pid= > /tmp/f3-dev-state/sony-raw; '
            'sort /tmp/f3-dev-state/sony-raw > /tmp/f3-dev-state/sony; '
            'echo dev-snapshot-rc=0 )')
RESTORE = '''( status=0
for key in ''' + ' '.join(SYSCTLS) + '''; do
    saved=/tmp/f3-dev-state/$key
    [ -f "$saved" ] || continue
    sysctl -n "$key" > /tmp/f3-dev-state/current || { echo "dev-restore-error=read:$key"; status=1; continue; }
    if ! cmp -s "$saved" /tmp/f3-dev-state/current; then
        # Sentinel preserves embedded/trailing newlines in exec_manifest.
        # Remove only sysctl's final output newline, never the value's bytes.
        value=$(cat "$saved"; printf .); value=${value%.}; value=${value%?}
        sysctl "$key=$value" >/dev/null || { echo "dev-restore-error=write:$key"; status=1; }
    fi
    sysctl -n "$key" > /tmp/f3-dev-state/current || status=1
    cmp -s "$saved" /tmp/f3-dev-state/current || { echo "dev-restore-error=value:$key"; status=1; }
done
pgrep -x dtrace | sort > /tmp/f3-dev-state/dtrace-after
cmp -s /tmp/f3-dev-state/dtrace /tmp/f3-dev-state/dtrace-after || { echo dev-restore-error=dtrace-processes; status=1; }
ps -J sony -o pid= > /tmp/f3-dev-state/sony-raw || { echo dev-restore-error=sony-ps; status=1; }
sort /tmp/f3-dev-state/sony-raw > /tmp/f3-dev-state/sony-after
cmp -s /tmp/f3-dev-state/sony /tmp/f3-dev-state/sony-after || { echo dev-restore-error=sony-processes; status=1; }
echo dev-restore-rc=$status
)'''



def private_directory(path):
    path = Path(path).expanduser().resolve()
    if path.is_relative_to(Path(harness.REPO).resolve()):
        raise ValueError('dev state and raw evidence require --out outside the repository')
    if ',' in str(path):
        raise ValueError('dev --out must be comma-free (QEMU option syntax)')
    path.mkdir(parents=True, exist_ok=True, mode=0o700)
    if path.stat().st_uid != os.getuid():
        raise ValueError('dev --out must be owned by the current user')
    path.chmod(0o700)
    return path


def write_json(path, data):
    temporary = path.with_suffix('.new')
    temporary.write_text(json.dumps(data, indent=2) + '\n')
    temporary.chmod(0o600)
    temporary.replace(path)


def state_at(directory):
    return json.loads((directory / 'state.json').read_text())


def update(directory, **changes):
    state = state_at(directory)
    state.update(changes)
    write_json(directory / 'state.json', state)


@contextmanager
def operation(directory):
    with (directory / 'operation.lock').open('a') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as error:
            raise ValueError('another dev command is active') from error
        yield


def live_state(directory):
    state = state_at(directory)
    detail = (f'; cause: {state["stop_reason"]}' if state.get('stop_reason') else
              '; no recorded cause (worker exited unexpectedly)')
    if state.get('version') != 1 or not owner_alive(state.get('owner', '')):
        raise ValueError(f'dev worker is gone{detail}; inspect {directory / "worker.log"} and use dev down')
    if state['phase'] != 'ready' or not owner_alive(state.get('qemu_owner', '')):
        raise ValueError(f'dev is {state["phase"]}{detail}; inspect {directory / "worker.log"} and use dev down')
    return state


def qemu_args(directory):
    return ['-fsdev', f'local,id=f3dev,path={directory / "share"},security_model=none,readonly=on',
            '-device', 'virtio-9p-pci,fsdev=f3dev,mount_tag=f3dev']


def reset_channel(channel):
    """Keep QEMU's result file open across runs, but never accept old frames."""
    channel._read()
    channel.buf = b''
    channel.pos = 0
    channel.receipts = []


class DeadlineChannel:
    """Bound lifecycle writes plus reads to one shared monotonic deadline."""
    def __init__(self, target, deadline):
        self.target, self.deadline = target, deadline

    def __getattr__(self, name):
        return getattr(self.target, name)

    def remaining(self, timeout):
        left = min(timeout, self.deadline - time.monotonic())
        if left <= 0:
            raise TimeoutError('dev lifecycle command deadline')
        return left

    def send(self, command, timeout=60):
        return self.target.send(command, timeout=self.remaining(timeout))

    def expect(self, pattern, timeout):
        return self.target.expect(pattern, self.remaining(timeout))


def control(console, channel, command, timeout=120):
    """Use the normal framed result transport for lifecycle commands too."""
    deadline = time.monotonic() + timeout
    return harness.Run(DeadlineChannel(console, deadline),
                       DeadlineChannel(channel, deadline)).sh(command, timeout=timeout)


def checked_control(console, channel, command, timeout=120):
    out = control(console, channel, f'( {command} ); echo dev-control-rc=$?', timeout)
    if harness.rc_of(out).get('dev-control-rc') != 0:
        raise RuntimeError('guest lifecycle command failed (see private results.log)')
    return out


def start_shell(console, channel):
    harness.Run(console, channel).start_session()


def end_shell(console, *, deadline=None):
    # Consume a fresh COM1 prompt; earlier boot/session prompts must not match.
    console.pos = len(console.buf)
    deadline = deadline or time.monotonic() + 30
    console.send('exit\r', timeout=min(5, max(0, deadline - time.monotonic())))
    console.expect(r'root@[^ ]+:~ # ', max(0, deadline - time.monotonic()))


def boot(directory):
    state = state_at(directory)
    generation = directory / ('boot-' + secrets.token_hex(6))
    generation.mkdir(mode=0o700)
    log = (generation / 'console.log').open('wb')
    results = generation / 'results.log'
    results.touch(mode=0o600)
    # Any future selection can include title checks: use the normal full-run
    # memory profile. Explicit MEM still overrides it, as in run.py.
    env = harness.vm_environment(os.environ, True, str(results))
    env.update(IMAGE=state['image'], PERSIST='1')
    env.pop('RESULTS_CONTROL', None)
    console = harness.Console([str(Path(harness.REPO, 'tools/qemu/run.sh')),
                               *harness.vm_clock.qemu_args(env), *qemu_args(directory)], log, env=env)
    update(directory, phase='booting', qemu_owner=f'{console.p.pid} {lstart(console.p.pid)}',
           boot_dir=str(generation))
    channel = harness.Channel(str(results), console)
    try:
        console.expect(r'login: ', 900)
        console.send('root\r')
        console.expect(r'root@[^ ]+:~ # ', 120)
        start_shell(console, channel)
        checked_control(console, channel,
                        'kldload -n orbis systrace_orbis sdt && kldload -n virtio_p9fs && '
                        'mkdir -p /mnt/f3dev && mount -t p9fs -o ro f3dev /mnt/f3dev && '
                        'kldstat -n orbis && echo dev-boot-module-sha256=$(sha256 -q /boot/kernel/orbis.ko)')
        update(directory, phase='ready')
        return console, channel, log, generation
    except BaseException:
        shutdown(console, channel, generation)
        channel.close()
        log.close()
        raise


def shutdown(console, channel, generation):
    """Same S24 policy: 30s clean, then bounded diagnostics and mux/kill stop.

    Only the owning worker signals its QEMU child; no stale PID is ever killed.
    Kernel replacement always means a boot-preloaded module on a fresh boot.
    """
    record = dict(mode='pending', complete=False)
    write_json(generation / 'shutdown.json', record)
    deadline = time.monotonic() + SHUTDOWN_SECONDS
    try:
        # poweroff works in the current result-channel shell as well as COM1.
        # Keep that shell available for diagnostics during a stalled shutdown.
        poweroff(console, deadline=deadline)
        channel.check_panic()
        record.update(mode='clean', complete=True)
        return True
    except (OSError, EOFError, RuntimeError, TimeoutError) as error:
        record['reason'] = str(error)
        diagnostic = generation / 'shutdown-diagnostics.txt'
        try:
            # A functioning shell can still explain a stalled leg/shutdown.
            output = control(console, channel,
                             'ps -axlww; jls; ps -ax -J sony -o pid= | '
                             'while read p; do timeout -k 1 2 procstat -kk "$p"; done',
                             timeout=SHUTDOWN_DIAGNOSTIC_SECONDS)
        except (OSError, EOFError, RuntimeError, TimeoutError) as failure:
            output = f'Diagnostics incomplete: {failure}\n'
        diagnostic.write_text(output)
        if console.p.poll() is None:
            try:
                console.send('\x01x', timeout=1)
                console.p.wait(timeout=5)
                record['method'] = 'qemu-mux-quit'
            except (OSError, TimeoutError, subprocess.TimeoutExpired):
                console.p.kill()
                console.p.wait(timeout=5)
                record['method'] = 'qemu-sigkill'
        else:
            record['method'] = 'already-exited'
        record.update(mode='forced', complete=True, diagnostics=diagnostic.name)
        return False
    finally:
        write_json(generation / 'shutdown.json', record)
        console.quit(timeout=1)


def load_manifest(out, m3t3_manifest=None):
    manifest = json.loads((out / 'payloads.json').read_text())
    title = out / 'title.json'
    manifest['title'] = (json.loads(title.read_text()) if title.exists() else
                         dict(staged=False, reason='no staged firmware/title'))
    if m3t3_manifest:
        evidence = json.loads(Path(m3t3_manifest).read_text())
        if (evidence.get('observer') != harness.m3t3_observer.bundle_hash() or
                evidence.get('source') != harness.m3t3_observer.source_hash()):
            raise ValueError('stale M3t-3 observer/source manifest')
        manifest['m3t3_evidence'] = evidence
    return manifest


def export_payloads(extra, target):
    """Match mkimage's root ownership/modes, independent of host umask/9p metadata.

    Stream a regular archive into UFS rather than recursively preserving 9p
    attributes. Check every extracted byte from both the host and jail views.
    """
    target.mkdir()
    hashes = []
    with tarfile.open(target / 'payloads.tar', 'w', dereference=True) as archive:
        for path in sorted(extra.rglob('*')):
            relative = path.relative_to(extra).as_posix()
            # mkimage keeps the base system's /root directory metadata.
            if relative == 'root' and path.is_dir():
                continue
            if '\n' in relative:
                raise ValueError('newline in payload path')
            info = archive.gettarinfo(str(path), arcname=relative)
            info.uid = info.gid = 0
            info.uname, info.gname = 'root', 'wheel'
            info.mode = 0o755 if path.is_dir() or os.access(path, os.X_OK) else 0o644
            if path.is_file():
                with path.open('rb') as source:
                    archive.addfile(info, source)
                hashes.append(hashlib.sha256(path.read_bytes()).hexdigest() + ' ' + relative)
            else:
                archive.addfile(info)
    (target / 'payloads.sha256').write_text('\n'.join(hashes) + '\n')


def stage_command(run_name):
    source = f'/mnt/f3dev/{run_name}'
    verify = ('while read -r expected path; do '
              'actual=$(sha256 -q "/$path") && [ "$actual" = "$expected" ] || '
              '{ echo "dev-stage-error=$path"; exit 1; }; done')
    return ('cd /root && rm -rf /root/orbis /root/title && '
            f'tar -xpf {source}/payloads.tar -C / && '
            f'{verify} < {source}/payloads.sha256 && '
            # A nullfs jail must see exactly the staged UFS bytes too.
            f'jexec sony /bin/sh -c \'{verify}\' < {source}/payloads.sha256 && '
            'echo dev-stage-sha256=host+jail && rm -f /tmp/dt.out /tmp/dt.err')


def prepare_run(a, directory, out):
    """Build only the normal selection's dependency closure; never call mkimage."""
    args = [sys.executable, str(Path(harness.HERE, 'build.py')), '--out', str(out),
            '--ps4abi', a.ps4abi]
    for selector in a.only:
        args += ['--only', selector]
    with (out / 'build.log').open('w') as log:
        subprocess.run(args, check=True, stdout=log, stderr=subprocess.STDOUT)
    manifest = load_manifest(out, a.m3t3_manifest)
    build_manifest = dict(manifest, title={'staged': True})
    all_plan = harness.make_plan(build_manifest)
    selected = harness.select_groups(a.only, all_plan, [])
    if harness.needs_title(selected):
        title = harness.title_guest.stage(str(out), os.environ, a.ps4abi)
        write_json(out / 'title.json', title)
        manifest['title'] = title
    # Validate the final aliases before touching the live guest. Missing
    # firmware can remove public-only aliases from the normal command plan.
    selected = harness.select_groups(a.only, harness.make_plan(manifest), [])
    if harness.title_required_missing(manifest, selected, os.environ.get('OP_TITLE_REQUIRED')):
        raise ValueError('OP_TITLE_REQUIRED=1, but title/firmware is not staged')
    if 'm3t3' in selected and not a.m3t3_manifest:
        a.m3t3_manifest = str(harness.m3t3_observer.prepare(out, a.m3t3_public_plan))
        manifest = load_manifest(out, a.m3t3_manifest)
    elif a.m3t3_manifest and manifest['m3t3_evidence'].get('public_plan') != '0'*64:
        delta = Path(a.m3t3_manifest).resolve().parent / 'extra/root/orbis/m3t3-public.delta'
        if hashlib.sha256(delta.read_bytes()).hexdigest() != manifest['m3t3_evidence'].get('public_delta'):
            raise ValueError('M3t-3 public stub delta does not match bound evidence')
        shutil.copyfile(delta, out / 'extra/root/orbis/m3t3-public.delta')
    plan = harness.make_plan(manifest, selected)
    plan.pack(out / 'extra')
    target = directory / 'share' / out.name
    export_payloads(out / 'extra', target)
    # Copy only the payload tree to the export; raw evidence is never exported.
    write_json(out / 'dev.json', dict(kind='PARTIAL/dev', gate=False,
                                    groups=sorted(selected),
                                    xlate_images=sorted(selected.xlate_images) if selected.xlate_images is not None else None,
                                    session=state_at(directory)['session']))
    return selected


def run_images(console, channel, generation, directory, request):
    out = Path(request['out'])
    manifest = load_manifest(out, request.get('m3t3_manifest'))
    with Path(harness.REPO, 'contracts/orbis/syscalls.toml').open('rb') as f:
        records = tomllib.load(f).get('syscall', [])
    all_plan = harness.make_plan(manifest)
    selected = harness.select_groups(request['only'], all_plan, records)
    plan = harness.make_plan(manifest, selected)
    r = harness.Run(console, channel, plan=plan, selected=selected)
    r.out = str(out)
    offsets = {name: (generation / name).stat().st_size for name in ('console.log', 'results.log')}
    healthy = True
    snapshot = False
    try:
        # Recreate a writable guest fixture tree. Existing tests mutate fixtures;
        # the host export stays read-only, and old payloads cannot fill gaps.
        staged = checked_control(console, channel, stage_command(out.name), timeout=300)
        (out / 'staging.log').write_text(staged)
        if harness.rc_of(control(console, channel, SNAPSHOT)).get('dev-snapshot-rc') != 0:
            raise RuntimeError('cannot snapshot dev sysctls')
        snapshot = True
        # A new shell gives DTrace its normal %1 job slot and fresh $$ state.
        end_shell(console)
        reset_channel(channel)
        r.start_session()
        print('PARTIAL/dev Orbis run; NEVER a gate. Groups: ' + ', '.join(sorted(selected)))
        harness.guest_checks(r, manifest)
    except (TimeoutError, EOFError, RuntimeError, OSError, IndexError) as error:
        # Raw output stays private, including exceptions from observer parsing.
        (out / 'session-error.txt').write_text(repr(error) + '\n')
        update(directory, stop_reason=f'guest session failed; see {out / "session-error.txt"}')
        r.check('console session', False, f'guest crashed, exited or leg stuck; see {out / "session-error.txt"}')
        healthy = False
    finally:
        if snapshot and healthy:
            try:
                # The plan has stopped its setup DTrace job. Per-leg observers
                # clean themselves; a leftover process fails the reuse check.
                restoration = control(console, channel, RESTORE)
                (out / 'restore.log').write_text(restoration)
                restored = harness.rc_of(restoration).get('dev-restore-rc') == 0
                r.check('dev sysctls restored and observers stopped', restored,
                        '' if restored else f'see {out / "restore.log"}')
                if not restored:
                    update(directory, stop_reason=f'reuse check failed; see {out / "restore.log"}')
                healthy = restored
            except (TimeoutError, EOFError, RuntimeError, OSError) as error:
                (out / 'restore.log').write_text(repr(error) + '\n')
                update(directory, stop_reason=f'reuse check raised; see {out / "restore.log"}')
                r.check('dev sysctls restored and observers stopped', False, 'session retired; see private logs')
                healthy = False
        # A failed/stuck session is shut down, so no later dev run can inherit
        # altered sysctls or an observer. No attempt to resume a partial leg.
        for name, offset in offsets.items():
            with (generation / name).open('rb') as source, (out / name).open('wb') as target:
                source.seek(offset)
                shutil.copyfileobj(source, target)
    rc = harness.finish_run(r, manifest, records, all_plan, str(out), request['ps4abi'])
    # The normal terminal unload oracle deliberately removes orbis. It remains
    # usable in dev mode, but must retire this VM after reporting its verdicts.
    if 'modules' in selected:
        update(directory, stop_reason='modules selection unloads orbis; VM retired intentionally')
    return rc, healthy and 'modules' not in selected


def worker(directory):
    os.umask(0o077)
    console = channel = log = generation = None
    def interrupted(signum, frame):
        raise RuntimeError(f'dev worker received signal {signum}')
    signal.signal(signal.SIGTERM, interrupted)
    try:
        # Parent publishes our PID identity before boot starts writing state.
        with (directory / 'operation.lock').open('a') as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
        console, channel, log, generation = boot(directory)
        while True:
            request_path = directory / 'request.json'
            if not request_path.exists():
                if console.p.poll() is not None:
                    raise RuntimeError(f'QEMU exited between dev operations (status {console.p.returncode})')
                channel._read()
                channel.check_panic()
                console.pump(0.1)
                continue
            request = json.loads(request_path.read_text())
            request_path.unlink()
            command = request['command']
            update(directory, phase=command, stop_reason=None, last_log=request['log'])
            keep = True
            rc = 0
            try:
                with Path(request['log']).open('w', buffering=1) as output, redirect_stdout(output), redirect_stderr(output):
                    if command == 'run':
                        rc, keep = run_images(console, channel, generation, directory, request)
                    elif command == 'reload-kernel':
                        expected = request['sha256']
                        output = checked_control(console, channel,
                            f'cp -f /mnt/f3dev/{request["module"]} /boot/kernel/orbis.ko && sync && '
                            'echo dev-module-hash=$(sha256 -q /boot/kernel/orbis.ko)')
                        if harness.result_of(output).get('dev-module-hash') != expected:
                            raise RuntimeError('installed orbis.ko SHA-256 mismatch')
                        clean = shutdown(console, channel, generation)
                        channel.close(); log.close()
                        console = None
                        print('dev reload-kernel shutdown: ' + ('clean' if clean else 'forced (diagnosed)'))
                        console, channel, log, generation = boot(directory)
                    elif command == 'down':
                        clean = shutdown(console, channel, generation)
                        rc = 0 if clean else 1
                        print('dev down: ' + ('clean' if clean else 'forced; inspect shutdown.json'))
                        console = None
                        keep = False
                        update(directory, stop_reason='dev down requested')
                    else:
                        raise ValueError('invalid dev worker command')
            except Exception as error:
                # Keep errors with possible raw Sony text out of public output.
                import traceback
                with Path(request['log']).open('a') as output:
                    output.write('FAIL  dev operation; session retired; see worker.log\n')
                traceback.print_exc()
                update(directory, stop_reason=f'{type(error).__name__}; see {directory / "worker.log"}')
                rc, keep = 1, False
            if not keep and console is not None:
                reason = state_at(directory).get('stop_reason') or 'run requested VM retirement'
                update(directory, stop_reason=reason)
                print(f'dev worker retiring: {reason}; operation log: {request["log"]}', flush=True)
                shutdown(console, channel, generation)
                console = None
            update(directory, phase='ready' if keep else 'stopped')
            write_json(directory / 'reply.json', dict(id=request['id'], rc=rc))
            if not keep:
                return rc
    except Exception as error:
        import traceback
        traceback.print_exc()
        reason = (f'QEMU exited between dev operations (status {console.p.returncode})'
                  if console is not None and console.p.poll() is not None
                  else type(error).__name__)
        update(directory, phase='failed', stop_reason=f'{reason}; see {directory / "worker.log"}')
        return 1
    finally:
        if console is not None:
            shutdown(console, channel, generation)
        if channel is not None:
            channel.close()
        if log is not None:
            log.close()


def submit(directory, command, **fields):
    live_state(directory)
    token = secrets.token_hex(8)
    log = Path(fields.get('out', directory)) / f'command-{token}.log'
    log.touch(mode=0o600)
    (directory / 'reply.json').unlink(missing_ok=True)
    write_json(directory / 'request.json', dict(id=token, command=command, log=str(log), **fields))
    with log.open() as output:
        while True:
            text = output.read()
            if text:
                print(text, end='', flush=True)
            reply_path = directory / 'reply.json'
            if reply_path.exists():
                reply = json.loads(reply_path.read_text())
                if reply['id'] == token:
                    print(output.read(), end='', flush=True)
                    return reply['rc']
            if not owner_alive(state_at(directory).get('owner', '')):
                state = state_at(directory)
                raise RuntimeError(f'dev worker exited: {state.get("stop_reason") or "no recorded cause"}; '
                                   f'inspect {directory / "worker.log"} and {log}')
            time.sleep(0.1)


def up(a, directory):
    path = directory / 'state.json'
    if path.exists():
        state = state_at(directory)
        if owner_alive(state.get('owner', '')) or owner_alive(state.get('qemu_owner', '')):
            raise ValueError('dev session already exists; use dev down first')
        if state['phase'] not in ('stopped', 'failed'):
            raise ValueError('stale dev state; inspect worker.log and use dev down')
    image = Path(os.environ.get('IMAGE', str(Path(os.environ.get('MAKEOBJDIRPREFIX',
                  str(Path.home() / 'src/orbkit-dev/obj')), 'image/openprospero.qcow2')))).expanduser().resolve(strict=True)
    overlay = directory / ('image-' + secrets.token_hex(6) + '.qcow2')
    subprocess.run(['qemu-img', 'create', '-f', 'qcow2', '-F',
                    'qcow2' if image.suffix == '.qcow2' else 'raw',
                    '-b', str(image), str(overlay)], check=True, stdout=subprocess.DEVNULL)
    (directory / 'share').mkdir(exist_ok=True, mode=0o700)
    for name in ('request.json', 'reply.json'):
        (directory / name).unlink(missing_ok=True)
    write_json(path, dict(version=1, phase='starting', session=secrets.token_hex(8),
                         image=str(overlay), base_image=str(image), owner='', qemu_owner='',
                         environment={key: os.environ.get(key) for key in RELOAD_ENV}))
    with (directory / 'worker.log').open('ab') as log:
        process = subprocess.Popen([sys.executable, str(Path(harness.HERE, 'run.py')), 'dev',
                                    '_worker', '--out', str(directory.parent)],
                                   stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
                                   start_new_session=True)
    update(directory, owner=f'{process.pid} {lstart(process.pid)}')
    return process


def wait_up(directory, process):
    deadline = time.monotonic() + 1200
    while time.monotonic() < deadline:
        state = state_at(directory)
        if state['phase'] == 'ready':
            live_state(directory)
            print(f'dev ready: {directory}; PARTIAL/dev results NEVER count as a gate')
            return 0
        if process.poll() is not None or state['phase'] in ('failed', 'stopped'):
            raise RuntimeError(f'dev up failed; inspect {directory / "worker.log"}')
        time.sleep(0.2)
    process.terminate()
    raise TimeoutError('dev up exceeded boot/login deadline; worker will shut down; inspect worker.log')


def retire_orphan(directory, state):
    """Recover a dead worker without signalling a recycled/unverified PID."""
    owner = state.get('qemu_owner', '')
    if owner_alive(owner):
        generation = Path(state['boot_dir'])
        (generation / 'shutdown-diagnostics.txt').write_text(
            'Worker exited; no live serial owner for guest diagnostics.\n'
            'Verified QEMU identity: ' + owner + '\nSee console.log and results.log.\n')
        pid = int(owner.split()[0])
        os.kill(pid, signal.SIGTERM)
        deadline = time.monotonic() + 5
        while owner_alive(owner) and time.monotonic() < deadline:
            time.sleep(0.1)
        if owner_alive(owner):
            os.kill(pid, signal.SIGKILL)
        deadline = time.monotonic() + 5
        while owner_alive(owner) and time.monotonic() < deadline:
            time.sleep(0.1)
        if owner_alive(owner):
            raise RuntimeError('orphan QEMU did not stop; state retained')
        write_json(generation / 'shutdown.json', dict(mode='forced', complete=True,
                   reason='worker exited', diagnostics='shutdown-diagnostics.txt'))
    update(directory, phase='stopped')
    print('dev down: retired stale session; inspect private shutdown evidence')
    return 0


def parser():
    ap = argparse.ArgumentParser(description='Persistent Orbis development loop; never a gate.')
    sub = ap.add_subparsers(dest='command', required=True)
    for name in ('up', 'run', 'reload-kernel', 'down', '_worker'):
        command = sub.add_parser(name)
        command.add_argument('--out', default=str(Path(os.environ.get('MAKEOBJDIRPREFIX',
                             str(Path.home() / 'src/orbkit-dev/obj')), 'tests-orbis-dev')))
        if name == 'run':
            command.add_argument('--only', action='append', required=True, metavar='IMAGE|GROUP')
            command.add_argument('--ps4abi', default=os.environ.get('PS4ABI_CONSOLE_RUN',
                                 str(Path.home() / 'src/orbis-ports/ps4-abi-console-run')))
            command.add_argument('--m3t3-manifest', default=os.environ.get('M3T3_MANIFEST'))
            command.add_argument('--m3t3-public-plan', help='private libkernel stub plan for fresh M3t-3 binding')
        if name == 'reload-kernel':
            command.add_argument('module', type=Path)
    return ap


def main(argv):
    os.umask(0o077)
    a = parser().parse_args(argv)
    try:
        root = private_directory(a.out)
        directory = root / 'dev'
        directory.mkdir(mode=0o700, exist_ok=True)
        if a.command == '_worker':
            return worker(directory)
        with operation(directory):
            if a.command == 'up':
                process = up(a, directory)
            elif a.command == 'down':
                if not (directory / 'state.json').exists():
                    print('dev down: no session')
                    return 0
                state = state_at(directory)
                if not owner_alive(state.get('owner', '')):
                    return retire_orphan(directory, state)
                return submit(directory, 'down')
            else:
                state = live_state(directory)
                # Preserve the boot's explicit host/tool selections for builds
                # and kernel restarts, including QEMU 11.0's machine override.
                for key, value in state['environment'].items():
                    if value is None:
                        os.environ.pop(key, None)
                    else:
                        os.environ[key] = value
                if a.command == 'run':
                    out = root / 'runs' / (time.strftime('%Y%m%d-%H%M%S') + '-' + secrets.token_hex(4))
                    out.mkdir(parents=True, mode=0o700)
                    print(f'PARTIAL/dev; NEVER a gate. Private evidence: {out}', flush=True)
                    prepare_run(a, directory, out)
                    return submit(directory, 'run', out=str(out), only=a.only, ps4abi=a.ps4abi,
                                  m3t3_manifest=a.m3t3_manifest)
                module = a.module.expanduser().resolve(strict=True)
                if not module.is_file() or module.name != 'orbis.ko':
                    raise ValueError('reload-kernel requires an existing orbis.ko file')
                target = directory / 'share' / ('module-' + secrets.token_hex(8) + '.ko')
                shutil.copyfile(module, target)
                return submit(directory, 'reload-kernel', module=target.name,
                              sha256=hashlib.sha256(target.read_bytes()).hexdigest())
        return wait_up(directory, process)
    except (OSError, ValueError, RuntimeError, TimeoutError, subprocess.SubprocessError) as error:
        print(f'Orbis dev: {error}', file=sys.stderr)
        return 1
