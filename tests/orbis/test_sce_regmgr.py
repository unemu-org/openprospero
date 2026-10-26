"""Execute production registry handlers with bounded user-memory doubles, no VM needed."""
import ctypes as C
import errno
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "tools/contracts"))
sys.dont_write_bytecode = True
import regmgr as R

SHIM = r'''
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <errno.h>
#include <string.h>
typedef unsigned int u_int;
#ifndef __offsetof
#define __offsetof offsetof
#endif
struct thread { long td_retval[2]; };
struct orbis_regmgr_call_args { int op, id; int *result; void *value; size_t len; };
#include <compat/sce/sce_regmgr.h>
#include <compat/sce/sce_regmgr_policy.h>
static struct { uintptr_t p; size_t n; int write; } regions[8];
static int count, logs;
static struct thread td;
void reset(void) { count = 0; logs = 0; td.td_retval[0] = 123; }
void allow(void *p, size_t n, int write) {
 regions[count].p = (uintptr_t)p; regions[count].n = n; regions[count++].write = write;
}
static int accessible(const void *ptr, size_t n, int write) {
 uintptr_t p = (uintptr_t)ptr;
 for (int i = 0; i < count; i++)
  if (p >= regions[i].p && p - regions[i].p <= regions[i].n &&
      n <= regions[i].n - (p - regions[i].p) && (!write || regions[i].write)) return 1;
 return 0;
}
static int copyin(const void *s, void *d, size_t n) {
 if (!accessible(s, n, 0)) return EFAULT;
 memcpy(d, s, n); return 0;
}
static int copyout(const void *s, void *d, size_t n) {
 if (!accessible(d, n, 1)) return EFAULT;
 memcpy(d, s, n); return 0;
}
static int atomic_testandset_int(volatile unsigned int *p, unsigned int b) {
 unsigned int mask = 1U << b, old = *p; *p |= mask; return (old & mask) != 0;
}
static void test_log(int priority, const char *fmt, ...) {
 (void)priority; (void)fmt; logs++;
}
#define log test_log
#define LOG_WARNING 4
'''
API = r'''
int call(int op, uint32_t id, void *result, void *value, size_t len) {
 struct orbis_regmgr_call_args a = {op, (int)id, result, value, len};
 return sys_orbis_regmgr_call(&td, &a);
}
long retval(void) { return td.td_retval[0]; }
int log_count(void) { return logs; }
void clear_logs(void) { memset((void *)regmgr_logged, 0, sizeof(regmgr_logged)); }
'''


class Handler(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.tmp.cleanup)
        root = Path(cls.tmp.name)
        src, lib = root / "test.c", root / "test.so"
        text = (REPO / "kernel/sys/compat/sce/sce_regmgr.c").read_text()
        src.write_text(SHIM + text[text.index("/* Start of handlers"):] + API)
        cc = os.environ.get("CC") or shutil.which("clang")
        result = subprocess.run([cc, "-shared", "-fPIC", "-Wall", "-Wextra", "-Werror",
                        "-I", str(REPO / "kernel/sys"), str(src), "-o", str(lib)],
                       capture_output=True, text=True)
        if result.returncode:
            raise RuntimeError(result.stderr)
        cls.k = C.CDLL(str(lib))
        cls.k.allow.argtypes = [C.c_void_p, C.c_size_t, C.c_int]
        cls.k.call.argtypes = [C.c_int, C.c_uint32, C.c_void_p, C.c_void_p, C.c_size_t]
        cls.k.retval.restype = C.c_long

    def setUp(self):
        self.k.reset()
        self.result = (C.c_uint32 * 3)(0xa5a5a5a5, 0x5a5a5a5a, 0xa5a5a5a5)
        self.statusp = C.byref(self.result, 4)
        self.k.allow(self.statusp, 4, 1)

    def call(self, op, ident, value, size, status=0):
        self.assertEqual(self.k.call(op, ident, self.statusp, value, size), 0)
        self.assertEqual(self.k.retval(), 0)
        self.assertEqual(list(self.result), [0xa5a5a5a5, status, 0xa5a5a5a5])

    def buffer(self, size, write=1):
        buf = (C.c_ubyte * size)(*([0xa5] * size))
        self.k.allow(buf, size, write)
        return buf

    def test_every_policy_current_and_initial(self):
        for key in R.from_repo(REPO)["keys"]:
            for initial in (False, True):
                with self.subTest(id=hex(key["id"]), initial=initial):
                    self.setUp()
                    buf = self.buffer(key["size"] + 16)
                    op = (7 + key["type"]) if initial else (2 + 2 * key["type"])
                    self.call(op, key["id"], buf, key["size"])
                    self.assertEqual(bytes(buf), key["initial" if initial else "current"] + b"\xa5" * 16)

    def test_readiness_uses_result_word_and_requires_no_value_buffer(self):
        for _ in range(2):
            self.call(0x11, 0, None, 0)
        self.assertEqual(self.k.log_count(), 0)
        for ident, value, size in ((1, None, 0), (0, C.c_void_p(1), 0),
                                   (0, None, 4)):
            self.call(0x11, ident, value, size, 0x800d0202)
        for ptr in (None, C.c_void_p(1)):
            self.assertEqual(self.k.call(0x11, 0, ptr, None, 0), errno.EFAULT)
        self.k.reset()
        self.k.allow(self.statusp, 4, 0)
        self.assertEqual(self.k.call(0x11, 0, self.statusp, None, 0), errno.EFAULT)
        self.assertEqual(self.result[1], 0x800d0202)

    def test_measured_int_lengths_and_null(self):
        for length in (0, 3, 4, 8, 2**64 - 1):
            self.setUp()
            buf = self.buffer(16)
            self.call(2, 0x7802c801, buf, length)
            self.assertEqual(bytes(buf), bytes(4) + b"\xa5" * 12)
        self.call(2, 0x7802c801, None, 4, 0x800d0202)

    def test_size_failures_preserve_output_and_oversize_preserves_tail(self):
        for op in (4, 8):
            for capacity in (0, 1, 16):
                self.setUp()
                buf = self.buffer(32)
                self.call(op, 0x19800000, buf, capacity, 0x800d0208)
                self.assertEqual(bytes(buf), b"\xa5" * 32)
        self.setUp()
        buf = self.buffer(32)
        self.call(4, 0x19800000, buf, 32)
        self.assertEqual(bytes(buf)[17:], b"\xa5" * 15)

    def test_unknown_id_type_and_measured_all_ones(self):
        buf = self.buffer(16)
        self.call(2, 0xdeadbeef, buf, 4, 0x800d0203)
        self.call(2, 0x19800000, buf, 4, 0x800d0207)
        self.assertEqual(bytes(buf), b"\xa5" * 16)
        self.call(2, 0xffffffff, buf, 4)
        self.assertEqual(bytes(buf)[:4], bytes(4))
        self.call(7, 0xffffffff, buf, 4)
        self.assertEqual(bytes(buf)[:4], b"\x01\0\x10\x01")

    def test_copy_faults_and_result_channel(self):
        self.call(2, 0x02020000, C.c_void_p(1), 4, 0x800d0210)
        buf = self.buffer(4, write=0)
        self.call(2, 0x02020000, buf, 4, 0x800d0210)
        self.assertEqual(bytes(buf), b"\xa5" * 4)
        for ptr in (None, C.c_void_p(1), C.c_void_p(-1)):
            self.assertEqual(self.k.call(2, 0x02020000, ptr, buf, 4), errno.EFAULT)
        self.call(0x1b, 0, C.c_void_p(-1), 41, 0x800d020f)
        # Readable result, unwritable output channel: report native EFAULT.
        self.k.reset()
        self.k.allow(self.statusp, 4, 0)
        self.assertEqual(self.k.call(4, 0x19800000, self.statusp, None, 17), errno.EFAULT)

    def packet(self, token=0x6b976df7f847ea43, selector=0, capacity=17):
        import struct
        buf = self.buffer(64)
        data = struct.pack("<QIIQ", token, selector, 0xfefefefe, capacity)
        C.memmove(buf, data, 24)
        return buf

    def test_nonsys_alias_and_header_guards(self):
        buf = self.packet()
        header = bytes(buf)[:24]
        self.call(0x1b, 0, buf, 41)
        expected = next(k["current"] for k in R.from_repo(REPO)["keys"] if k["id"] == 0x19800000)
        self.assertEqual(bytes(buf), header + expected + b"\xa5" * 23)

    def test_nonsys_malformed_envelopes_tokens_selectors(self):
        cases = [(17, 40, 0, 0x800d0208), (16, 40, 0, 0x800d0208),
                 (17, 23, 0, 0x800d0208), (17, 2073, 0, 0x800d0208),
                 (2**64-1, 41, 0, 0x800d0208), (17, 41, 1, 0x800d0203)]
        for cap, length, selector, status in cases:
            self.setUp()
            buf = self.packet(selector=selector, capacity=cap)
            before = bytes(buf)
            self.call(0x1b, 0, buf, length, status)
            self.assertEqual(bytes(buf), before)
        for token, status in ((0, 0x800d0203), (2**64-1, 0x800d0204)):
            self.setUp()
            buf = self.packet(token=token)
            before = bytes(buf)
            self.call(0x1b, 0, buf, 41, status)
            self.assertEqual(bytes(buf), before)

    def test_integer_tokens_do_not_map_to_numeric_keys(self):
        import struct
        tokens = (0x1ac46343411b3f40, 0x503f69bde385a6ac, 0x2d946f62aef8f878,
                  0x0c82671adf0eeb34, 0x1be26343c3d71f40, 0x32ab6083911038b2,
                  0x1867623ad98d3b92, 2**64-1)
        for token in tokens:
            self.setUp()
            buf = self.buffer(16)
            C.memmove(buf, struct.pack("<QII", token, 0, 0xa5a5a5a5), 16)
            before = bytes(buf)
            self.call(0x19, 0, buf, 16, 0x800d0204 if token == 2**64-1 else 0x800d0203)
            self.assertEqual(bytes(buf), before)

    def test_all_other_ops_fail_and_log_once(self):
        self.k.clear_logs()
        legacy = (0, 1, 5, 11, 18, 22, 23, 36)
        for op in range(0x3b):
            if op in (2, 4, 6, 7, 8, 9, 0x11, 0x19, 0x1b):
                continue
            self.setUp()
            buf = self.buffer(32)
            for _ in range(2):
                if op in legacy:
                    self.assertEqual(self.k.call(op, 0, self.statusp, buf, 32), errno.ENOENT)
                    self.assertEqual(self.result[1], 0x5a5a5a5a)
                else:
                    self.call(op, 0, buf, 32, 0x800d0219)
                self.assertEqual(bytes(buf), b"\xa5" * 32)
            self.assertEqual(self.k.log_count(), 1)


class FreeBSDCompilation(unittest.TestCase):
    def test_production_source(self):
        from test_start_stubs import FreeBSDCompilation as Start
        # Reuse the pinned-header compile command setup with the new source.
        import test_start_stubs
        old = test_start_stubs.SOURCE
        try:
            test_start_stubs.SOURCE = REPO / "kernel/sys/compat/sce/sce_regmgr.c"
            Start("test_actual_handlers_and_generated_argument_layout").test_actual_handlers_and_generated_argument_layout()
        finally:
            test_start_stubs.SOURCE = old


if __name__ == "__main__":
    unittest.main()
