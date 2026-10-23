#!/usr/bin/env python3
"""Build one freestanding own title and its matched name variant; no console."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

from verify import NAMES, TITLES, digest, inspect, pair, uncalled, verify_pair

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
             '-fno-stack-protector','-O1','-Wall','-Wextra','-Werror','-I'+str(a.runtime)]
    objects = []
    for source in [HERE/'start.S',HERE/'params.c',HERE/'snapshot.c',HERE/'main.c',HERE/'memory.c',a.runtime/'ps4abi_text.c']:
        obj = a.out/(source.stem+'.o')
        subprocess.run([cc,*flags,'-c',str(source),'-o',str(obj)],check=True)
        objects.append(str(obj))
    elf = a.out/'preload-param.elf'
    subprocess.run([cc,*flags,'-nostdlib','-fuse-ld=lld','-pie','-Wl,-m,elf_x86_64',
                    '-Wl,--script='+str(a.kit/'cmake/orbis-tls.ld'),'-Wl,--eh-frame-hdr','-Wl,--no-rosegment',
                    '-Wl,-T,'+str(HERE.parent/'dynlib599/got.ld'),*objects,'-L'+str(a.sdk/'lib'),
                    '-lSceRandom','-lSceRtc','-lSceNpManager','-lSceNpCommon','-lkernel',
                    '-lSceLibcInternal','-lSceSysmodule','-o',str(elf)],check=True)
    # Use the existing SDK converter once. The name change is in our image;
    # dependencies, attributes, code, relocation layout and fingerprint stay equal.
    converter = a.sdk/('bin/macos/create-fself-macos' if sys.platform=='darwin' else 'bin/linux/create-fself')
    subprocess.run([str(converter),'-in='+str(elf),'-out='+str(a.out/'base.oelf'),
                    '--eboot',str(a.out/'base.bin'),'--paid','0x3800000000000011'],check=True,
                   env=dict(os.environ,OO_PS4_TOOLCHAIN=str(a.sdk)))
    meta = inspect(a.out/'base.oelf','control')
    uncalled(elf,meta['imports'],objdump)
    # Rewrap the matched OELFs with our existing orbsdk SELF writer, so each
    # container's integrity digest is valid (the only additional derived delta).
    tool = a.orbsdk/'tools/orbis-elf.py'
    spec = importlib.util.spec_from_file_location('preload_sdk_elf',tool)
    writer = importlib.util.module_from_spec(spec); spec.loader.exec_module(writer)
    base = (a.out/'base.oelf').read_bytes()
    for variant in NAMES:
        out = a.out/variant; out.mkdir()
        data = bytearray(base)
        off = meta['name_offset']; data[off:off+17] = NAMES[variant]
        oelf = out/'preload-param.oelf'; oelf.write_bytes(data)
        inspect(oelf,variant)
        binary = writer.make_self(bytes(data),0x3800000000000011)
        (out/'eboot.bin').write_bytes(binary)
        stage = out/'pkg-stage'; (stage/'sce_module').mkdir(parents=True)
        shutil.copy2(out/'eboot.bin',stage/'eboot.bin'); (stage/'eboot.bin').chmod(0o755)
        mods = {}
        for n in ('libc.prx','libSceFios2.prx'):
            shutil.copy2(a.sdk/'src/modules'/n,stage/'sce_module'/n)
            mods[n] = digest(stage/'sce_module'/n)
        manifest = dict(schema=1,experiment='t2_preload_param',variant=variant,title_id=TITLES[variant],
                        capture='main-entry-only',phases=['main'],**meta,
                        eboot_sha256=digest(out/'eboot.bin'),oelf_sha256=digest(oelf),
                        modules_sha256=mods,source_commit=subprocess.check_output(['git','-C',str(REPO),'rev-parse','HEAD'],text=True).strip())
        (out/'preload-param.json').write_text(json.dumps(manifest,indent=2)+'\n')
        shutil.copy2(out/'preload-param.json',stage/'preload-param.json')
    pair((a.out/'control/preload-param.oelf').read_bytes(),(a.out/'spc/preload-param.oelf').read_bytes(),meta['name_offset'])
    (a.out/'build-inputs.json').write_text(json.dumps({str(f.relative_to(HERE)):digest(f) for f in HERE.iterdir() if f.is_file()},indent=2)+'\n')
    verify_pair(a.out)
    print('preload-param: built/staged TMPS10057 control and TMPS10058 SPC from one linked ELF')

if __name__ == '__main__': main()
