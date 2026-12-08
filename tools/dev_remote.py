#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""BC-250 dev lifecycle, also available as gate_remote.py dev COMMAND.

Mac: bundle committed HEAD and control the session. Board: kernel/image builds,
KVM, private inputs, Cargo, display and a two-entry input-keyed image cache.
All transport and the board reservation are shared with gate_remote.py. No board
operation is performed by --dry-run. Interrupted reservations are refused, never
stolen; inspect ~/op-gate/vm.lock and the named systemd unit before recovery.
"""
import argparse
import datetime
import hashlib
import importlib.util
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
from types import SimpleNamespace

import gate_remote as gate

REPO = gate.REPO
MODULES = 'orbis systrace_orbis opgpu s24_pad_test'
# syscore_explore.image -> build.py --vmlib-only, build.sh and mkimage.sh.
# Host runners and graphics are deliberately outside the image dependency set.
IMAGE_INPUTS = ('kernel', 'runtime', 'tests/orbis/images', 'tests/orbis/build.py',
                'tests/orbis/syscore_explore.py', 'tests/orbis/title_guest.py', 'config', 'contracts',
                'tools/build', 'tools/contracts', 'tools/pins')
IMAGE_ARTIFACTS = ('openprospero.qcow2', *(name + '.ko' for name in MODULES.split()))
# Caller diagnostics are saved with the session, then restored for every backend
# launch. Do not forward arbitrary OPGPU_* settings or host build/display paths.
# PROFILE_SYNC remains controlled exclusively by --profile-sync.
OPGPU_DIAGNOSTIC_ENV = (
    'OPGPU_CACHE_KEY_DIAGNOSTICS', 'OPGPU_CAPTURE_IB_CTX', 'OPGPU_FAULT_DUMP', 'OPGPU_FAULT_DUMP_BYTES',
    'OPGPU_GPU_TIMESTAMPS', 'OPGPU_PROFILE_BUFFER_POOL', 'OPGPU_PROFILE_LIFECYCLE',
    'OPGPU_TRACE_DEPTH_RETENTION', 'OPGPU_TRACK_FILE', 'OPGPU_WRITE_TRACKING',
)


def diagnostic_environment(env):
    return {key: env[key] for key in OPGPU_DIAGNOSTIC_ENV if key in env}


# Board policy (op-1y2.42): reserve guest RAM plus 3 GiB for the backend's
# scene-load peak. Require MemFree, not just reclaimable MemAvailable, so
# reclaim occurs before the guest watchdog and FPS measurement can run.
BACKEND_MEMORY_HEADROOM = 3 * 1024**3


def positive(value):
    n = int(value)
    if n <= 0:
        raise argparse.ArgumentTypeError('must be positive')
    return n


def parser():
    p = argparse.ArgumentParser(description=__doc__)
    # Accept transport options before or after the subcommand.
    common = argparse.ArgumentParser(add_help=False)
    common.add_argument('--host', type=gate.host_arg, default=argparse.SUPPRESS)
    common.add_argument('--dry-run', action='store_true', default=argparse.SUPPRESS)
    common.add_argument('--allow-dirty', action='store_true', default=argparse.SUPPRESS)
    p.add_argument('--host', type=gate.host_arg, default='bc250')
    p.add_argument('--dry-run', action='store_true')
    p.add_argument('--allow-dirty', action='store_true', help='send HEAD only; exclude local changes')
    sub = p.add_subparsers(dest='command', required=True)
    up = sub.add_parser('up', parents=[common])
    up.add_argument('--celeste', action='store_true', help='deploy Celeste (same as --game CUSA11302)')
    up.add_argument('--game', type=title_id, help='deploy this title id from ~/op-private/games on the board')
    up.add_argument('--window', action='store_true')
    up.add_argument('--stacks-after', type=positive, default=120,
                    help='capture title threads once after this many seconds without a draw on a new launch context (default 120)')
    up.add_argument('--discovery', action='store_true',
                    help='skip GPU admission gaps and write inventory; output is not faithful')
    up.add_argument('--gpu-inventory', action='store_true',
                    help='write the decode-only GPU requirement inventory in the backend run directory')
    up.add_argument('--profile-sync', action='store_true',
                    help='enable synchronous GPU profiling (affects frame rate)')
    up.add_argument('--label', type=gate.run_id_arg, default='bc250')
    up.add_argument('--out', type=Path, help='fresh private Mac transport directory')
    images = up.add_mutually_exclusive_group()
    images.add_argument('--rebuild-image', action='store_true', help='force a fresh board image build')
    images.add_argument('--image-dir', type=Path, help='upload an existing prepared image instead of building on the board')
    fps = sub.add_parser('fps', parents=[common])
    fps.add_argument('--seconds', type=positive, default=120)
    sub.add_parser('backend', parents=[common], help='rebuild and reboot session; no backend reattachment')
    sub.add_parser('stacks', parents=[common], help='capture the launched title threads without stopping it')
    reload = sub.add_parser('reload-kernel', parents=[common])
    reload.add_argument('module', type=Path, help='newly built orbis.ko from this worktree')
    sub.add_parser('down', parents=[common])
    return p


def token():
    return datetime.datetime.now(datetime.timezone.utc).strftime('%Y%m%d-%H%M%S-') + secrets.token_hex(4)


def image_command(repo, out):
    return [sys.executable, '-B', str(repo/'tests/orbis/syscore_explore.py'),
            '--out', str(out), 'image', '--build-all']


def image_key(repo, firmware, env=None):
    """Hash image source trees plus dirty bytes, never the whole checkout HEAD.

    Firmware is an external input: inventory its identity/size/mtime without
    reading proprietary binaries or hashing gigabytes on the warm path.
    """
    env = os.environ if env is None else env
    digest = hashlib.sha256()
    def add(value):
        digest.update(json.dumps(value, sort_keys=True).encode() + b'\0')
    def git(*args):
        return subprocess.check_output(['git', '--no-optional-locks', '-C', str(repo), *args])
    add(('remote-dev-image-v3', MODULES, 'amd64', '8g'))
    # This file may be a per-run helper copy. Load the shared build identities
    # from the checked-out recipe, rather than from the helper's directory.
    spec = importlib.util.spec_from_file_location('op_build_inputs', repo/'tools/build/build_inputs.py')
    inputs = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(inputs)
    src = Path(env.get('FREEBSD_SRC', str(Path.home()/'src/orbkit-dev/freebsd-src'))).expanduser().resolve()
    add(inputs.image_configuration(src, env))
    digest.update(git('ls-tree', '-z', 'HEAD', '--', *IMAGE_INPUTS))
    dirty = git('diff', '--name-only', '--no-renames', '-z', 'HEAD', '--', *IMAGE_INPUTS)
    dirty += git('ls-files', '--others', '--exclude-standard', '-z', '--', *IMAGE_INPUTS)
    for name in sorted(set(filter(None, dirty.split(b'\0')))):
        path = repo/os.fsdecode(name)
        add(os.fsdecode(name))
        if path.is_symlink():
            add(('symlink', os.readlink(path)))
        elif path.is_file():
            add(('file', bool(path.stat().st_mode & 0o111)))
            with path.open('rb') as stream:
                for block in iter(lambda: stream.read(1024 * 1024), b''):
                    digest.update(block)
        else:
            add('deleted')
        digest.update(b'\0')
    # build.sh/mkimage.sh use these overrides in addition to tools/pins;
    # build.py --vmlib-only checks contracts/orbsdk.lock and orbdata.lock.
    add({k: v for k, v in env.items() if k.startswith('RETAIL_SIZE_') or k in (
        'LLVM_VERSION', 'LLVM_BINDIR', 'ORBSDK', 'ORBDATA', 'FREEBSD_SRC',
        'SOURCE_DATE_EPOCH', 'REPRODUCIBLE', 'MAKEFS', 'OP_PIN_OVERRIDE', 'X86JIT_DIR')})
    firmware = firmware.expanduser().resolve()
    add(str(firmware))
    if not firmware.is_dir():
        add('firmware unavailable')
    else:
        for path in [firmware, *sorted(firmware.rglob('*'))]:
            info = path.lstat()
            # Do not include ctime/nlink: image staging hard-links the inputs.
            add((str(path.relative_to(firmware)), info.st_ino, info.st_mode, info.st_size,
                 info.st_mtime_ns, os.readlink(path) if path.is_symlink() else None))
    return digest.hexdigest()


def image_payload(build):
    """Map only uploadable image artifacts; never stage loose firmware."""
    image = build/'image'
    result = {'openprospero.qcow2': image/'openprospero.qcow2'}
    result.update((name + '.ko', image/f'stage/boot/kernel/{name}.ko') for name in MODULES.split())
    result['retail'] = image/'retail'
    return result


def validate_payload(payload):
    for name in IMAGE_ARTIFACTS:
        if not payload[name].is_file() or payload[name].stat().st_size == 0:
            raise ValueError(f'missing prepared image artifact: {payload[name]}')
    retail = payload['retail']
    records = json.loads((retail/'manifest.json').read_text())
    if not isinstance(records, list) or not records:
        raise ValueError('missing retail image providers')
    for record in records:
        name = record['file']
        if not isinstance(name, str) or Path(name).name != name or name in ('.', '..'):
            raise ValueError('invalid retail provider filename')
        path = retail/name
        if not path.is_file() or path.stat().st_size != record['bytes']:
            raise ValueError(f'missing or truncated retail provider: {path}')


def cached_image(directory, key, *, board=False):
    try:
        if (directory/'image-key').read_text().strip() != key:
            return False
        payload = ({name: directory/name for name in (*IMAGE_ARTIFACTS, 'retail')}
                   if board else image_payload(directory))
        validate_payload(payload)
        return True
    except (OSError, ValueError, KeyError, TypeError):
        return False


def prune_images(root, current, *, prefix='image-'):
    """Keep the current successful entry and the most recently used other one."""
    entries = [p for p in root.iterdir() if not p.is_symlink() and p.is_dir()
               and re.fullmatch(re.escape(prefix) + r'[0-9a-f]{64}', p.name)]
    others = sorted((p for p in entries if p != current),
                    key=lambda p: (p.stat().st_mtime_ns, p.name), reverse=True)
    for old in others[1:]:
        shutil.rmtree(old)


def remember_image(root, directory):
    directory.touch()
    pointer = root/'last-good.tmp'
    pointer.unlink(missing_ok=True)
    pointer.symlink_to(directory.name, target_is_directory=True)
    pointer.replace(root/'last-good')
    prune_images(root, directory, prefix='image-' if directory.name.startswith('image-') else '')


def select_image(a, root, *, repo=None):
    repo = REPO if repo is None else repo
    if a.image_dir:
        build = a.image_dir.expanduser().resolve()
        if (build/'openprospero.qcow2').is_file():
            build = build.parent
        payload = image_payload(build)
        validate_payload(payload)
        marker = build/'image-key'
        key = marker.read_text().strip() if marker.exists() else ''
        if not re.fullmatch(r'[0-9a-f]{64}', key):
            # Foreign builds have no input manifest: identify their upload bytes
            # rather than incorrectly claiming the current source identity.
            digest = hashlib.sha256(b'remote-dev-prepared-v1\0')
            files = [p for p in payload.values() if p.is_file()]
            files += [p for p in payload['retail'].rglob('*') if p.is_file()]
            for path in sorted(files):
                digest.update(str(path.relative_to(build/'image')).encode() + b'\0')
                with path.open('rb') as stream:
                    for block in iter(lambda: stream.read(1024 * 1024), b''):
                        digest.update(block)
                digest.update(b'\0')
            key = digest.hexdigest()
        return key, build, True
    if os.environ.get('OP_PIN_OVERRIDE') == '1':
        raise ValueError('image caching requires pinned build sources; unset OP_PIN_OVERRIDE or use --image-dir')
    fw = Path(os.environ.get('OP_PS4_FW', '~/src/orbkit-dev/obj/ps4fw-11.00/11.00'))
    key = image_key(repo, fw)
    build = root/key
    return key, build, not a.rebuild_image and cached_image(build, key)


def prepare_image(a, root, key, build, reused, *, repo=None):
    repo = REPO if repo is None else repo
    if a.image_dir:
        print(f'image: reused {key} (--image-dir {build})')
        return
    root.mkdir(parents=True, exist_ok=True, mode=0o700)
    if not reused:
        # A failed forced rebuild preserves the previous image and last-good.
        temporary = root/('.image-' + key + '-' + token())
        temporary.mkdir(mode=0o700)
        try:
            execute(['env', 'LOCAL_MODULES=' + MODULES, *image_command(repo, temporary)])
            validate_payload(image_payload(temporary))
            fw = Path(os.environ.get('OP_PS4_FW', '~/src/orbkit-dev/obj/ps4fw-11.00/11.00'))
            if image_key(repo, fw) != key:
                raise RuntimeError('image inputs changed during build; retry dev up')
            (temporary/'image-key').write_text(key + '\n')
            if build.exists():
                shutil.rmtree(build)
            temporary.rename(build)
        finally:
            if temporary.exists():
                shutil.rmtree(temporary)
    remember_image(root, build)
    print(f'image: {"reused" if reused else "built"} {key}')


def board_image(run, key, *, store=False, replace=False):
    if not re.fullmatch(r'[0-9a-f]{64}', key):
        raise ValueError('invalid image key')
    root = run.parent/'images'
    directory = root/key
    if not store:
        present = not replace and cached_image(directory, key)
        if present:
            directory.touch()
            prune_images(root, directory, prefix='')
        print('OPIMAGE: ' + ('present' if present else 'missing'))
        return
    incoming = run/'inputs/image'
    validate_payload({name: incoming/name for name in (*IMAGE_ARTIFACTS, 'retail')})
    # Normalize explicit uploads to the same build layout as native images.
    temporary = run/'inputs/upload-build'
    payload = image_payload(temporary)
    for name in (*IMAGE_ARTIFACTS, 'retail'):
        payload[name].parent.mkdir(parents=True, exist_ok=True)
        (incoming/name).rename(payload[name])
    incoming.rmdir()
    (temporary/'image-key').write_text(key + '\n')
    root.mkdir(parents=True, exist_ok=True, mode=0o700)
    if directory.exists():
        shutil.rmtree(directory)
    temporary.rename(directory)
    remember_image(root, directory)


def parse_status(text):
    """Accept only our final, unambiguous JSON status line, not log fragments."""
    rows = [line[7:] for line in text.splitlines() if line.startswith('OPDEV: ')]
    if len(rows) != 1:
        raise ValueError('missing or ambiguous remote dev status')
    status = json.loads(rows[0])
    if not isinstance(status, dict) or status.get('state') not in ('starting', 'ready', 'failed', 'down'):
        raise ValueError('invalid remote dev status')
    if status['state'] == 'ready' and (not isinstance(status.get('run'), str) or
            not isinstance(status.get('ctx3_batches'), int) or status['ctx3_batches'] < 0):
        raise ValueError('invalid ready status')
    return status


def header():
    return '''set -euo pipefail
umask 077
cd "$HOME"
lock="$HOME/op-gate/vm.lock"
repo="$HOME/op-gate/src"
'''


def existing(expected=None):
    script = header() + '''owner=$(cat "$lock/owner" 2>/dev/null || true)
kind=$(cat "$lock/kind" 2>/dev/null || true)
if [[ "$kind" != dev* || ! "$owner" =~ ^dev-[A-Za-z0-9-]+$ ]]; then
    echo "dev: board held by ${kind:-gate} ${owner:-unknown}; no managed dev session" >&2
    exit 3
fi
r="$HOME/op-gate/$owner"
'''
    if expected is not None:
        script += f'test "$owner" = {shlex.quote(expected)} || {{ echo "dev: reservation owner changed" >&2; exit 3; }}\n'
    return script


def board_command(action, extra=''):
    return f'/usr/bin/python3 -B "$r/helper/dev_remote.py" --board {action} --run "$r" {extra}'.rstrip()


def fallback_cleanup():
    # ExecStopPost may already have archived the helper and released vm.lock.
    # Never follow a new reservation or invoke an archived helper as fallback.
    return '''if test -d "$r" && test "$(cat "$lock/owner" 2>/dev/null || true)" = "$owner"; then
    ''' + board_command('down') + '\nfi\n'


def service(action, job):
    # Start before any firmware upload. On startup failure/stop, systemd invokes
    # the existing dev down lifecycle before removing binary copies and the lock.
    cleanup = board_command('down')
    return f'''systemd-run --user --unit="op-$owner-{job}.service" \\
    --working-directory="$repo" -p KillMode=control-group -p RemainAfterExit=yes -p UMask=0077 \\
    -p TimeoutStopSec=180 {('-p "ExecStopPost=' + cleanup.replace('"', '') + '"') if action == 'up' else ''} \\
    {board_command(action, '--job ' + job)} > "$r/{job}.submit.log" 2>&1
'''


def commands(a, build, run_id, job, *, image_build=None, key='0'*64, commit='0'*40):
    h = a.host
    scripts = {}
    guard = f'test "$(cat "$lock/command-token" 2>/dev/null || true)" = {shlex.quote(job)} || {{ echo "dev: command reservation changed" >&2; exit 3; }}\n'
    if a.command == 'up':
        scripts['reserve'] = header() + f'''mkdir -p "$HOME/op-gate"
if ! mkdir "$lock"; then
    echo "dev: board held by $(cat "$lock/kind" 2>/dev/null || echo gate) $(cat "$lock/owner" 2>/dev/null || echo unknown)" >&2
    exit 3
fi
owner={shlex.quote(run_id)}
r="$HOME/op-gate/$owner"
printf '%s\\n' "$owner" > "$lock/owner"
printf '%s\\n' {shlex.quote('dev ' + a.label)} > "$lock/kind"
trap 'rm -f -- "$lock/owner" "$lock/kind"; rmdir "$lock"' ERR
mkdir "$r"
mkdir -p "$r/inputs/image/retail"
test -r /dev/kvm && test -w /dev/kvm
for c in python3 git rsync systemd-run systemctl xorriso qemu-img; do command -v "$c"; done
mkdir "$lock/command"
'''
        scripts['start'] = existing() + service('up', 'session')
        scripts['checkout'] = existing(run_id) + gate.checkout_script(commit)
        extra = '--key ' + shlex.quote(key)
        scripts['image-probe'] = existing() + board_command('image-probe', extra +
            (' --replace' if a.rebuild_image else '')) + '\n'
        scripts['image-save'] = existing() + board_command('image-save', extra) + '\n'
        cfg = json.dumps(dict(label=a.label, celeste=deploys(a), game=game_of(a), window=a.window, profile_sync=a.profile_sync, diagnostics=diagnostic_environment(os.environ), stacks_after=a.stacks_after, gpu_inventory=a.gpu_inventory, discovery=a.discovery, image_key=key if a.image_dir else None, rebuild_image=a.rebuild_image))
        scripts['ready'] = existing() + f"printf '%s\\n' {shlex.quote(cfg)} > \"$r/options.json\"\ntouch \"$r/inputs.ready\"\n"
    else:
        scripts['claim'] = existing() + '''mkdir "$lock/command" || { echo 'dev: another command is active (inspect vm.lock/command)' >&2; exit 3; }
''' + f"printf '%s\\n' {shlex.quote(job)} > \"$lock/command-token\"\n"
        if a.command == 'backend':
            scripts['pause'] = existing() + board_command('pause') + '\n'
            scripts['checkout'] = existing() + gate.checkout_script(commit)
            scripts['start'] = existing() + service('backend', job)
        elif a.command == 'reload-kernel':
            scripts['start'] = existing() + service('reload-kernel', job)
        elif a.command == 'fps':
            scripts['fps'] = existing() + board_command('fps', f'--seconds {a.seconds}') + '\n'
        elif a.command == 'stacks':
            scripts['stacks'] = existing() + board_command('stacks') + '\n'
        elif a.command == 'down':
            scripts['down'] = existing() + '''systemctl --user stop "op-$owner-session.service"
''' + fallback_cleanup()
    scripts['poll'] = existing() + board_command('status', '--job ' + job) + '\n'
    scripts['cancel'] = existing() + f'''for unit in "op-$owner-{job}.service" "op-$owner-session.service"; do
    if test "$(systemctl --user show "$unit" -p LoadState --value)" != not-found; then
        systemctl --user stop "$unit"
    fi
done
''' + fallback_cleanup()
    scripts['release'] = existing() + 'rm -f -- "$lock/command-token"\nrmdir "$lock/command"\n'
    scripts['abort'] = existing() + '''if test "$(systemctl --user show "op-$owner-session.service" -p LoadState --value)" != not-found; then
    systemctl --user stop "op-$owner-session.service"
fi
if test "$(cat "$lock/owner" 2>/dev/null || true)" = "$owner"; then
    rm -rf -- "$r/inputs"
    rm -f -- "$lock/owner" "$lock/kind"
    rmdir "$lock/command"
    rmdir "$lock"
fi
'''
    if a.command == 'up':
        # A failed unit can already have archived its evidence and released the
        # lock. Poll that evidence and make cancellation idempotent, without
        # following the next owner's reservation.
        fixed = header() + f'owner={shlex.quote(run_id)}\nr="$HOME/op-gate/$owner"\n'
        for name in ('start', 'image-probe', 'image-save', 'ready', 'release'):
            scripts[name] = existing(run_id) + scripts[name][len(existing()):]
        scripts['poll'] = fixed + board_command('status', '--job session') + '\n'
        for name in ('cancel', 'abort'):
            scripts[name] = (fixed + 'test "$(cat "$lock/owner" 2>/dev/null || true)" = "$owner" || exit 0\n'
                             + scripts[name][len(existing()):])
    if a.command != 'up':
        for name in scripts:
            if name != 'claim':
                scripts[name] = existing() + guard + scripts[name][len(existing()):]
    if a.command == 'down':
        # A completed stop hook also removes the command reservation. Release
        # only our original token; absence or a successor's token is success.
        scripts['release'] = header() + f'''if test "$(cat "$lock/command-token" 2>/dev/null || true)" = {shlex.quote(job)}; then
    rm -f -- "$lock/command-token"
    rmdir "$lock/command"
fi
'''
    cmds = {k: gate.remote(h, script) for k, script in scripts.items()}
    if a.command == 'up':
        cmds['source'] = [*gate.RSYNC, str(build/'source.bundle'),
                          f'{h}:op-gate/{run_id}/source.bundle']
    elif a.command == 'backend':
        transfer = existing() + guard + 'cd "$r"\nexec rsync "$@"'
        path = 'bash -c ' + shlex.quote(transfer) + ' bash'
        cmds['source'] = [*(v for v in gate.RSYNC if not v.startswith('--rsync-path=')),
                          '--rsync-path=' + path, str(build/'source.bundle'), h + ':source.bundle']
    # Prepared-image upload is explicit; normal up builds and caches on the board.
    if a.command == 'up' and a.image_dir:
        payload = image_payload(image_build or build)
        base = f'{h}:op-gate/{run_id}/inputs/image/'
        cmds['image'] = [*gate.RSYNC, str(payload['openprospero.qcow2']), base + 'openprospero.qcow2']
        cmds['retail'] = [*gate.RSYNC, str(payload['retail']) + '/', base + 'retail/']
        for name in MODULES.split():
            cmds[name] = [*gate.RSYNC, str(payload[name + '.ko']), base + name + '.ko']
    if a.command == 'reload-kernel':
        # rsync remote destination cannot expand a shell variable under fish.
        # --rsync-path evaluates the validated lock owner in Bash instead.
        path = 'bash -c ' + shlex.quote(existing() + guard + 'cd "$r/inputs"\nexec rsync "$@"') + ' bash'
        cmds['module'] = [*(v for v in gate.RSYNC if not v.startswith('--rsync-path=')),
                          '--rsync-path=' + path, str(a.module.resolve()), h + ':reload.ko']
    return cmds


def execute(command, *, capture=False):
    if capture:
        return subprocess.check_output(command, text=True)
    subprocess.run(command, check=True)


CELESTE = 'CUSA11302'


def title_id(value):
    if not re.fullmatch(r'(CUSA|PPSA)[0-9]{5}', value):
        raise argparse.ArgumentTypeError('title id must look like CUSA12345')
    return value


def deploys(a):
    return bool(getattr(a, 'celeste', False) or getattr(a, 'game', None))


def game_of(a):
    return getattr(a, 'game', None) or CELESTE


def wait_status(cmd, seconds, celeste=False):
    deadline = time.monotonic() + seconds
    while True:
        state = parse_status(execute(cmd, capture=True))
        if state['state'] == 'failed':
            raise RuntimeError(state.get('error', 'remote dev failed; inspect run logs'))
        if state['state'] == 'ready' and (not celeste or state['ctx3_batches'] > 0):
            return state
        if time.monotonic() >= deadline:
            raise TimeoutError('remote dev readiness deadline; inspect run logs')
        time.sleep(5)


def client(a):
    run_id, job = 'dev-' + token(), token()
    if a.command == 'up':
        job = 'session'
    obj = Path(os.environ.get('MAKEOBJDIRPREFIX', '~/src/orbkit-dev/obj')).expanduser()
    build = (getattr(a, 'out', None) or obj/'remote-dev'/run_id).resolve()
    commit = '0'*40
    if a.command in ('up', 'backend') and not a.dry_run:
        commit = gate.source_commit(REPO, a.allow_dirty)
    key, image_build = '0'*64, None
    if a.command == 'up' and a.image_dir:
        key, image_build, _ = select_image(a, obj/'remote-dev')
    cmds = commands(a, build, run_id, job, image_build=image_build, key=key, commit=commit)
    uploads = ('image', 'retail', *MODULES.split(), 'image-save')
    order = {'up': ('reserve', 'source', 'checkout', 'start',
                    *(('image-probe', *uploads) if getattr(a, 'image_dir', None) else ()), 'ready', 'poll', 'release'),
             'backend': ('claim', 'pause', 'source', 'checkout', 'start', 'poll', 'release'),
             'reload-kernel': ('claim', 'module', 'start', 'poll', 'release'),
             'fps': ('claim', 'fps', 'release'), 'stacks': ('claim', 'stacks', 'release'),
             'down': ('claim', 'down')}[a.command]
    if a.dry_run:
        print('DRY RUN: no commands, host contact or file writes.')
        if a.command in ('up', 'backend'):
            print('LOCAL: require clean HEAD; bundle and upload committed source only')
        if a.command == 'up':
            if a.image_dir:
                print(f'image: upload prepared {key} ({image_build}); skip uploads when board cache is present')
            else:
                print('BOARD: source ~/op-gate/env.sh; compute image input key (kernel/recipe/firmware, excluding graphics)')
                print('BOARD: reuse last-good image or build --build-all; publish atomically; keep two cache entries')
        for name in order:
            print(f'REMOTE {name}: {shlex.join(cmds[name])}')
        print('WITHIN BOARD HELPER: ' + board_plan(a, key=key if a.command == 'up' and a.image_dir else None))
        if a.command in ('up', 'backend', 'reload-kernel'):
            print('REMOTE cancel on failure: ' + shlex.join(cmds['cancel']))
        if a.command == 'up':
            print('REMOTE abort before submission: ' + shlex.join(cmds['abort']))
        return 0
    if a.command == 'up':
        if build.is_relative_to(REPO) or build.exists():
            raise ValueError('--out must be a fresh directory outside the checkout')
        if obj.expanduser().resolve().is_relative_to(REPO):
            raise ValueError('MAKEOBJDIRPREFIX must be outside the checkout')
    if a.command == 'reload-kernel' and (a.module.name != 'orbis.ko' or not a.module.is_file()):
        raise ValueError('reload-kernel requires an existing orbis.ko built from this worktree')
    claimed = reserved = started = on_board = False
    bundle_path = None
    try:
        for name in order:
            if name == 'source':
                build.mkdir(parents=True, mode=0o700)
                bundle_path = build/'source.bundle'
                gate.write_bundle(bundle_path, commit)
            if on_board and name in uploads:
                continue
            if name == 'image-probe':
                answer = execute(cmds[name], capture=True).strip()
                if answer not in ('OPIMAGE: present', 'OPIMAGE: missing'):
                    raise ValueError('missing or ambiguous board image cache status')
                on_board = answer == 'OPIMAGE: present'
                if on_board:
                    print('image: on board')
            elif name == 'poll':
                state = wait_status(cmds[name], 23400)
                if a.command == 'up' and state.get('image_reused') is not None:
                    print(f'image: {"reused" if state["image_reused"] else "built"} on board {state["image_key"]}')
                print(f'dev ready: {state["run"]} ctx3_batches={state["ctx3_batches"]} '
                      f'profile_sync={state.get("profile_sync", "unknown")}')
                if state.get('title_status'):
                    print(state['title_status'])
            else:
                execute(cmds[name])
            reserved |= name == 'reserve'
            claimed |= name in ('claim', 'reserve')
            started |= name == 'start'
            if name == 'release':
                claimed = False
            if name == 'down':
                claimed = False
        return 0
    except BaseException:
        if reserved or (claimed and a.command in ('backend', 'reload-kernel')):
            claimed = False
            execute(cmds['cancel'] if a.command != 'up' or started else cmds['abort'])
        raise
    finally:
        if bundle_path is not None:
            bundle_path.unlink(missing_ok=True)
        if claimed:
            execute(cmds['release'])


def board_plan(a, *, key=None):
    """Readable expansion of the board Python operations used by dry-run."""
    base = '/usr/bin/python3 -B "$repo/tests/orbis/syscore_explore.py" --out "$r/session" '
    if a.command == 'stacks':
        return base + 'dev stacks; bounded read-only procstat/ps capture in results.log and stacks-*.txt'
    if a.command == 'fps':
        return ('wait for 3000 ctx3 batches, take latest profile timestamp as from_us, '
                f'then wait for the next {a.seconds} seconds of backend time; '
                'validate results.log after dev-launched and ctx2 flips in the window; '
                'print RUN INVALID with reasons and exit 1 on failure; '
                '/usr/bin/python3 "$repo/tests/orbis/flip_cadence.py" --ctx 3 '
                '--from-us "$from_us" --to-us "$to_us" "$run_dir/opgpu-backend.log"')
    if a.command == 'down':
        return (base + 'dev down; purge inputs, all run ISO trees/images/overlays; preserve the 2-entry image cache; '
                'move "$r" to "$HOME/op-private/runs/"; release own vm.lock')
    if a.command == 'reload-kernel':
        return base + 'dev reload-kernel "$r/inputs/reload.ko"; optional saved game launch; report title running, no draw yet; watchdog captures threads if no draw on a new launch context'
    def quote(arg):
        for prefix, variable in (('RUN', 'r'), ('REPO', 'repo'), ('HOME', 'HOME')):
            if str(arg).startswith(prefix + '/'):
                return '"$' + variable + str(arg)[len(prefix):] + '"'
        if str(arg).startswith('$'):
            return '"' + str(arg) + '"'
        return shlex.quote(str(arg))
    options = dict(window=getattr(a, 'window', False), game=game_of(a),
                   stacks_after=getattr(a, 'stacks_after', 120))
    launch = ' '.join(quote(arg) for arg in syscore(Path('REPO'), Path('RUN/session'),
                      *up_args(Path('RUN'), options, getattr(a, 'label', 'saved-label-new-generation'),
                               private=Path('HOME/op-private'),
                               env={'CARGO_TARGET_DIR':'$CARGO_TARGET_DIR', 'OP_PS4_FW':'$OP_PS4_FW'})))
    cache = f'"$HOME/op-gate/images/{key}' if key else '"$image_cache'
    for name in ('openprospero.qcow2', 'retail'):
        launch = launch.replace('"$r/inputs/' + name + '"', cache + '/image/' + name + '"')
    for name in ('opgpu.ko', 's24_pad_test.ko'):
        launch = launch.replace('"$r/inputs/' + name + '"', cache + '/image/stage/boot/kernel/' + name + '"')
    return (('wait inputs.ready (30 min); ' if a.command == 'up' else 'read saved window/game/module/stacks_after options; ')
            + 'source "$HOME/op-gate/env.sh"; cd "$repo/graphics/runtime"; '
            '"$CARGO" build --release; '
            'require MemFree/MemAvailable >= guest RAM + 3 GiB; if low, sudo -n sync, '
            'sudo -n sh -c \'echo 1 > /proc/sys/vm/drop_caches\', recheck or refuse; '
            'with the sourced build, display and pipeline-cache environment: ' + launch
            + ('; ' + base + 'dev deploy "$HOME/op-private/games/' + game_of(a) + '"; report title running, no draw yet; watchdog captures threads if no draw on a new launch context'
               if deploys(a) else '; saved game option applies on backend restart'))


def paths(run):
    run = run.resolve()
    if run.parent != Path.home().resolve()/'op-gate' or not re.fullmatch(r'dev-[A-Za-z0-9-]+', run.name):
        raise ValueError('invalid board dev directory')
    return run, gate.board_repo(), run/'session'


def environment(run):
    env = gate.board_environment()
    # syscore_explore supplies the common retail CPU profile and selected image.
    for key in ('CPU', 'SMP', 'QEMU_VHOST', 'IMAGE'):
        env.pop(key, None)
    # Presence enables profiling, even when the value is '0'. Ignore stale
    # board defaults and restore the mode saved for this session.
    options = json.loads((run/'options.json').read_text()) if (run/'options.json').exists() else {}
    env.update(diagnostic_environment(options.get('diagnostics', {})))
    if options.get('profile_sync', False):
        env['OPGPU_PROFILE_SYNC'] = '1'
    else:
        env.pop('OPGPU_PROFILE_SYNC', None)
        os.environ.pop('OPGPU_PROFILE_SYNC', None)
    # The backend launcher resolves this opt-in to its actual run directory.
    if options.get('discovery', False):
        env['OPGPU_DISCOVERY'] = '1'
    else:
        env.pop('OPGPU_DISCOVERY', None)
        os.environ.pop('OPGPU_DISCOVERY', None)
    if options.get('gpu_inventory', False) or options.get('discovery', False):
        env['OPGPU_INVENTORY'] = 'run'
    else:
        env.pop('OPGPU_INVENTORY', None)
        os.environ.pop('OPGPU_INVENTORY', None)
    return env


def harness(repo):
    sys.path.insert(0, str(repo/'tests/orbis'))
    import syscore_explore
    import syscore_dev
    return syscore_explore, syscore_dev


def syscore(repo, out, *args):
    return ['/usr/bin/python3', '-B', str(repo/'tests/orbis/syscore_explore.py'),
            '--out', str(out), *map(str, args)]


def up_args(run, options, label, *, private=None, env=None):
    env = os.environ if env is None else env
    private = private if private is not None else Path.home()/'op-private'
    inputs = run/'inputs'
    if options.get('image_key'):
        if not re.fullmatch(r'[0-9a-f]{64}', options['image_key']):
            raise ValueError('invalid saved image key')
        inputs = run.parent/'images'/options['image_key']
        payload = image_payload(inputs)
        inputs = inputs/'image'
    else:
        payload = {name: inputs/name for name in (*IMAGE_ARTIFACTS, 'retail')}
    args = ['dev', 'up', '--label', label, '--image', inputs/'openprospero.qcow2',
            '--retail-dir', inputs/'retail', '--baseline', private/'baselines/home-menu3',
            '--launch', 'mini', '--wait', '900', '--share-app', private/'games'/options.get('game', CELESTE),
            '--lnc-kick', private/'lnc-kick-dev/eboot.bin', '--pad-module', payload['s24_pad_test.ko'],
            '--pad-login', '--opgpu-draws', '--opgpu-module', payload['opgpu.ko'],
            '--stacks-after', str(options.get('stacks_after', 120)),
            '--opgpu-backend', Path(env['CARGO_TARGET_DIR'])/'release/opgpu',
            '--firmware', Path(env['OP_PS4_FW'])]
    if options['window']:
        args += ['--opgpu-window', '--opgpu-pad-input', 'keyboard']
    if options.get('module'):
        args += ['--module', options['module']]
    return args


def current(repo, out):
    h, dev = harness(repo)
    return dev.read_state(out/'dev', h)


def read_memory(path=Path('/proc/meminfo')):
    fields = {}
    for line in path.read_text().splitlines():
        match = re.fullmatch(r'(MemFree|MemAvailable):\s+(\d+) kB', line)
        if match:
            fields[match[1]] = int(match[2]) * 1024
    if 'MemFree' not in fields:
        raise RuntimeError('dev: cannot read MemFree from /proc/meminfo; refusing VM start')
    # Older Linux kernels lack MemAvailable; MemFree is a conservative fallback.
    return fields['MemFree'], fields.get('MemAvailable', fields['MemFree'])


def memory_preflight_decision(free, available, guest, *, reclaimed=False):
    required = guest + BACKEND_MEMORY_HEADROOM
    if min(free, available) >= required:
        return 'ready'
    return 'refuse' if reclaimed else 'reclaim'


def memory_preflight(repo, env):
    harness_module, _ = harness(repo)
    guest = harness_module.memory_bytes(env.get('MEM', '8G'))
    required = guest + BACKEND_MEMORY_HEADROOM
    for reclaimed in (False, True):
        free, available = read_memory()
        detail = (f'MemFree={free / 1024**3:.2f} GiB '
                  f'MemAvailable={available / 1024**3:.2f} GiB; '
                  f'need {required / 1024**3:.2f} GiB '
                  f'(guest {guest / 1024**3:.2f} GiB + backend 3 GiB)')
        print('dev memory preflight: ' + detail, flush=True)
        decision = memory_preflight_decision(free, available, guest, reclaimed=reclaimed)
        if decision == 'ready':
            return
        if decision == 'refuse':
            raise RuntimeError('dev: refusing VM start after page-cache reclaim: ' + detail +
                               '; wait for more free RAM and retry dev up')
        print('dev: low free RAM; syncing and dropping clean page cache only', flush=True)
        try:
            subprocess.run(['sudo', '-n', 'sync'], check=True, timeout=30)
            subprocess.run(['sudo', '-n', 'sh', '-c', 'echo 1 > /proc/sys/vm/drop_caches'],
                           check=True, timeout=30)
        except (OSError, subprocess.SubprocessError) as error:
            raise RuntimeError('dev: refusing VM start: non-interactive page-cache reclaim '
                               'unavailable or failed; ' + detail +
                               '; wait for more free RAM and retry dev up') from error


def run_invalid_reasons(results, backend, start, end):
    """Heartbeat evidence is session-wide; ctx2 flips use the cadence window.

    Remember title flips before the window too: mode A can already be present
    when steady-state measurement starts. Boot/home ctx2 flips are harmless.
    """
    reasons = []
    launched = False
    for line in results:
        if re.search(r'\bdev-launched\b', line):
            launched = True
        if launched and 'Killing Shell UI' in line:
            reasons.append('results.log: Killing Shell UI after dev-launched (heartbeat timeout)')
            break
    if not launched:
        reasons.append('results.log: missing dev-launched marker; cannot validate session')
    title_flipped = False
    for line in backend:
        flip = re.search(r'\bphase=flip ctx=([23])\b', line)
        if not flip:
            continue
        if flip[1] == '3':
            title_flipped = True
        elif title_flipped:
            timestamp = re.search(r'\bt_us=(\d+)\b', line)
            if timestamp and start <= int(timestamp[1]) <= end:
                reasons.append('opgpu-backend.log: phase=flip ctx=2 after first phase=flip ctx=3 '
                               f'in measured window at t_us={timestamp[1]} (Shell UI stalled)')
                break
    return reasons


def report_validity(log, start, end):
    try:
        with log.with_name('results.log').open(errors='replace') as results, \
             log.open(errors='replace') as backend:
            reasons = run_invalid_reasons(results, backend, start, end)
    except OSError as error:
        reasons = [f'cannot read validity evidence: {error}']
    status = 'INVALID' if reasons else 'VALID'
    log.with_name('fps-validity.json').write_text(json.dumps(dict(
        validity=status, reasons=reasons, from_us=start, to_us=end)) + '\n')
    print(f'*** RUN {status} ***', flush=True)
    for reason in reasons:
        print('INVALID: ' + reason, flush=True)
    return not reasons


def log_progress(path, offset=0, batches=0, latest=None):
    """Consume complete lines; cadence uses the backend clock in either sync mode."""
    try:
        with path.open('rb') as stream:
            stream.seek(offset)
            while line := stream.readline():
                if not line.endswith(b'\n'):
                    break
                offset = stream.tell()
                if re.search(rb'\bphase=draw_batch ctx=3\b', line):
                    batches += 1
                if re.search(rb'\bphase=(submit|flip) ctx=3\b', line):
                    match = re.search(rb'\bt_us=(\d+)\b', line)
                    if match:
                        latest = int(match[1])
    except FileNotFoundError:
        pass
    return offset, batches, latest


def wait_draws(repo, out, *, steady=False, seconds=0, timeout=1800):
    state = current(repo, out)
    log = Path(state['run_dir'])/'opgpu-backend.log'
    offset = batches = 0
    latest = start = None
    deadline = time.monotonic() + timeout + seconds
    while time.monotonic() < deadline:
        current(repo, out)  # Detect dead VM/worker, never report stale draws.
        console = log.with_name('console.log')
        if console.exists() and 'opgpu0: transport dead' in console.read_text(errors='replace'):
            raise RuntimeError('opgpu transport dead; inspect console.log')
        offset, batches, latest = log_progress(log, offset, batches, latest)
        if batches >= (3000 if steady else 1) and latest is not None:
            if not seconds:
                return log, latest, latest
            if start is None:
                start = latest
            if latest >= start + seconds * 1_000_000:
                return log, start, start + seconds * 1_000_000
        time.sleep(1)
    raise TimeoutError('Celeste steady-state/draw measurement deadline')


def publish(directory, job, **status):
    tmp = directory/(job + '.status.tmp')
    tmp.write_text(json.dumps(status) + '\n')
    tmp.replace(directory/(job + '.status'))


def cleanup(run, repo, out):
    if (out/'dev/state.json').exists():
        subprocess.run(syscore(repo, out, 'dev', 'down'), check=True)
    (run/'source.bundle').unlink(missing_ok=True)
    # Remove all staged original programs, image files and firmware-bearing
    # overlays, including reload-kernel generations. Keep private logs/evidence.
    if (run/'inputs').exists():
        shutil.rmtree(run/'inputs')
    for directory in list(out.glob('runs/*/iso')):
        shutil.rmtree(directory)
    for pattern in ('**/*.qcow2', '**/*.img', '**/*.iso'):
        for path in run.glob(pattern):
            path.unlink()
    archive = Path.home()/'op-private/runs'/run.name
    archive.parent.mkdir(parents=True, exist_ok=True)
    if run.exists():
        run.rename(archive)
    lock = Path.home()/'op-gate/vm.lock'
    if (lock/'owner').read_text().strip() == run.name:
        (lock/'owner').unlink()
        (lock/'kind').unlink(missing_ok=True)
        (lock/'command-token').unlink(missing_ok=True)
        # down may own the client command reservation.
        if (lock/'command').exists():
            (lock/'command').rmdir()
        lock.rmdir()
    print(f'dev down: {archive}')


def board(a):
    run, repo, out = paths(a.run)
    lock = run.parent/'vm.lock'
    if not run.exists() and a.board == 'down':
        return 0  # ExecStopPost and explicit recovery may both call down.
    if a.board == 'status':
        evidence = run if run.exists() else Path.home()/'op-private/runs'/run.name
        status = evidence/(a.job + '.status')
        row = json.loads(status.read_text()) if status.exists() else {'state': 'starting'}
        if not run.exists() and row['state'] != 'failed':
            raise RuntimeError(f'dev session ended; inspect {evidence} and its systemd journal')
        if row['state'] == 'ready':
            if (lock/'owner').read_text().strip() != run.name:
                raise ValueError('dev reservation owner changed')
            os.environ.update(environment(run))
            state = current(repo, out)
            _, batches, _ = log_progress(Path(state['run_dir'])/'opgpu-backend.log')
            row.update(run=state['run_dir'], ctx3_batches=batches)
            if row.get('title_status'):
                row['title_status'] = 'title drawing' if batches else 'title running, no draw yet'
        print('OPDEV: ' + json.dumps(row))
        return 0
    if (lock/'owner').read_text().strip() != run.name or not (lock/'kind').read_text().startswith('dev '):
        raise ValueError('dev reservation owner changed')
    if a.board in ('image-probe', 'image-save'):
        board_image(run, a.key, store=a.board == 'image-save', replace=a.replace)
        return 0
    os.environ.update(environment(run))
    if a.board == 'down':
        cleanup(run, repo, out)
        return 0
    if a.board == 'pause':
        subprocess.run(syscore(repo, out, 'dev', 'down'), check=True)
        return 0
    if a.board == 'fps':
        log, start, end = wait_draws(repo, out, steady=True, seconds=a.seconds)
        if not report_validity(log, start, end):
            return 1
        subprocess.run(['/usr/bin/python3', str(repo/'tests/orbis/flip_cadence.py'),
                        '--ctx', '3', '--from-us', str(start), '--to-us', str(end), str(log)], check=True)
        return 0
    if a.board == 'stacks':
        subprocess.run(syscore(repo, out, 'dev', 'stacks'), check=True)
        return 0
    job = 'session' if a.board == 'up' else a.job
    try:
        if a.board == 'up':
            deadline = time.monotonic() + 1800
            while not (run/'inputs.ready').exists():
                if time.monotonic() >= deadline:
                    raise TimeoutError('input upload deadline')
                time.sleep(1)
        options = json.loads((run/'options.json').read_text())
        env = environment(run)
        if a.board in ('up', 'backend'):
            gate.check_board(repo, env)
            if a.board == 'up' and not options.get('image_key'):
                root = run.parent/'images'
                args = SimpleNamespace(image_dir=None, rebuild_image=options.get('rebuild_image', False))
                key, image_build, reused = select_image(args, root, repo=repo)
                prepare_image(args, root, key, image_build, reused, repo=repo)
                options['image_key'] = key
                options['image_reused'] = reused
                (run/'options.json').write_text(json.dumps(options) + '\n')
            subprocess.run([env['CARGO'], 'build', '--release'], cwd=repo/'graphics/runtime', env=env, check=True)
            label = options['label'] if a.board == 'up' else options['label'] + '-backend-' + secrets.token_hex(4)
            memory_preflight(repo, env)
            with gate.qemu_uclamp.watch(env, f'op-{run.name}-{job}.service'):
                subprocess.run(syscore(repo, out, *up_args(run, options, label)), cwd=repo, env=env, check=True)
        else:
            with gate.qemu_uclamp.watch(env, f'op-{run.name}-{job}.service'):
                subprocess.run(syscore(repo, out, 'dev', 'reload-kernel', run/'inputs/reload.ko'),
                               cwd=repo, env=env, check=True)
            options['module'] = str(run/'inputs/reload.ko')
            (run/'options.json').write_text(json.dumps(options) + '\n')
        if options['celeste']:
            subprocess.run(syscore(repo, out, 'dev', 'deploy', Path.home()/'op-private/games'/options.get('game', CELESTE)),
                           cwd=repo, env=env, check=True)
        state = current(repo, out)
        _, batches, _ = log_progress(Path(state['run_dir'])/'opgpu-backend.log')
        publish(run, job, state='ready', run=state['run_dir'], ctx3_batches=batches,
                image_key=options.get('image_key'), image_reused=options.get('image_reused'),
                profile_sync=options.get('profile_sync', False),
                title_status=('title drawing' if batches else 'title running, no draw yet')
                if options['celeste'] else None)
        return 0
    except BaseException as error:
        publish(run, job, state='failed', error=str(error))
        raise


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    if argv and argv[0] == '--board':
        p = argparse.ArgumentParser()
        p.add_argument('--board', choices=('up', 'backend', 'reload-kernel', 'status', 'fps', 'pause',
                                          'down', 'stacks', 'image-probe', 'image-save'), required=True)
        p.add_argument('--run', type=Path, required=True)
        p.add_argument('--job', type=gate.run_id_arg, default='session')
        p.add_argument('--seconds', type=positive, default=120)
        p.add_argument('--key', default='')
        p.add_argument('--replace', action='store_true')
        a = p.parse_args(argv)
        os.umask(0o077)
        if a.board in ('up', 'backend', 'reload-kernel'):
            def interrupted(signum, frame):
                # subprocess.run then kills/waits its direct child; ExecStopPost
                # retires the detached dev worker using its recorded identity.
                raise KeyboardInterrupt(f'signal {signum}')
            signal.signal(signal.SIGTERM, interrupted)
        # Separate short-lived command helpers from the dev worker; no new RPC.
        return board(a)
    a = parser().parse_args(argv)
    try:
        return client(a)
    except subprocess.CalledProcessError as error:
        print(f'dev: command failed ({error.returncode})', file=sys.stderr)
        return 3 if error.returncode == 3 else 1
    except (OSError, ValueError, RuntimeError, TimeoutError, KeyboardInterrupt) as error:
        print(f'dev: {error}', file=sys.stderr)
        return 1


if __name__ == '__main__':
    sys.dont_write_bytecode = True
    sys.exit(main())
