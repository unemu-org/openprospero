#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Check the built requester's complete import surface; no firmware is executed."""
from pathlib import Path
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'orbis'))
from dynlib_oracle import Image, nid

CALLS = {
    'libkernel': {'sceKernelDebugOutText', 'sceKernelWrite', 'sceKernelOpen',
                  'sceKernelRead', 'sceKernelClose', 'sceKernelGetAppInfo',
                  'sceKernelDlsym', 'sceKernelUsleep', '_exit'},
    'libSceSysmodule': {'sceSysmoduleLoadModuleInternal',
                        'sceSysmoduleGetModuleHandleInternal'},
    'libSceUserService': {'sceUserServiceInitialize', 'sceUserServiceGetForegroundUser',
                          'sceUserServiceGetInitialUser'},
}


def verify(build):
    elf = Image(build / 'lnc_kick.oelf')
    needed = {elf.cstr(v) for t, v in elf.tags if t == 1}
    if needed != {name + '.prx' for name in CALLS}:
        raise ValueError(f'unexpected needed modules: {needed}')
    imports = {s.split('#')[0] for s, sh, _ in elf.syms if s and not sh}
    if imports != {nid(name) for names in CALLS.values() for name in names}:
        raise ValueError(f'unexpected import surface: {imports}')
    if not (build / 'eboot.bin').read_bytes().startswith(bytes.fromhex('4f153d1d')):
        raise ValueError('eboot.bin is not a fake SELF')
    print('LNCKICK verified: fake SELF; libkernel + UserService + Sysmodule; original LNC resolved at runtime')


if __name__ == '__main__':
    verify(Path(sys.argv[1]))
