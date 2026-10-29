#!/usr/bin/env python3
"""Offline link/import, fatal-boundary and narrow adapter regressions."""
import importlib.util
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
RUNTIME = Path(os.environ.get('PS4ABI_CONSOLE_RUN',
    Path.home() / 'src/orbis-ports/ps4-abi-console-run')) / 'abi-core/runtime'
spec = importlib.util.spec_from_file_location('s27stage', HERE / 'stage.py')
stage = importlib.util.module_from_spec(spec)
spec.loader.exec_module(stage)


class SyntheticImage:
    """Metadata-only OELF double; contains no SDK or console bytes."""
    def __init__(self):
        self.d = b''
        self.strings, self.tags, self.syms = {}, [], []
        for ident, module in enumerate(sorted(stage.CALLS)):
            self.strings[ident] = module
            self.strings[100 + ident] = module + '.prx'
            self.tags += [(1, 100 + ident), (0x6100000f, ident << 48 | ident)]
            for name in stage.CALLS[module]:
                self.syms.append((stage.nid(name) + '#A#' + stage.NID_ALPHA[ident], 0, 0))

    def cstr(self, offset):
        return self.strings[offset]


class Imports(unittest.TestCase):
    def verify(self, image):
        with patch.object(stage, 'Image', return_value=image):
            return stage.verify('synthetic.oelf')

    def test_exact_reviewed_inventory(self):
        self.assertEqual(set(self.verify(SyntheticImage())), {n + '.prx' for n in stage.ALLOWED})

    def test_unreviewed_libkernel_imports_rejected(self):
        for name in ('sceKernelSetAuthInfo', 'sceKernelSetProcessFocus', 'unlink', 'socket'):
            image = SyntheticImage()
            ident = sorted(stage.CALLS).index('libkernel')
            image.syms.append((stage.nid(name) + '#A#' + stage.NID_ALPHA[ident], 0, 0))
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, 'unreviewed import'):
                self.verify(image)

    def test_missing_unknown_provider_or_unencoded_import_rejected(self):
        image = SyntheticImage()
        image.syms.pop()
        with self.assertRaisesRegex(ValueError, 'missing reviewed imports'):
            self.verify(image)
        for symbol in ('ordinary_undefined', stage.nid('write') + '#A#Z'):
            image = SyntheticImage()
            image.syms.append((symbol, 0, 0))
            with self.subTest(symbol=symbol), self.assertRaises(ValueError):
                self.verify(image)

    def test_generic_fatal_reporter_rejected_even_with_allowed_imports(self):
        for value in (b'/data/orbis-abort.log', b'ORBIS_ABORT_LOG'):
            image = SyntheticImage()
            image.d = value
            with self.assertRaisesRegex(ValueError, 'fatal reporter'):
                self.verify(image)

    def test_package_identity_matches_cmake_and_runbook(self):
        self.assertEqual(stage.LABEL, 'OPS27PADPROBE000')
        self.assertEqual(len(stage.LABEL), 16)
        cmake = (HERE / 'CMakeLists.txt').read_text()
        self.assertEqual(re.search(r'set\(CONTENT_LABEL (\w+)\)', cmake)[1], stage.LABEL)
        readme = (HERE / 'README.md').read_text()
        package = f'IV0000-{stage.TITLE}_00-{stage.LABEL}.pkg'
        self.assertIn(f'export S27_PKG="$S27_OBJ/{package}"', readme)
        self.assertIn('test -s "$S27_PKG"', readme)
        self.assertIn('--content-label ' + stage.LABEL + ' ', readme)
        self.assertNotIn(stage.LABEL + '0', readme)

    def test_cmake_removes_forced_archives_and_objects(self):
        # Configure with a metadata-only toolchain. No SDK binary is linked.
        with tempfile.TemporaryDirectory(prefix='s27-link-') as temp:
            root = Path(temp)
            toolchain = root / 'fake.cmake'
            toolchain.write_text('''
set(PS4 TRUE)
set(ORBIS_COMPAT_DIR unused)
set(CMAKE_TRY_COMPILE_TARGET_TYPE STATIC_LIBRARY)
set(PS4_LINK_FLAGS "-L${CMAKE_CURRENT_LIST_DIR}")
set(CMAKE_EXE_LINKER_FLAGS_INIT "${PS4_LINK_FLAGS} -Wl,--whole-archive unsafe-compat.a -Wl,--no-whole-archive unsafe-libc16.o")
function(orbis_compat_verify)
endfunction()
function(ps4_create_eboot target)
endfunction()
''')
            subprocess.run(['cmake', '-S', str(HERE), '-B', str(root / 'build'),
                '-G', 'Unix Makefiles', '-DCMAKE_TOOLCHAIN_FILE=' + str(toolchain)],
                check=True, capture_output=True, text=True)
            link = (root / 'build/CMakeFiles/s27_pad_probe.dir/link.txt').read_text()
            self.assertNotIn('unsafe-', link)
            self.assertNotIn('whole-archive', link)
            self.assertIn('platform.c.', link)
            self.assertIn('fatal.c.', link)

    def test_round2_retains_logger_and_exact_raw_scope(self):
        cmake = (HERE / 'CMakeLists.txt').read_text()
        self.assertIn('PS4ABI_LOG_MODE=0666 PS4ABI_RUN_END_KLOG_ONLY', cmake)
        self.assertIn('"${HOST}/ps4abi_host.c"', cmake)
        source = (HERE / 'round2.h').read_text()
        commands = set(re.findall(r'0x[0-9a-fA-F]{8}\b', source))
        self.assertEqual(commands, {'0x80084803', '0x800c4802', '0x8030482e',
            '0x80104801', '0x80104823', '0x8010480e', '0x8010480f', '0xc0288c01',
            '0xa5a5a5a5', '0x5a5a5a5a'})
        combined = source + (HERE / 'main.c').read_text()
        self.assertEqual(set(re.findall(r'timed_raw3\((\d+),', combined)), {'5', '6', '54'})
        self.assertNotIn('scePadRead', stage.CALLS['libScePad'])
        self.assertFalse(any(n.startswith('sceMbus') for names in stage.CALLS.values() for n in names))
        self.assertNotIn('PS4ABI_RUN_END_KLOG_ONLY=0', cmake)


class Adapters(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory(prefix='s27-adapters-')
        cls.addClassCleanup(cls.temp.cleanup)
        cls.root = Path(cls.temp.name)

    def compile(self, name, source, doubles, defines=()):
        obj = self.root / (name + '.o')
        double = self.root / (name + '.c')
        exe = self.root / name
        double.write_text(doubles)
        cc = ['clang', '-std=c11', '-D_DEFAULT_SOURCE', '-Wall', '-Wextra', '-Werror',
              '-I' + str(HERE.parent / 'host'), '-I' + str(RUNTIME)]
        subprocess.run([*cc, *defines, '-c', str(HERE / source), '-o', str(obj)], check=True)
        subprocess.run([*cc, str(double), str(obj), '-o', str(exe)], check=True)
        return exe

    def test_every_guard_byte_and_unused_envelope(self):
        # Standalone authored memory test: no SDK, runtime or target syscalls.
        src = self.root / 'guards.c'
        exe = self.root / 'guards'
        src.write_text(r'''
#include <assert.h>
#include "evidence.h"
int main(void) {
    struct guarded g;
    for (unsigned fill = 90; fill <= 165; fill += 75) {
        for (unsigned n = 4; n <= 512; n += 4) {
            guard_fill(&g, fill); assert(guard_ok(&g, n, fill));
            for (unsigned i = 0; i < S27_GUARD; ++i) {
                g.pre[i] ^= 255; assert(!guard_ok(&g, n, fill)); g.pre[i] ^= 255;
                g.post[i] ^= 255; assert(!guard_ok(&g, n, fill)); g.post[i] ^= 255;
            }
            for (unsigned i = n; i < S27_CAP; ++i) {
                g.data[i] ^= 255; assert(!guard_ok(&g, n, fill)); g.data[i] ^= 255;
            }
        }
    }
    assert(!guard_ok(&g, 513, 165)); return 0;
}
''')
        subprocess.run(['clang', '-std=c11', '-Wall', '-Wextra', '-Werror',
            '-I' + str(HERE), str(src), '-o', str(exe)], check=True)
        subprocess.run([str(exe)], check=True)

    def test_clock_and_mode_adapters(self):
        exe = self.compile('platform', 'platform.c', r'''
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <string.h>
#include <sys/time.h>
#include <time.h>
int s27_clock_gettime(clockid_t, struct timespec *);
int s27_stat_mode(const char *, unsigned *);
static int fallback, fail;
uint64_t sceKernelGetProcessTimeCounterFrequency(void) { return fallback ? 0 : 100; }
uint64_t sceKernelGetProcessTimeCounter(void) { return 345; }
uint64_t sceKernelGetProcessTime(void) { return 3450000; }
int32_t sceKernelGettimeofday(struct timeval *t) {
    t->tv_sec = 10; t->tv_usec = 123; return fail ? -1 : 0;
}
int sceKernelStat(const char *path, void *out) {
    assert(!strcmp(path, "/dev/usb"));
    memset(out, 0xff, 256);
    uint16_t mode = 012345; memcpy((char *)out + 8, &mode, 2);
    return fail ? -7 : 0;
}
int main(void) {
    struct timespec t; unsigned mode;
    for (fallback = 0; fallback < 2; ++fallback) {
        assert(!s27_clock_gettime(CLOCK_MONOTONIC, &t));
        assert(t.tv_sec == 3 && t.tv_nsec == 450000000);
    }
    assert(!s27_clock_gettime(CLOCK_REALTIME, &t));
    assert(t.tv_sec == 10 && t.tv_nsec == 123000);
    assert(s27_clock_gettime((clockid_t)123456, &t) == -1 && errno == EINVAL);
    assert(!s27_stat_mode("/dev/usb", &mode) && mode == 012345);
    fail = 1;
    assert(s27_stat_mode("/dev/usb", &mode) == -7 && mode == 0);
    assert(s27_clock_gettime(CLOCK_REALTIME, &t) == -1);
    return 0;
}
''', ('-Dclock_gettime=s27_clock_gettime',))
        subprocess.run([str(exe)], check=True)

    def test_fatal_paths_use_only_existing_logger(self):
        exe = self.compile('fatal', 'fatal.c', r'''
#include <assert.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
_Noreturn void s27_abort(void);
_Noreturn void s27_assert(const char *, const char *, int, const char *);
_Noreturn void s27_abort_message(const char *, ...);
static int incomplete, reenter;
void ps4abi_host_incomplete(const char *s) { assert(!strcmp(s, "fatal")); incomplete = 1; }
void ps4abi_note(const char *fmt, ...) {
    assert(incomplete); puts(fmt); fflush(stdout);
    if (reenter) s27_abort();
}
_Noreturn void s27_exit(int code) { assert(incomplete && code == 134); _exit(code); }
/* A fatal handler must never acquire a new output path. */
int open(const char *p, int flags, ...) { (void)p; (void)flags; _exit(99); }
FILE *fopen(const char *p, const char *mode) { (void)p; (void)mode; _exit(99); }
int main(int argc, char **argv) {
    assert(argc == 2);
    if (!strcmp(argv[1], "assert")) s27_assert("expr", "file", 1, "func");
    if (!strcmp(argv[1], "message")) s27_abort_message("message");
    reenter = !strcmp(argv[1], "reenter");
    s27_abort();
}
''', ('-Dabort=s27_abort', '-D__assert_fail=s27_assert',
      '-Dabort_message=s27_abort_message', '-D_Exit=s27_exit'))
        for mode in ('abort', 'assert', 'message', 'reenter'):
            with self.subTest(mode=mode):
                sentinel = self.root / 'forbidden.log'
                result = subprocess.run([str(exe), mode], capture_output=True, text=True,
                    env={**os.environ, 'ORBIS_ABORT_LOG': str(sentinel)}, timeout=5)
                self.assertEqual(result.returncode, 134, result.stderr)
                self.assertEqual(result.stdout.count('s27 fatal:'), 1)
                self.assertFalse(sentinel.exists())


if __name__ == '__main__':
    unittest.main()
