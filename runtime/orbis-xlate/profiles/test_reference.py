# SPDX-License-Identifier: BSD-2-Clause
"""Light checks; no Rust/C builds or VM required."""
import hashlib
import json
import unittest

from derive_overlay import ROOT, check, overlay, runtime_metadata


class ReferenceTest(unittest.TestCase):
    def setUp(self):
        self.capture = (ROOT / "o6.cpuid").read_text()
        self.profile = (ROOT / "reference.cpuid").read_text()

    def test_exact_signatures_alignment_and_explicit_qemu_range_correction(self):
        check(self.capture, self.profile)
        self.assertEqual(hashlib.sha256(self.profile.encode()).hexdigest(),
                         "4fd5c0a41b2b9abb63bba1a2184ceb634664b57da6f6badeef0d4ef4fb8547ab")
        rule = "out_of_range=highest-basic\n"
        self.assertEqual(self.profile.count(rule), 1)
        changed = [(a, b) for a, b in zip(self.capture.splitlines(), self.profile.replace(rule, "").replace("constant=0xe,0x0,0x0,0x0,0x0\n", "").splitlines()) if a != b]
        self.assertEqual(len(changed), 7)
        signatures = [(a, b) for a, b in changed
                      if a.startswith(("constant=0x1,", "constant=0x80000001,"))]
        self.assertEqual(len(signatures), 2)
        for a, b in signatures:
            self.assertEqual(a.split(",")[1], "0x830f10")
            self.assertEqual(b.split(",")[1], "0x710f31")
            self.assertEqual(a.split(",")[2], b.split(",")[2])  # EBX unchanged.
        self.assertIn("constant=0x1,0x710f31,0x80800,0xfed83203,0x178bfbfd\n", self.profile)
        self.assertIn("constant=0x80000001,0x710f31,0x0,0x173,0x2dd3fbfd\n", self.profile)
        self.assertIn("constant=0x8000000a,0x0,0x0,0x0,0x0\n", self.profile)
        a, b = next((a, b) for a, b in changed if a.startswith("indexed=0x7,0x0,"))
        before, after = ([int(v, 0) for v in row.split("=", 1)[1].split(",")]
                         for row in (a, b))
        self.assertEqual(before[:3] + before[4:], after[:3] + after[4:])
        self.assertEqual(before[3] ^ after[3], 1 << 18)
        self.assertEqual(after[3] & (1 << 18), 0)

    def test_refuses_non_overlay_changes_additions_and_omissions(self):
        for mutated in (
            self.profile.replace("xcr0=0x7", "xcr0=0x3"),
            self.profile.replace("0x219801a9", "0x219c01a9"),  # Restore RDSEED.
            self.profile.replace("0x219801a9", "0x219801a8"),  # Another EBX bit.
            self.profile.replace("0xfed83203", "0xfed8320b"),  # Restore MONITOR.
            self.profile.replace("0xfed83203", "0xfef83203"),  # Enable X2APIC.
            self.profile.replace("0x178bfbfd", "0x178bfbff"),  # Enable VME.
            self.profile.replace("0x173,0x2dd3fbfd", "0x177,0x2dd3fbfd"),  # Restore SVM.
            self.profile.replace("0x173,0x2dd3fbfd", "0x173,0x2dd3fbff"),  # Enable VME alias.
            self.profile.replace("0xfed83203", "0xfed83202"),  # Preserved ECX bit.
            self.profile.replace("0x173,0x2dd3fbfd", "0x172,0x2dd3fbfd"),
            *(self.profile.replace("constant=0x8000000a,0x0,0x0,0x0,0x0",
                                   "constant=0x8000000a," + ",".join(hex(int(i == reg)) for i in range(4)))
              for reg in range(4)),
            self.profile.replace("fallback=0x0,0x0,0x0,0x0", "fallback=0x1,0x0,0x0,0x0"),
            self.profile.replace("out_of_range=highest-basic\n", ""),
            self.profile.replace("out_of_range=highest-basic", "out_of_range=fixed"),
            self.profile.replace("topology=0xb,0x2,0x0,0x0,0x2,0x0", "topology=0xb,0x2,0x0,0x0,0x2,0x1"),
            self.profile + "constant=0x1f,0,0,0,0\n",
            self.profile.replace("constant=0x3,0x0,0x0,0x0,0x0\n", ""),
            self.profile.replace("constant=0x40000000,0x0,0x0,0x0,0x0", "constant=0x40000000,0x40000001,0x54474354,0x43544743,0x47435447"),
            self.profile.replace("constant=0x40000001,0x0,0x0,0x0,0x0", "constant=0x40000001,0x1,0x0,0x0,0x0"),
            self.profile.replace("constant=0x80000008,0x3028,", "constant=0x80000008,0x283028,"),
            self.profile.replace("indexed=0xd,0x3,0x40,0x3c0,0x0,0x0", "indexed=0xd,0x3,0x0,0x0,0x0,0x0"),
            self.profile.replace("constant=0x0,0xe,", "constant=0x0,0xd,"),
            self.profile.replace("constant=0xe,0x0,0x0,0x0,0x0\n", ""),
            self.profile.replace("constant=0xe,0x0,0x0,0x0,0x0", "constant=0xe,0x1,0x0,0x0,0x0"),
            self.capture,  # The unattested overlay cannot be silently omitted.
        ):
            self.assertNotEqual(mutated, self.profile)
            with self.assertRaises(ValueError):
                check(self.capture, mutated)

    def test_inactive_xsave_provenance_keeps_measured_board_rows_separate_from_reference(self):
        metadata = json.loads((ROOT / "reference.json").read_text())
        policy = metadata["inactive_xsave"]
        self.assertEqual(policy["policy"], "reference-or-zero; host-passthrough")
        self.assertEqual(policy["source"], "kvm-supported.json (collect-kvm.py)")
        self.assertEqual(policy["board_rows"],
                         "MEASURED D/3,D/4,D/5,D/6,D/7,D/9=(0,0,0,0); KVM_X86_XCOMP_GUEST_SUPP=0x7")
        self.assertEqual((ROOT / "reference.meta").read_text(), runtime_metadata(metadata))
        # Admission adapts the runtime table; the attested TCG rows stay intact.
        self.assertIn("indexed=0xd,0x3,0x40,0x3c0,0x0,0x0\n", self.profile)
        self.assertIn("indexed=0xd,0x9,0x8,0xa80,0x0,0x0\n", self.profile)

    def test_overlay_preserves_processor_type_and_reserved_bits(self):
        modified = self.capture.replace("0x830f10", "0xf083ff10")
        result = overlay(modified)
        self.assertIn("constant=0x1,0xf071ff31,", result)
        self.assertIn("constant=0x80000001,0xf071ff31,", result)

    def test_missing_and_duplicate_overlay_leaf_refused(self):
        for leaf in ("0x0", "0x1", "0x80000001", "0x8000000a", "0x80000008", "0x40000000", "0x40000001"):
            row = next(r for r in self.capture.splitlines(True) if r.startswith(f"constant={leaf},"))
            for modified in (self.capture.replace(row, ""), self.capture + row):
                with self.assertRaises(ValueError):
                    overlay(modified)

    def test_alignment_clears_only_the_requested_bits_even_if_previously_present(self):
        # TCG already lacked X2APIC and both VME aliases. Exercise those masks
        # with authored inputs so their no-op on O6 cannot hide a missing mask.
        modified = self.capture.replace("0xfed8320b,0x178bfbfd", "0xfef8320b,0x178bfbff")
        modified = modified.replace("0x177,0x2dd3fbfd", "0x177,0x2dd3fbff")
        modified = modified.replace("constant=0x80000008,0x3028,", "constant=0x80000008,0x283028,")
        modified = modified.replace("constant=0x40000001,0x0,0x0,0x0,0x0", "constant=0x40000001,0x1,0x2,0x3,0x4")
        self.assertEqual(overlay(modified), self.profile)

    def test_missing_and_duplicate_rdseed_subleaf_refused(self):
        row = next(r for r in self.capture.splitlines(True) if r.startswith("indexed=0x7,0x0,"))
        for modified in (self.capture.replace(row, ""), self.capture + row):
            with self.assertRaises(ValueError):
                overlay(modified)


if __name__ == "__main__":
    unittest.main()
