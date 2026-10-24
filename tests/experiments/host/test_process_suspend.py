"""Child-only probe safety; simulated lifecycle errors are not Sony measurements."""
import os
from pathlib import Path
import re
import shlex
import subprocess
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
RUNTIME = Path(os.environ.get("PS4ABI_CONSOLE_RUN", Path.home() / "src/orbis-ports/ps4-abi-console-run")) / "abi-core/runtime"


class ProcessSuspendProbe(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.work = tempfile.TemporaryDirectory(prefix="process-suspend-")
        cls.addClassCleanup(cls.work.cleanup)
        cls.binary = Path(cls.work.name) / "probe"
        subprocess.run([*shlex.split(os.environ.get("CC", "clang")), "-std=c11",
                        "-Wall", "-Wextra", "-Werror", "-I" + str(RUNTIME),
                        str(HERE / "process_suspend_doubles.c"), "-o", str(cls.binary)], check=True)

    def run_case(self, name):
        p = subprocess.run([str(self.binary), name], capture_output=True, text=True, timeout=10)
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertEqual(p.stderr, "")
        self.assertIn("MODEL no controller children remain", p.stdout)
        return p.stdout

    def test_real_children_stop_and_continue_under_explicit_host_model(self):
        out = self.run_case("model")
        self.assertIn("target_reaped 1 sequence_complete 1", out)
        for stage in ("baseline", "signal_continued", "after_resume"):
            m = re.search(stage + r" heartbeat_before (\d+) after (\d+)", out)
            self.assertIsNotNone(m, out)
            self.assertGreater(int(m[2]), int(m[1]), out)
        m = re.search(r"after_suspend_again heartbeat_before (\d+) after (\d+)", out)
        self.assertEqual(m[1], m[2], out)

    def test_enosys_and_denial_are_incomplete_and_never_reach_suspend(self):
        for mode, errno in (("enosys", 78), ("eperm", 1)):
            with self.subTest(mode=mode):
                out = self.run_case(mode)
                self.assertRegex(out, rf"prepare_suspend nr 614 pid \d+ rc {errno} carry 1")
                self.assertIn("target_reaped 1 sequence_complete 0", out)
                self.assertNotIn("suspend nr 561", out)

    def test_setup_failures_do_not_leak_or_attempt_lifecycle(self):
        for mode in ("guard_fork_fail", "target_fork_fail", "kqueue_fail", "register_fail"):
            with self.subTest(mode=mode):
                out = self.run_case(mode)
                self.assertIn("incomplete 1" if "fork" in mode else "sequence_complete 0", out)
                self.assertNotIn("prepare_suspend nr", out)

    def test_guard_kills_target_but_pins_pid_until_controller_leaves_syscall(self):
        out = self.run_case("blocked_suspend")
        self.assertIn("MODEL guard retained target during blocked syscall", out)
        self.assertIn("guard_expired 1", out)
        self.assertIn("target_reaped 1 sequence_complete 0", out)
        self.assertNotIn("prepare_resume nr", out)

    def test_missing_signal_delivery_refuses_to_create_any_child(self):
        out = self.run_case("kill_missing")
        self.assertIn("signal_cleanup_unavailable incomplete 1 no_children 1", out)
        self.assertNotIn("baseline heartbeat", out)
        self.assertNotIn("reap pid", out)


if __name__ == "__main__":
    unittest.main()
