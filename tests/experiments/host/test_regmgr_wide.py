#!/usr/bin/env python3
# Copyright (c) 2026 Mikołaj Mikołajczyk
# SPDX-License-Identifier: BSD-2-Clause
"""Synthetic metadata and getter doubles only; no firmware or console required."""
import contextlib
import io
import os
from pathlib import Path
import shlex
import struct
import subprocess
import tempfile
import unittest

import regmgr_keys as keys

HERE = Path(__file__).resolve().parent


def fixture(fields, methods=()):
    """Minimal ECMA-335 streams, with integer constants belonging to Field rows."""
    strings, blobs, fieldrows, constrows = bytearray(b'\0'), bytearray(b'\0'), b'', b''
    for row, (name, value) in enumerate(fields, 1):
        fieldrows += struct.pack('<HHH', 0x8056, len(strings), 0)
        strings += name.encode() + b'\0'
        constrows += struct.pack('<HHH', 0x09, row << 2, len(blobs))
        blobs += b'\x04' + struct.pack('<I', value)
    methodrows = b''
    for name, signature in methods:
        methodrows += struct.pack('<IHHHHH', 0x2050, 0, 0x86, len(strings), len(blobs), 1)
        strings += name.encode() + b'\0'
        blobs += bytes([len(signature)]) + signature
    counts = [(4, len(fields)), (6, len(methods)), (11, len(fields))]
    counts = [(t, n) for t, n in counts if n]
    table = struct.pack('<IBBBBQQ', 0, 2, 0, 0, 1, sum(1 << t for t, _ in counts), 0)
    table += b''.join(struct.pack('<I', n) for _, n in counts)
    table += fieldrows + methodrows + constrows
    streams = [('#~', table), ('#Strings', strings), ('#Blob', blobs)]
    root = b'BSJB' + struct.pack('<HHII', 1, 1, 0, 4) + b'v1\0\0' + struct.pack('<HH', 0, 3)
    offset = len(root) + sum(8 + ((len(name) + 4) & ~3) for name, _ in streams)
    headers, data = b'', b''
    for name, stream in streams:
        headers += struct.pack('<II', offset, len(stream)) + name.encode() + b'\0'
        headers += b'\0' * (-len(headers) % 4)
        data += stream
        offset += len(stream)
    return root + headers + data


def triple(name, key, typ, size):
    return [(f'SCE_REGMGR_ENT_{kind}_{name}', value)
            for kind, value in [('KEY', key), ('TYP', typ), ('SIZ', size)]]


class MetadataTests(unittest.TestCase):
    def test_sorted_aliases_and_ranges(self):
        fields = triple('synthetic_b', 0xf0000000, 2, 65) + triple('synthetic_a', 7, 0, 4)
        fields += triple('synthetic_alias', 7, 0, 4)
        image = fixture(fields)
        self.assertEqual(keys.triples(keys.constants(image)), [(7, 0, 4), (0xf0000000, 2, 65)])
        with tempfile.TemporaryDirectory() as temp:
            module = Path(temp) / keys.MODULE
            module.write_bytes(image)
            output = Path(temp) / 'generated.h'
            with contextlib.redirect_stdout(io.StringIO()):
                keys.generate(module, output, 1, 1)
            header = output.read_text()
            self.assertIn('#define REGWIDE_START 1u', header)
            self.assertIn('{ 0xf0000000u, 2u, 65u }', header)
            self.assertNotIn('{ 0x00000007u', header)
            for start, count in [(-1, 1), (2, 1), (0, 0), (0, 129)]:
                with self.assertRaises(ValueError):
                    keys.generate(module, output, start, count)

    def test_bad_triples_fail_closed(self):
        cases = [triple('x', 1, 0, 8), triple('x', 1, 3, 4), triple('x', 1, 1, 0),
                 triple('x', 1, 2, 65537), triple('x', 1, 0, 4)[:-1],
                 triple('x', 1, 0, 4) + triple('y', 1, 2, 4)]
        for fields in cases:
            with self.subTest(fields=fields), self.assertRaises(ValueError):
                keys.triples(keys.constants(fixture(fields)))

    def test_bad_metadata_and_repository_output(self):
        for image in [b'', fixture(triple('x', 1, 0, 4))[:-1], b'BSJBBSJB']:
            with self.subTest(length=len(image)), self.assertRaises((ValueError, IndexError)):
                keys.constants(image)
        with self.assertRaises(ValueError):
            keys.generate(Path('/nonexistent'), keys.REPO / 'generated.h')
        with self.assertRaises(ValueError):
            keys.firmware_module('/tmp/kernel.elf')

    def test_compressed_lengths(self):
        for data, expected in [(b'\x7f', (127, 1)), (b'\x81\x80', (384, 2)),
                               (b'\xc1\x02\x03\x04', (0x01020304, 4))]:
            self.assertEqual(keys.compressed(data, 0), expected)
        with self.assertRaises(ValueError):
            keys.compressed(b'\xe0', 0)


STUB = r'''
#pragma once
#define S04_DYNLIB_COMMON_H
#include <stddef.h>
#include <stdint.h>
typedef size_t ps4abi_size;
typedef uint64_t ps4abi_u64;
struct s04_info_ex { size_t size; char name[256]; };
long s04_sys4(long, long, long, long, long, int *);
void s04_zero(void *, size_t);
void *ps4abi_resolve(const char *);
void ps4abi_record(const char *, const char *, ...);
'''
DOUBLES = r'''
#include "stub.h"
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
static int calls, err;
static int *error(void) { return &err; }
static int integer(unsigned id, int *out) {
    if (id != 7) abort();
    *out = (calls++ % 2) ? 0x01100001 : 0x12345678;
    if (getenv("GUARD")) ((unsigned char *)out)[4] = 0;
    return 0;
}
static int bytes(unsigned id, void *out, size_t n) {
    if (!((id == 9 && n == 65) || (id == 8 && n == 17))) abort();
    calls++;
    memset(out, 0x42, n);
    if (getenv("FAIL")) { err = 13; return (int)0x800d0102u; }
    return 0;
}
static int string(unsigned id, void *out, size_t n) {
    if (id != 8) abort();
    return bytes(id, out, n);
}
static int binary(unsigned id, void *out, size_t n) {
    if (id != 9) abort();
    return bytes(id, out, n);
}
static int sym(int handle, const char *name, void **out) {
    if (handle != 77) abort();
    *out = strstr(name, "GetInt") ? (void *)integer :
        strstr(name, "GetStr") ? (void *)string : (void *)binary;
    return 0;
}
void *ps4abi_resolve(const char *name) {
    if (!strcmp(name, "sceKernelDlsym")) return (void *)sym;
    if (!strcmp(name, "__error")) return (void *)error;
    abort();
}
long s04_sys4(long nr, long a, long b, long c, long d, int *cf) {
    (void)a; (void)d; *cf = 0;
    switch (nr) {
    case 20: return 123;
    case 587: memset((void *)b, 0, 136); return 0;
    case 610: return 2;
    case 592: ((int *)a)[0] = 77; *(uint64_t *)c = 1; return 0;
    case 608: strcpy(((struct s04_info_ex *)c)->name, "libSceRegMgr.sprx"); return 0;
    default: abort();
    }
}
void s04_zero(void *p, size_t n) { memset(p, 0, n); }
void ps4abi_record(const char *tag, const char *fmt, ...) {
    va_list ap; va_start(ap, fmt); printf("%s ", tag); vprintf(fmt, ap); puts(""); va_end(ap);
}
void ps4abi_main(void);
int main(void) { ps4abi_main(); return 0; }
'''


class GetterTests(unittest.TestCase):
    def test_dispatch_privacy_errors_and_guard_stop(self):
        with tempfile.TemporaryDirectory() as temp:
            directory = Path(temp)
            (directory / 'stub.h').write_text(STUB)
            (directory / 'doubles.c').write_text(DOUBLES)
            (directory / 't2_regmgr_keys.generated.h').write_text('''
#define REGWIDE_TOTAL 3u
#define REGWIDE_START 0u
#define REGWIDE_MAX_SIZE 65u
#define REGWIDE_SOURCE_SHA256 "synthetic"
static const struct regwide_key regwide_keys[] = {{7,0,4},{8,1,17},{9,2,65}};
''')
            executable = directory / 'test'
            subprocess.run(shlex.split(os.environ.get('CC', 'clang')) + [
                '-std=c11', '-Wall', '-Wextra', '-Werror', '-I', str(directory),
                '-include', str(directory / 'stub.h'), str(HERE.parent / 't2_regmgr_wide.c'),
                str(directory / 'doubles.c'), '-o', str(executable)], check=True)
            def run(**extra):
                return subprocess.check_output([str(executable)], env={**os.environ, **extra}, text=True)
            log = run()
            summaries = [line for line in log.splitlines() if line.startswith('regwide_summary ')]
            self.assertEqual(len(summaries), 3)
            self.assertIn('initial_eq_current 0 initial_eq_01100001 1', summaries[0])
            self.assertIn('initial_eq_current 1 initial_eq_01100001 -1', summaries[1])
            self.assertFalse(any('hex ' in line or '12345678' in line for line in summaries))
            self.assertEqual(log.count('regwide_private '), 8)
            self.assertIn('offset 64 hex 42', log)
            self.assertIn('current_ok 0 initial_ok 0 current_rc 800d0102', run(FAIL='1'))
            guarded = run(GUARD='1')
            self.assertEqual(guarded.count('regwide_summary '), 1)
            self.assertIn('initial_attempted 0', guarded)
            self.assertIn('completed 1 guard_error 1', guarded)


if __name__ == '__main__':
    unittest.main()
