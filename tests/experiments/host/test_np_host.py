#!/usr/bin/env python3
# Copyright (c) 2026 Mikołaj Mikołajczyk
# SPDX-License-Identifier: BSD-2-Clause
"""Offline syscall doubles: snapshot bounds, privacy and no IPMI side effects."""
import os
from pathlib import Path
import shlex
import subprocess
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
HARNESS = Path(os.environ.get("PS4ABI_CONSOLE_RUN", Path.home() / "src/orbis-ports/ps4-abi-console-run"))


class NpHostTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory(prefix="np-host-test-")
        cls.addClassCleanup(cls.temp.cleanup)
        cls.binary = Path(cls.temp.name) / "np-host"
        subprocess.run([*shlex.split(os.environ.get("CC", "clang")), "-std=c11",
                        "-Wall", "-Wextra", "-Werror", "-fsanitize=address,undefined",
                        "-I" + str(HARNESS / "abi-core/runtime"),
                        str(HERE / "np_host_doubles.c"), "-o", str(cls.binary)], check=True)

    def run_case(self, name):
        result = subprocess.run([str(self.binary), name], text=True, capture_output=True, timeout=5)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(result.stderr, "")
        self.assertNotIn("SECRET_ACCOUNT", result.stdout)
        self.assertIn("decision stop_no_passive_owner_query", result.stdout)
        for line in result.stdout.splitlines():
            if line.startswith("sce.np_host_summary "):
                self.assertNotRegex(line, r"\b(?:pid|start_sec|start_usec|address|rc|cf|bytes)\b|\d")
        for name in ("SceNpMgrIpc", "SceNpService", "SceNpIdMapper"):
            self.assertIn(f"endpoint {name} presence unknown owner unknown creation_order unknown", result.stdout)
        return result.stdout

    def test_order_is_time_based_and_process_presence_does_not_claim_endpoint(self):
        out = self.run_case("normal")
        for name, order in (("SceSysCore.elf", "before"), ("SceShellCore.elf", "self"),
                            ("GoldHENLoader", "after"), ("SceNpService", "before"),
                            ("SceOther.elf", "same_start")):
            self.assertIn(f"process {name} presence found relative_to_shellcore {order}", out)
        self.assertIn("census complete", out)
        self.assertIn("process SceSysCore.elf pid 42 start_sec 100 start_usec 999999", out)

    def test_failures_never_become_not_found_or_partial_census(self):
        for case in ("getpid_fail", "mmap_fail", "self_denied", "self_short", "self_stride",
                     "self_pid", "denied", "partial", "oversized", "truncated", "empty",
                     "guard", "stride", "pid_reuse", "self_name", "self_absent", "duplicate_pid"):
            with self.subTest(case=case):
                out = self.run_case(case)
                self.assertNotIn("census complete", out)
                self.assertNotIn("presence found", out)
                self.assertNotIn("not_found", out)

    def test_shell_absence_is_scoped_to_complete_visible_snapshot(self):
        out = self.run_case("shell_absent")
        self.assertIn("process SceShellCore.elf presence not_found identity unknown", out)
        self.assertIn("census complete", out)
        self.assertNotRegex(out, r"relative_to_shellcore (before|after|self|same_start)")

    def test_ambiguous_shell_and_missing_times_do_not_invent_order(self):
        for case in ("shell_duplicate", "redacted_time", "invalid_usec"):
            with self.subTest(case=case):
                out = self.run_case(case)
                self.assertIn("census complete", out)
                self.assertNotRegex(out, r"relative_to_shellcore (before|after|self|same_start)")

    def test_names_cannot_inject_lines_or_read_beyond_comm(self):
        for case in ("bad_name", "unterminated"):
            with self.subTest(case=case):
                out = self.run_case(case)
                self.assertIn("process redacted presence found", out)
                self.assertNotIn("bad", out)
                self.assertNotIn("XXXXXXXXXXXXXXXXXXXX", out)


if __name__ == "__main__":
    unittest.main()
