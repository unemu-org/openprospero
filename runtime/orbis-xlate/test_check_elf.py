#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Synthetic ELF64 fixtures for both translator address-space contracts."""
import contextlib
import io
from pathlib import Path
import struct
import tempfile
import unittest

from check_elf import ARM64_IMAGE_BASE, ARM64_IMAGE_HI, check


def elf(machine=183, base=ARM64_IMAGE_BASE):
    data = bytearray(0x2000)
    data[:7] = b"\x7fELF\x02\x01\x01"
    struct.pack_into("<HHIQQQ", data, 16, 2, machine, 1, base + 0x1000, 64, 0)
    struct.pack_into("<HHH", data, 52, 64, 56, 2)
    struct.pack_into("<IIQQQQQQ", data, 64, 1, 4, 0, base, base, 0x1000, 0x1000, 0x1000)
    struct.pack_into("<IIQQQQQQ", data, 120, 1, 5, 0x1000, base + 0x1000,
                     base + 0x1000, 0x1000, 0x1000, 0x1000)
    return data


class ElfTests(unittest.TestCase):
    def verify(self, data, error=None):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "fixture"
            path.write_bytes(data)
            with contextlib.redirect_stdout(io.StringIO()):
                if error:
                    with self.assertRaisesRegex(AssertionError, error):
                        check(path)
                else:
                    check(path)

    def test_both_valid_architectures(self):
        for machine, base in [(62, 0x70000000), (183, ARM64_IMAGE_BASE),
                              (183, ARM64_IMAGE_HI - 0x2000)]:
            with self.subTest(machine=machine, base=base):
                self.verify(elf(machine, base))

    def test_wrong_architecture_or_type(self):
        for typ, machine in [(3, 183), (2, 40), (2, 0)]:
            data = elf()
            struct.pack_into("<HH", data, 16, typ, machine)
            with self.subTest(typ=typ, machine=machine):
                self.verify(data, "ET_EXEC")

    def test_architecture_placement_limits(self):
        for machine, base in [(183, 0x70000000), (183, ARM64_IMAGE_BASE - 0x1000),
                              (183, ARM64_IMAGE_HI - 0x1000), (183, ARM64_IMAGE_HI),
                              (62, ARM64_IMAGE_BASE), (62, 0x6ffff000), (62, 0x7dfff000)]:
            with self.subTest(machine=machine, base=base):
                self.verify(elf(machine, base), "outside translator image range")

    def test_dynamic_headers_rejected(self):
        for kind in [2, 3]:
            data = elf()
            struct.pack_into("<I", data, 120, kind)
            with self.subTest(kind=kind):
                self.verify(data, "PT_DYNAMIC or PT_INTERP")

    def test_page_overlap(self):
        data = elf()
        struct.pack_into("<Q", data, 120 + 16, ARM64_IMAGE_BASE)
        self.verify(data, "overlapping PT_LOAD pages")

    def test_entry_must_be_executable(self):
        data = elf()
        struct.pack_into("<Q", data, 24, ARM64_IMAGE_BASE)
        self.verify(data, "entry outside executable")

    def test_header_bounds(self):
        for offset, fmt, value, error in [(32, "Q", 0x2000, "program header bounds"),
                                          (54, "H", 55, "program header layout"),
                                          (56, "H", 17, "program header layout"),
                                          (56, "H", 0, "program header layout")]:
            data = elf()
            struct.pack_into("<" + fmt, data, offset, value)
            with self.subTest(offset=offset, value=value):
                self.verify(data, error)

    def test_load_bounds(self):
        for offset, value, error in [(120 + 32, 0x1001, "PT_LOAD file bounds"),
                                      (120 + 8, 0x1001, "PT_LOAD file bounds"),
                                      (120 + 16, ARM64_IMAGE_BASE + 0x1001, "page congruence")]:
            data = elf()
            struct.pack_into("<Q", data, offset, value)
            with self.subTest(offset=offset):
                self.verify(data, error)

    def test_program_headers_must_be_mapped(self):
        data = elf()
        struct.pack_into("<Q", data, 64 + 32, 64)
        self.verify(data, "program headers not mapped")

    def test_first_load_maps_headers(self):
        data = elf()
        struct.pack_into("<I", data, 64, 0)
        self.verify(data, "first PT_LOAD")

    def test_short_or_wrong_class(self):
        self.verify(b"\x7fELF", "ELF file size")
        data = elf()
        data[4] = 1
        self.verify(data, "ELF64 little endian")


if __name__ == "__main__":
    unittest.main()
