"""FreeBSD option queries and image-only configuration/tool identities."""
import hashlib
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys


CONFIGS = {'SRCCONF': '/etc/src.conf', '__MAKE_CONF': '/etc/make.conf',
           'SRC_ENV_CONF': '/etc/src-env.conf'}
TOOL_VARS = ('XCC', 'XCXX', 'XCPP', 'XLD', 'CC', 'CXX', 'CPP')


def identity(command, env):
    path = shutil.which(command, path=env.get('PATH', os.defpath))
    if path is None:
        raise ValueError(f'build tool not found: {command}')
    info = Path(path).stat()
    version = subprocess.check_output([path, '--version'], env=env, text=True).splitlines()[0]
    return [str(Path(path).resolve()), info.st_size, info.st_mtime_ns, version]


def configuration(src, env):
    configs = {}
    opaque = False
    for key, default in CONFIGS.items():
        if key == 'SRCCONF' and (src/'src.conf').exists():
            default = str(src/'src.conf')
        name = env.get(key, default)
        path = Path(name) if name else None
        if path is not None and not path.is_absolute():
            path = src/path
        data = path.read_bytes() if path and path.is_file() else b''
        configs[key] = [name, hashlib.sha256(data).hexdigest()]
        # Includes, expansions, shell commands and continuations need an input
        # closure we cannot establish by hashing one file. Compiler/config path
        # overrides also need evaluated identities; refuse reuse for those.
        for line in data.decode().splitlines():
            line = line.strip()
            if not line or line.startswith('#'):
                continue
            match = re.fullmatch(r'([A-Za-z_][A-Za-z0-9_]*)\s*(?:\?=|:=|\+=|=)\s*[^$`\\]*', line)
            opaque |= match is None or match[1] in (*TOOL_VARS, *CONFIGS, 'CROSS_TOOLCHAIN')
    # SRC_OPT_LIST below covers all evaluated FreeBSD options (including group
    # options). These additional inputs cover code generation and tool selection.
    inputs = {k: v for k, v in env.items() if
              k.startswith(('WITH_', 'WITHOUT_', 'MK_', 'XCC', 'XCXX', 'XCPP', 'XLD')) or
              k.endswith('FLAGS') or k in (*TOOL_VARS, 'LD', 'AR', 'NM', 'STRIPBIN',
                  'XSTRIPBIN', 'SOURCE_DATE_EPOCH', 'REPRODUCIBLE', 'LLVM_VERSION',
                  'LLVM_BINDIR', 'MACHINE', 'MACHINE_ARCH', 'TARGET', 'TARGET_ARCH',
                  'MAKE', 'MAKELEVEL', 'MAKESYSPATH', 'MAKEOBJDIR', 'OBJROOT', 'OBJTOP',
                  'CPUTYPE', 'MALLOC_PRODUCTION', 'CROSS_TOOLCHAIN', 'CROSS_TOOLCHAIN_PREFIX',
                  'OP_CCACHE', 'CCACHE_BIN')}
    # A toolchain makefile is another configuration dependency, potentially with
    # includes/commands. Never silently reuse an image with an unknown closure.
    opaque |= any(env.get(key) for key in ('CROSS_TOOLCHAIN', 'MAKESYSPATH', 'MAKEFLAGS', 'MFLAGS'))
    return dict(configs=configs, env=inputs), opaque


def cross_bindir(env):
    if platform.system() == 'Darwin':
        return None  # build.sh uses make.py's Homebrew discovery on macOS
    if env.get('LLVM_BINDIR'):
        return env['LLVM_BINDIR']
    version = env.get('LLVM_VERSION', '21')
    debian, arch = Path('/usr/lib/llvm-' + version), Path('/usr/lib/llvm' + version)
    return str((arch if not (debian/'bin').is_dir() and (arch/'bin').is_dir() else debian)/'bin')


def compilers(env, *, bindir=None):
    bindir = cross_bindir(env) if bindir is None else bindir
    tools = {}
    for var, name in (('XCC', 'clang'), ('XCXX', 'clang++'), ('XCPP', 'clang-cpp'), ('XLD', 'ld.lld')):
        tool = env.get(var)
        if not tool:
            directory = bindir
            if directory is None:
                package = 'llvm@' + env.get('LLVM_VERSION', '21')
                prefix = subprocess.check_output(['brew', '--prefix', package], env=env, text=True).strip()
                directory = str(Path(prefix)/'bin')
                if name == 'ld.lld' and not (Path(directory)/name).is_file():
                    prefix = subprocess.check_output(['brew', '--prefix', package.replace('llvm', 'lld')],
                                                     env=env, text=True).strip()
                    directory = str(Path(prefix)/'bin')
            tool = str(Path(directory)/name)
        tools[var] = identity(tool, env)
    for var, name in (('CC', 'cc'), ('CXX', 'c++'), ('CPP', 'cpp')):
        tools[var] = identity(env.get(var) or '/usr/bin/' + name, env)
    return tools


def source_options(src, arch, command, env=None, *, cleanup=False):
    """Query exactly the variable depend-cleanup.sh extracts from Makefile.inc1.

    No build target is run. Keep the whole list, conservatively including the
    options FreeBSD filters out of its .src_opts comparison. Group options such
    as INIT_ALL are included too; a WITH_/WITHOUT_ environment scan misses them.
    cleanup=True also returns the evaluated controls for FreeBSD cleanup;
    these decide whether to probe the checks and are not extra stamp inputs.
    """
    query = '${SRC_OPT_LIST:O:@v@OP_SRC_OPT=${v}@:ts\n}'
    if cleanup:
        query += '\nOP_MK_CLEAN=${MK_CLEAN}\nOP_MK_DEPEND_CLEANUP=${MK_DEPEND_CLEANUP}'
    result = subprocess.check_output([
        *command, '-f', 'Makefile.inc1', 'MACHINE=' + arch,
        'MACHINE_ARCH=' + ('aarch64' if arch == 'arm64' else arch),
        '-V', query], cwd=src, env=env, text=True)
    # make.py can print bmake bootstrap progress before the query's output.
    options = [row.removeprefix('OP_SRC_OPT=') for row in result.splitlines()
               if row.startswith('OP_SRC_OPT=')]
    if not options or not all(re.fullmatch(r'[A-Za-z_][A-Za-z0-9_]*=.*', row) for row in options):
        raise ValueError('cannot determine FreeBSD SRC_OPT_LIST; refusing world/image reuse')
    if cleanup:
        controls = dict(row.removeprefix('OP_MK_').split('=', 1)
                        for row in result.splitlines() if row.startswith('OP_MK_'))
        if set(controls) != {'CLEAN', 'DEPEND_CLEANUP'} or any(
                value not in ('yes', 'no') for value in controls.values()):
            raise ValueError('cannot determine FreeBSD cleanup controls')
        return options, controls
    return options


def image_configuration(src, env):
    data, opaque = configuration(src, env)
    if opaque:
        raise ValueError('image caching refused: external make configuration has untracked dependencies; '
                         'use a literal configuration or --image-dir')
    bindir = cross_bindir(env)
    toolchain = ('--cross-bindir=' + bindir if bindir else
                 '--cross-toolchain=llvm@' + env.get('LLVM_VERSION', '21'))
    command = [sys.executable, str(src/'tools/build/make.py'), toolchain, '--no-clean',
               '-DWITH_DISK_IMAGE_TOOLS_BOOTSTRAP', '-DWITH_LOCAL_MODULES',
               '-DWITH_CCACHE_BUILD' if env.get('OP_CCACHE', '0') == '1' else '-DWITHOUT_CCACHE_BUILD',
               '-DWITH_REPRODUCIBLE_BUILD' if env.get('REPRODUCIBLE', '1') == '1' else '-DWITHOUT_REPRODUCIBLE_BUILD',
               'TARGET=amd64', 'TARGET_ARCH=amd64']
    if env.get('OP_CCACHE', '0') == '1':
        ccache = shutil.which('ccache', path=env.get('PATH', os.defpath))
        if ccache is None:
            raise ValueError('OP_CCACHE_MISSING: install ccache before computing the image key')
        command.append('CCACHE_BIN=' + ccache)
    data['tools'] = compilers(env, bindir=bindir)
    data['options'] = source_options(src, 'amd64', command, env)
    data['epoch'] = hashlib.sha256((src/'.clean_build_epoch').read_bytes()).hexdigest()
    return data
