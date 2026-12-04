"""Host regressions for QEMU failure reporting; authored subprocesses only."""
import contextlib
import io
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]/'tools/qemu'))
import smoke


class SmokeFailures(unittest.TestCase):
    def test_early_eof_includes_stderr_and_partial_output_in_failure_and_log(self):
        for output in ("Host doesn't support requested features", '', 'bad byte: \\377'):
            with self.subTest(output=output), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                runner = root/'run.sh'
                runner.write_text("#!/bin/sh\nprintf '%b' \"$DIAGNOSTIC\" >&2\nexit 1\n")
                runner.chmod(0o755)
                log = root/'smoke.log'
                stderr = io.StringIO()
                with patch.object(smoke, 'HERE', str(root)), \
                     patch.dict(smoke.os.environ, DIAGNOSTIC=output), \
                     patch.object(sys, 'argv', ['smoke.py', '--log', str(log), '--boot-timeout', '5']), \
                     contextlib.redirect_stderr(stderr), contextlib.redirect_stdout(io.StringIO()):
                    self.assertEqual(smoke.main(), 1)
                expected = output if output else '<no output>'
                if output.startswith('bad byte:'):
                    expected = 'bad byte: \ufffd'
                self.assertIn(expected, stderr.getvalue())
                self.assertIn('QEMU console closed', stderr.getvalue())
                self.assertIn('SMOKE FAIL', log.read_text(errors='replace'))
                self.assertIn(expected, log.read_text(errors='replace'))

    def test_shutdown_failure_includes_qemu_output(self):
        with io.BytesIO() as log:
            console = smoke.Console([sys.executable, '-c',
                                     "import sys; print('QEMU: shutdown error'); sys.exit(7)"], log)
            try:
                with self.assertRaisesRegex(RuntimeError, 'QEMU exited with status 7[\\s\\S]*shutdown error'):
                    console.wait_exit(5)
            finally:
                console.quit(timeout=1)


if __name__ == '__main__':
    unittest.main()
