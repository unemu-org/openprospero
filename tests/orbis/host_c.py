"""Run VFS doubles without invoking the macOS native C linker/xcrun."""
import os
from pathlib import Path
import shutil
import subprocess
import sys


def run_host_c(source, directory, *, extra=()):
    cc = os.environ.get('CC') or shutil.which('clang')
    flags = ['-O1', '-g', '-Wall', '-Wextra', '-Werror', *extra]
    if sys.platform == 'darwin':
        # LLVM bitcode + lli never invokes the native linker or xcrun. Supply
        # the SDK explicitly so clang does not try to discover it via xcrun.
        lli = Path(shutil.which(cc) or cc).resolve().with_name('lli')
        if not lli.is_file():
            raise RuntimeError('macOS host doubles require LLVM clang and sibling lli')
        sdk = '/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk'
        output = Path(directory, 'test.bc')
        command = [cc, *flags, '-isysroot', sdk, '-emit-llvm', '-c', str(source), '-o', str(output)]
        execute = [str(lli), str(output)]
    else:
        output = Path(directory, 'test')
        command = [cc, *flags, '-fsanitize=address,undefined', str(source), '-o', str(output)]
        execute = [str(output)]
    subprocess.run(command, check=True, timeout=30)
    result = subprocess.run(execute, capture_output=True, text=True, timeout=30)
    if result.returncode:
        raise AssertionError(result.stdout + result.stderr)
    return result
