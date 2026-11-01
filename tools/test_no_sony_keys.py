#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Tests for tools/no_sony_keys.py."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import no_sony_keys  # noqa: E402


class NoSonyKeys(unittest.TestCase):
    def scan(self, files):
        return no_sony_keys.scan(list(files), lambda p: files[p])

    def test_every_name_is_refused_in_code(self):
        for name in no_sony_keys.FORBIDDEN:
            hits = self.scan({"kernel/x.c": f"int a;\nuse({name});\n"})
            self.assertEqual([(p, n) for p, n, _ in hits], [("kernel/x.c", 2)], name)

    def test_build_files_are_code(self):
        for path in ("tests/titles/t/CMakeLists.txt", "tools/build/a.sh", "x.cmake", "y.py"):
            self.assertTrue(self.scan({path: "pkg_build pkg.gp4 ."}), path)

    def test_documentation_may_name_them(self):
        self.assertFalse(self.scan({"docs/adr/ADR-016.md": "no PkgSignKey or FakeKeyset"}))

    def test_guard_files_are_exempt(self):
        self.assertFalse(self.scan({path: "PkgSignKey" for path in no_sony_keys.EXEMPT}))

    def test_clean_code_passes(self):
        self.assertFalse(self.scan({"a.c": "int ekpfs_from_passcode(void);\n"}))

    def test_repository_is_clean(self):
        self.assertEqual(no_sony_keys.main(), 0)


if __name__ == "__main__":
    unittest.main()
