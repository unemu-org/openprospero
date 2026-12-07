#!/usr/bin/env python3
"""Build and gate on a KVM board; the client only sends committed source and fetches logs.

check.sh all --vm-host bc250 delegates before any local lock, build or image step.
Both gate and dev use ~/op-gate/src, detached at the bundled HEAD, under vm.lock.
Dirty trees are refused; --allow-dirty explicitly sends committed HEAD only.
Board settings live in ~/op-gate/env.sh (initial template: tools/board-env.sh).
Systemd keeps the job alive across disconnects. Inspect op-gate-<run-id>.service
and ~/op-gate/<run-id> before recovering a reservation; never steal vm.lock.
--timeout includes the build (default six hours). --dry-run performs no I/O.
"""
import argparse
import datetime
import json
import os
from pathlib import Path
import re
import secrets
import shlex
import shutil
import signal
import subprocess
import sys
import time

import qemu_uclamp

REPO = Path(__file__).resolve().parents[1]
SSH = ['ssh', '-o', 'BatchMode=yes', '-o', 'ConnectTimeout=10',
       '-o', 'ServerAliveInterval=15', '-o', 'ServerAliveCountMax=2']
RSYNC = ['rsync', '-aL', '--sparse', '-e', shlex.join(SSH),
         '--rsync-path=bash -c ' + shlex.quote('exec rsync "$@"') + ' bash']
LOG_NAMES = ('console.log', 'results.log', 'checks.txt', 'coverage.json', 'profile.json',
             'xlate-checks.log', 'memory-xlate.json', 'time-xlate.json', 'runs',
             'prepare-profile.json', 'mkimage.log', 'm3t3-evidence.json', 'payloads.json', 'title.json')


def host_arg(value):
    # SSH aliases only: also prevents option and rsync remote-shell injection.
    if not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9_.-]*', value):
        raise argparse.ArgumentTypeError('host must be an SSH alias (letters, digits, dot, dash, underscore)')
    return value


def run_id_arg(value):
    if not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9-]{0,63}', value):
        raise argparse.ArgumentTypeError('invalid run id')
    return value


def parse_verdict(text, status):
    """Require one full-run verdict consistent with run.py's status; fail closed."""
    rows = re.findall(r'^(\d+)/(\d+) checks passed(, (\d+) SKIPPED \(not a full pass\))?$', text, re.M)
    if len(rows) != 1:
        raise ValueError('missing or ambiguous full Orbis verdict')
    passed, total, _, skipped = rows[0]
    passed, total, skipped = int(passed), int(total), int(skipped or 0)
    expected = 1 if passed < total else (5 if skipped else 0)
    if not 0 <= passed <= total or total == 0 or status != expected:
        raise ValueError(f'Orbis verdict disagrees with exit status {status}')
    return f'{passed}/{total} checks passed' + (f', {skipped} SKIPPED (not a full pass)' if skipped else '')


def cpu_profile(repo):
    meta = dict(line.split('=', 1) for line in
                (repo/'runtime/orbis-xlate/profiles/reference.meta').read_text().splitlines() if '=' in line)
    base = (repo/'tools/qemu/amd64-cpu.txt').read_text().strip()
    if meta['cpu'] != base + meta['overlay']:
        raise ValueError('reference CPU differs from amd64-cpu.txt masks plus its identity overlay')
    match = re.fullmatch(r'(\d+) sockets?, (\d+) cores?, (\d+) threads?', meta['topology'])
    if not match:
        raise ValueError('invalid reference CPU topology')
    sockets, cores, threads = map(int, match.groups())
    return meta['cpu'] + ',enforce', f'{sockets*cores*threads},sockets={sockets},cores={cores},threads={threads}'


def remote(host, script):
    # The login shell is fish. Every remote shell program goes through bash.
    return [*SSH, host, 'bash -c ' + shlex.quote(script)]


def board_repo():
    return Path.home()/'op-gate/src'


def source_commit(repo, allow_dirty=False):
    commit = subprocess.check_output(['git', '--no-optional-locks', '-C', str(repo), 'rev-parse', 'HEAD'], text=True).strip()
    if not re.fullmatch(r'[0-9a-f]{40,64}', commit):
        raise ValueError('invalid HEAD commit')
    dirty = subprocess.check_output(['git', '--no-optional-locks', '-C', str(repo), 'status', '--porcelain',
                                     '--untracked-files=all'], text=True)
    if dirty:
        if not allow_dirty:
            raise ValueError('dirty source tree; commit changes first, or --allow-dirty to send HEAD only')
        print('warning: --allow-dirty sends committed HEAD only; local changes are excluded', file=sys.stderr)
    return commit


def write_bundle(path, commit):
    subprocess.run(['git', '-C', str(REPO), 'bundle', 'create', str(path), 'HEAD'], check=True)
    heads = subprocess.check_output(['git', 'bundle', 'list-heads', str(path)], text=True)
    if heads.strip() != commit + ' HEAD':
        raise ValueError('HEAD changed during bundle creation; retry')


def checkout_script(commit):
    if not re.fullmatch(r'[0-9a-f]{40,64}', commit):
        raise ValueError('invalid source commit')
    # Used only while the caller owns vm.lock. Never mirror external checkouts.
    return f'''test "$(cat "$HOME/op-gate/vm.lock/owner")" = "$owner"
repo="$HOME/op-gate/src"
test ! -L "$repo"
if test ! -e "$repo"; then git init --quiet --template= "$repo"; fi
test -d "$repo/.git" && test ! -L "$repo/.git"
git -C "$repo" fetch --no-tags "$r/source.bundle" HEAD
test "$(git -C "$repo" rev-parse FETCH_HEAD)" = {commit}
git -C "$repo" checkout --detach --force {commit}
git -C "$repo" clean -fdx
if test ! -e "$HOME/op-gate/env.sh"; then
    cp -f "$repo/tools/board-env.sh" "$HOME/op-gate/env.sh"
fi
if test ! -d "$r/helper"; then
    mkdir "$r/helper"
    cp -f "$repo/tools/gate_remote.py" "$repo/tools/dev_remote.py" "$repo/tools/qemu_uclamp.py" "$r/helper/"
fi
printf '%s\\n' {commit} > "$r/source-commit"
'''


def board_environment():
    config = Path.home()/'op-gate/env.sh'
    data = subprocess.check_output(['bash', '-c',
        'set -euo pipefail; source "$1"; /usr/bin/python3 -c '
        + shlex.quote('import json,os; print(json.dumps(dict(os.environ)))'), 'bash', str(config)], text=True)
    env = json.loads(data)
    if env.get('ACCEL') != 'kvm':
        raise ValueError('board env.sh must select ACCEL=kvm')
    env['PYTHONDONTWRITEBYTECODE'] = '1'
    return env


def check_board(repo, env):
    qemu = env['QEMU']
    version = subprocess.check_output([qemu, '--version'], text=True).splitlines()[0]
    # Read the pin through the same shell function as check.sh, no duplicate version.
    wanted = subprocess.check_output(['sh', '-c', '. "$1"; qemu_tag', 'sh', str(repo/'tools/pins')],
                                     text=True).strip().removeprefix('v')
    if not re.match(r'QEMU emulator version ' + re.escape(wanted) + r'(?:\s|$)', version):
        raise ValueError(f'board QEMU must be {wanted}: {version}')
    if not os.access('/dev/kvm', os.R_OK | os.W_OK):
        raise ValueError('/dev/kvm must be readable and writable')
    return version


def commands(host, run_id, out, commit, title_required, timeout, allow_cold=False):
    relative = f'op-gate/{run_id}'
    unit = f'op-gate-{run_id}.service'
    prefix = f'set -euo pipefail\numask 077\ncd "$HOME"\nowner={shlex.quote(run_id)}\nr="$HOME/{relative}"\n'
    reserve = prefix + '''mkdir -p "$HOME/op-gate"
test ! -e "$r" || { echo 'gate: run directory already exists' >&2; exit 1; }
if ! mkdir "$HOME/op-gate/vm.lock"; then
    echo "gate: board held by $(cat "$HOME/op-gate/vm.lock/kind" 2>/dev/null || echo gate) $(cat "$HOME/op-gate/vm.lock/owner" 2>/dev/null || echo unknown)" >&2
    exit 3
fi
printf '%s\\n' "$owner" > "$HOME/op-gate/vm.lock/owner"
printf '%s\\n' gate > "$HOME/op-gate/vm.lock/kind"
trap 'rm -f -- "$HOME/op-gate/vm.lock/owner" "$HOME/op-gate/vm.lock/kind"; rmdir "$HOME/op-gate/vm.lock"' ERR
mkdir -p "$r/inputs"
for c in python3 git rsync systemd-run systemctl; do command -v "$c"; done
'''
    checkout = prefix + checkout_script(commit)
    start = prefix + f'''systemd-run --user --unit={unit} --working-directory="$HOME/op-gate/src" \\
    -p KillMode=control-group -p RemainAfterExit=yes -p TimeoutStopSec=180 -p UMask=0077 \\
    -p RuntimeMaxSec={timeout + 180} \\
    -p "ExecStopPost=/usr/bin/python3 -B $r/helper/gate_remote.py --cleanup $r" \\
    /usr/bin/python3 -B "$r/helper/gate_remote.py" --worker "$r" \\
    --title-required {title_required} --timeout {timeout}{' --allow-cold' if allow_cold else ''}
'''
    poll = prefix + f'''if test -f "$r/exit-status"; then cat "$r/exit-status"
else
    state=$(systemctl --user show {unit} -p ActiveState --value)
    case "$state" in
        activating|active|deactivating) echo RUNNING ;;
        *) systemctl --user show {unit} -p ActiveState -p Result -p ExecMainStatus >&2; exit 1 ;;
    esac
fi
'''
    cleanup = prefix + f'''if test "$(systemctl --user show {unit} -p LoadState --value)" != not-found; then
    systemctl --user stop {unit}
fi
if test -f "$r/helper/gate_remote.py"; then
    /usr/bin/python3 -B "$r/helper/gate_remote.py" --cleanup "$r"
elif test "$(cat "$HOME/op-gate/vm.lock/owner" 2>/dev/null || true)" = "$owner"; then
    rm -f -- "$HOME/op-gate/vm.lock/owner" "$HOME/op-gate/vm.lock/kind"
    rmdir "$HOME/op-gate/vm.lock"
fi
'''
    return dict(reserve=remote(host, reserve),
        source=[*RSYNC, str(out/'source.bundle'), f'{host}:{relative}/source.bundle'],
        checkout=remote(host, checkout), start=remote(host, start), poll=remote(host, poll),
        cleanup=remote(host, cleanup),
        fetch=[*RSYNC, '--exclude=inputs/', '--exclude=source.bundle', '--exclude=helper/',
               f'{host}:{relative}/', str(out) + '/'])


def dry_run(cmds, out):
    print('DRY RUN: no commands executed; no host contacted.')
    print('LOCAL: require clean HEAD; create Git bundle; upload source; fetch evidence to ' + str(out))
    for name, command in cmds.items():
        print(f'REMOTE {name}: {shlex.join(command)}')
    print('BOARD: source ~/op-gate/env.sh; tools/check.sh all (pins, keys, contracts, build, mkimage, smoke, orbis)')
    print('BOARD: fixed checkout ~/op-gate/src; ACCEL=kvm; no TCG fallback; per-host QEMU pin')


def send(a):
    out = a.out.expanduser().resolve()
    if a.dry_run:
        dry_run(commands(a.host, a.run_id, out, '0'*40, a.title_required, a.timeout, a.allow_cold), out)
        return 0
    commit = source_commit(REPO, a.allow_dirty)
    if out.is_relative_to(REPO) or out.exists():
        raise ValueError('--out must be a fresh directory outside the checkout')
    out.mkdir(parents=True, mode=0o700)
    cmds = commands(a.host, a.run_id, out, commit, a.title_required, a.timeout, a.allow_cold)
    status = 1
    problem = None
    reserved = subprocess.run(cmds['reserve']).returncode
    if reserved:
        return reserved if reserved == 3 else 1
    try:
        write_bundle(out/'source.bundle', commit)
        for name in ('source', 'checkout', 'start'):
            subprocess.run(cmds[name], check=True)
        deadline = time.monotonic() + a.timeout + 180
        while True:
            row = subprocess.check_output(cmds['poll'], text=True).strip()
            if row != 'RUNNING':
                status = int(row)
                if status not in (0, 1, 3, 4, 5, 129, 130, 143):
                    raise ValueError('invalid board exit status')
                break
            if time.monotonic() >= deadline:
                raise TimeoutError('remote gate deadline; stopping its systemd unit')
            time.sleep(5)
    except (OSError, ValueError, subprocess.SubprocessError, TimeoutError, KeyboardInterrupt) as error:
        problem = error
    finally:
        cleanup_rc = subprocess.run(cmds['cleanup']).returncode
        fetch_rc = subprocess.run(cmds['fetch']).returncode
        (out/'source.bundle').unlink(missing_ok=True)
    if cleanup_rc or fetch_rc:
        raise RuntimeError(f'remote cleanup/fetch failed ({cleanup_rc}/{fetch_rc}); inspect ~/op-gate/{a.run_id}')
    transcript = out/'check.log'
    if transcript.exists():
        text = transcript.read_text(errors='replace')
        # Native check summaries name the temporary board log root. Resolve them
        # to the evidence copied back, while leaving the archived raw log intact.
        text = re.sub(r'/[^\s]*?/op-gate/' + re.escape(a.run_id) + r'/inputs/check',
                      lambda _: str(out/'logs'), text)
        print(text, end='')
    if problem is not None:
        raise RuntimeError(f'remote gate interrupted: {problem}')
    # The board writes the exit marker only after evidence cleanup and lock release.
    if (out/'exit-status').read_text().strip() != str(status):
        raise ValueError('fetched exit status disagrees with board status')
    return status


def run_directory(path):
    path = path.resolve()
    run_id_arg(path.name)
    if path.parent != Path.home().resolve()/'op-gate':
        raise ValueError('worker/cleanup directory must be ~/op-gate/<run-id>')
    return path


def stop_vm(run):
    """Kill only our recorded process group, including an orphaned QEMU after a crash."""
    record = run/'vm.pgid'
    if not record.exists():
        return
    pgid = int(record.read_text())
    if pgid <= 1:
        raise ValueError('invalid VM process group')
    members = []
    for proc in Path('/proc').iterdir():
        if not proc.name.isdecimal():
            continue
        try:
            if os.getpgid(int(proc.name)) == pgid:
                argv = (proc/'cmdline').read_bytes().split(b'\0')
                if argv[0]:  # Empty cmdline: a zombie, not a live VM owner.
                    members.append(argv)
        except (ProcessLookupError, FileNotFoundError):
            pass
    if not members:
        return
    owned = any(os.fsencode(run.parent/'src/tools/check.sh') in argv for argv in members)
    if not owned:
        raise RuntimeError('VM process group identity changed; refusing to signal it')
    try:
        os.killpg(pgid, signal.SIGTERM)
    except ProcessLookupError:
        return
    # check.sh needs up to five seconds to retire its step's separate group.
    for _ in range(150):
        try:
            os.killpg(pgid, 0)
        except ProcessLookupError:
            return
        time.sleep(0.1)
    try:
        os.killpg(pgid, signal.SIGKILL)
    except ProcessLookupError:
        pass


def cleanup_run(path):
    run = run_directory(path)
    lock = run.parent/'vm.lock'
    owner = lock/'owner'
    if not (run/'exit-status').exists():
        stop_vm(run)
    logs = run/'logs'
    logs.mkdir(mode=0o700, exist_ok=True)
    prepared = run/'inputs/check'
    for src in prepared.glob('*'):
        if src.is_file():
            src.replace(logs/src.name)
    (logs/'orbis').mkdir(exist_ok=True)
    for name in LOG_NAMES:
        src = prepared/'orbis'/name
        if src.exists():
            src.replace(logs/'orbis'/name)
    if (run/'inputs').exists():
        shutil.rmtree(run/'inputs')
    (run/'source.bundle').unlink(missing_ok=True)
    status_file = run/'runner-status'
    status = int(status_file.read_text()) if status_file.exists() else 1
    if owner.is_file() and owner.read_text().strip() == run.name:
        owner.unlink()
        (lock/'kind').unlink(missing_ok=True)
        lock.rmdir()
    (run/'exit-status.tmp').write_text(str(status) + '\n')
    (run/'exit-status.tmp').replace(run/'exit-status')


def worker(a):
    run = run_directory(a.worker)
    repo = board_repo()
    status = 1
    def interrupted(signum, frame):
        raise KeyboardInterrupt(f'signal {signum}')
    signal.signal(signal.SIGTERM, interrupted)
    signal.signal(signal.SIGINT, interrupted)
    with (run/'check.log').open('w') as log:
        try:
            if (run.parent/'vm.lock/owner').read_text().strip() != run.name:
                raise ValueError('remote reservation owner changed')
            env = board_environment()
            # Override env.sh only for the gate; dev_remote shares the loader.
            env['OPGPU_FLOAT'] = 'exact'
            if a.allow_cold:
                env['OP_ALLOW_COLD'] = '1'
            print(check_board(repo, env), file=log, flush=True)
            cpu, smp = cpu_profile(repo)
            env.update(CPU=cpu, SMP=smp, OP_TITLE_REQUIRED=a.title_required,
                       OP_CHECK_LOGS=str(run/'inputs/check'))
            with qemu_uclamp.watch(env, f'op-gate-{run.name}.service', log), \
                 subprocess.Popen(['bash', str(repo/'tools/check.sh'), 'all'], cwd=repo,
                    env=env, start_new_session=True, stdin=subprocess.DEVNULL,
                    stdout=log, stderr=subprocess.STDOUT) as process:
                (run/'vm.pgid').write_text(str(process.pid))
                try:
                    status = process.wait(timeout=a.timeout)
                finally:
                    stop_vm(run)
                    process.wait(timeout=30)
        except (Exception, KeyboardInterrupt) as error:
            print(f'gate worker failed: {error!r}', file=log, flush=True)
            status = 1
        finally:
            (run/'runner-status').write_text(str(status) + '\n')
            signal.signal(signal.SIGTERM, signal.SIG_IGN)
            signal.signal(signal.SIGINT, signal.SIG_IGN)
            cleanup_run(run)
    return status


def parser():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    modes = ap.add_mutually_exclusive_group(required=True)
    modes.add_argument('--host', type=host_arg)
    modes.add_argument('--worker', type=Path, help=argparse.SUPPRESS)
    modes.add_argument('--cleanup', type=Path, help=argparse.SUPPRESS)
    ap.add_argument('--dry-run', action='store_true')
    ap.add_argument('--allow-dirty', action='store_true', help='send committed HEAD only, excluding local changes')
    ap.add_argument('--allow-cold', action='store_true', help='permit a cold world build (about 75 min on BC-250)')
    ap.add_argument('--run-id', type=run_id_arg, default=datetime.datetime.now(datetime.timezone.utc).strftime(
        '%Y%m%d-%H%M%S-') + secrets.token_hex(4))
    ap.add_argument('--out', type=Path, help='fresh local evidence directory')
    ap.add_argument('--title-required', choices=('0', '1'), default=os.environ.get('OP_TITLE_REQUIRED', '1'))
    ap.add_argument('--timeout', type=int, default=21600)
    return ap


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    if argv and argv[0] == 'dev':
        import dev_remote
        return dev_remote.main(argv[1:])
    ap = parser()
    a = ap.parse_args(argv)
    if a.timeout <= 0:
        ap.error('--timeout must be positive')
    if a.host and a.out is None:
        obj = Path(os.environ.get('MAKEOBJDIRPREFIX', '~/src/orbkit-dev/obj')).expanduser()
        a.out = obj/'check'/a.run_id
    if a.dry_run and not a.host:
        ap.error('--dry-run requires --host')
    if a.host and not a.dry_run:
        def interrupted(signum, frame):
            raise KeyboardInterrupt(f'signal {signum}')
        signal.signal(signal.SIGTERM, interrupted)
        signal.signal(signal.SIGHUP, interrupted)
    try:
        if a.worker:
            return worker(a)
        if a.cleanup:
            cleanup_run(a.cleanup)
            return 0
        return send(a)
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError, KeyboardInterrupt) as error:
        print(f'gate: {error}', file=sys.stderr)
        return 1


if __name__ == '__main__':
    sys.dont_write_bytecode = True
    os.umask(0o077)
    sys.exit(main())
