#!/usr/bin/env python3
# Copyright (c) 2026 Mikołaj Mikołajczyk
# SPDX-License-Identifier: BSD-2-Clause
"""Synthetic AOT/metadata and original-getter doubles; never accesses a console."""
import contextlib
import io
import os
from pathlib import Path
import re
import shlex
import struct
import subprocess
import tempfile
import unittest

import regmgr_keys as keys
from test_regmgr_wide import fixture, triple, STUB

HERE = Path(__file__).resolve().parent
FAMILY = 'SYNTHETIC_01_03'


def indexed_fixture(shift=8, count=3, signature=b'\x20\x01\x09\x09', family=FAMILY):
    fields = triple('ordinary', 7, 0, 4)
    fields += [(f'SCE_REGMGR_ENT_{kind}_{family}', value)
               for kind, value in [('MIN', 1), ('MAX', count)]]
    names = [f'SCE_REGMGR_ENT_CAT_{family}']
    for field, typ, size in [('text', 1, 17), ('bytes', 2, 6)]:
        names.append(f'SCE_REGMGR_ENT_KEY_{family}_{field}')
        fields += [(f'SCE_REGMGR_ENT_{kind}_{family}_{field}', value)
                   for kind, value in [('TYP', typ), ('SIZ', size)]]
    # Reversed native body order proves the method-address table drives pairing.
    image = bytearray(0x300)
    image[:6] = b'\x7fELF\x02\x01'
    struct.pack_into('<H', image, 18, 62)
    struct.pack_into('<Q', image, 32, 64)
    struct.pack_into('<HH', image, 54, 56, 1)
    struct.pack_into('<IIQQQQQQ', image, 64, 1, 5, 0x100, 0x1000, 0, 0x200, 0x200, 16)
    for i, target in enumerate((0x280, 0x240, 0x200)):
        p = 0x100 + 5 * i
        image[p] = 0xe8
        struct.pack_into('<i', image, p + 1, target - p - 5)
        body = bytes.fromhex('55 48 89 e5 8d 46 ff c1 e6') + bytes([shift])
        body += b'\x81\xc6' + struct.pack('<I', 0x12340000 - (1 << shift) + i)
        body += b'\x83\xf8' + bytes([count]) + b'\xb8' + struct.pack('<I', 0x12340000)
        body += bytes.fromhex('0f 42 c6 5d c3')
        image[target:target + len(body)] = body
    image += fixture(fields, [(name, signature) for name in names])
    return bytes(image)


class IndexedTests(unittest.TestCase):
    def test_expansion_ranges_types_and_legacy_order(self):
        for shift in (8, 16):
            with self.subTest(shift=shift):
                image = indexed_fixture(shift)
                values = keys.constants(image)
                self.assertEqual(keys.triples(values), [(7, 0, 4)])
                expected = [(0x12340000 + slot * (1 << shift) + field, typ, size)
                            for slot in range(3) for field, typ, size in [(1, 1, 17), (2, 2, 6)]]
                self.assertEqual(keys.expanded_triples(image, values, FAMILY), expected)
                self.assertEqual(keys.expanded_triples(image, values), [(7, 0, 4)] + expected)
                with self.assertRaisesRegex(ValueError, 'unknown indexed family'):
                    keys.expanded_triples(image, values, 'UNKNOWN')
        nested = indexed_fixture(family=FAMILY + '_NESTED')
        with self.assertRaisesRegex(ValueError, 'unknown indexed family'):
            keys.expanded_triples(nested, keys.constants(nested), FAMILY)

    def test_bad_metadata_and_native_bodies_fail_closed(self):
        image = indexed_fixture()
        cases = [image[:6], image[:-1], indexed_fixture(signature=b'\x00\x01\x09\x09'),
                 indexed_fixture(count=4)]
        corrupt = bytearray(image)
        corrupt[0x240 + 24] = 0x90  # remove conditional selection
        cases.append(bytes(corrupt))
        corrupt = bytearray(image)
        corrupt[0x100] = 0x90  # truncate method table
        cases.append(bytes(corrupt))
        corrupt = bytearray(image)
        corrupt[0x120:0x12f] = image[0x100:0x10f]  # ambiguous table
        # Relocations for the copied table must still address the original bodies.
        for i in range(3):
            struct.pack_into('<i', corrupt, 0x121 + 5 * i, (0x280 - 0x40 * i) - (0x120 + 5 * i) - 5)
        cases.append(bytes(corrupt))
        for bad in cases:
            with self.subTest(length=len(bad)), self.assertRaises((ValueError, IndexError, KeyError)):
                keys.expanded_triples(bad, keys.constants(bad))
        for name, value in [('MAX_' + FAMILY, 4), ('MIN_' + FAMILY, 0),
                            ('SIZ_' + FAMILY + '_text', 0), ('TYP_' + FAMILY + '_text', 3),
                            ('TYP_unmatched', 0)]:
            values = keys.constants(image)
            values['SCE_REGMGR_ENT_' + name] = value
            with self.subTest(name=name), self.assertRaises(ValueError):
                keys.expanded_triples(image, values)
        values = keys.constants(image)
        values.update(dict(triple('conflict', 0x12340001, 0, 4)))
        with self.assertRaisesRegex(ValueError, 'conflicting ID alias'):
            keys.expanded_triples(image, values)
        orphan = fixture([(f'SCE_REGMGR_ENT_TYP_{FAMILY}_text', 1)])
        with self.assertRaisesRegex(ValueError, 'orphaned type metadata'):
            keys.indexed_families(orphan, keys.constants(orphan))

    def test_generated_header_and_inventory(self):
        with tempfile.TemporaryDirectory() as temp:
            directory = Path(temp)
            module, output = directory / keys.MODULE, directory / 'keys.h'
            module.write_bytes(indexed_fixture())
            with contextlib.redirect_stdout(io.StringIO()):
                keys.generate(module, output, 2, 2, family=FAMILY)
            header = output.read_text()
            self.assertIn('#define REGWIDE_TOTAL 6u', header)
            self.assertIn('{ 0x12340101u, 1u, 17u }', header)
            self.assertNotIn('0x00000007u', header)
            inventory = directory / 'inventory.tsv'
            keys.inventory(module, inventory)
            report = inventory.read_text()
            self.assertIn('SYNTHETIC_01_03_text\t0x12340001\t0x12340201\t0x100\t3\tstring\t17', report)
            with self.assertRaises(ValueError):
                keys.inventory(module, keys.REPO / 'inventory.tsv')


DOUBLES = r'''
#include "stub.h"
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
static int calls, err;
static int *error(void) { return getenv("NO_ERRNO") ? NULL : &err; }
static int read_value(unsigned id, void *out, size_t n, int type, int initial) {
    unsigned slot = (id - 0x64800000u) >> 16;
    unsigned field = id & 0xffff;
    if (slot >= 16 || field != (unsigned)(calls % 6 / 2 + 1) * 0x100 ||
        slot != (unsigned)calls / 6 || initial != calls % 2 || err != 0 ||
        (field == 0x100 ? type != 1 || n != 17 : type != 2 || n != (field == 0x200 ? 6u : 8u)))
        abort();
    calls++;
    memset(out, 0x42, n);
    if (type == 1) {
        switch (slot % 5) {
        case 0: memcpy(out, "\1\0private-device", 17); break;
        case 1: memcpy(out, "\0private-device", 16); break;
        case 2: memcpy(out, "private-device\0", 15); break;
        case 3: memcpy(out, "\1private-device\0", 16); break;
        default: break; /* no NUL */
        }
    }
    err = 37 + initial;
    if (getenv("GUARD")) ((unsigned char *)out)[n] = 0;
    if (getenv("UNDERFLOW")) ((unsigned char *)out)[-1] = 0;
    return getenv("FAIL") ? (int)0x800d0102u : 0;
}
static int str(unsigned id, void *p, size_t n) { return read_value(id,p,n,1,0); }
static int str_init(unsigned id, void *p, size_t n) { return read_value(id,p,n,1,1); }
static int bin(unsigned id, void *p, size_t n) { return read_value(id,p,n,2,0); }
static int bin_init(unsigned id, void *p, size_t n) { return read_value(id,p,n,2,1); }
static int sym(int handle, const char *name, void **out) {
    if (handle != 77) abort();
    if (!strcmp(name,"sceRegMgrGetStr")) *out = (void *)str;
    else if (!strcmp(name,"sceRegMgrGetStrInitVal")) *out = (void *)str_init;
    else if (!strcmp(name,"sceRegMgrGetBin")) *out = (void *)bin;
    else if (!strcmp(name,"sceRegMgrGetBinInitVal")) *out = (void *)bin_init;
    else abort();
    if (getenv("MISSING_GETTER")) *out = NULL;
    return 0;
}
void *ps4abi_resolve(const char *name) {
    if (!strcmp(name,"sceKernelDlsym")) return (void *)sym;
    if (!strcmp(name,"__error")) return (void *)error;
    abort();
}
long s04_sys4(long nr, long a, long b, long c, long d, int *cf) {
    (void)a; (void)b; (void)d; *cf = 0;
    switch(nr) {
    case 592: ((int *)a)[0]=77; *(uint64_t *)c=getenv("BAD_COUNT") ? 129 : 1; return 0;
    case 608: strcpy(((struct s04_info_ex *)c)->name,
                    getenv("MISSING_MODULE") ? "other.sprx" : "libSceRegMgr.sprx"); return 0;
    default: abort(); /* no registry syscall, identity or lifecycle */
    }
}
void s04_zero(void *p, size_t n) { memset(p,0,n); }
void ps4abi_record(const char *tag, const char *fmt, ...) {
    va_list ap; va_start(ap,fmt); printf("%s ",tag); vprintf(fmt,ap); puts(""); va_end(ap);
}
void ps4abi_main(void);
int main(void) { ps4abi_main(); return 0; }
'''


class CompanionGetterTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory()
        directory = Path(cls.temp.name)
        (directory / 'stub.h').write_text(STUB)
        (directory / 'doubles.c').write_text(DOUBLES)
        cls.executable = directory / 'test'
        subprocess.run(shlex.split(os.environ.get('CC', 'clang')) + [
            '-std=c11', '-Wall', '-Wextra', '-Werror', '-I', str(directory),
            '-include', str(directory / 'stub.h'), str(HERE.parent / 't2_regmgr_companion.c'),
            str(directory / 'doubles.c'), '-o', str(cls.executable)], check=True)

    @classmethod
    def tearDownClass(cls):
        cls.temp.cleanup()

    def run_probe(self, **extra):
        log = subprocess.check_output([str(self.executable)], env={**os.environ, **extra}, text=True)
        self.assertNotIn('private-device', log)
        self.assertNotIn('424242', log)
        self.assertLessEqual(len(log.splitlines()), 100)
        self.assertLess(len(log), 14000)
        return log

    def test_exact_reads_and_redaction(self):
        log = self.run_probe()
        rows = [line for line in log.splitlines() if line.startswith('companion ')]
        self.assertEqual(len(rows), 96)
        expected_ids = [0x64800100 + slot * 0x10000 + field * 0x100
                        for slot in range(16) for field in range(3) for _ in range(2)]
        self.assertEqual([int(line.split()[2], 16) for line in rows], expected_ids)
        for i, line in enumerate(rows):
            suffix = r' length \d+ marker [01] empty [01]' if i % 6 < 2 else ''
            self.assertRegex(line, rf'^companion id [0-9a-f]{{8}} initial {i % 2} rc 0 errno {37 + i % 2}{suffix}$')
        for slot, expected in enumerate(['1 marker 1 empty 0', '0 marker 0 empty 1',
                                         '14 marker 0 empty 0', '15 marker 0 empty 0',
                                         '17 marker 0 empty 0']):
            self.assertIn('length ' + expected, rows[slot * 6])
        self.assertIn('calls 96 guard_error 0', log)

    def test_failed_reads_never_classify_or_dump_output(self):
        log = self.run_probe(FAIL='1')
        rows = [line for line in log.splitlines() if line.startswith('companion ')]
        self.assertEqual(len(rows), 96)
        for i, line in enumerate(rows):
            suffix = ' length -1 marker -1 empty -1' if i % 6 < 2 else ''
            self.assertTrue(line.endswith(f'rc 800d0102 errno {37 + i % 2}' + suffix))

    def test_guard_failure_stops_before_next_getter(self):
        for flag in ['GUARD', 'UNDERFLOW']:
            log = self.run_probe(**{flag: '1'})
            self.assertEqual(log.count('companion id '), 1)
            self.assertIn('length -1 marker -1 empty -1', log)
            self.assertIn('calls 1 guard_error 1', log)

    def test_missing_setup_never_reads(self):
        for flag in ['NO_ERRNO', 'MISSING_MODULE', 'MISSING_GETTER', 'BAD_COUNT']:
            log = self.run_probe(**{flag: '1'})
            self.assertNotIn('companion id ', log)
            self.assertIn('calls 0 setup_error', log)


if __name__ == '__main__':
    unittest.main()
