"""Firmware-independent census/budget checks, with an optional local firmware re-run."""
import importlib.util
import os
from pathlib import Path
import re
import struct
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('dynlib_census', ROOT / 'tools/dynlib_census.py')
census = importlib.util.module_from_spec(spec)
spec.loader.exec_module(census)
NOTE = ROOT / 'docs/research/t2-dynlib-limits.md'


def limits():
    header = (ROOT / 'kernel/sys/compat/sce/sce_dynlib.h').read_text()
    return {name: eval(value, {'__builtins__': {}}, {})
            for name, value in re.findall(r'^#define\s+SCE_DYNLIB_(MAX_\w+|NAME_MAX)\s+([()\d *]+)$', header, re.M)}


def summary():
    return {key: (int(value), name) for key, value, name in
            re.findall(r'^\| (\w+) \| (\d+) \| `([^`]+)` \|', NOTE.read_text(), re.M)}


def own_elf(path, deps=(), exports=0, rela_slots=0):
    """Sectionless, independently packed ELF with duplicate tags and RELA slots."""
    strings = bytearray(b'own\0')
    tags = [(0x6100000d, 0)]
    for dep in deps:
        tags.append((1, len(strings)))
        strings.extend(dep.encode() + b'\0')
    tags += [(0x61000013, 0)] * exports
    tags += [(0x61000035, 0), (0x61000037, len(strings)),
             (0x6100002f, len(strings)), (0x61000031, rela_slots * 24), (0, 0)]
    dynamic = b''.join(struct.pack('<qQ', *tag) for tag in tags)
    data = strings + b''.join(struct.pack('<QQq', i*8, 7, 0) for i in range(rela_slots))
    phoff, dynoff, dloff = 64, 256, 8192
    blob = bytearray(dloff + len(data))
    blob[:6] = b'\x7fELF\x02\x01'
    struct.pack_into('<H', blob, 16, 0xfe18 if path.suffix == '.sprx' else 0xfe10)
    struct.pack_into('<Q', blob, 32, phoff)
    struct.pack_into('<HH', blob, 54, 56, 3)
    ph = [(2, 4, dynoff, 0, 0, len(dynamic), len(dynamic), 8),
          (0x61000000, 4, dloff, 0, 0, len(data), len(data), 1),
          (7, 4, 0, 0, 0, 0, 123, 16)]
    for i, p in enumerate(ph):
        struct.pack_into('<IIQQQQQQ', blob, phoff + 56*i, *p)
    blob[dynoff:dynoff+len(dynamic)] = dynamic
    blob[dloff:] = data
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(blob)


class Limits(unittest.TestCase):
    def test_every_limit_has_rounded_double_census_headroom(self):
        measured, configured = summary(), limits()
        self.assertEqual(set(measured), set(census.LIMITS))
        maxima = {}
        for key, limit in census.LIMITS.items():
            maxima[limit] = max(maxima.get(limit, 0), measured[key][0])
        self.assertEqual(set(configured), set(maxima))
        for name, value in maxima.items():
            with self.subTest(name=name):
                self.assertEqual(configured[name], 1 << (2*value-1).bit_length())

    def test_sectionless_elf_duplicate_tags_rela_slots_and_closure(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            own_elf(root/'system_ex/app/OWN/eboot.bin', ['provider.prx']*89, exports=3, rela_slots=5)
            own_elf(root/'lib/provider.sprx', ['provider.prx'])
            result = census.census(root)
            self.assertEqual(result['images'], 2)
            self.assertEqual(result['executables'], 1)
            for key, value in [('needed_files', 89), ('exports', 3), ('plt_slots', 5),
                               ('rela', 5), ('tls', 123), ('tls_align', 16), ('objects_estimate', 2)]:
                self.assertEqual(result['maxima'][key]['max'], value, key)
            (root/'broken.prx').write_bytes(b'own non-ELF')
            with self.assertRaisesRegex(ValueError, 'not ELF'):
                census.census(root)

    def test_truncated_dynamic_is_an_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)/'eboot.bin'
            own_elf(path)
            path.write_bytes(path.read_bytes()[:300])
            with self.assertRaisesRegex(ValueError, 'truncated'):
                census.read_image(path)

    def test_fresh_local_census_matches_recorded_numbers(self):
        root = Path(os.environ.get('OP_PS4_FW', Path.home()/'src/orbkit-dev/obj/ps4fw-11.00/11.00'))
        if not root.is_dir():
            self.skipTest('local firmware absent; numeric summary remains tested')
        result = census.census(root)
        self.assertEqual((result['images'], result['executables']), (544, 70))
        self.assertEqual({k: (v['max'], v['file']) for k, v in result['maxima'].items()}, summary())


if __name__ == '__main__':
    unittest.main()
