#!/usr/bin/env python3
"""Check own title imports; stage local runtime modules outside git, with hashes."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path.insert(0, str(REPO / 'tests/orbis'))
from dynlib_oracle import Image, nid, NID_ALPHA

TITLE = 'TMPS10060'
LABEL = 'OPS27PADPROBE000'
ALLOWED = {
    'libkernel', 'libScePad', 'libSceUserService', 'libSceVideoOut', 'libSceSystemService',
}
# Function names are metadata. This list denies even accidental direct output,
# routing, privilege or raw USB imports; unknown imports fail the exact inventory.
CALLS = {
    # Result/owner-token IO, /dev enumeration, libc allocator/stdio support,
    # watchdog thread and exit, local clocks/resolver/klog, own framebuffer.
    # No generic compatibility library, privilege setter or pad output API.
    'libkernel': ['__error', '_exit', '_fcntl', '_nanosleep', '_open', 'close',
        'fsync', 'getdents', 'madvise', 'mmap', 'munmap', 'poll',
        'pthread_create', 'pthread_detach', 'read', 'write',
        'sceKernelAllocateDirectMemory', 'sceKernelDebugOutText', 'sceKernelDlsym',
        'sceKernelGetDirectMemorySize', 'sceKernelGetModuleList',
        'sceKernelGetProcessTime', 'sceKernelGetProcessTimeCounter',
        'sceKernelGetProcessTimeCounterFrequency', 'sceKernelGettimeofday',
        'sceKernelMapDirectMemory', 'sceKernelReleaseDirectMemory',
        'sceKernelStat', 'sceKernelUsleep'],
    'libScePad': ['scePadInit', 'scePadOpen', 'scePadClose', 'scePadReadState',
                  'scePadRead', 'scePadGetControllerInformation'],
    'libSceUserService': ['sceUserServiceInitialize', 'sceUserServiceGetInitialUser',
        'sceUserServiceGetLoginUserIdList', 'sceUserServiceGetEvent', 'sceUserServiceTerminate'],
    'libSceVideoOut': ['sceVideoOutOpen', 'sceVideoOutRegisterBuffers',
        'sceVideoOutSetBufferAttribute', 'sceVideoOutGetFlipStatus', 'sceVideoOutSubmitFlip'],
    'libSceSystemService': ['sceSystemServiceHideSplashScreen'],
}

def digest(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()

def checkout(p):
    return subprocess.check_output(['git', '-C', str(p), 'rev-parse', 'HEAD'], text=True).strip()

def verify(elf):
    e = Image(elf)
    if any(s in e.d for s in (b'/data/orbis-abort.log', b'ORBIS_ABORT_LOG')):
        raise ValueError('generic compatibility fatal reporter linked')
    needed = sorted(e.cstr(v) for t, v in e.tags if t == 1)
    if set(needed) != {n + '.prx' for n in ALLOWED}:
        raise ValueError(f'unexpected dependencies: {needed}')
    # Module IDs in the SCE import name suffix use the same alphabet as NIDs.
    modules = {v >> 48: e.cstr(v & 0xffffffff) for t, v in e.tags if t == 0x6100000f}
    found = {n: set() for n in CALLS}
    for symbol, shndx, _ in e.syms:
        if shndx or not symbol:
            continue
        if symbol.count('#') != 2:
            raise ValueError(f'unencoded import: {symbol}')
        encoded, _, module = symbol.split('#')
        ident = 0
        for c in module:
            ident = ident * 64 + NID_ALPHA.index(c)
        provider = modules.get(ident)
        if provider not in CALLS:
            raise ValueError(f'unreviewed import provider: {provider}')
        names = {nid(n): n for n in CALLS[provider]}
        if encoded not in names:
            raise ValueError(f'unreviewed import from {provider}: {encoded}')
        found[provider].add(names[encoded])
    for module, names in CALLS.items():
        if found[module] != set(names):
            raise ValueError(f'missing reviewed imports: {module}: {set(names)-found[module]}')
    return needed

def main():
    p = argparse.ArgumentParser(description=__doc__)
    for n in ('build', 'sdk', 'kit', 'compat', 'runner'):
        p.add_argument('--' + n, type=Path, required=True)
    a = p.parse_args()
    build = a.build.resolve()
    if build == REPO or REPO in build.parents:
        p.error('private output must be outside this repository')
    needed = verify(build / 's27_pad_probe.oelf')
    stage = build / 'pkg-stage'
    (stage / 'sce_module').mkdir(parents=True, exist_ok=True)
    allowed_files = {'libc.prx', 'libSceFios2.prx'}
    if {x.name for x in (stage / 'sce_module').iterdir()} - allowed_files:
        raise ValueError('unexpected staged module; use a fresh build directory')
    sources = list(HERE.glob('*')) + [REPO / 'tests/experiments/host' / n for n in
        ('ps4abi_host.c', 'host.h', 'stamp.cmake')]
    source_hashes = {str(x.relative_to(REPO)): digest(x) for x in sources if x.is_file()}
    sdk_hashes = {n: digest(a.sdk / 'include/orbis' / n) for n in
        ('Pad.h', '_types/pad.h', 'UserService.h', '_types/user.h', 'VideoOut.h', '_types/video.h')}
    modules = {n: digest(a.sdk / 'src/modules' / n) for n in sorted(allowed_files)}
    meta = dict(schema=1, experiment='s27_pad_probe', profile='installed-title',
        title_id=TITLE, content_label=LABEL, package=f'IV0000-{TITLE}_00-{LABEL}.pkg',
        firmware='11.00', repo_commit=checkout(REPO), kit_commit=checkout(a.kit),
        compat_commit=checkout(a.compat), runner_commit=checkout(a.runner),
        sources_sha256=source_hashes, sdk_headers_sha256=sdk_hashes, needed=needed,
        eboot_sha256=digest(build / 'eboot.bin'), modules_sha256=modules,
        log_path='/data/s27-pad-probe.log', raw_results_private=True)
    manifest = build / 's27-pad-probe.json'
    manifest.write_text(json.dumps(meta, indent=2) + '\n')
    shutil.copy2(build / 'eboot.bin', stage / 'eboot.bin')
    (stage / 'eboot.bin').chmod(0o755)
    shutil.copy2(manifest, stage / manifest.name)
    for n in sorted(allowed_files):
        shutil.copy2(a.sdk / 'src/modules' / n, stage / 'sce_module' / n)
    print(f's27: verified getter/UI imports; staged {TITLE} in {stage}')

if __name__ == '__main__':
    main()
