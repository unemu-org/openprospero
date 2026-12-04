#!/usr/bin/env python3
"""Prepare private PS5 userspace payloads, or run one bounded native VM probe.

No Sony bytes enter the checkout. The VM phase requires an image built from
this branch with prepare's extra/ applied by IMAGE_EXTRA. Process-list errors
fail closed; no VM/image/kernel jobs are started while another job is active.
"""
import argparse
import ctypes
import hashlib
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import time

REPO = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO / 'tests/orbis'))
sys.path.insert(0, str(REPO / 'tools/qemu'))
import test_sce_image as reader
import smoke
import run as orbis_run


def needed(path):
    """Only userspace ELF metadata, no code analysis or section lookup."""
    with path.open('rb') as f:
        eh = struct.unpack('<16sHHIQQQIHHHHHH', f.read(64))
        if eh[0][:4] != b'\x7fELF':
            raise ValueError(f'not a decrypted ELF: {path.name}')
        f.seek(eh[5])
        headers = [struct.unpack('<IIQQQQQQ', f.read(56)) for _ in range(eh[10])]
        dyn = next((h for h in headers if h[0] == 2), None)
        if not dyn:
            return eh[1], []
        f.seek(dyn[2])
        tags = []
        for _ in range(dyn[5] // 16):
            tag, value = struct.unpack('<QQ', f.read(16))
            if not tag:
                break
            tags.append((tag, value))
        old = next((h for h in headers if h[0] == 0x61000000), None)
        table = next(v for t, v in tags if t == (0x61000035 if old else 5))
        size = next(v for t, v in tags if t == (0x61000037 if old else 10))
        if old:
            offset = old[2] + table
        else:
            load = next(h for h in headers if h[0] == 1 and
                        h[3] <= table and table - h[3] + size <= h[5])
            offset = load[2] + table - load[3]
        f.seek(offset)
        strings = f.read(size)
        names = []
        for tag, value in tags:
            if tag != 1:
                continue
            end = strings.index(b'\0', value)
            name = strings[value:end].decode('ascii')
            if '/' in name or name in ('', '.', '..'):
                raise ValueError('DT_NEEDED contains a path')
            names.append(name)
        return eh[1], names


def prepare(args, out):
    firmware = args.firmware.resolve()
    entry = Path('system/common/lib/citroncore.elf')
    out.mkdir(parents=True, exist_ok=True)
    host = out / 'host'
    host.mkdir(exist_ok=True)
    lib = reader.compile_reader(host, os.environ.get('CC') or shutil.which('clang'))
    if needed(firmware / entry)[0] not in (0xFE00, 0xFE10):
        raise ValueError('chosen target does not have an exec e_type')
    if lib.image_format(bytes(firmware / entry)) != 1:
        raise ValueError('chosen target does not have Prospero format')
    roots = [firmware / d for d in ('system/common/lib', 'system/priv/lib',
                                    'system_ex/common_ex/lib', 'system_ex/priv_ex/lib')]
    queue = [entry, Path('system/common/lib/libkernel.sprx'),
             Path('system/common/lib/libSceLibcInternal.sprx'),
             Path('system/common/lib/libSceSysmodule.sprx')]
    files, missing = {}, set()
    while queue:
        relative = queue.pop(0)
        if str(relative) in files:
            continue
        path = firmware / relative
        error = lib.classify(bytes(path))
        if error:
            raise ValueError(f'{relative}: errno {error}: {lib.reason()}')
        _, dependencies = needed(path)
        target = out / 'extra' / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, target)
        target.chmod(0o755)
        with path.open('rb') as source:
            digest = hashlib.file_digest(source, 'sha256').hexdigest()
        files[str(relative)] = {'size': path.stat().st_size, 'sha256': digest}
        for name in dependencies:
            candidates = [name, name[:-4]+'.sprx'] if name.endswith('.prx') else [name]
            provider = next((root / n for root in [path.parent, *roots]
                             for n in candidates if (root / n).is_file()), None)
            if provider is None:
                missing.add(name)
            else:
                queue.append(provider.relative_to(firmware))
    manifest = {'entry': '/' + str(entry), 'e_type': '0xfe10', 'format': 'Prospero',
                'files': files, 'missing_DT_NEEDED': sorted(missing),
                'bytes': sum(f['size'] for f in files.values())}
    (out / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    print(f'prepared {len(files)} userspace images, {manifest["bytes"]} bytes; '
          f'missing DT_NEEDED: {sorted(missing)}')
    print(f'IMAGE_EXTRA={out / "extra"} tools/build/mkimage.sh {out / "image"}')


def wait_free():
    while True:
        active = []
        for pattern in ('qemu-system', 'check.sh'):
            check = subprocess.run(['pgrep', '-f', pattern], capture_output=True, text=True)
            if check.returncode not in (0, 1):
                raise RuntimeError(f'pgrep -f {pattern!r} failed: {check.stderr.strip()}')
            if check.returncode == 0:
                active.append(pattern)
        if not active:
            return
        print(f'waiting 2 minutes: active {active}', flush=True)
        # Short sleeps preserve interruptibility; the next poll is in 2 minutes.
        for _ in range(4):
            time.sleep(30)


def vm(args, out):
    manifest = json.loads((out / 'manifest.json').read_text())
    wait_free()
    env = os.environ.copy()
    env.update(IMAGE=str(args.image.resolve()), RESULTS=str(out / 'results.log'))
    with (out / 'console.log').open('wb') as log:
        console = smoke.Console([str(REPO / 'tools/qemu/run.sh')], log, env=env)
        try:
            console.expect(r'login: ', 900)
            console.send('root\r')
            console.expect(r'# $|# \Z|root@[^ ]+:~ # ', 120)
            channel = smoke.Channel(str(out / 'results.log'), console)
            session = orbis_run.Run(console, channel)
            session.start_session()
            # Native timeout, outside the Sony jail, reaps a program that cannot
            # exit after an ENOSYS. Exactly one Sony exec, no other experiments.
            command = ('timeout -k 2 15 jexec sony ' + manifest['entry'] +
                       '; echo prospero-probe-rc=$?')
            trace = session.sh(command, timeout=90, kernel=True)
            (out / 'trace.txt').write_text(trace)
            unknown = next((line for line in trace.splitlines()
                            if 'prospero:' in line and 'unknown syscall' in line), None)
            print(unknown or 'no Prospero unknown syscall: inspect trace.txt for exec failure')
        finally:
            console.quit()


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    sub = ap.add_subparsers(dest='phase', required=True)
    sub.add_parser('idle')
    pre = sub.add_parser('prepare')
    pre.add_argument('--firmware', required=True, type=Path)
    pre.add_argument('--out', required=True, type=Path)
    run = sub.add_parser('vm')
    run.add_argument('--image', required=True, type=Path)
    run.add_argument('--out', required=True, type=Path)
    args = ap.parse_args()
    if args.phase == 'idle':
        wait_free()
        return
    out = args.out.resolve()
    if out == REPO or REPO in out.parents:
        ap.error('--out must be outside the repository')
    if args.phase == 'prepare':
        prepare(args, out)
    else:
        vm(args, out)


if __name__ == '__main__':
    main()
