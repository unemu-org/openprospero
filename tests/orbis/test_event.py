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
    def test_subscription_payload_isolation_and_lifetime(self):
        production = (REPO / 'kernel/sys/compat/sce/sce_event.c').read_text()
        production = production[production.index('#define\tSCE_EVFILT_HOST'):
                                production.index('static int\nsce_kevent_copyin')]
        with tempfile.TemporaryDirectory(prefix='orbis-event-') as tmp:
            src, exe = Path(tmp, 'event.c'), Path(tmp, 'event')
            src.write_text((REPO / 'tests/orbis/host/event_shim.h').read_text() + production +
                           (REPO / 'tests/orbis/host/event.c').read_text())
            subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-O1', '-g',
                            *KERNEL_WARNINGS, '-Wno-unused-variable', '-Wno-missing-prototypes',
                            '-fsanitize=address,undefined', '-I', str(REPO / 'kernel/sys'),
                            str(src), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=15)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('subscription payload isolation clear detach PASS', result.stdout)

    def test_guest_compiles(self):
        with tempfile.TemporaryDirectory(prefix='orbis-event-guest-') as tmp:
            build.build_image(os.environ.get('CC') or shutil.which('clang'),
                              shutil.which('ld.lld') or '/opt/homebrew/opt/lld/bin/ld.lld',
                              'events', [str(Path(build.IMAGES, n)) for n in
                                         ('sce_crt.S', 'events.c')], tmp)
