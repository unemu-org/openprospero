"""Prepare kernel-build header prerequisites in disposable syntax-test storage."""
from pathlib import Path
import re
import subprocess


REPO = Path(__file__).resolve().parents[2]
FREEBSD_PIN = re.search(r'^FREEBSD_COMMIT=([0-9a-f]{40})$',
                        (REPO / 'tools/pins').read_text(), re.M).group(1)


def prepare_headers(scratch, freebsd, arch="amd64"):
    scratch = Path(scratch)
    (scratch / 'machine').symlink_to(freebsd / f'sys/{arch}/include')
    (scratch / 'x86').symlink_to(freebsd / 'sys/x86/include')
    # Match the build's public-source hook patch without changing freebsd-src.
    for name in ('sys/kern/kern_sig.c', 'sys/sys/sysent.h'):
        out = scratch / name
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_bytes(subprocess.check_output(
            ['git', '-C', str(freebsd), 'show', f'{FREEBSD_PIN}:{name}']))
    subprocess.run(['git', 'apply', str(REPO / 'tools/build/patches/sysentvec-signal-hooks.patch')],
                   cwd=scratch, check=True)
    # These are the kernel make rules' generators, not a kernel build. Generate
    # every vnode header locally so the test does not depend on a stale objdir.
    for option in ('-h', '-p', '-q'):
        subprocess.run(['awk', '-f', str(freebsd / 'sys/tools/vnode_if.awk'),
                        str(freebsd / 'sys/kern/vnode_if.src'), option],
                       cwd=scratch, check=True)
    return ['-I', str(scratch), '-I', str(scratch / 'sys')]
