#!/usr/bin/env python3
"""Build one freestanding SPC NP dependency calibration title; no console."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

from verify import NAMES, TITLES, digest, inspect, uncalled, verify_build

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--out', type=Path, required=True, help='new directory outside the repository')
    p.add_argument('--sdk', type=Path, default=Path(os.environ.get('OO_PS4_TOOLCHAIN',Path.home()/'.local/opt/openorbis')))
    p.add_argument('--kit', type=Path, default=Path(os.environ.get('ORBIS_KIT_DIR',Path.home()/'src/orbis-ports/orbis-porting-kit')))
    p.add_argument('--orbsdk', type=Path, default=Path(os.environ.get('ORBSDK_ROOT',Path.home()/'src/orbis-ports/orbsdk')))
    p.add_argument('--runtime', type=Path, default=Path(os.environ.get('PS4ABI_CONSOLE_RUN',Path.home()/'src/orbis-ports/ps4-abi-console-run'))/'abi-core/runtime')
    a = p.parse_args()
    a.out = a.out.resolve()
    if a.out.is_relative_to(REPO): p.error('build outside the repository')
    a.out.mkdir(parents=True,exist_ok=False)
    cc = shutil.which('clang'); objdump = shutil.which('llvm-objdump')
    if not cc or not objdump: p.error('LLVM clang and llvm-objdump must be on PATH')
    flags = ['--target=x86_64-pc-freebsd12-elf','-fPIC','-ffreestanding','-fno-builtin',
             '-fno-stack-protector','-fno-jump-tables','-O1','-Wall','-Wextra','-Werror','-I'+str(a.runtime)]
    objects = []
    for source in [HERE/'start.S',HERE/'params.c',HERE/'snapshot.c',HERE/'main.c',HERE/'memory.c',a.runtime/'ps4abi_text.c']:
        obj = a.out/(source.stem+'.o')
        subprocess.run([cc,*flags,'-c',str(source),'-o',str(obj)],check=True)
        objects.append(str(obj))
    # SDK SSL stubs have no SONAME. Link the same bytes under ShellUI's
    # provider filename; canonical module/library identities are restored below.
    stubs = a.out/'stubs'; stubs.mkdir()
    shutil.copy2(a.sdk/'lib/libSceSsl.so', stubs/'libSceSsl2.so')
    elf = a.out/'npdeps-calibration.elf'
    subprocess.run([cc,*flags,'-nostdlib','-fuse-ld=lld','-pie','-Wl,-m,elf_x86_64',
                    '-Wl,--script='+str(a.kit/'cmake/orbis-tls.ld'),'-Wl,--eh-frame-hdr','-Wl,--no-rosegment',
                    '-Wl,-T,'+str(HERE.parent/'dynlib599/got.ld'),*objects,'-L'+str(stubs),'-L'+str(a.sdk/'lib'),
                    '-lSceNpUtility','-lSceNet','-lSceNetCtl','-lSceHttp','-lSceSsl2','-lSceRtc','-lkernel',
                    '-lSceLibcInternal','-lSceSysmodule','-o',str(elf)],check=True)
    # Reuse the preload-param SDK converter and fake-SELF writer.
    converter = a.sdk/('bin/macos/create-fself-macos' if sys.platform=='darwin' else 'bin/linux/create-fself')
    subprocess.run([str(converter),'-library-path='+str(stubs),'-in='+str(elf),'-out='+str(a.out/'base.oelf'),
                    '--eboot',str(a.out/'base.bin'),'--paid','0x3800000000000011'],check=True,
                   env=dict(os.environ,OO_PS4_TOOLCHAIN=str(a.sdk)))
    # Adapt only our DT_NEEDED filename vs module/library identity distinction:
    # libSceSsl2.prx is provided by libSceSsl2.sprx, exporting libSceSsl.
    from dynlib_oracle import Image
    e = Image(a.out/'base.oelf')
    data = bytearray(e.d)
    dl = next(p for p in e.ph if p[0] == 0x61000000)
    identities = {v&0xffffffff for t,v in e.tags if t in (0x6100000f,0x61000015) and e.cstr(v&0xffffffff) == 'libSceSsl2'}
    if len(identities) != 1: raise ValueError('expected shared SSL module/library identity')
    for off in identities:
        at = dl[2]+e.strtab+off
        data[at:at+11] = b'libSceSsl\0\0'
    (a.out/'base.oelf').write_bytes(data)
    meta = inspect(a.out/'base.oelf','spc')
    uncalled(elf,meta['imports'],objdump)
    tool = a.orbsdk/'tools/orbis-elf.py'
    spec = importlib.util.spec_from_file_location('preload_sdk_elf',tool)
    writer = importlib.util.module_from_spec(spec); spec.loader.exec_module(writer)
    base = (a.out/'base.oelf').read_bytes()
    for variant in NAMES:
        out = a.out/variant; out.mkdir()
        data = bytearray(base)
        oelf = out/'npdeps-calibration.oelf'; oelf.write_bytes(data)
        inspect(oelf,variant)
        binary = writer.make_self(bytes(data),0x3800000000000011)
        (out/'eboot.bin').write_bytes(binary)
        stage = out/'pkg-stage'; (stage/'sce_module').mkdir(parents=True)
        shutil.copy2(out/'eboot.bin',stage/'eboot.bin'); (stage/'eboot.bin').chmod(0o755)
        mods = {}
        for n in ('libc.prx','libSceFios2.prx'):
            shutil.copy2(a.sdk/'src/modules'/n,stage/'sce_module'/n)
            mods[n] = digest(stage/'sce_module'/n)
        manifest = dict(schema=1,experiment='t2_npdeps_calibration',variant=variant,title_id=TITLES[variant],
                        capture='main-entry-only',phases=['main'],**meta,
                        eboot_sha256=digest(out/'eboot.bin'),oelf_sha256=digest(oelf),
                        modules_sha256=mods,source_commit=subprocess.check_output(['git','-C',str(REPO),'rev-parse','HEAD'],text=True).strip())
        (out/'npdeps-calibration.json').write_text(json.dumps(manifest,indent=2)+'\n')
        shutil.copy2(out/'npdeps-calibration.json',stage/'npdeps-calibration.json')
    (a.out/'build-inputs.json').write_text(json.dumps({str(f.relative_to(HERE)):digest(f) for f in HERE.iterdir() if f.is_file()},indent=2)+'\n')
    verify_build(a.out)
    print('npdeps-calibration: built/staged TMPS10059 SPC NP dependency calibration')

if __name__ == '__main__': main()
