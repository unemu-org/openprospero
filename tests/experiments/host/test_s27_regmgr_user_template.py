#!/usr/bin/env python3
# Copyright (c) 2026 Mikołaj Mikołajczyk
# SPDX-License-Identifier: BSD-2-Clause
"""Local probe output/guard checks. Never execute a PS4 syscall or firmware.

Only the raw syscall helper is replaced in a temporary source copy. The real
experiment logic and ps4abi formatter run against bounded local doubles.
The unchanged syscall helper is checked separately by cross-compilation.
"""
import os
from pathlib import Path
import re
import shlex
import subprocess
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
SOURCE = HERE.parent / 's27_regmgr_user_template.c'
RUNTIME = Path(os.environ.get(
    'PS4ABI_CONSOLE_RUN', Path.home() / 'src/orbis-ports/ps4-abi-console-run'
)) / 'abi-core/runtime'

DOUBLES = r'''
#include "ps4abi.h"
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
static int err, calls;
static int mode(const char *s) { const char *v = getenv("CASE"); return v && !strcmp(v,s); }
static int *error(void) { return &err; }
static void output(unsigned id, void *p, unsigned n, unsigned type) {
    unsigned char *b = p;
    calls++;
    if (type > 2 || n > 841 || !n ||
        (id != 0x02040000u && (id & 0xfff00000u) != 0x07800000u)) abort();
    if (!type) {
        if (n != 4) abort();
        *(unsigned *)p = id == 0x02040000u ? 0 :
            (id & 0xffffu) == 0x100 ? 0xffffffffu : 0x12345678u;
    } else if (type == 1 && mode("padding")) {
        b[0] = 'X'; b[1] = 0; /* Leave the rest at the starting sentinel. */
    } else if (type == 1 && mode("unterminated")) {
        memset(b, 0x42, n);
    } else {
        memset(b, 0, n);
        if (mode("marker")) {
            if (type == 1) b[0] = 1;
            else *(unsigned *)p = 0x01100001u;
        } else if (!mode("zero") && n > 8) {
            memcpy(b,"PRIVATE",7); /* Must never appear in any output form. */
        }
    }
}
static int library(unsigned id, void *p, unsigned n, unsigned type) {
    if (err && !mode("no_errno")) abort(); /* Clear errno when accessor exists. */
    output(id,p,n,type);
    err = 37;
    if (mode("guards")) ((unsigned char *)p)[-1] = 0;
    return mode("library_error") ? (int)0x800d0203u : 0;
}
static int integer(unsigned id, int *p) { return library(id,p,4,0); }
static int string(unsigned id, void *p, ps4abi_size n) { return library(id,p,(unsigned)n,1); }
static int binary(unsigned id, void *p, ps4abi_size n) { return library(id,p,(unsigned)n,2); }
static int load(const char *path, ps4abi_size n, const void *args, unsigned flags,
                const void *opt, int *start) {
    if (strcmp(path,"/system/common/lib/libSceRegMgr.sprx") || n || args || flags || opt)
        abort();
    *start = -1; return -1;
}
ps4abi_fn ps4abi_resolve(const char *name) {
    if (!strcmp(name,"__error")) return mode("no_errno") ? 0 : (ps4abi_fn)error;
    if (!strcmp(name,"sceKernelLoadStartModule")) return (ps4abi_fn)load;
    if (!strcmp(name,"sceRegMgrGetIntInitVal")) return mode("missing") ? 0 : (ps4abi_fn)integer;
    if (!strcmp(name,"sceRegMgrGetStrInitVal")) return mode("missing") ? 0 : (ps4abi_fn)string;
    if (!strcmp(name,"sceRegMgrGetBinInitVal")) return mode("missing") ? 0 : (ps4abi_fn)binary;
    abort(); /* No current-value getter, setter or registry lifecycle resolution. */
}
long mock_raw(unsigned type, unsigned id, int *result, void *p, unsigned n, int *cf) {
    if (mode("raw_errno")) { calls++; *cf = 1; return 13; }
    output(id,p,n,type);
    *result = 0; *cf = 0;
    if (mode("guards")) {
        ((unsigned char *)p)[n] = 0;
        ((unsigned char *)result)[-1] = 0;
    }
    return 0;
}
void ps4abi_note(const char *fmt, ...) { (void)fmt; }
void ps4abi_record(const char *tag, const char *fmt, ...) {
    char prefix[64], line[1024];
    va_list ap;
    ps4abi_join(prefix,sizeof prefix,"sce.",tag," ");
    va_start(ap,fmt);
    ps4abi_vline(line,sizeof line,prefix,fmt,ap);
    va_end(ap);
    fputs(line,stdout);
}
int main(void) {
    ps4abi_main();
    if (calls != (mode("missing") ? 444 : 888)) abort();
    return 0;
}
'''

ROW = re.compile(
    r'^<118>sce.ut seq (\d+) id ([0-9a-f]{8}) t ([012]) n (\d+) '
    r'l1 (\S+) r1 (\S+) l2 (\S+) r2 (\S+) eq (\S+) full (\S+)$')


class UserTemplateProbeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory()
        out = Path(cls.temp.name)
        source = SOURCE.read_text()
        start = source.index('static long raw_initial(')
        end = source.index('static void library_read(', start)
        mock = '''long mock_raw(unsigned, unsigned, int *, void *, unsigned, int *);
static long raw_initial(unsigned type, unsigned id, int *r, void *p,
                        unsigned n, int *cf) {
    return mock_raw(type,id,r,p,n,cf);
}
'''
        (out / 'probe.c').write_text(source[:start] + mock + source[end:])
        (out / 'doubles.c').write_text(DOUBLES)
        cls.binary = out / 'probe'
        subprocess.run(shlex.split(os.environ.get('CC', 'clang')) + [
            '-std=c11', '-Os', '-Wall', '-Wextra', '-Werror', '-I', str(RUNTIME),
            str(out / 'probe.c'), str(out / 'doubles.c'),
            str(RUNTIME / 'ps4abi_text.c'), '-o', str(cls.binary)
        ], check=True)

    @classmethod
    def tearDownClass(cls):
        cls.temp.cleanup()

    def probe(self, case='success'):
        text = subprocess.check_output([str(self.binary)], text=True,
                                       env={**os.environ, 'CASE': case})
        lines = text.splitlines()
        self.assertEqual(len(lines), 225)
        self.assertEqual([int(re.search(r' seq (\d+)', x)[1]) for x in lines],
                         list(range(1, 226)))
        self.assertLess(max(map(len, lines)), 1023)
        self.assertLess(len(text), 100000)
        self.assertNotIn('PRIVATE', text)
        self.assertNotIn('50524956415445', text.lower())
        rows = [ROW.fullmatch(x) for x in lines[2:-1]]
        self.assertTrue(all(rows))
        self.assertEqual(len({r[2] for r in rows}), 222)
        for r in rows:
            if r[3] != '0':
                for column in (5, 6, 7, 8):
                    self.assertEqual(r[column].split('/')[-2], '00000000')
        return rows, lines[-1]

    def test_complete_compact_redacted_records(self):
        rows, end = self.probe()
        self.assertIn('calls 888 skipped 0 expected 888', end)
        for r in rows:
            self.assertEqual(r[9], '1/1/1/1')
            self.assertEqual(r[10], '1/1/1/1')
            self.assertEqual(r[5].split('/')[2:4], ['37', '7'])
            self.assertEqual(r[6].split('/')[0:5], ['0', '0', '0', '00000000', '1f'])

    def test_each_guard_channel_invalidates_equality(self):
        rows, _ = self.probe('guards')
        for r in rows:
            self.assertEqual(r[5].split('/')[3], '6')
            self.assertEqual(r[6].split('/')[4], '15')
            self.assertEqual(r[9], '-1/-1/-1/-1')

    def test_string_padding_is_separate_from_logical_equality(self):
        rows, _ = self.probe('padding')
        for r in rows:
            if r[3] == '1':
                self.assertEqual(r[9], '1/1/1/1')
                self.assertEqual(r[10], '1/1/0/0')

    def test_unterminated_strings_have_no_logical_equality(self):
        rows, _ = self.probe('unterminated')
        for r in rows:
            if r[3] == '1':
                self.assertEqual(r[5].split('/')[-1], r[4])
                self.assertEqual(r[9], '-1/-1/-1/-1')

    def test_missing_library_keeps_raw_calls_and_skip_count(self):
        rows, end = self.probe('missing')
        self.assertIn('calls 444 skipped 444 expected 888', end)
        for r in rows:
            self.assertEqual(r[5].split('/')[0], '0')
            self.assertEqual(r[9], '-1/-1/-1/1')

    def test_library_error_keeps_raw_results_independent(self):
        rows, _ = self.probe('library_error')
        for r in rows:
            self.assertEqual(r[5].split('/')[1], '800d0203')
            self.assertEqual(r[9], '-1/-1/-1/1')

    def test_raw_errno_preserves_distinct_result_sentinels(self):
        rows, _ = self.probe('raw_errno')
        for r in rows:
            self.assertEqual(r[6].split('/')[:4], ['13', '1', '13', '13579bdf'])
            self.assertEqual(r[8].split('/')[:4], ['13', '1', '13', '2468ace0'])
            self.assertEqual(r[9], '-1/-1/1/-1')

    def test_absent_errno_accessor(self):
        # This double cannot check the real TLS slot when resolution is absent.
        rows, _ = self.probe('no_errno')
        self.assertTrue(all(r[5].split('/')[2] == '-1' for r in rows))

    def test_exact_zero_and_marker_shapes(self):
        for case, string_shape, binary_shape in [('zero', '5', '1'), ('marker', 'a', '2')]:
            rows, _ = self.probe(case)
            for r in rows:
                if r[3] in ('1', '2'):
                    self.assertEqual(r[5].split('/')[5],
                                     string_shape if r[3] == '1' else binary_shape)


if __name__ == '__main__':
    unittest.main()
