# SPDX-License-Identifier: BSD-2-Clause
"""Execute authored runner shell with host stand-ins; no builds or guests."""
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys
import tempfile
import unittest

import c1
from test_c1 import plan
import xlate_trace as xl


HERE = Path(__file__).parent
KNOB = 'debug.sce_xlate.exec_manifest'
SAVED = 'native-oracle\t/previous image\ntranslated\t/other\n\n'


class ManifestShell(unittest.TestCase):
    def execute(self, script, *, saved=SAVED, failure='', status=0, strict=0):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'state').write_text(json.dumps({KNOB: saved, 'debug.sce_xlate.exec_strict': str(strict)}))
            stub = root / 'stub'
            stub.write_text(f'#!{sys.executable}\n' + r'''
import json, os, pathlib, signal, sys, time
root = pathlib.Path(os.environ['MANIFEST_TEST_ROOT'])
state = json.loads((root/'state').read_text())
name = pathlib.Path(sys.argv[0]).name
args = sys.argv[1:]
failure = os.environ['MANIFEST_TEST_FAILURE']
knob = 'debug.sce_xlate.exec_manifest'
def log(event):
    with (root/'log').open('a') as f: f.write(json.dumps(event)+'\n')
if name == 'sysctl':
    if args[0] == '-n':
        if args[1] == knob and failure == 'read': sys.exit(1)
        print(state.get(args[1], '0')); sys.exit(0)
    for arg in args:
        key, value = arg.split('=', 1)
        log(['write', key, value])
        if key == knob:
            restore = value == os.environ['MANIFEST_TEST_SAVED']
            if failure == ('restore' if restore else 'publish'): sys.exit(1)
        state[key] = value
    (root/'state').write_text(json.dumps(state))
elif name in ('timeout', 'launch'):
    if any('m3t1-profile' in a for a in args): sys.exit(0)
    log(['launch', state[knob], state['debug.sce_xlate.exec_strict']])
    if failure == 'term': os.kill(os.getppid(), signal.SIGTERM)
    print('XL-PID authored native1 99999999', flush=True)
    if any('kill -STOP' in a for a in args): time.sleep(.15)
    sys.exit(int(os.environ['MANIFEST_TEST_STATUS']))
elif name == 'dtrace':
    out = pathlib.Path(args[args.index('-o')+1])
    signal.signal(signal.SIGTERM, lambda *a: sys.exit(0))
    out.write_text('M3-READY\n')
    while True: signal.pause()
elif name == 'sha256': print('1'*64)
elif name == 'ps': print('T')
elif name == 'uuidgen': print('authored-run')
''')
            stub.chmod(0o755)
            for name in ('sysctl', 'timeout', 'launch', 'dtrace', 'sha256', 'ps', 'uuidgen', 'kldload'):
                (root/name).symlink_to(stub)
            # Only redirect host artifacts and cd; preserve destination paths.
            script = script.replace('cd /root/orbis', 'cd ' + shlex.quote(tmp))
            script = script.replace('/tmp/', tmp + '/')
            script = script.replace('/root/orbis/m3t2-profile', ':')
            for digest in ('2'*64, '4'*64, '5'*64, '6'*64):
                script = script.replace(digest, '1'*64)
            env = dict(os.environ, PATH=tmp+os.pathsep+os.environ['PATH'],
                       MANIFEST_TEST_ROOT=tmp, MANIFEST_TEST_FAILURE=failure,
                       MANIFEST_TEST_STATUS=str(status), MANIFEST_TEST_SAVED=saved)
            proc = subprocess.run(['sh', '-c', script], cwd=root, env=env,
                                  capture_output=True, text=True, timeout=45)
            events = [json.loads(line) for line in (root/'log').read_text().splitlines()] if (root/'log').exists() else []
            state = json.loads((root/'state').read_text())
            return proc, events, state

    def shared(self, command, *, m3=False):
        # Retain generated save/traps and the real leg functions and call sites;
        # omit the group's unrelated base DTrace session and evidence printing.
        setup = command.split('rm -f /tmp/xl.dt', 1)[0]
        function = ((HERE/'m3t1/run.sh').read_text() if m3 else
                    re.search(r'xl_run\(\) \{.*?\n\}', command, re.S)[0])
        if m3:
            body = command.split('timeout -k 2 20 /root/orbis/m3t1-profile ordinary || exit 1\n', 1)[1]
            body = body.rsplit('\nsleep 1\n', 1)[0]
            # The real target is replaced by timeout; the fake ps owns rendezvous.
            setup += '\nxl_observer=; xl_pid=\n: > /tmp/m3-all.dt\n: > /tmp/m3-all.err\n'
        elif 'xl_la57=' in command:
            body = 'xl_la57=' + command.split('xl_la57=', 1)[1].split('\ndmesg -a', 1)[0]
        else:
            body = 'for xl_fixture in ' + command.split('for xl_fixture in ', 1)[1].rsplit('\nsleep 1\n', 1)[0]
        return setup + '\nxl_bounded_stop() { kill -TERM \"$1\" 2>/dev/null || :; wait \"$1\"; }\n' + function + '\n' + body

    def assert_legs(self, events, rows, saved=SAVED):
        self.assertEqual([e[1] for e in events if e[0] == 'launch'], rows)
        # Every launch follows exactly one publication and ends with restoration.
        writes = [e[2] for e in events if e[:2] == ['write', KNOB]]
        self.assertEqual(writes, [v for row in rows for v in (row, saved)] + [saved])

    def test_shared_fixture_legs_and_bench_modes(self):
        script = self.shared(xl.XLATE)
        rows = []
        for image in xl.FIXTURES:
            rows += [f'{mode}\t/jails/sony/root/orbis/{image}' for mode in
                     ('native-oracle', 'native-oracle', 'translated')]
        rows += ['translated\t/jails/sony/root/orbis/xlate_min',
                 'native-oracle\t/jails/sony/root/orbis/xlate_bench',
                 'translated\t/jails/sony/root/orbis/xlate_bench',
                 'translated\t/jails/sony/root/orbis/xlate_bench']
        proc, events, state = self.execute(script)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assert_legs(events, rows)
        self.assertEqual(state[KNOB], SAVED)

    def test_sony_registry_uses_executable_vnode_for_each_leg(self):
        for image, (executable, *_) in xl.SONY_COMMANDS.items():
            with self.subTest(image=image):
                proc, events, state = self.execute(self.shared(xl.xlate_sony(image)))
                self.assertEqual(proc.returncode, 0, proc.stderr)
                self.assert_legs(events, [f'{mode}\t/jails/sony/root/orbis/{executable}'
                                         for mode in ('native-oracle', 'native-oracle', 'translated')])
                self.assertEqual(state[KNOB], SAVED)

    def test_m3_generated_modes_restore_empty_and_multiline_manifests(self):
        image = xl.M3_IMAGES[0]
        script = self.shared(xl.m3_command(image), m3=True)
        for saved in ('', SAVED):
            with self.subTest(saved=saved):
                proc, events, state = self.execute(script, saved=saved)
                self.assertEqual(proc.returncode, 0, proc.stderr)
                self.assert_legs(events, [f'{"native-oracle" if mode.startswith("native") else "translated"}\t/jails/sony/root/orbis/{image}'
                                         for mode in xl.m3_modes(image)], saved)
                self.assertEqual(state[KNOB], saved)

    def test_shared_failure_timeout_and_signal_restore(self):
        scripts = (self.shared(xl.xlate_sony('xlate_lk_empty')),
                   self.shared(xl.m3_command(xl.M3_IMAGES[0]), m3=True))
        for script in scripts:
            for failure, status in (('publish', 0), ('term', 0), ('', 124), ('restore', 0), ('read', 0)):
                with self.subTest(m3='m3t1' in script, failure=failure, status=status):
                    proc, events, state = self.execute(script, failure=failure, status=status)
                    if failure in ('publish', 'read'):
                        self.assertFalse(any(e[0] == 'launch' for e in events))
                    if failure != 'restore':
                        self.assertEqual(state[KNOB], SAVED)
                    if failure:
                        self.assertNotEqual(proc.returncode, 0)

    def test_c1_native_and_translated_publication_and_cleanup(self):
        p = plan()
        for leg in ('native', 'translated'):
            p['attempts'][0]['leg'] = leg
            command = c1.command(p, p['attempts'][0])
            # Keep real C1 save/publish/traps; stop at its observer boundary.
            script = command.split("printf '%s\\n'", 1)[0] + '\nlaunch\n)'
            for failure, status in (('', 0), ('', 124), ('publish', 0), ('term', 0), ('restore', 0)):
                with self.subTest(leg=leg, failure=failure, status=status):
                    proc, events, state = self.execute(script, failure=failure, status=status)
                    row = f'{"translated" if leg == "translated" else "native-oracle"}\t/jails/sony/root/orbis/xlate_c1_static_integer_warm'
                    self.assertEqual([e[1] for e in events if e[0] == 'launch'], [] if failure == 'publish' else [row])
                    self.assertIn(['write', KNOB, SAVED], events)
                    if failure != 'restore':
                        self.assertEqual(state[KNOB], SAVED)
                    self.assertIn('C1-CLEANUP ' + ('1' if failure == 'restore' else '0'), proc.stdout)

    def test_m3t2_native_and_interpreter_publication_and_cleanup(self):
        source = (HERE/'m3t2/run.sh').read_text()
        source = source.split('    m2_bootfile=', 1)[0] + '\n    launch\n    m2_cleanup; m2_clean_rc=$?\n    trap - EXIT\n    exit \"$m2_clean_rc\"\n)\n'
        for tier in ('native', 'interpreter'):
            for failure, status in (('', 0), ('', 124), ('publish', 0), ('term', 0), ('restore', 0)):
                with self.subTest(tier=tier, failure=failure, status=status):
                    proc, events, state = self.execute(source + f'm2_main thread_suspend {tier}', failure=failure, status=status)
                    row = f'{"native-oracle" if tier == "native" else "translated"}\t/jails/sony/root/orbis/thread_suspend'
                    self.assertEqual([e[1] for e in events if e[0] == 'launch'], [] if failure == 'publish' else [row])
                    self.assertIn(['write', KNOB, SAVED], events)
                    if failure != 'restore':
                        self.assertEqual(state[KNOB], SAVED)
                    else:
                        self.assertNotEqual(proc.returncode, 0)

    def test_m3t3_limits_rows_to_leg_destinations(self):
        source = (HERE/'m3t3/run.sh').read_text().split('    set -- "./$m3_image"', 1)[0] + '\n    launch\n)\n'
        for tier in ('native', 'interpreter'):
            mode = 'native-oracle' if tier == 'native' else 'translated'
            for image, argument in (('xlate_fork_exact', ''), ('xlate_fork_exec', ''),
                                    ('xlate_fork_exec', 'unselected'), ('thread_suspend', '')):
                with self.subTest(tier=tier, image=image, argument=argument):
                    proc, events, state = self.execute(source + f'm3_main {image} {tier} header {shlex.quote(argument)}')
                    self.assertEqual(proc.returncode, 0, proc.stderr)
                    rows = [f'{mode}\t/jails/sony/root/orbis/{image}']
                    if image == 'xlate_fork_exec' and not argument:
                        rows += [f'{mode}\t/jails/sony/root/orbis/xlate_fork_translated',
                                 'native-oracle\t/jails/sony/root/orbis/xlate_fork_oracle']
                    self.assertEqual([e[1] for e in events if e[0] == 'launch'], ['\n'.join(rows)])
                    self.assertEqual(state[KNOB], SAVED)
                    self.assertEqual([e[2] for e in events if e[0] == 'launch'], ['1'])
                    self.assertEqual(state['debug.sce_xlate.exec_strict'], '0')

    def test_m3t3_strict_policy_restores_both_initial_modes(self):
        source = (HERE/'m3t3/run.sh').read_text().split('    set -- "./$m3_image"', 1)[0]
        source += '\n    launch\n    m3_cleanup; trap - EXIT\n    exit "$m3_restore"\n)\n'
        for strict in (0, 1):
            for failure in ('', 'publish', 'term', 'restore', 'read'):
                with self.subTest(strict=strict, failure=failure):
                    proc, events, state = self.execute(
                        source + 'm3_main xlate_fork_exec native header unselected',
                        strict=strict, failure=failure)
                    self.assertEqual(state['debug.sce_xlate.exec_strict'], str(strict))
                    self.assertTrue(all(e[2] == '1' for e in events if e[0] == 'launch'))
                    if failure in ('publish', 'read'):
                        self.assertFalse(any(e[0] == 'launch' for e in events))
                    if failure:
                        self.assertNotEqual(proc.returncode, 0)

    def test_m3t3_failure_timeout_and_signal_restore(self):
        source = (HERE/'m3t3/run.sh').read_text().split('    set -- "./$m3_image"', 1)[0]
        source += '\n    launch\n    m3_cleanup; trap - EXIT\n    exit "$m3_restore"\n)\n'
        script = source + "m3_main xlate_fork_exec interpreter header ''"
        for failure, status in (('', 124), ('publish', 0), ('term', 0), ('restore', 0), ('read', 0)):
            with self.subTest(failure=failure, status=status):
                proc, events, state = self.execute(script, failure=failure, status=status)
                if failure in ('publish', 'read'):
                    self.assertFalse(any(e[0] == 'launch' for e in events))
                if failure == 'read':
                    self.assertFalse(events)
                else:
                    self.assertIn(['write', KNOB, SAVED], events)
                if failure != 'restore':
                    self.assertEqual(state[KNOB], SAVED)
                else:
                    self.assertNotEqual(proc.returncode, 0)


if __name__ == '__main__':
    unittest.main()
