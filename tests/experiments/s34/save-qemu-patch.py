#!/usr/bin/env python3
"""Save only the S34 delta against the unmodified shared QEMU checkout."""
import subprocess
from pathlib import Path
base = Path.home() / 'src/orbkit-dev/qemu-src-arm64'
copy = Path('/private/tmp/s34/qemu-src')
files = ['accel/hvf/meson.build', 'accel/hvf/hvf-all.c', 'accel/hvf/s34.c',
         'accel/hvf/s34-core.h', 'include/system/s34.h',
         'target/arm/hvf/hvf.c', 'system/physmem.c', 'system/memory_ldst.c.inc']
def make_patch(base, copy):
    patch = ''
    # Stable file order and system diff's blank-line hunk placement reproduce
    # the checked-in patch byte for byte, including headers for new files.
    for name in sorted(files):
        old = str(base / name) if (base / name).exists() else '/dev/null'
        result = subprocess.run(
            ['diff', '-u', '-L', 'a/' + name, '-L', 'b/' + name, old, str(copy / name)],
            capture_output=True, text=True)
        if result.returncode not in (0, 1):
            raise RuntimeError(result.stderr)
        patch += result.stdout
    return patch

if __name__ == '__main__':
    Path(__file__).with_name('qemu-s34.patch').write_text(make_patch(base, copy))
