"""Synthetic S12 images through the production C image/dynamic parser."""
import ctypes
import errno
import os
from pathlib import Path
import shutil
import struct
import tempfile
import unittest

import test_sce_image as reader


def fixture():
    """Five LOADs; metadata starts 13 bytes after BSS, on its last page."""
    meta_va, meta_off = 0x10130, 0x14130
    strings = b"fixture\0libkernel.prx\0libkernel\0fixturelib\0"
    blob = bytearray(strings)
    blob.extend(bytes((-len(blob)) % 8))
    sym = len(blob)
    blob.extend(bytes(24))
    rela = len(blob)
    blob.extend(struct.pack('<QQq', 0x8000, 8, 0x70))
    plt = len(blob)
    blob.extend(struct.pack('<QQq', 0x8008, 7, 0))
    hash_at = len(blob)
    blob.extend(struct.pack('<IIII', 1, 1, 0, 0))
    tags = [(5, meta_va), (10, len(strings)), (6, meta_va + sym),
            (11, 24), (0x6100003F, 24), (7, meta_va + rela), (8, 24),
            (9, 24), (23, meta_va + plt), (2, 24), (20, 7), (3, 0x8000),
            (4, meta_va + hash_at), (0x6100003D, 16),
            (0x61000041, 0), (0x61000043, 0x101 << 32),
            (0x61000045, (1 << 48) | (0x101 << 32) | 22),
            (0x61000047, (2 << 48) | (1 << 32) | 32),
            (0x61000049, (3 << 48) | (1 << 32) | 22), (1, 8), (0, 0)]
    dynamic = len(blob)
    blob.extend(b''.join(struct.pack('<QQ', *tag) for tag in tags))
    ph = [(1, 1, 0x4000, 0, 0, 0x100, 0x100, 0x4000),
          (1, 4, 0x8000, 0x4000, 0x4000, 0x60, 0x60, 0x4000),
          (1, 6, 0xC000, 0x8000, 0x8000, 0x80, 0x80, 0x4000),
          (0x6474E552, 4, 0xC000, 0x8000, 0x8000, 0x80, 0x4000, 1),
          (7, 4, 0, 0, 0, 0, 0, 0),
          (0x61000001, 4, 0x8000, 0x4000, 0x4000, 0x60, 0x60, 8),
          (1, 6, 0x10000, 0xC000, 0xC000, 0x20, 0x4123, 0x4000),
          (1, 0, meta_off, meta_va, meta_va, len(blob), len(blob), 0x4000),
          (2, 6, meta_off + dynamic, meta_va + dynamic, meta_va + dynamic,
           len(tags) * 16, len(tags) * 16, 8)]
    data = bytearray(meta_off + len(blob))
    ident = b'\x7fELF\x02\x01\x01\x09\x03' + bytes(7)
    struct.pack_into('<16sHHIQQQIHHHHHH', data, 0, ident, 0xFE10, 62, 1,
                     0x70, 64, 0, 0, 64, 56, len(ph), 0, 0, 0)
    for i, header in enumerate(ph):
        struct.pack_into('<IIQQQQQQ', data, 64 + 56 * i, *header)
    struct.pack_into('<QIIQQ', data, 0x8000, 0x60, 0x4942524F, 5,
                     (0x07000044 << 32) | 0x10590001, 0)
    data[meta_off:] = blob
    return data


class ProsperoFormat(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix='prospero-format-')
        cls.out = Path(cls.tmp.name)
        cls.lib = reader.compile_reader(cls.out, os.environ.get('CC') or shutil.which('clang'))

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def save(self, data):
        path = self.out / 'fixture.elf'
        path.write_bytes(data)
        return bytes(path)

    def test_tables_and_per_image_choice(self):
        path = self.save(fixture())
        self.assertEqual(self.lib.classify(path), 0, self.lib.reason())
        self.assertEqual(self.lib.image_format(path), 1)
        self.assertEqual(self.lib.is_static(), 0)
        self.assertEqual(self.lib.listed_exec(), 1)
        # The old-format decision remains independent on the next image.
        ps4 = reader.dynamic_fixture(reader.ImageReader.static)
        path = self.save(ps4)
        self.assertEqual(self.lib.classify(path), 0, self.lib.reason())
        self.assertEqual(self.lib.image_format(path), 0)

    def test_only_four_loads_are_mapped(self):
        path = self.save(fixture())
        segments = (ctypes.c_uint64 * (64 * 7))()
        count = ctypes.c_int()
        self.assertEqual(self.lib.mapped_layout(path, segments, ctypes.byref(count)), 0)
        self.assertEqual(count.value, 4)
        # Reinterpret each 56-byte ELF PHDR; no metadata or RELRO mapping.
        raw = bytes(segments)
        headers = [struct.unpack_from('<IIQQQQQQ', raw, 56*i) for i in range(count.value)]
        self.assertTrue(all(h[0] == 1 and h[1] for h in headers))
        self.assertEqual(headers[-1][6], 0x4123)  # BSS stays intact.

    def test_sdk_upper_word_and_abi_versions(self):
        for abi in range(4):
            data = fixture()
            data[8] = abi
            path = self.save(data)
            sdk = ctypes.c_uint32()
            self.assertEqual(self.lib.compiled_sdk(path, ctypes.byref(sdk)), 0)
            self.assertEqual(sdk.value, 0x07000044)

    def test_reject_bad_table_virtual_addresses_and_sizes(self):
        for tag_index, value in [(0, 0x1012F), (0, 2**64-1), (2, 0x10131),
                                 (4, 25), (6, 25), (9, 25), (1, 0)]:
            with self.subTest(tag_index=tag_index, value=value):
                data = fixture()
                dynamic = struct.unpack_from('<Q', data, 64 + 8*56 + 8)[0]
                struct.pack_into('<Q', data, dynamic + tag_index*16 + 8, value)
                self.assertEqual(self.lib.classify(self.save(data)), errno.ENOEXEC)

    def test_reject_unterminated_dynamic(self):
        data = fixture()
        dynamic, size = (struct.unpack_from('<Q', data, 64+8*56+i)[0] for i in (8, 32))
        struct.pack_into('<Q', data, dynamic+size-16, 0x6FFFFFF9)
        self.assertEqual(self.lib.classify(self.save(data)), errno.ENOEXEC)

    def test_metadata_and_relro_must_be_contained(self):
        # Move DYNAMIC out of metadata; move RELRO beyond its containing LOAD.
        for index, field, value in [(8, 16, 0x18000), (3, 16, 0xC000),
                                    (3, 40, 0x8000), (7, 40, 0), (5, 32, 0x50)]:
            with self.subTest(index=index, field=field):
                data = fixture()
                struct.pack_into('<Q', data, 64 + index*56 + field, value)
                self.assertEqual(self.lib.classify(self.save(data)), errno.ENOEXEC)


# Reuse the pre-existing compiler-built PS4 fixture only in the mixed-format case.
# Its lifecycle is managed by the same unittest module, without firmware input.
def setUpModule():
    reader.ImageReader.setUpClass()


def tearDownModule():
    reader.ImageReader.tearDownClass()


if __name__ == '__main__':
    unittest.main()
