"""Exercise the daemon guest assertions against raw S27 records; never boot a VM."""
import ctypes as C
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import Mock

import build
import run
import test_sce_authinfo as auth

REPO = Path(__file__).resolve().parents[2]
IMAGES = REPO / 'tests/orbis/images'

SHIM = r'''
#define SCE_TEST_H
#define ENOSYS 78
#define EINVAL 22
typedef unsigned long u64;
typedef long i64;
static i64 sc6(i64, i64, i64, i64, i64, i64, i64, int *);
static void out(const char *s) { (void)s; }
#define main guest_main
#include "GUEST_SOURCE"
#undef main
static u64 identity[17], appinfo[9], seeded[9];
static int process_type, exec_called, seed_called;
static i64 sc6(i64 nr, i64 a, i64 b, i64 c, i64 d, i64 e, i64 g, int *f) {
    (void)c; (void)g;
    *f = 0;
    if (nr == 20) return 10;
    if (nr == 587) {
        if (a < 0 || a == 0x7fffffff) { *f = 1; return 3; }
        if (b == 1) { *f = 1; return 14; }
        for (int i = 0; i < 17; i++) ((u64 *)b)[i] = identity[i];
        return 0;
    }
    if (nr == 610) {
        if (a == 0 || a < -1 || a == 0x7fffffff) {
            *f = 1; return a == 0 ? 78 : 3;
        }
        return process_type;
    }
    if (nr == 612) { ((u64 *)a)[1] = 0; return 0; }
    if (nr == 607) {
        for (int i = 0; i < 17; i++) ((u64 *)b)[i] = 0;
        ((u64 *)b)[0] = 0x3800000000000007UL;
        return 0;
    }
    if (nr == 202) {
        int *mib = (int *)a;
        if (mib[0] == 0 && mib[1] == 3) {
            ((int *)c)[0] = 7; ((int *)c)[1] = 1; *(u64 *)d = 8;
        } else if (mib[0] == 7) {
            for (int i = 0; i < 16; i++) ((unsigned char *)c)[i] = 0;
            ((unsigned char *)c)[4] = 1; ((unsigned char *)c)[5] = 0x83;
            *(u64 *)d = 16;
        } else if (b == 4 && mib[0] == 1 && mib[1] == 14 && mib[2] == 35 && mib[3] == 10) {
            if (e) {
                if (g != 72) { *f = 1; return 22; }
                seed_called++;
                for (int i = 0; i < 9; i++) seeded[i] = ((u64 *)e)[i];
            } else {
                for (int i = 0; i < 9; i++) ((u64 *)c)[i] = appinfo[i];
                *(u64 *)d = 72;
            }
        } else { *f = 1; return 3; }
        return 0;
    }
    if (nr == 59) {
        const char **args = (const char **)b;
        exec_called = same((const char *)a, args[0]) && same(args[0], args[1]) &&
            same(args[2], "0") && same(args[3], "0") && args[4] == NULL;
        *f = 1; return 2; /* A host double never executes a guest image. */
    }
    *f = 1; return 78;
}
int count(void) { return NDAEMONS; }
const char *path(int i) { return console_daemons[i].profile.path; }
int exercise(int i, const u64 *ai, const u64 *app, int type) {
    for (int w = 0; w < 17; w++) identity[w] = ai[w];
    for (int w = 0; w < 9; w++) appinfo[w] = app[w];
    process_type = type; fails = 0;
    long ap[] = {4, (long)"authinfo", (long)path(i), (long)"0", (long)"0"};
    return guest_main(ap);
}
int launcher(int i) {
    fails = exec_called = seed_called = 0;
    long ap[] = {5, (long)"authinfo", (long)"launch", (long)path(i), (long)"0", (long)"0"};
    guest_main(ap);
    return exec_called && seed_called == 1;
}
const u64 *launch_record(void) { return seeded; }
'''


class DaemonGuest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix='orbis-authinfo-guest-')
        cls.addClassCleanup(cls.tmp.cleanup)
        directory = Path(cls.tmp.name)
        source = directory / 'guest.c'
        source.write_text(SHIM.replace('GUEST_SOURCE', str(IMAGES / 'authinfo.c')))
        cc = os.environ.get('CC') or shutil.which('clang')
        subprocess.run([cc, '-shared', '-fPIC', '-Wall', '-Wextra', '-Werror',
                        str(source), '-o', str(directory / 'guest.so')],
                       capture_output=True, text=True, check=True)
        cls.lib = C.CDLL(str(directory / 'guest.so'))
        cls.lib.path.restype = C.c_char_p
        cls.lib.exercise.argtypes = [C.c_int, C.POINTER(C.c_ulong), C.POINTER(C.c_ulong), C.c_int]
        cls.lib.launch_record.restype = C.POINTER(C.c_ulong)
        lines = (REPO / 'tests/experiments/s27_authinfo_daemons.expected').read_text().splitlines()
        cls.records = {}
        for path, entry in auth.A.load(auth.SystemServiceIdentity.policy_text)['binaries']:
            if 's27_authinfo_daemons.expected#' not in entry[4]:
                continue
            record = entry[4].split('#')[1].split('+')[0]
            comm, _, pid, _ = record.split()
            identity = {}
            appinfo = {}
            for line in lines:
                m = re.fullmatch(re.escape(comm) + r' \+0x([0-9a-f]+) (0x[0-9a-f]+)', line)
                if m:
                    identity[int(m[1], 16)] = int(m[2], 16)
                m = re.fullmatch(re.escape(f'{comm} pid {pid}') +
                                 r' app\+0x([0-9a-f]+) (0x[0-9a-f]+)', line)
                if m:
                    appinfo[int(m[1], 16)] = int(m[2], 16)
            cls.records[path] = ([identity[o] for o in range(0, 0x88, 8)],
                                 [appinfo[o] for o in range(0, 0x48, 8)])

    def test_guest_checks_every_measured_word_and_type_for_each_daemon(self):
        self.assertEqual(self.lib.count(), 11)
        paths = [self.lib.path(i).decode() for i in range(self.lib.count())]
        self.assertEqual(set(paths), set(self.records))
        for i, path in enumerate(paths):
            identity, appinfo = self.records[path]
            ai = (C.c_ulong * 17)(*identity)
            app = (C.c_ulong * 9)(*appinfo)
            with self.subTest(path=path):
                self.assertEqual(self.lib.exercise(i, ai, app, 2), 0)
                self.assertEqual(self.lib.exercise(i, ai, app, 0), 1)
            for values, n in ((ai, 17), (app, 9)):
                for word in range(n):
                    with self.subTest(path=path, kind=n, word=word):
                        values[word] ^= 1
                        self.assertEqual(self.lib.exercise(i, ai, app, 2), 1)
                        values[word] ^= 1

    def test_launcher_supplies_each_full_appinfo_record_before_exec(self):
        for i in range(self.lib.count()):
            path = self.lib.path(i).decode()
            with self.subTest(path=path):
                self.assertEqual(self.lib.launcher(i), 1)
                self.assertEqual(list(self.lib.launch_record()[:9]), self.records[path][1])

    def test_guest_builds_with_freestanding_toolchain(self):
        with tempfile.TemporaryDirectory(prefix='orbis-authinfo-image-') as directory:
            build.build_image(build.llvm_bin() + '/clang', build.llvm_bin() + '/ld.lld',
                              'authinfo', [str(IMAGES / x) for x in ('sce_crt.S', 'authinfo.c')],
                              directory)

    def test_runner_requires_every_daemon_and_rejects_missing_or_failed_evidence(self):
        paths = list(self.records)
        command_plan = run.make_plan({'self': {'refused': {}}}, {'authinfo'})
        commands = [cmd for cmd, _, _, _ in command_plan.commands if ' launch ' in cmd]
        self.assertEqual(len(commands), 1)
        command = commands[0]
        subprocess.run(['sh', '-n'], input=command, text=True, check=True)
        for path in paths:
            self.assertIn(path, command)
        self.assertIn('test ! -e', command)
        self.assertIn('test ! -L', command)
        self.assertIn("trap", command)
        self.assertEqual(command.count('timeout -k 2 20 $S launch'), 11)
        # Execute only the read-only preflight with temporary host paths. A
        # refusal at any position must stop before staging or cleanup starts.
        preflight = shlex.split(command)[-1].split('trap ', 1)[0]
        staged = ['/system/sys/SceSysCore.elf', *paths]
        with tempfile.TemporaryDirectory(prefix='orbis-authinfo-preflight-') as directory:
            for path in staged:
                preflight = preflight.replace(path, directory + path)
            for path in staged:
                existing = Path(directory + path)
                existing.parent.mkdir(parents=True, exist_ok=True)
                for symlink in (False, True):
                    if symlink:
                        existing.symlink_to('missing-target')
                    else:
                        existing.touch()
                    result = subprocess.run(['sh', '-c', preflight + 'echo reached-staging'],
                                            capture_output=True, text=True)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertNotIn('reached-staging', result.stdout)
                    existing.unlink()
        good = ''.join(f'daemon-{letter}-rc=0\n' for letter in 'abcdefghijk')
        good += ''.join(f'authinfo daemon {path}\n' for path in paths)
        good += ('ok   Orbis authinfo contract\n'
                 'ok   daemon appinfo matches all recorded launch words, nothing past 0x48\n'
                 'ok   daemon launcher seeds recorded appinfo before exec\n') * 11

        def accepted(output):
            runner = Mock()
            runner.selected = {'authinfo'}
            runner.group.side_effect = lambda name: name == 'authinfo'
            runner.sh.side_effect = lambda cmd, **kw: output if ' launch ' in cmd else ''
            run.guest_checks(runner, {'self': {'refused': {}}})
            return next(call.args[1] for call in runner.check.call_args_list
                        if call.args[0] == 'Orbis authinfo: recorded daemon profiles and launch appinfo')

        self.assertTrue(accepted(good))
        for line in good.splitlines(keepends=True):
            self.assertFalse(accepted(good.replace(line, '', 1)), line)
        for bad in ('', good + 'FAIL late\n', good.replace('daemon-k-rc=0', 'daemon-k-rc=1')):
            self.assertFalse(accepted(bad))


if __name__ == '__main__':
    unittest.main()
