"""Persistent S24 lifecycle using read-only virtio-9p exports and a serial sh.

No host RPC server: the detached worker only owns/drains the existing runner.
Commands talk directly to QEMU's stock sockets. All state/artifacts are private.
"""
from argparse import Namespace
import base64
from collections import deque
from contextlib import contextmanager
import fcntl
import gzip
import json
import os
from pathlib import Path
import re
import secrets
import shlex
import signal
import socket
import stat
import subprocess
import sys
import time
import zlib

import pad_script


# Preserve VM/build selection, including unset values, without recording the
# caller's whole environment (which may contain unrelated credentials).
RELOAD_ENV = ('MAKEOBJDIRPREFIX', 'ACCEL', 'A1_ACCEL', 'CPU', 'MEM', 'SMP', 'QEMU',
              'QEMU_PREFIX', 'QEMU_VHOST', 'EFI_CODE', 'EFI_VARS', 'X86JIT_DIR',
              'LLVM_BIN', 'FREEBSD_SRC', 'PATH')
SHUTDOWN_SECONDS = 30
SHUTDOWN_DIAGNOSTIC_SECONDS = 15
OBSERVER_MAX_SECONDS = 1800
OBSERVER_MAX_BYTES = 16 * 1024 * 1024
ARM64_RELOAD_REFUSAL = ('arm64-reload-kernel: module overlay preparation is amd64-only; '
                        'rebuild the arm64 image, then dev down/up')


class DevStopRequested(RuntimeError):
    pass


class TitleWatchdog:
    """One read-only capture per successful deploy; the dev worker owns the timer.

    Follow contexts created beyond the cursor between prepare and launch.
    Only a positive draw count on one of those contexts disarms the timer.
    """
    def __init__(self, directory):
        self.directory = Path(directory)
        self.generation = None
        self.offset = 0
        self.done = False
        self.next_poll = 0
        self.contexts = set()

    def poll(self, *, on_idle=None):
        now = time.monotonic()
        if now < self.next_poll:
            return
        self.next_poll = now + 1
        try:
            with operation(self.directory):
                state = json.loads((self.directory / 'state.json').read_text())
                if state['phase'] != 'ready':
                    return
                path = self.directory / 'title-watch.json'
                if not path.exists():
                    return
                record = json.loads(path.read_text())
                if record['generation'] != self.generation:
                    self.generation = record['generation']
                    self.offset = record['offset']
                    self.done = False
                    self.contexts.clear()
                if self.done:
                    return
                log = Path(record['run_dir']) / 'opgpu-backend.log'
                try:
                    with log.open('rb') as stream:
                        if log.stat().st_size < self.offset:
                            self.offset = 0
                            self.contexts.clear()
                        stream.seek(self.offset)
                        while line := stream.readline():
                            if not line.endswith(b'\n'):
                                break
                            self.offset = stream.tell()
                            created = re.search(rb'^opgpu: phase=context_create ctx=([0-9]+)\b', line)
                            if created:
                                self.contexts.add(int(created[1]))
                            draw = re.search(rb'^opgpu: phase=draw_batch ctx=([0-9]+)\b', line)
                            count = re.search(rb'\bdraws=([0-9]+)(?:\s|$)', line)
                            if (draw and int(draw[1]) in self.contexts and count and
                                    int(count[1]) > 0):
                                self.done = True
                                return
                except FileNotFoundError:
                    pass
                if now < record['deadline']:
                    return
                self.done = True  # A failed/incomplete diagnostic never kills the session or retries forever.
                capture_stacks(self.directory, record, reason='no-draw', on_idle=on_idle)
        except ValueError as error:
            if str(error) != 'another dev command is active':
                raise


def capture_stacks(directory, state, *, reason='requested', on_idle=None):
    destination = Path(state['run_dir']) / ('stacks-' + reason + '-' + secrets.token_hex(4) + '.txt')
    try:
        output = shell(directory, 'sh /mnt/dev-guest.sh stacks', timeout=150, guest_timeout=120,
                       max_output=8 * 1024 * 1024, on_idle=on_idle)
    except (OSError, RuntimeError, TimeoutError) as error:
        destination.write_text(f'dev-stacks {reason} incomplete: {error}\n')
        raise
    destination.write_text(f'dev-stacks reason={reason}\n' + output)
    return destination, output


def stacks(a, harness):
    directory = Path(a.out, 'dev').resolve()
    with operation(directory):
        state = read_state(directory, harness)
        destination, output = capture_stacks(directory, state)
        print(output, end='')
        print(f'dev stacks: {destination}')
    return 0


def update_state(directory, **changes):
    path = directory / 'state.json'
    state = json.loads(path.read_text())
    state.update(changes)
    temporary = directory / 'state.new'
    temporary.write_text(json.dumps(state, indent=2) + '\n')
    temporary.replace(path)


def read_state(directory, harness, *, ready=True):
    state = json.loads((directory / 'state.json').read_text())
    if state.get('version') != 2:
        raise ValueError('unsupported dev state version; use dev down before a fresh dev up')
    if not harness.owner_alive(state.get('owner', '')):
        raise ValueError('dev worker is gone; use dev down to inspect/retire the state')
    if ready and (state.get('phase') != 'ready' or
                  not harness.owner_alive(state.get('qemu_owner', ''))):
        raise ValueError(f"dev is {state.get('phase')}; see {directory / 'worker.log'}")
    return state


@contextmanager
def operation(directory):
    """Serialize deploy/down without a second daemon or persistent client lock."""
    with (directory / 'operation.lock').open('a') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as error:
            raise ValueError('another dev command is active') from error
        yield


def shared_apps(a, harness):
    """Inspect names/metadata and SFO identity only; never open app payloads."""
    apps = {}
    for directory in [*(getattr(a, 'title_app', None) or []),
                      *(getattr(a, 'share_app', None) or [])]:
        root = Path(directory).expanduser().resolve(strict=True)
        if not root.is_dir() or (root / 'sce_sys').is_symlink():
            raise ValueError(f'shared app must be a directory with regular sce_sys: {root}')
        title = harness.sfo_title_id(root / 'sce_sys/param.sfo')
        if title in apps:
            raise ValueError(f'duplicate shared TITLE_ID: {title}')
        for name in ('eboot.bin', 'sce_sys/param.sfo'):
            path = root / name
            if path.is_symlink() or not path.is_file():
                raise ValueError(f'shared app requires regular {name}: {root}')
        if (root / 'eboot.bin').stat().st_mode & 0o111 == 0:
            raise ValueError('shared app eboot.bin is not executable; p9fs passes host modes '
                             '(chmod a+x on a private copy)')
        # QEMU exports this exact root. Reject links/special files rather than
        # following a link outside the owner's explicitly selected app tree.
        def walk_error(error):
            raise error
        for parent, directories, files in os.walk(root, followlinks=False, onerror=walk_error):
            for name in directories + files:
                path = Path(parent, name)
                if path.is_symlink() or not (path.is_dir() or path.is_file()):
                    raise ValueError(f'shared app contains a link or special node: {path}')
        if ',' in str(root):
            raise ValueError('shared app paths must be comma-free (QEMU option syntax)')
        out = Path(a.out).expanduser().resolve()
        if out == root or out.is_relative_to(root):
            raise ValueError('dev --out must stay outside every shared app (source is never written)')
        if getattr(a, 'label', None):
            run = (out / 'runs' / a.label).resolve()
            if root == run or root.is_relative_to(run) or run.is_relative_to(root):
                raise ValueError('shared app must stay outside the run directory (which is replaced)')
        control = (out / 'dev').resolve()
        if root == control or root.is_relative_to(control) or control.is_relative_to(root):
            raise ValueError('shared app must stay outside the dev control directory')
        if Path(harness.OBJ).resolve().is_relative_to(root):
            raise ValueError('image lock directory must stay outside every shared app')
        apps[title] = str(root)
    return apps


def qemu_args(directory, apps=None):
    for name in ('control.sock',):
        path = str(directory / name)
        if ',' in path or len(os.fsencode(path)) > 100:
            raise ValueError('dev socket paths must be short and comma-free; use --out /private/tmp/s24')
    args = []
    for title, root in (apps or {}).items():
        if ',' in root:
            raise ValueError('shared app paths must be comma-free')
        args += ['-fsdev', f'local,id=dev{title},path={root},security_model=none,readonly=on',
                 '-device', f'virtio-9p-pci,fsdev=dev{title},mount_tag=dev{title}']
    return args


class TerminalStream:
    """Decode live nmdm lines from the results port into the terminal artifact."""
    def __init__(self, path):
        self.file = path.open('wb')
        self.pos = 0

    def read(self, channel):
        channel._read()
        *lines, partial = channel.buf[self.pos:].split(b'\n')
        retained = []
        for line in lines:
            if line.startswith(b'S24-TERMINAL '):
                self.file.write(line[len(b'S24-TERMINAL '):].removesuffix(b'\r') + b'\n')
            else:
                retained.append(line + b'\n')
        # Keep control/results text for the normal section parser, but do not
        # retain an unbounded duplicate of the persistent terminal stream.
        channel.buf = channel.buf[:self.pos] + b''.join(retained)
        self.pos = len(channel.buf)
        channel.buf += partial
        channel.pos = min(channel.pos, len(channel.buf))
        self.file.flush()

    def close(self):
        self.file.close()


def guest_exited(console):
    # Also recognize an exit already consumed by Console.expect: recovery
    # after a missing result trailer must still power off from the root shell.
    return re.search(rb'(?m)^S24-GUEST-EXIT=[0-9]+\r?$', console.buf)


def wait_ready(console, channel, terminal, timeout):
    """Startup can finish with failure/exit as well as readiness."""
    deadline = time.monotonic() + timeout
    observing = False
    login_started = False
    while True:
        terminal.read(channel)
        channel.check_panic('development readiness')
        if (re.search(rb'(?m)^S24-DEV-FAILED .*\r?$', channel.buf) or guest_exited(console)):
            return False
        started = re.search(rb'(?m)^S24-DEV-WAIT seconds=([0-9]+)\r?$', channel.buf)
        if started and not observing:
            # Module preparation/boot have separate budgets. Once guest
            # observation begins, enforce --wait even if its loop stalls.
            deadline = min(deadline, time.monotonic() + int(started[1]) + 5)
            observing = True
        login = re.search(rb'(?m)^S24-PAD-LOGIN-START seconds=([0-9]+)\r?$', channel.buf)
        if login and not login_started:
            # Independent of --wait and the guest observation loop: its clock
            # starts when Sony launches, before ShellUI emits any gate.
            deadline = min(deadline, time.monotonic() + int(login[1]) + 2)
            login_started = True
        left = deadline - time.monotonic()
        if left <= 0:
            raise TimeoutError('dev readiness deadline')
        if re.search(rb'(?m)^S24-DEV-READY\r?$', channel.buf):
            return True
        console.pump(min(left, 0.1))


def wait_for_exit(console, channel, backend=None, *, terminal=None, timeout=None, watchdog=None):
    # The root shell echoes "echo S24-GUEST-EXIT=$?" when starting guest.sh.
    # Only its eventual numeric output ends the persistent session.
    deadline = time.monotonic() + timeout if timeout is not None else None
    def drain(timeout=0):
        if terminal:
            terminal.read(channel)
        if deadline is not None and time.monotonic() >= deadline:
            raise TimeoutError('dev guest teardown deadline')
        console.pump(timeout)
        channel.check_panic('development session')
        if backend and backend.process.poll() is not None:
            raise RuntimeError(f'opgpu backend exited during development session (returncode {backend.process.returncode}; negative = signal)')
        if len(console.buf) > 2 * 1024 * 1024:
            console.buf = console.buf[-1024 * 1024:]
            console.pos = 0
            channel.cpos = 0
            del console.lines[:-8192]
    while not guest_exited(console):
        drain(0.1)
        if watchdog:
            try:
                watchdog.poll(on_idle=drain)
            except (OSError, RuntimeError, TimeoutError) as error:
                print(f'dev automatic stacks incomplete: {error}', flush=True)


def stop_failed_start(directory, console, channel, terminal, *, deadline=None):
    """Ask the running guest to unwind; the caller then powers off from COM1."""
    if not guest_exited(console):
        if deadline is None:
            deadline = time.monotonic() + 30
        shell(directory, 'touch /tmp/s24/dev.stop', timeout=max(0, min(10, deadline - time.monotonic())))
        wait_for_exit(console, channel, terminal=terminal,
                      timeout=max(0, deadline - time.monotonic()))


def poweroff(console, *, deadline=None):
    # One bounded shutdown budget, including UART writes and QEMU exit.
    if deadline is None:
        deadline = time.monotonic() + SHUTDOWN_SECONDS
    left = deadline - time.monotonic()
    if left <= 0:
        raise TimeoutError('dev clean shutdown deadline')
    console.send('poweroff\r', timeout=min(5, left))
    console.expect(r'Uptime|Powering off|halted', max(0, deadline - time.monotonic()))
    console.wait_exit(max(0, deadline - time.monotonic()))


def shutdown_record(run, record=None):
    path = run / 'shutdown.json'
    if record is not None:
        temporary = path.with_suffix('.new')
        temporary.write_text(json.dumps(record, indent=2) + '\n')
        temporary.replace(path)
    return json.loads(path.read_text()) if path.exists() else {}


def active_shutdown_request(directory, run):
    """A dead caller, previous worker or expired request cannot shorten shutdown."""
    try:
        request = json.loads((directory / 'shutdown-request.json').read_text())
        state = json.loads((directory / 'state.json').read_text())
        now = time.monotonic()
        if not (request['created'] <= now and
                request['created'] < request['deadline'] <= request['created'] + SHUTDOWN_SECONDS
                and request['worker'] == state['owner'] and request['run_dir'] == str(run.resolve())):
            return None
        import syscore_explore
        if not syscore_explore.owner_alive(request['requester']):
            return None
        if now >= request['deadline']:
            # A live down caller still holding operation.lock owns its expired
            # window: do not grant it another 30 seconds. A leftover file does
            # not own that lock and must not affect a later shutdown.
            with (directory / 'operation.lock').open('r') as lock:
                try:
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    return request
            return None
        return request
    except (OSError, ValueError, KeyError, TypeError):
        return None


def force_vm(directory, run, reason, stop):
    """Caller owns shutdown.lock. Diagnostics precede a disposable VM stop."""
    started = time.monotonic()
    record = dict(mode='pending', stage='diagnostics', reason=reason,
                  diagnostics='shutdown-diagnostics.txt', complete=False)
    shutdown_record(run, record)
    diagnostic = run / record['diagnostics']
    diagnostic.write_text(f'Dev forced-stop diagnostics: {reason}\n')
    diagnostic_deadline = time.monotonic() + SHUTDOWN_DIAGNOSTIC_SECONDS
    try:
        output = shell(directory, 'sh /mnt/dev-guest.sh shutdown-diagnostics',
                       timeout=SHUTDOWN_DIAGNOSTIC_SECONDS)
    except (OSError, TimeoutError, RuntimeError) as error:
        # shell includes received output in its exception on timeout/disconnect.
        output = f'Diagnostics incomplete: {error}\n'
        if 'expected serve or deploy TITLE_ID generation' in str(error):
            # Live sessions may still have the previous ISO. Stock prison0
            # commands provide the same evidence without requiring a reboot.
            script = ('jls & ps -axlww -J sony & '
                      'if [ -n "${JID:-}" ]; then '
                      'pids=$(ps -ax -o jid= -o pid= | awk -v j="$JID" \'$1==j {print $2}\'); '
                      'else pids=$(ps -ax -J sony -o pid=); fi; for p in $pids; do '
                      'timeout --foreground -k 1 2 procstat -kk "$p" & done; wait')
            left = diagnostic_deadline - time.monotonic()
            if left > 0:
                try:
                    output += 'Legacy guest diagnostic fallback:\n' + shell(directory,
                        'sh -c ' + shlex.quote(script), timeout=left)
                except (OSError, TimeoutError, RuntimeError) as fallback_error:
                    output += f'Legacy diagnostics incomplete: {fallback_error}\n'
    with diagnostic.open('a') as log:
        log.write(output)
    record['stage'] = 'forcing'
    shutdown_record(run, record)
    try:
        record['method'] = stop()
    except (OSError, TimeoutError, RuntimeError, subprocess.TimeoutExpired) as error:
        record.update(mode='failed', stage='stop-failed', error=str(error))
        shutdown_record(run, record)
        raise
    record.update(mode='forced', stage='complete', complete=True,
                  elapsed_seconds=time.monotonic() - started)
    shutdown_record(run, record)
    print(f'dev VM forced stop ({record["method"]}): {reason}; diagnostics: {diagnostic}', flush=True)


def shutdown_vm(console, directory, run):
    """Worker owns the clean window and records clean versus forced shutdown."""
    console.p.poll()  # Reap an exited child before waiting for the down caller's lock.
    with (directory / 'shutdown.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        record = shutdown_record(run)
        if record.get('complete'):
            return record['mode'] == 'clean'  # Parent may have stopped an older worker's VM.
        deadline = time.monotonic() + SHUTDOWN_SECONDS
        request = active_shutdown_request(directory, run)
        if request:
            deadline = min(deadline, request['deadline'])
        shutdown_record(run, dict(mode='pending', stage='clean', deadline=deadline, complete=False))
        try:
            poweroff(console, deadline=deadline)
        except (OSError, TimeoutError, EOFError, RuntimeError) as error:
            def stop():
                if console.p.poll() is not None:
                    return 'already-exited'
                try:
                    # run.sh execs QEMU; use its existing mux before SIGKILL.
                    console.send('\x01x', timeout=1)
                    console.p.wait(timeout=5)
                    return 'qemu-mux-quit'
                except (OSError, TimeoutError, subprocess.TimeoutExpired):
                    console.p.kill()
                    console.p.wait(timeout=5)
                    return 'qemu-sigkill'
            force_vm(directory, run, str(error), stop)
            return False
        shutdown_record(run, dict(mode='clean', stage='complete', complete=True))
        return True


def shell(directory, command, *, timeout=240, guest_timeout=180, max_output=1024 * 1024,
          on_line=None, on_idle=None):
    """Run one bounded prison0 command through stock sh on the command port
    (amd64: the COM2 results port; arm64: virtio serial port 2).

    A fresh marker rejects stale/partial replies. UART pacing matches Console;
    the helper is on the boot ISO so the command itself fits the small FIFO.
    on_idle keeps the worker's console/terminal draining during both paced
    transmission and quiet receives, without extending the command deadline.
    """
    token = 'DEV-' + secrets.token_hex(12)
    body = (f'timeout --foreground -k 2 {guest_timeout} sh -c {shlex.quote("exec " + command)} < /dev/null; '
            f'printf "\\n{token}:%s\\n" "$?"\n')
    # The persistent shell receives no quotes or escapes. A reset completes
    # any truncated word/pipeline; only a child sh parses the decoded command.
    # Thus SIGINT, a send timeout or a broken socket cannot poison later lines.
    wire = '\n:;\necho ' + base64.b64encode(body.encode()).decode() + ' | base64 -d | sh\n'
    deadline = time.monotonic() + timeout
    chunks = deque()
    size = 0
    pending = bytearray()
    def diagnostic():
        return b''.join(chunks).decode('utf-8', 'replace')
    def remaining():
        left = deadline - time.monotonic()
        if left <= 0:
            raise TimeoutError(f'dev guest command timed out after {timeout}s: {command}\n'
                               + diagnostic())
        return left
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as channel:
        try:
            channel.settimeout(remaining())
            channel.connect(str(directory / 'control.sock'))
            for byte in wire.encode():
                if on_idle is not None:
                    on_idle()
                channel.settimeout(remaining())
                channel.sendall(bytes([byte]))
                time.sleep(0.01)
            pattern = re.compile(rb'(?:^|\n)' + token.encode() + rb':([0-9]+)\r?\n')
            while True:
                if on_idle is not None:
                    on_idle()
                channel.settimeout(min(remaining(), 0.1) if on_idle is not None else remaining())
                try:
                    part = channel.recv(65536)
                except socket.timeout:
                    if on_idle is None:
                        raise
                    continue
                if not part:
                    raise RuntimeError('dev serial disconnected before command completion:\n'
                                       + diagnostic())
                # Search only completed new lines. Never copy/rescan the whole
                # export on each UART receive; streamed data goes straight to disk.
                lines = part.split(b'\n')
                for index, piece in enumerate(lines):
                    pending.extend(piece)
                    if len(pending) > max_output:
                        del pending[:-max_output]
                    if index == len(lines) - 1:
                        break
                    line = bytes(pending)
                    pending.clear()
                    match = pattern.fullmatch(b'\n' + line + b'\n')
                    if match:
                        output = diagnostic()
                        status = int(match[1])
                        if status:
                            reason = 'timed out' if status in (124, 137) else 'failed'
                            raise RuntimeError(f'dev guest command {reason} ({status}): {command}\n{output}')
                        return output
                    if on_line is not None:
                        on_line(line.removesuffix(b'\r'))
                    chunks.append(line + b'\n')
                    size += len(line) + 1
                    while size > max_output and chunks:
                        excess = size - max_output
                        first = chunks.popleft()
                        if len(first) > excess:
                            chunks.appendleft(first[excess:])
                            size -= excess
                        else:
                            size -= len(first)

        except TimeoutError as error:
            raise TimeoutError(f'dev serial command timed out after {timeout}s: {command}\n'
                               + diagnostic()) from error


def validate_up(a, harness):
    harness.validate_arch(a)
    if not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9_.-]*', a.label):
        raise ValueError('dev --label must be a simple run directory name')
    if Path(a.out).resolve().is_relative_to(Path(harness.REPO).resolve()):
        raise ValueError('dev artifacts must stay outside the repository (ADR-000)')
    apps = shared_apps(a, harness)
    if a.launch != 'mini' or not apps or not a.lnc_kick:
        raise ValueError('dev up requires --launch mini, --title-app or --share-app, and --lnc-kick')
    if a.launch_title or a.launch_at is not None or a.save_baseline or a.observer or a.pad_native_trace:
        raise ValueError('dev up does not accept scheduled launches, baseline saving or bounded observers')
    if a.wait < 1:
        raise ValueError('--wait must be positive (home/pad readiness budget)')
    if not 1 <= getattr(a, 'stacks_after', 120) <= 86400:
        raise ValueError('--stacks-after must be 1..86400 seconds')
    # Validate the requester without scheduling a launch at boot.
    request = Namespace(**vars(a))
    request.launch_title, request.launch_at = next(iter(apps)), 0
    config = harness.launch_requester_config(request)
    if any(marker not in config['data'] for marker in
           (b'dev stop complete\0', b'sceLncUtilForceKillApp\0', b'dev stop state retry\0',
            b'dev fallback probe v1\0', b'dev wait-absent complete\0')):
        raise ValueError('rebuild --lnc-kick with dev PID probe and absence verification before dev up')


def up(a, harness):
    validate_up(a, harness)
    directory = Path(a.out, 'dev').resolve()
    qemu_args(directory)  # Refuse unusable paths before reserving the session.
    directory.mkdir(mode=0o700)  # Never silently replace a live or stale session.
    remembered = list(sys.argv[1:])
    # Freeze environment-derived argparse defaults too; explicit options win
    # on the next command even when its caller has a different environment.
    for option, value in (('--firmware', getattr(a, 'firmware', None)),
                          ('--lnc-kick', getattr(a, 'lnc_kick', None))):
        if value is not None and not any(arg == option or arg.startswith(option + '=')
                                         for arg in remembered):
            remembered += [option, str(value)]
    environment = {name: os.environ.get(name) for name in RELOAD_ENV}
    environment['MAKEOBJDIRPREFIX'] = str(harness.OBJ)
    state = dict(version=2, arch=getattr(a, 'arch', 'amd64'), phase='starting', owner='', qemu_owner='',
                 run_dir=str(Path(a.out, 'runs', a.label).resolve()),
                 apps=shared_apps(a, harness), audio=bool(getattr(a, 'audio', None)),
                 stacks_after=getattr(a, 'stacks_after', 120),
                 restart=dict(argv=remembered, cwd=os.getcwd(), environment=environment))
    # Preserve exact argv/options/environment, including --private-lock.
    argv = [sys.executable, '-B', str(Path(harness.HERE, 'syscore_explore.py')),
            *sys.argv[1:], '--dev-worker']
    # Publish the child's identity before down can signal startup. The up
    # caller's PID must never be mistaken for the detached worker's PID.
    with operation(directory):
        (directory / 'state.json').write_text(json.dumps(state) + '\n')
        try:
            with (directory / 'worker.log').open('wb') as log:
                worker = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=log,
                                          stderr=subprocess.STDOUT, start_new_session=True)
            update_state(directory, owner=f'{worker.pid} {harness.lstart(worker.pid)}')
        except BaseException:
            update_state(directory, phase='failed')
            raise
    deadline = time.monotonic() + harness.startup_timeout(a)
    while time.monotonic() < deadline:
        state = json.loads((directory / 'state.json').read_text())
        if state['phase'] == 'ready':
            read_state(directory, harness)
            print(f'dev ready: {state["run_dir"]}; use dev deploy/logs/down with --out {a.out}')
            return 0
        if worker.poll() is not None or state['phase'] in ('failed', 'stopped'):
            raise RuntimeError(f'dev up failed; see {directory / "worker.log"}')
        time.sleep(0.2)
    worker.terminate()  # The worker unwinds the guest and powers off before exit.
    worker.wait(timeout=90)
    raise TimeoutError(f'dev up still waiting; state retained at {directory}')


def worker(a, harness):
    directory = Path(a.out, 'dev').resolve()
    a.dev_directory = str(directory)
    stop_requested = False
    def interrupted(signum, frame):
        nonlocal stop_requested
        stop_requested = True
        raise DevStopRequested(f'dev worker received signal {signum}')
    signal.signal(signal.SIGTERM, interrupted)
    try:
        # up publishes Popen's identity under this short lock. Wait until it
        # has finished, so parent and child never race on state.new.
        with (directory / 'operation.lock').open('a') as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            update_state(directory, owner=f'{os.getpid()} {harness.lstart(os.getpid())}', phase='booting')
        result = harness.run(a)
        record = shutdown_record(Path(json.loads((directory / 'state.json').read_text())['run_dir']))
        forced = record.get('complete') and record.get('mode') == 'forced'
        stopped = result == 0 or (stop_requested and record.get('mode') == 'clean')
        update_state(directory, phase='forced' if forced else ('stopped' if stopped else 'failed'))
        return 0 if stopped else result
    except DevStopRequested:
        # Waiting on Lock or preparing the module: their context/finally blocks
        # have released the lock and stopped the preparation VM before here.
        update_state(directory, phase='stopped')
        return 0
    except BaseException:
        update_state(directory, phase='failed')
        raise


def deploy_observer_config(a):
    seconds = getattr(a, 'observer_seconds', 30)
    if not isinstance(seconds, int) or not 1 <= seconds <= OBSERVER_MAX_SECONDS:
        raise ValueError('--observer-seconds must be in 1..1800')
    source = getattr(a, 'observer', None)
    if source is None:
        return None
    path = Path(source).expanduser()
    if not path.is_file():
        raise ValueError('--observer must name a regular file')
    with path.open('rb') as stream:
        if not stat.S_ISREG(os.fstat(stream.fileno()).st_mode):
            raise ValueError('--observer must name a regular file')
        data = stream.read(65537)
    if len(data) > 65536 or not data.isascii() or b'\0' in data:
        raise ValueError('--observer must be ASCII D source, at most 64 KiB, without NULs')
    return dict(path=str(path.resolve()), data=data, seconds=seconds)


def send_deploy_observer(directory, observer):
    # Compress first, then bound each paced UART command independently. Even
    # incompressible 64 KiB source must fit shell()'s per-command send budget.
    send_source(directory, 'observer-source', observer['data'])


def send_source(directory, action, data):
    """Reuse the bounded compressed UART upload for authored shell/D source."""
    encoded = base64.b64encode(gzip.compress(data, mtime=0)).decode('ascii')
    for offset in range(0, len(encoded), 4096):
        mode = 'reset' if offset == 0 else 'append'
        shell(directory, f'sh /mnt/dev-guest.sh {action} {mode} {encoded[offset:offset + 4096]}')
    shell(directory, f'sh /mnt/dev-guest.sh {action} ready')


def control_reply(output):
    """COM2 multiplexes full terminal records with control command replies."""
    return ''.join(line for line in output.splitlines(keepends=True)
                   if not line.startswith('S24-TERMINAL '))


def pad(a, harness):
    directory = Path(a.out, 'dev').resolve()
    generation = None
    token = secrets.token_hex(8)
    try:
        with operation(directory):
            read_state(directory, harness)
            if getattr(a, 'cancel', False):
                if a.script is not None:
                    raise ValueError('dev pad --cancel takes no SCRIPT')
                print(shell(directory, 'sh /mnt/dev-guest.sh pad-cancel',
                            timeout=15, guest_timeout=8), end='')
                return 0
            if not 1 <= a.wait <= 86400:
                raise ValueError('dev pad --wait must be in 1..86400')
            if a.script is None:
                raise ValueError('dev pad requires SCRIPT or --cancel')
            steps = pad_script.parse(a.script, a.wait)
            generation = directory / ('pad-' + token)
            generation.mkdir()
            (generation / 'plan.json').write_text(json.dumps(steps, indent=2) + '\n')
            send_source(directory, 'pad-source', pad_script.guest_script(steps).encode('ascii'))
            started = control_reply(shell(directory, f'sh /mnt/dev-guest.sh pad {token}',
                                          timeout=15, guest_timeout=5))
            match = re.search(r'^pad-job ([0-9]+) ' + token + r'\r?$', started, re.M)
            if not match or int(match[1]) <= 1:
                raise RuntimeError('missing pad job pid: ' + started)
        deadline = time.monotonic() + a.wait + 10
        while True:
            # Short polls leave cancellation and down able to use COM2.
            with operation(directory):
                output = control_reply(shell(directory, f'sh /mnt/dev-guest.sh pad-status {token}',
                                             timeout=15, guest_timeout=5))
            if 'pad-script-worker-rc=' in output:
                break
            if output.strip() != 'pad-script-pending':
                raise RuntimeError('dev pad incomplete:\n' + output)
            if time.monotonic() >= deadline:
                raise TimeoutError('dev pad deadline')
            time.sleep(0.2)
        summary = pad_script.summarize(steps, output.replace('\r\n', '\n'), '')
        if (not summary['complete'] or any(step['status'] != 'applied' for step in summary['steps'])
                or not re.search(r'^pad-script-worker-rc=0\r?$', output, re.M)
                or 'PAD NEUTRAL FAILED:' in output):
            raise RuntimeError('dev pad incomplete:\n' + output)
        (generation / 'result.txt').write_text(output)
        print(output, end='')
        print(f'dev pad sent {len(steps)} steps; {generation}')
    except BaseException as error:
        cleanup = ''
        # A busy refusal belongs to the existing caller; leave that job alone.
        if not (isinstance(error, RuntimeError) and 'previous pad job still running' in str(error)):
            try:
                with operation(directory):
                    read_state(directory, harness)
                    # The start reply may be lost and another caller may have
                    # replaced the job before this lock was reacquired.
                    command = f'sh /mnt/dev-guest.sh pad-cancel {token}'
                    shell(directory, command, timeout=15, guest_timeout=8)
            except BaseException as cancel_error:
                cleanup = f'\nPAD CANCELLATION FAILED: {cancel_error}; buttons may still be held'
                print(cleanup, file=sys.stderr)
        if generation is not None:
            (generation / 'result.txt').write_text(f'{type(error).__name__}: {error}' + cleanup + '\n')
        raise
    return 0


def deploy(a, harness):
    observer = deploy_observer_config(a)
    directory = Path(a.out, 'dev').resolve()
    with operation(directory):
        state = read_state(directory, harness)
        apps = shared_apps(Namespace(share_app=[a.app_dir], out=a.out), harness)
        title, root = next(iter(apps.items()))
        if state['apps'].get(title) != root:
            raise ValueError('deploy path and TITLE_ID must match --share-app or --title-app at dev up; '
                             'new IDs require original registration first')
        generation = directory / ('deploy-' + secrets.token_hex(8))
        generation.mkdir()
        (generation / 'source.json').write_text(json.dumps(apps, indent=2) + '\n')
        # Disarm the previous generation before a stop/relaunch, including failures.
        (directory / 'title-watch.json').unlink(missing_ok=True)
        try:
            command = f'sh /mnt/dev-guest.sh deploy-prepare {title} {generation.name}'
            if observer:
                (generation / 'observer-plan.json').write_text(json.dumps(
                    dict(source=observer['path'], seconds=observer['seconds']), indent=2) + '\n')
                send_deploy_observer(directory, observer)
                command += f" {observer['seconds']}"
            output = shell(directory, command)
            # Preparation has stopped the previous title. Keep fast launch draws
            # by fencing before the separate launch command reaches the guest.
            backend_log = Path(state['run_dir']) / 'opgpu-backend.log'
            offset = backend_log.stat().st_size if backend_log.exists() else 0
            output += shell(directory, f'sh /mnt/dev-guest.sh deploy-launch {title} {generation.name}')
        except (OSError, RuntimeError, TimeoutError) as error:
            (generation / 'result.txt').write_text(str(error) + '\n')
            raise
        (generation / 'result.txt').write_text(output)
        watch = dict(generation=generation.name, run_dir=state['run_dir'], offset=offset,
                     deadline=time.monotonic() + state.get('stacks_after', 120))
        temporary = directory / 'title-watch.new'
        temporary.write_text(json.dumps(watch) + '\n')
        temporary.replace(directory / 'title-watch.json')
        print(output, end='')
        print(f'dev deployed {title}; {generation}')
    return 0


def down(a, harness):
    directory = Path(a.out, 'dev').resolve()
    if not directory.exists():
        print('dev is down')
        return 0
    with operation(directory):
        return _down(directory, harness)


def _down(directory, harness):
    try:
        return _down_session(directory, harness)
    finally:
        (directory / 'shutdown-request.json').unlink(missing_ok=True)


def _down_session(directory, harness):
    """Caller holds operation.lock through shutdown and state retirement."""
    state = json.loads((directory / 'state.json').read_text())
    run = Path(state['run_dir'])
    run.mkdir(parents=True, exist_ok=True)
    owner, qemu = state.get('owner', ''), state.get('qemu_owner', '')
    if harness.owner_alive(owner) or harness.owner_alive(qemu):
        created = time.monotonic()
        deadline = created + SHUTDOWN_SECONDS
        request = dict(created=created, deadline=deadline, worker=owner, run_dir=str(run.resolve()),
                       requester=f'{os.getpid()} {harness.lstart(os.getpid())}')
        (directory / 'shutdown-request.json').write_text(json.dumps(request) + '\n')
        if state.get('phase') in ('starting', 'booting', 'preparing-module') and harness.owner_alive(owner):
            try:
                os.kill(int(owner.split(' ', 1)[0]), signal.SIGTERM)
            except ProcessLookupError:
                pass
        else:
            try:
                command = 'sh /mnt/dev-guest.sh down'
                output = shell(directory, command, timeout=10)
                if state.get('audio'):
                    (run / 'sndstat-down.txt').write_text(output)
            except (OSError, RuntimeError, TimeoutError) as error:
                (run / 'shutdown-request-error.txt').write_text(str(error) + '\n')
                print(f'dev down guest cleanup failed: {error}', file=sys.stderr)
        while (harness.owner_alive(owner) or harness.owner_alive(qemu)) and time.monotonic() < deadline:
            time.sleep(0.2)
        # A current worker owns this lock through its clean window, diagnostic
        # capture and forced stop. An older/crashed worker needs the down caller
        # to do that work. Never race two diagnostic readers on COM2.
        finish_deadline = time.monotonic() + SHUTDOWN_DIAGNOSTIC_SECONDS + 15
        while harness.owner_alive(qemu):
            with (directory / 'shutdown.lock').open('a') as lock:
                try:
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    pass
                else:
                    if not harness.owner_alive(qemu):
                        break
                    def stop():
                        # Recheck the PID plus start time after diagnostics.
                        signalled = harness.owner_alive(qemu)
                        if signalled:
                            try:
                                os.kill(int(qemu.split(' ', 1)[0]), signal.SIGKILL)
                            except ProcessLookupError:
                                signalled = False
                        end = time.monotonic() + 5
                        while harness.owner_alive(qemu) and time.monotonic() < end:
                            time.sleep(0.1)
                        if harness.owner_alive(qemu):
                            raise TimeoutError('dev QEMU survived SIGKILL; state retained')
                        return 'qemu-sigkill' if signalled else 'already-exited'
                    force_vm(directory, run, 'clean shutdown exceeded 30s or worker exited', stop)
                    break
            if time.monotonic() >= finish_deadline:
                raise TimeoutError('dev shutdown coordinator did not finish; state retained')
            time.sleep(0.1)
        # QEMU must be gone and the worker must release its image/backend locks
        # before retiring state or starting the next preparation/boot.
        worker_deadline = time.monotonic() + 25  # Backend has a bounded 10s TERM/10s KILL wait.
        while harness.owner_alive(owner) and time.monotonic() < worker_deadline:
            time.sleep(0.1)
        if harness.owner_alive(owner):
            raise TimeoutError('dev worker still owns the image lock; state retained')
    state = json.loads((directory / 'state.json').read_text())
    if harness.owner_alive(state.get('qemu_owner', '')):
        raise RuntimeError('dev QEMU still alive; state retained')
    record = shutdown_record(run)
    if record.get('complete') and record.get('mode') == 'forced':
        update_state(directory, phase='forced')
        state['phase'] = 'forced'
    harness.recover_known_dev_lock(directory.parent)
    # Retain logs and deployment evidence. A fresh up reserves a new dev/.
    retired = directory.with_name('dev-ended-' + secrets.token_hex(6))
    (directory / 'shutdown-request.json').unlink(missing_ok=True)
    directory.rename(retired)
    print(f'dev down ({state["phase"]}); artifacts: {retired}')
    if state['phase'] not in ('stopped', 'forced'):
        raise RuntimeError('dev did not record a completed shutdown; inspect artifacts')
    return 0


def reload_kernel(a, harness):
    started = time.monotonic()
    status = 'failed'
    try:
        if getattr(a, 'arch', 'amd64') == 'arm64':
            raise ValueError(ARM64_RELOAD_REFUSAL)
        module = a.module.expanduser().resolve(strict=True)
        if not module.is_file():
            raise ValueError('reload-kernel requires an existing orbis.ko file')
        directory = Path(a.out, 'dev').resolve()
        with operation(directory):
            state = read_state(directory, harness)
            # Later commands normally omit --arch. The session is authoritative;
            # refuse before down can destroy a working arm64 session.
            if state.get('arch') == 'arm64':
                raise ValueError(ARM64_RELOAD_REFUSAL)
            restart = state.get('restart')
            if not restart:
                raise ValueError('session has no remembered options; use dev down and a fresh dev up')
            # Strip both argparse spellings; preserve all other options and
            # repeated flags. A fresh label retains the previous run's logs.
            argv, skip = [], False
            for arg in restart['argv']:
                if skip:
                    skip = False
                elif arg in ('--module', '--label'):
                    skip = True
                elif not arg.startswith(('--module=', '--label=')):
                    argv.append(arg)
            base = re.sub(r'-reload-[0-9a-f]{8}$', '', Path(state['run_dir']).name)
            label = base + '-reload-' + secrets.token_hex(4)
            argv += ['--module', str(module), '--label', label]
            environment = dict(os.environ)
            for name, value in restart['environment'].items():
                if value is None:
                    environment.pop(name, None)
                else:
                    environment[name] = value
            if not Path(restart['cwd']).is_dir():
                raise ValueError('original dev up working directory is gone')
            down_started = time.monotonic()
            _down(directory, harness)  # Clean or explicitly recorded disposable-VM forced stop.
            print(f'dev reload-kernel shutdown elapsed {time.monotonic() - down_started:.1f}s', flush=True)
            up_started = time.monotonic()
            result = subprocess.run([sys.executable, '-B', str(Path(harness.HERE, 'syscore_explore.py')),
                                     *argv], cwd=restart['cwd'], env=environment)
            print(f'dev reload-kernel startup elapsed {time.monotonic() - up_started:.1f}s', flush=True)
            status = 'ready' if result.returncode == 0 else 'failed'
            return result.returncode
    finally:
        print(f'dev reload-kernel {status}; elapsed {time.monotonic() - started:.1f}s')


class ObserverExport:
    """Decode the existing base64/gzip frame incrementally into a private file."""
    def __init__(self, stream):
        self.stream = stream
        self.started = self.ended = False
        self.decoder = zlib.decompressobj(16 + zlib.MAX_WBITS)
        self.size = 0
        self.error = None

    def line(self, line):
        # Finish draining the serial reply even after corrupt input, so a retry
        # or another command never queues behind the old export.
        if self.error is not None:
            return
        try:
            if line == b'S24-DEV-OBSERVER-DATA-BEGIN':
                if self.started:
                    raise ValueError('duplicate frame')
                self.started = True
            elif line == b'S24-DEV-OBSERVER-DATA-END':
                if not self.started or not self.decoder.eof:
                    raise ValueError('incomplete gzip frame')
                self.ended = True
            elif self.started and not self.ended and not line.startswith(b'S24-TERMINAL '):
                compressed = base64.b64decode(b''.join(line.split()), validate=True)
                # Bound expansion before writing, including a compressed bomb.
                data = self.decoder.decompress(compressed, OBSERVER_MAX_BYTES + 1 - self.size)
                self.size += len(data)
                if self.size > OBSERVER_MAX_BYTES:
                    raise ValueError('observer exceeds its 16 MiB limit')
                if self.decoder.unused_data:
                    raise ValueError('trailing compressed data')
                self.stream.write(data)
        except (ValueError, OSError, EOFError, zlib.error) as error:
            self.error = error

    def finish(self):
        if self.error is not None:
            raise ValueError(str(self.error)) from self.error
        if not self.started or not self.ended:
            raise ValueError('missing frame')


def observer_logs(directory, harness):
    with operation(directory):
        read_state(directory, harness)
        info = shell(directory, 'sh /mnt/dev-guest.sh observer-info')
        match = re.search(r'^dev-observer (deploy-[a-z0-9-]+) ([0-9]+)\r?$', info, re.M)
        if not match or not 0 <= int(match[2]) <= OBSERVER_MAX_SECONDS + 2:
            raise RuntimeError('missing or invalid deploy observer information')
        generation = directory / match[1]
        if not generation.is_dir():
            raise ValueError('observer deploy directory is missing')
        deadline = time.monotonic() + int(match[2]) + 15
    while True:
        # Release both the lock and guest foreground shell between short polls.
        # Ctrl-C leaves no guest wait command blocking pad/down.
        with operation(directory):
            read_state(directory, harness)
            result = shell(directory, f'sh /mnt/dev-guest.sh observer-status {generation.name}',
                           timeout=15, guest_timeout=5)
            status = re.search(r'^observer-dtrace-status=([0-9]+)\r?$', result, re.M)
            if status:
                break
        if control_reply(result).strip() != 'observer-pending':
            raise RuntimeError('missing deploy observer exit status')
        if time.monotonic() >= deadline:
            raise TimeoutError('deploy observer did not end within its deadline')
        time.sleep(0.5)
    # Revalidate after reacquiring: another deploy may have begun meanwhile.
    with operation(directory):
        read_state(directory, harness)
        for part, name in (('txt', 'observer.txt'), ('err', 'observer.err')):
            temporary = generation / (name + '.new')
            try:
                for attempt in range(3):
                    with temporary.open('wb') as stream:
                        export = ObserverExport(stream)
                        shell(directory, f'sh /mnt/dev-guest.sh observer-export {part} {generation.name}',
                              timeout=600, guest_timeout=590, max_output=65536, on_line=export.line)
                        try:
                            export.finish()
                            break
                        except ValueError as error:
                            if attempt == 2:
                                raise RuntimeError(f'invalid compressed observer {part}: {error}') from error
                temporary.replace(generation / name)
            finally:
                temporary.unlink(missing_ok=True)
        with (generation / 'observer.txt').open('rb') as stream:
            ended = any(line.rstrip(b'\r\n') == b'S24-DEV-OBSERVER-END' for line in stream)
        print(f'observer-dtrace-status={status[1]}')
        print(f'observer-end-marker={"present" if ended else "missing"}')
        print(f'dev observer logs: {generation}')
    return 0


def logs(a, harness):
    directory = Path(a.out, 'dev').resolve()
    state = read_state(directory, harness, ready=False)
    if state.get('phase') == 'ready' and state.get('audio'):
        with operation(directory):
            output = shell(directory, 'sh /mnt/dev-guest.sh audio-snapshot logs')
            with Path(state['run_dir'], 'sndstat-logs.txt').open('a') as stream:
                stream.write(output)
    if getattr(a, 'observer', False):
        return observer_logs(directory, harness)
    # klog includes sceKernelDebugOutText via sce_mdbg.c's printf, including
    # loop: lines. No remote tail process, bounded DTrace observer or log RPC.
    paths = [Path(state['run_dir'], name) for name in ('console.log', 'results.log')]
    files = {}
    pending = {path: b'' for path in paths}

    def emit(path, data, *, final=False):
        sys.stdout.buffer.write(data)
        lines = (pending[path] + data).split(b'\n')
        pending[path] = b'' if final else lines.pop()
        for line in lines:
            if b'dynlib vmlib' in line:
                # Preserve pid, comm and the entire kernel diagnostic, including
                # refusals. Keep these visible even amid verbose title output.
                sys.stdout.buffer.write(b'\ndev vmlib [' + path.name.encode() + b']: ' + line + b'\n')
        sys.stdout.buffer.flush()

    try:
        while True:
            for path in paths:
                if path not in files and path.exists():
                    files[path] = path.open('rb')
                if path in files:
                    data = files[path].read(65536)
                    if data:
                        emit(path, data)
            if not harness.owner_alive(state['owner']):
                # Files are already flushed by the worker; drain any remainder.
                for path, stream in files.items():
                    while data := stream.read(65536):
                        emit(path, data)
                    emit(path, b'', final=True)
                return 0
            time.sleep(0.1)
    except KeyboardInterrupt:
        return 0
    finally:
        for stream in files.values():
            stream.close()


def main(a, harness):
    try:
        if a.dev_cmd == 'up':
            return worker(a, harness) if a.dev_worker else up(a, harness)
        return {'deploy': deploy, 'pad': pad, 'stacks': stacks, 'down': down, 'logs': logs,
                'reload-kernel': reload_kernel}[a.dev_cmd](a, harness)
    except (ValueError, OSError, RuntimeError, TimeoutError, subprocess.SubprocessError) as error:
        print(f'syscore_explore dev: {error}', file=sys.stderr)
        return 1
