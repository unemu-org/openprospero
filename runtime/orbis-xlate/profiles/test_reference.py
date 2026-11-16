# SPDX-License-Identifier: BSD-2-Clause
"""Light checks; no Rust/C builds or VM required."""
import unittest

from derive_overlay import ROOT, check, overlay


class ReferenceTest(unittest.TestCase):
    def setUp(self):
        self.capture = (ROOT / "o6.cpuid").read_text()
        self.profile = (ROOT / "reference.cpuid").read_text()

    def test_exact_two_eax_changes_and_explicit_qemu_range_correction(self):
        check(self.capture, self.profile)
        rule = "out_of_range=highest-basic\n"
        self.assertEqual(self.profile.count(rule), 1)
        changed = [(a, b) for a, b in zip(self.capture.splitlines(), self.profile.replace(rule, "").splitlines()) if a != b]
        self.assertEqual(len(changed), 2)
        for a, b in changed:
            self.assertEqual(a.split(",")[1], "0x830f10")
            self.assertEqual(b.split(",")[1], "0x710f31")
            self.assertEqual(a.split(",")[2:], b.split(",")[2:])

    def test_refuses_non_overlay_changes_additions_and_omissions(self):
        for mutated in (
            self.profile.replace("xcr0=0x7", "xcr0=0x3"),
            self.profile.replace("0x219c01a9", "0x219c01a8"),
            self.profile.replace("fallback=0x7", "fallback=0x6"),
            self.profile.replace("out_of_range=highest-basic\n", ""),
            self.profile.replace("out_of_range=highest-basic", "out_of_range=fixed"),
            self.profile.replace("topology=0xb,0x2,0x0,0x0,0x2,0x0", "topology=0xb,0x2,0x0,0x0,0x2,0x1"),
            self.profile + "constant=0x1f,0,0,0,0\n",
            self.profile.replace("constant=0x3,0x0,0x0,0x0,0x0\n", ""),
            self.capture,  # The unattested overlay cannot be silently omitted.
        ):
            self.assertNotEqual(mutated, self.profile)
            with self.assertRaises(ValueError):
                check(self.capture, mutated)

    def test_overlay_preserves_processor_type_and_reserved_bits(self):
        modified = self.capture.replace("0x830f10", "0xf083ff10")
        result = overlay(modified)
        self.assertIn("constant=0x1,0xf071ff31,", result)
        self.assertIn("constant=0x80000001,0xf071ff31,", result)

    def test_missing_and_duplicate_signature_refused(self):
        row = next(r for r in self.capture.splitlines(True) if r.startswith("constant=0x1,"))
        for modified in (self.capture.replace(row, ""), self.capture + row):
            with self.assertRaises(ValueError):
                overlay(modified)


if __name__ == "__main__":
    unittest.main()
