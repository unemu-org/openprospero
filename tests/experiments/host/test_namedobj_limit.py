"""Offline syscall doubles for name calibration, capacity naming and cleanup."""
import os
from pathlib import Path
import shlex
import subprocess
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
HARNESS = Path(os.environ.get("PS4ABI_CONSOLE_RUN", Path.home() / "src/orbis-ports/ps4-abi-console-run"))


class NamedobjLimitProbe(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory(prefix="namedobj-limit-probe-")
        cls.addClassCleanup(cls.temp.cleanup)
        cls.binary = Path(cls.temp.name) / "probe"
        subprocess.run([*shlex.split(os.environ.get("CC", "clang")), "-std=c11",
                        "-Wall", "-Wextra", "-Werror", "-fsanitize=address,undefined",
                        "-I" + str(HARNESS / "abi-core/runtime"),
                        str(HERE / "namedobj_limit_doubles.c"), "-o", str(cls.binary)], check=True)

    def run_case(self, length, capacity=4096, fail_cleanup=0):
        result = subprocess.run([str(self.binary), str(length), str(capacity), str(fail_cleanup)],
                                capture_output=True, text=True, timeout=10)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(result.stderr, "")
        self.assertNotIn("nm0000", result.stdout)
        return result.stdout

    def test_retail_style_name_bound_then_capacity_and_cleanup(self):
        out = self.run_case(31, 4031)
        self.assertIn("longest_accepted 31 first_rejected_length 32 first_rejected_errno 63", out)
        self.assertIn("created 31 deleted 31", out)
        self.assertIn("name_length 6 phase_cap 70000", out)
        self.assertEqual(out.count("count 4031 safety_cap 70000 phase_cap 70000 cap_reached 0 errno 35"), 3)
        self.assertEqual(out.count("cleanup_created 4031 deleted 4031"), 3)

    def test_no_rejection_is_only_a_lower_bound_and_safety_cap_is_unique(self):
        out = self.run_case(64, 70000)
        self.assertIn("longest_accepted 64 first_rejected_length 0 first_rejected_errno 0", out)
        self.assertEqual(out.count("count 70000 safety_cap 70000 phase_cap 70000 cap_reached 1 errno 0"), 3)

    def test_tiny_name_namespace_is_bounded_before_counter_wrap(self):
        out = self.run_case(2)
        self.assertIn("name_length 2 phase_cap 1296 safety_cap 70000 namespace_limited 1", out)
        self.assertEqual(out.count("count 1296 safety_cap 70000 phase_cap 1296 cap_reached 1 errno 0"), 3)

    def test_no_accepted_name_skips_capacity_and_unmaps(self):
        out = self.run_case(0)
        self.assertIn("longest_accepted 0 first_rejected_length 1 first_rejected_errno 63", out)
        self.assertIn("skipped 1", out)
        self.assertNotIn("cleanup_created", out)
        self.assertIn("complete 1 munmap_errno 0", out)

    def test_failed_calibration_cleanup_stops_and_keeps_backing(self):
        out = self.run_case(31, fail_cleanup=1)
        self.assertIn("created 1 deleted 0 delete_errors 1 first_delete_errno 22 remaining 1", out)
        self.assertIn("incomplete 1 backing_retained 1", out)
        self.assertNotIn("stage capacity_setup", out)


if __name__ == "__main__":
    unittest.main()
