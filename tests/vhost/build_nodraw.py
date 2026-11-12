#!/usr/bin/env python3
"""Compile current modules using the repository's captured pinned kernel flags.

Only output directories are written; FreeBSD source, shared obj and pins stay
read-only. Generated kernel headers come from the existing pinned kernel build.
"""
import concurrent.futures
import importlib.util
import json
import os
from pathlib import Path
import subprocess

REPO = Path(__file__).resolve().parents[2]


def build(out):
    freebsd = Path(os.environ.get('FREEBSD_SRC', Path.home() / 'src/orbkit-dev/freebsd-src'))
    subprocess.run(['sh', '-c', '. "$1/tools/pins" && pin_check FreeBSD "$2" "$FREEBSD_COMMIT"',
                    'pins', str(REPO), str(freebsd)], check=True)
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    spec = importlib.util.spec_from_file_location('compile_commands', REPO / 'tools/dev/compile_commands.py')
    cc = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(cc)
    db = cc.Db()
    cc.kernel(db, [])
    commands = []
    for module in ('orbis', 'opgpu'):
        directory = out / module
        directory.mkdir(exist_ok=True)
        objects = []
        for name in sorted(cc.module_srcs()[module]):
            entries = [e for p, e in db.entries.items() if p.endswith('/' + name)]
            if len(entries) != 1:
                raise RuntimeError(f'no unambiguous pinned compile command for {name}')
            entry = entries[0]
            obj = directory / (name[:-2] + '.o')
            command = entry['arguments'] + ['-I' + str(REPO / 'kernel/sys'), '-o', str(obj)]
            commands.append(dict(directory=entry['directory'], arguments=command))
            objects.append(str(obj))
        first = commands[-1]['arguments']
        # CTF exactly as the gate's buildkernel makes it (OPENPROSPERO sets
        # DEBUG=-g and WITH_CTF=1; sys/conf/kmod.mk): ctfconvert -L VERSION -g
        # per object, ctfmerge after the -r link. DTrace resolves the S24
        # trace's private module types (e.g. sce_ipmi.c's struct ipmi_request)
        # only from this CTF. The pinned flags already carry -g -gdwarf-4; the
        # tools are the gate's host binaries in its -B toolchain directory.
        if '-g' not in first:
            raise RuntimeError('pinned module flags lack -g: ctfconvert needs DWARF')
        ctf_bin = Path(next(a[2:] for a in first if a.startswith('-B')))

        def compile_one(entry):
            result = subprocess.run(entry['arguments'], cwd=entry['directory'], capture_output=True, text=True)
            if result.returncode:
                raise RuntimeError(result.stdout + result.stderr)
            subprocess.run([str(ctf_bin / 'ctfconvert'), '-L', 'VERSION', '-g',
                            entry['arguments'][-1]], check=True)
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            list(pool.map(compile_one, commands[-len(objects):]))
        sysdir = next(a[2:] for a in first if a.startswith('-I') and a.endswith('/freebsd-src/sys'))
        lld = '/opt/homebrew/opt/lld@21/bin/ld.lld'
        target = directory / (module + '.ko')
        subprocess.run([lld, '-m', 'elf_x86_64_fbsd', '-warn-common', '--build-id=sha1', '-T',
                        str(Path(sysdir) / 'conf/ldscript.kmod.amd64'), '-r', '-o', str(target), *objects], check=True)
        subprocess.run([str(ctf_bin / 'ctfmerge'), '-L', 'VERSION', '-g', '-o', str(target), *objects], check=True)
    (out / 'commands.json').write_text(json.dumps(commands, indent=2) + '\n')
    return out / 'orbis/orbis.ko', out / 'opgpu/opgpu.ko'


if __name__ == '__main__':
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out', required=True)
    build(parser.parse_args().out)
