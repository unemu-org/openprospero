#!/usr/bin/env python3
"""Guard expensive world builds and record only successful, matching worlds.

Invoked by build.sh after pin/patch validation. No board or private inputs.
The obj path deliberately stays FreeBSD's source-path-specific obj path.
"""
import argparse
import contextlib
import difflib
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

import build_inputs


ARTIFACTS = ('lib/libc/libc.a', 'tmp/legacy/usr/sbin/makefs')


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def world_inputs(a):
    # HEAD and the verified applied patches cover source changes; build.sh's
    # freebsd_prepare rejects other edits. Keep the full evaluated option list
    # for reuse, including options ignored by FreeBSD's *clean* decision: those
    # can still require an incremental buildworld. No driver/schema hashes.
    commit = subprocess.check_output(
        ['git', '--no-optional-locks', '-C', str(a.src), 'rev-parse', 'HEAD'],
        text=True).strip()
    options, controls = build_inputs.source_options(a.src, a.arch, a.command, cleanup=True)
    return dict(commit=commit,
                patches=[[name, sha(a.repo/'tools/build/patches'/f'{name}.patch')]
                         for name in a.patches.split()],
                options=options), controls


def cold_reason(a, options):
    """Run the pinned FreeBSD epoch/options checks without any cleanup writes.

    Do NOT execute depend-cleanup.sh -n: clean_world still writes its markers.
    Load only its function definitions, then replace clean_world with exit.
    The make query was evaluated by source_options with the build's arguments;
    replay that list through FreeBSD's own extract_src_opts filter. Thus both
    old and new options use the pinned IGNORE filter, including future changes.
    """
    if not a.objtop.is_dir():
        return f'{a.objtop}: Not a directory'
    script = (a.src/'tools/build/depend-cleanup.sh').read_text()
    # Fail closed on an upstream structural change; never eval its executable
    # preamble, check invocation, or later surgical dependency cleanup rules.
    try:
        start = script.index('\nextract_epoch()\n')
        end = script.index('\ncheck_epoch_and_opts\n', start)
    except ValueError:
        raise ValueError('unsupported FreeBSD depend-cleanup.sh structure') from None
    functions = script[start:end]
    if 'check_epoch_and_opts()' not in functions or 'clean_world()' not in functions:
        raise ValueError('unsupported FreeBSD depend-cleanup.sh structure')
    probe = r'''set -eu
err() { echo "$*" >&2; exit 1; }
''' + functions + r'''
# Feed the already evaluated make result through the original extract_src_opts.
op_make() { printf '%s\n' "$OP_SRC_OPTIONS"; }
MAKE=op_make
clean_world() { exit 10; }
printf 'OP_IGNORED_OPTS=%s\n' "$IGNORED_OPTS"
check_epoch_and_opts
'''
    result = subprocess.run(['sh', '-c', probe], text=True, capture_output=True,
                            env=os.environ | dict(OBJTOP=str(a.objtop), SRCTOP=str(a.src),
                                                  OP_SRC_OPTIONS='\n'.join(options)))
    if result.returncode not in (0, 10):
        raise ValueError('FreeBSD cleanup preflight failed: ' + result.stderr.strip())
    if result.returncode == 0:
        return None
    ignored, reason = result.stdout.split('\n', 1)
    reason = reason.strip()
    if not reason.startswith('Cleaning - '):
        raise ValueError('FreeBSD cleanup preflight returned no cleaning reason')
    if reason == 'Cleaning - build options have changed':
        # Preserve FreeBSD's exact reason and show which options caused it.
        pattern = re.compile(r'^WITH(OUT)?_(' + ignored.removeprefix('OP_IGNORED_OPTS=') + ')=')
        old = a.objtop/'.src_opts'
        previous = old.read_text().splitlines() if old.is_file() else [f'# {old}']
        previous = [row for row in previous if not pattern.search(row)]
        current = [row for row in options if not pattern.search(row)]
        delta = '\n'.join(difflib.unified_diff(previous, current, fromfile=str(old),
                                              tofile='current source options', lineterm=''))
        reason += '\n' + delta
    return reason


def completed_inputs(stamp):
    """Read both minimal stamps and pre-guard schema 1/2 successful stamps.

    Old drivers wrote `inputs` only after a successful buildworld. Their extra
    fingerprint/cleanup fields are deliberately irrelevant to this comparison.
    A stale/unreadable stamp requires buildworld, never implies a cold build.
    """
    if not isinstance(stamp, dict):
        return None
    inputs = stamp.get('inputs')
    if not isinstance(inputs, dict):
        return None
    if stamp.get('complete') is not True and inputs.get('schema') not in (1, 2):
        return None
    return {key: inputs.get(key) for key in ('commit', 'patches', 'options')}


def read_stamp(path):
    try:
        return json.loads(path.read_text())
    except (OSError, ValueError):
        return None


def write_stamp(path, data):
    with tempfile.NamedTemporaryFile(mode='w', dir=path.parent, delete=False) as stream:
        temporary = Path(stream.name)
        try:
            json.dump(data, stream, sort_keys=True)
            stream.write('\n')
            stream.flush()
            os.fsync(stream.fileno())
            temporary.replace(path)
        finally:
            temporary.unlink(missing_ok=True)


def step(command, target, lock):
    start = time.monotonic()
    print(f'==> {target} started {time.strftime("%F %T")}', flush=True)
    # An orphaned make keeps the lock if only the driver receives a signal.
    subprocess.run([*command, target], check=True, pass_fds=(lock.fileno(),))
    print(f'==> done in {time.monotonic() - start:.1f} s', flush=True)


def run(a):
    stamp = a.objtop/'.op-world.json'
    # Keep the lock outside OBJTOP: FreeBSD can remove the tree while cleaning.
    # In particular, do not create a missing OBJTOP before predicting coldness.
    a.objtop.parent.mkdir(parents=True, exist_ok=True)
    with contextlib.ExitStack() as locks:
        lock = locks.enter_context((a.objtop.parent/('.op-build-' + a.objtop.name + '.lock')).open('a'))
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            # Respect a still-running old driver during the lock-path migration.
            legacy = a.objtop/'.op-build.lock'
            if legacy.is_file():
                old_lock = locks.enter_context(legacy.open('r'))
                fcntl.flock(old_lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise ValueError(f'OP_BUILD_BUSY: another build owns {a.objtop}') from None
        if a.what in ('world', 'all', 'preflight'):
            data, controls = world_inputs(a)
            # Match Makefile.inc1's branches too: MK_CLEAN=yes bypasses the
            # dependency checks; MK_DEPEND_CLEANUP=no disables those checks.
            if controls['CLEAN'] == 'yes':
                reason = '>>> Cleaning up the temporary build tree'
            elif controls['DEPEND_CLEANUP'] == 'yes':
                reason = cold_reason(a, data['options'])
            else:
                reason = None if a.objtop.is_dir() else f'{a.objtop}: Not a directory'
            complete = all((a.objtop/p).is_file() for p in ARTIFACTS)
            # Pin override permits edits outside the applied patches. Those
            # cannot be represented by the minimal verified-source stamp, so
            # run buildworld incrementally and do not publish a reuse stamp.
            verified = os.environ.get('OP_PIN_OVERRIDE') != '1'
            reuse = (reason is None and verified and complete and
                     completed_inputs(read_stamp(stamp)) == data)
            state = 'cold: ' + reason if reason else ('reuse' if reuse else 'incremental')
            print('==> world preflight: ' + state, flush=True)
            if reason:
                message = (f'OP_COLD_WORLD: {reason}\n  FREEBSD_SRC={a.src}\n'
                           f'  OBJTOP={a.objtop}\n  Budget about 75 minutes on the BC-250 '
                           '(12 threads) without compiler-cache hits; cache timing is unmeasured.\n'
                           '  Explicitly permit with OP_ALLOW_COLD=1 or --allow-cold.')
                if os.environ.get('OP_ALLOW_COLD') != '1' and not a.allow_cold:
                    raise ValueError(message)
                print(message + '\n  Cold world explicitly allowed.', flush=True)
            if a.what == 'preflight':
                return
            if reuse:
                print(f'==> skip buildworld: matching completed world in {a.objtop}', flush=True)
            else:
                # Failure/interruption must not authorize partially built objects.
                stamp.unlink(missing_ok=True)
                step(a.command, 'buildworld', lock)
                if not all((a.objtop/p).is_file() for p in ARTIFACTS):
                    raise ValueError('OP_WORLD_INCOMPLETE: buildworld succeeded without required artifacts')
                if world_inputs(a) != (data, controls):
                    raise ValueError('OP_WORLD_INPUT_CHANGED: inputs changed during buildworld; no stamp written')
                if verified:
                    write_stamp(stamp, dict(inputs=data, complete=True))
        if a.what in ('all', 'kernel'):
            step(a.command, 'buildkernel', lock)
        elif a.what == 'kernel-toolchain':
            stamp.unlink(missing_ok=True)
            step(a.command, 'kernel-toolchain', lock)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--allow-cold', action='store_true')
    parser.add_argument('--repo', type=Path, required=True)
    parser.add_argument('--src', type=Path, required=True)
    parser.add_argument('--objtop', type=Path, required=True)
    parser.add_argument('--arch', required=True)
    parser.add_argument('--patches', required=True)
    parser.add_argument('--what', choices=('world', 'kernel', 'all', 'kernel-toolchain', 'preflight'), required=True)
    parser.add_argument('command', nargs=argparse.REMAINDER)
    a = parser.parse_args()
    if a.command[:1] == ['--']:
        a.command.pop(0)
    try:
        run(a)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f'build.sh: {error}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
