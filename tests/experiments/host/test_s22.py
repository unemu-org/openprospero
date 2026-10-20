#!/usr/bin/env python3
"""Offline safety regressions with thread/622/public-call doubles. No PS4 calls."""
import os
from pathlib import Path
import platform
import re
import shlex
import subprocess
import tempfile
import time
import unittest

HERE = Path(__file__).resolve().parent
RUNTIME = Path(os.environ.get("PS4ABI_CONSOLE_RUN", Path.home() / "src/orbis-ports/ps4-abi-console-run")) / "abi-core/runtime"


class S22Safety(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.work = tempfile.TemporaryDirectory(prefix="s22-safety-")
        cls.addClassCleanup(cls.work.cleanup)
        cls.binary = Path(cls.work.name) / "s22-doubles"
        cc = shlex.split(os.environ.get("CC", "clang"))
        if platform.system() == "Darwin" and platform.machine() == "arm64":
            cc += ["-arch", "x86_64"]
        subprocess.run([*cc, "-std=c11", "-Wall", "-Wextra", "-Werror", "-pthread",
                        "-I" + str(RUNTIME), str(HERE / "s22_doubles.c"), "-o", str(cls.binary)], check=True)

    def run_case(self, name, code=0):
        result = subprocess.run([str(self.binary), name], capture_output=True, text=True, timeout=5)
        self.assertEqual(result.returncode, code, result.stdout + result.stderr)
        self.assertEqual(result.stderr, "")
        tags = re.findall(r"^<118>run.call (\S+)", result.stdout, re.M)
        self.assertEqual(len(tags), len(set(tags)), "duplicate capture tags")
        return result.stdout

    def test_complete_composites_and_cleanup(self):
        for name, count, destroyed in (("sync_all", 8, 8), ("ipmi_all", 7, 23)):
            with self.subTest(name=name):
                out = self.run_case(name)
                self.assertEqual(out.count("worker joined"), count)
                self.assertIn(f"incomplete 0 destroyed {destroyed}", out)
                self.assertIn("run.end", out)
                self.assertNotIn("INCOMPLETE", out)

    def test_isolated_raw_selectors(self):
        for name in ("abi", "lnc", "bad_name", "bad_size", "stale"):
            with self.subTest(name=name):
                out = self.run_case(name)
                self.assertIn("incomplete 0", out)
                self.assertIn("run.end", out)

    def test_watchdog_kills_blocked_320_and_201_without_cleanup(self):
        for name, op in (("watch_320", "320"), ("watch_201", "201")):
            with self.subTest(name=name):
                out = self.run_case(name, 42)
                self.assertIn("watchdog:", out)
                self.assertIn(op, out.split("watchdog:", 1)[1])
                self.assertIn("TEST process_exit 1 destroyed 0 flushed 0", out)
                self.assertNotIn("<118>run.end", out)
                self.assertNotIn("subcase.end", out)

    def test_watchdog_exits_even_when_fatal_logger_is_blocked(self):
        started = time.monotonic()
        out = self.run_case("blocked_logger", 42)
        self.assertLess(time.monotonic() - started, 3)
        self.assertIn("TEST blocked logger entered; hard exit without flush or cleanup", out)
        self.assertNotIn("<118>run.end", out)
        self.assertNotIn("subcase.end", out)

    def test_watchdog_covers_blocked_checkpoint_and_join_logging(self):
        # Outside the inner subcase check, the never-disarmed run enforcer must
        # still end the process: a stuck fsync checkpoint, or a stuck write
        # during post-worker join logging.
        for name in ("blocked_flush", "blocked_join_log"):
            with self.subTest(name=name):
                started = time.monotonic()
                out = self.run_case(name, 42)
                self.assertLess(time.monotonic() - started, 4)
                self.assertIn("TEST run enforcer exit", out)
                self.assertNotIn("<118>run.end", out)

    def test_failed_recreate_checkpoint_skips_cycle_two(self):
        out = self.run_case("recreate_flush_fail")
        self.assertIn("evidence checkpoint failed", out)
        self.assertNotIn("recreate cycle 2", out)
        self.assertIn("incomplete 1", out)
        self.assertNotIn("<118>run.end", out)

    def test_failed_join_exits_process(self):
        out = self.run_case("join_fail", 42)
        self.assertIn("worker not joined", out)
        self.assertNotIn("<118>run.end", out)

    def test_canary_failure_aborts_and_suppresses_end(self):
        for name in ("raw_guard", "evf_guard"):
            with self.subTest(name=name):
                out = self.run_case(name, 42)
                self.assertIn("output canary changed", out)
                self.assertIn("TEST process_exit 1", out)
                self.assertEqual(out.count("watchdog 15000000us"), 1)
                self.assertNotIn("<118>run.end", out)

    def test_registration_failure_cleans_only_owned_objects(self):
        for name, destroyed in (("server_fail", 0), ("client_fail", 1)):
            with self.subTest(name=name):
                out = self.run_case(name)
                self.assertIn(f"incomplete 1 destroyed {destroyed}", out)
                self.assertNotIn("<118>run.end", out)

    def test_201_eintr_is_preserved_and_not_treated_as_empty(self):
        out = self.run_case("error_201", 42)
        self.assertEqual(out.count("carry 1 errno 35"), 2)
        self.assertEqual(out.count("carry 1 errno 4"), 1)
        self.assertIn("unexpected raw622 failure", out)
        self.assertNotIn("<118>run.end", out)


if __name__ == "__main__":
    unittest.main()
