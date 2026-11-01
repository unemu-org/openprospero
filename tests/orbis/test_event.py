"""Run production Sony knote operations and compile their guest regression."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

import build
from test_metadbg import KERNEL_WARNINGS

REPO = Path(__file__).resolve().parents[2]


class Event(unittest.TestCase):
    def run_host(self, scenario, expected):
        production = (REPO / 'kernel/sys/compat/sce/sce_event.c').read_text()
        production = production[production.index('#define\tSCE_EVFILT_HOST'):
                                production.index('int\nsys_orbis_kevent')]
        with tempfile.TemporaryDirectory(prefix='orbis-event-') as tmp:
            src, exe = Path(tmp, 'event.c'), Path(tmp, 'event')
            src.write_text((REPO / 'tests/orbis/host/event_shim.h').read_text() + production +
                           (REPO / 'tests/orbis/host/event.c').read_text())
            subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-O1', '-g',
                            *KERNEL_WARNINGS, '-Wno-unused-variable', '-Wno-missing-prototypes',
                            '-fsanitize=address,undefined', '-I', str(REPO / 'kernel/sys'),
                            str(src), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe), scenario], capture_output=True, text=True, timeout=15)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn(expected, result.stdout)

    def test_subscription_payload_isolation_and_lifetime(self):
        self.run_host('subscriptions', 'subscription payload isolation clear detach PASS')

    def test_s03_retail_registration_and_error_copyout(self):
        self.run_host('retail', 'S03 retail U4 U5 G2 G3 G4 G5 PASS')

    def test_s03_user_and_timer_translation(self):
        self.run_host('user-timers', 'S03 user timer translation PASS')

    def test_guest_compiles(self):
        with tempfile.TemporaryDirectory(prefix='orbis-event-guest-') as tmp:
            for name, sources in [('events', ('sce_crt.S', 'events.c')),
                                  ('dce_exec', ('sce_crt.S', 'fork_child.S', 'dce_exec.c'))]:
                with self.subTest(image=name):
                    build.build_image(os.environ.get('CC') or shutil.which('clang'),
                                      shutil.which('ld.lld') or '/opt/homebrew/opt/lld/bin/ld.lld',
                                      name, [str(Path(build.IMAGES, n)) for n in sources], tmp)
