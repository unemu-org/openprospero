#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Verify the actual SFO, stage and exact title import surface before VM use."""
from pathlib import Path
import struct
import sys

sys.dont_write_bytecode = True
REPO = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(REPO / 'tests/orbis'))
from dynlib_oracle import Image, nid, NID_ALPHA
from package_adapter import generate_keystone, read_gp4_passcode

# Only direct libkernel file IO for the SaveData mount; unknown imports fail.
CALLS = {
    'libkernel': {
        'sceKernelDebugOutText', 'sceKernelUsleep',
        'sceKernelAllocateDirectMemory', 'sceKernelGetDirectMemorySize',
        'sceKernelMapDirectMemory', 'sceKernelMunmap', 'sceKernelReleaseDirectMemory',
        'sceKernelOpen', 'sceKernelWrite', 'sceKernelRead', 'sceKernelClose', 'sceKernelUnlink',
    },
    'libScePad': {'scePadInit', 'scePadOpen', 'scePadReadState'},
    'libSceUserService': {'sceUserServiceInitialize', 'sceUserServiceGetInitialUser',
                         'sceUserServiceGetLoginUserIdList', 'sceUserServiceGetUserName'},
    'libSceSaveData': {'sceSaveDataInitialize3', 'sceSaveDataMount2', 'sceSaveDataUmount'},
    'libSceVideoOut': {'sceVideoOutOpen', 'sceVideoOutClose', 'sceVideoOutRegisterBuffers',
                     'sceVideoOutSetBufferAttribute', 'sceVideoOutGetFlipStatus',
                     'sceVideoOutSubmitFlip'},
    'libSceSystemService': {'sceSystemServiceHideSplashScreen',
                            'sceSystemServiceGetStatus', 'sceSystemServiceGetAppStatus'},
    'libSceNpManager': {'sceNpGetState', 'sceNpGetOnlineId'},
}
SFO = {
    'TITLE_ID': 'TMPS10070', 'TITLE': 'OpenProspero Menu', 'CATEGORY': 'gd',
    'APP_TYPE': 1, 'CONTENT_ID': 'IV0000-TMPS10070_00-OPMENUTITLE00000',
    'DISP_LOCATION_1': 0, 'DISP_LOCATION_2': 0,
}


def check_sfo(path):
    data = path.read_bytes()
    magic, version, keys, values, count = struct.unpack_from('<4s4I', data)
    if magic != b'\0PSF' or version != 0x101:
        raise ValueError('invalid SFO header')
    found = {}
    for i in range(count):
        key, fmt, size, capacity, offset = struct.unpack_from('<HHIII', data, 20 + i * 16)
        if size > capacity or values + offset + capacity > len(data):
            raise ValueError('invalid SFO entry bounds')
        end = data.index(0, keys + key, values)
        name = data[keys + key:end].decode('ascii')
        raw = data[values + offset:values + offset + size]
        if name in found:
            raise ValueError(f'duplicate SFO key: {name}')
        if fmt == 0x404 and size == capacity == 4:
            found[name] = struct.unpack('<I', raw)[0]
        elif fmt == 0x204 and raw.endswith(b'\0'):
            found[name] = raw[:-1].decode('utf-8')
        else:
            raise ValueError(f'unexpected SFO format: {name}')
    for name, expected in SFO.items():
        if found.get(name) != expected:
            raise ValueError(f'{name}: expected {expected!r}, got {found.get(name)!r}')


def check_imports(path):
    elf = Image(path)
    needed = {elf.cstr(v) for t, v in elf.tags if t == 1}
    if needed != {name + '.prx' for name in CALLS}:
        raise ValueError(f'unexpected needed modules: {sorted(needed)}')
    modules = {v >> 48: elf.cstr(v & 0xffffffff) for t, v in elf.tags if t == 0x6100000f}
    found = {name: set() for name in CALLS}
    for symbol, shndx, _ in elf.syms:
        if shndx or not symbol:
            continue
        encoded, _, module = symbol.split('#')
        ident = 0
        for char in module:
            ident = ident * 64 + NID_ALPHA.index(char)
        provider = modules.get(ident)
        names = {nid(name): name for name in CALLS.get(provider, ())}
        if encoded not in names:
            raise ValueError(f'unreviewed import: {provider}: {encoded}')
        found[provider].add(names[encoded])
    if found != CALLS:
        raise ValueError(f'import inventory mismatch: {found}')
    if any(token in elf.d for token in (b'/data/', b'ORBIS_ABORT_LOG')):
        raise ValueError('file reporter/path in title')
    print('S28MENU system modules: ' + ', '.join(sorted(needed)))


def check_keystone(keystone, passcode):
    if keystone.is_symlink() or not keystone.is_file() or keystone.stat().st_size != 0x60:
        raise ValueError('sce_sys/keystone must be a regular 0x60-byte file')
    if keystone.read_bytes() != generate_keystone(passcode):
        raise ValueError('sce_sys/keystone must match the OpenProspero generator for the staged GP4 passcode')


def main():
    build = Path(sys.argv[1]).resolve()
    stage = build / 'pkg-stage'
    check_sfo(stage / 'sce_sys/param.sfo')
    check_keystone(stage / 'sce_sys/keystone', read_gp4_passcode(stage / 'pkg.gp4'))
    check_imports(build / 'menu_title.oelf')
    if (stage / 'eboot.bin').read_bytes() != (build / 'eboot.bin').read_bytes():
        raise ValueError('stale staged eboot')
    if {p.name for p in (stage / 'sce_module').iterdir()} != {'libc.prx', 'libSceFios2.prx'}:
        raise ValueError('unexpected staged modules')
    for name in ('libc.prx', 'libSceFios2.prx'):
        if (stage / 'sce_module' / name).stat().st_size == 0:
            raise ValueError(f'empty module: {name}')
    png = (stage / 'sce_sys/icon0.png').read_bytes()
    if png[:8] != b'\x89PNG\r\n\x1a\n' or struct.unpack_from('>II', png, 16) != (512, 512):
        raise ValueError('icon must be a 512x512 PNG')
    print(f'S28MENU verified --title-app {stage}')
    print('S28MENU DISP_LOCATION_1=0 DISP_LOCATION_2=0 (Integer, four bytes)')


if __name__ == '__main__':
    main()
