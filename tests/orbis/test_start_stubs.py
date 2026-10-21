"""Host execution of the production 532/605/612 handlers (op-gf6.11).

Only copyin/copyout and sce_unsupported are replaced. No VM, Sony image or console is needed.
Evidence and assumptions: docs/research/t1-start-stubs.md.
"""
import ctypes as C
import errno
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
SOURCE = REPO / "kernel/sys/compat/sce/sce_start.c"
SHIM = r"""
#include <errno.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
struct thread { long td_retval[2]; };
struct orbis_regmgr_call_args { int op; int id; int *result; void *value; size_t len; };
struct orbis_workaround8849_args { int id; };
struct orbis_get_proc_type_info_args { void *info; };
static struct thread td;
static uint32_t profile_flags; static int profile_error;
/* sce_authinfo.c's lookup of the caller's profile (tests/orbis/test_sce_authinfo.py). */
static int sce_authinfo_proc_type_flags(struct thread *t __unused, uint32_t *flagsp) {
 if (profile_error) return profile_error;
 *flagsp = profile_flags; return 0;
}
static struct { uintptr_t p; size_t n; int write; } regions[8];
static int count, writes, logs;
static char last_log[256];
void profile(uint32_t flags, int error) { profile_flags=flags; profile_error=error; }
void reset(void) { profile_flags=0; profile_error=0; count=0; writes=0; logs=0; last_log[0]=0; td.td_retval[0]=0xdead; }
void allow(void *p, size_t n, int write) {
 regions[count].p=(uintptr_t)p; regions[count].n=n; regions[count++].write=write;
}
static int accessible(const void *ptr, size_t n, int write) {
 uintptr_t p=(uintptr_t)ptr;
 for (int i=0; i<count; i++)
  if (p>=regions[i].p && p-regions[i].p<=regions[i].n &&
      n<=regions[i].n-(p-regions[i].p) && (!write || regions[i].write)) return 1;
 return 0;
}
static int copyin(const void *p, void *d, size_t n) {
 if (!accessible(p,n,0)) return EFAULT;
 memcpy(d,p,n); return 0;
}
static int copyout(const void *p, void *d, size_t n) {
 if (!accessible(d,n,1)) return EFAULT;
 writes++; memcpy(d,p,n); return 0;
}
static void sce_unsupported(struct thread *t __unused, const char *what, const char *fmt, ...) {
 va_list ap; int n;
 logs++; n=snprintf(last_log, sizeof(last_log), "%s: ", what);
 va_start(ap, fmt); vsnprintf(last_log+n, sizeof(last_log)-n, fmt, ap); va_end(ap);
}
"""
API = r"""
int regmgr(int op, int id, int *result, void *value, size_t len) {
 struct orbis_regmgr_call_args a={op,id,result,value,len};
 return sys_orbis_regmgr_call(&td,&a);
}
int workaround(int id) { struct orbis_workaround8849_args a={id}; return sys_orbis_workaround8849(&td,&a); }
int proc_type_info(void *info) {
 struct orbis_get_proc_type_info_args a={info}; return sys_orbis_get_proc_type_info(&td,&a);
}
long retval(void) { return td.td_retval[0]; }
int copyouts(void) { return writes; }
int log_count(void) { return logs; }
const char *log_text(void) { return last_log; }
"""


class StartStubs(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-start-stubs-")
        cls.addClassCleanup(cls.tmp.cleanup)
        cc = os.environ.get("CC") or shutil.which("clang")
        if not cc:
            raise RuntimeError("host clang required (CC)")
        text = SOURCE.read_text()
        handlers = text[text.index("/* Start of the handlers"):]
        src, lib = Path(cls.tmp.name, "start.c"), Path(cls.tmp.name, "start.so")
        src.write_text(SHIM + handlers + API)
        result = subprocess.run([cc, "-shared", "-fPIC", "-Wall", "-Wextra", "-Werror",
                                 str(src), "-o", str(lib)], capture_output=True, text=True)
        if result.returncode:
            raise RuntimeError(result.stderr)
        cls.k = C.CDLL(str(lib))
        cls.k.allow.argtypes = [C.c_void_p, C.c_size_t, C.c_int]
        cls.k.regmgr.argtypes = [C.c_int, C.c_int, C.c_void_p, C.c_void_p, C.c_size_t]
        cls.k.proc_type_info.argtypes = [C.c_void_p]
        cls.k.profile.argtypes = [C.c_uint32, C.c_int]
        cls.k.retval.restype = C.c_long
        cls.k.log_text.restype = C.c_char_p

    def setUp(self):
        self.k.reset()

    def test_regmgr_reports_missing_entry_for_every_op_and_writes_nothing(self):
        result = C.c_int(0x5a5a5a5a)
        value = (C.c_ubyte * 32)(*([0xa5] * 32))
        self.k.allow(C.byref(result), 4, 1)
        self.k.allow(value, 32, 1)
        for op in (0, 1, 2, 0x18, 0x19, 0x1e, 0x30, 0x3a, 0x3b, -1):
            with self.subTest(op=op):
                self.assertEqual(self.k.regmgr(op, 0x20c0000, C.byref(result), value, 4),
                                 errno.ENOENT)
        self.assertEqual(result.value, 0x5a5a5a5a)
        self.assertEqual(bytes(value), b"\xa5" * 32)
        self.assertEqual(self.k.copyouts(), 0)

    def test_regmgr_logs_op_id_and_name_hash(self):
        value = (C.c_ulonglong * 2)(0x1be26343c3d71f40, 0)
        self.k.allow(value, 16, 0)
        self.assertEqual(self.k.regmgr(0x19, 0, None, value, 16), errno.ENOENT)
        self.assertEqual(self.k.log_count(), 1)
        self.assertEqual(self.k.log_text(),
                         b"regmgr_call: op 0x19 id 0 len 16 name 0x1be26343c3d71f40: "
                         b"no registry, ENOENT")

    def test_regmgr_bad_or_short_value_is_not_a_fault(self):
        for value, length in ((None, 16), (C.c_void_p(1), 16), (C.c_void_p(-1), 8)):
            self.assertEqual(self.k.regmgr(0x19, 0, None, value, length), errno.ENOENT)
        short = (C.c_ubyte * 4)()
        self.k.allow(short, 4, 1)
        self.assertEqual(self.k.regmgr(1, 0x2110000, None, short, 4), errno.ENOENT)
        self.assertIn(b"name 0:", self.k.log_text())

    def test_workaround8849_is_einval_for_every_id(self):
        for ident in (0, 0x78028a00, 1, -1):
            self.assertEqual(self.k.workaround(ident), errno.EINVAL)
        self.assertEqual(self.k.retval(), 0xdead)

    def test_proc_type_info_answers_size_0x10(self):
        info = (C.c_ulonglong * 3)(0x10, 0xa5a5a5a5a5a5a5a5, 0xa5a5a5a5a5a5a5a5)
        self.k.allow(info, 24, 1)
        self.assertEqual(self.k.proc_type_info(info), 0)
        self.assertEqual(list(info), [0x10, 0, 0xa5a5a5a5a5a5a5a5])
        self.assertEqual(self.k.retval(), 0)

    def test_proc_type_info_answers_the_profile_flags(self):
        # op-mol.8: a listed system profile's proc_type_flags at +0xc, type 0 at +8.
        for flags in (0x90, 0xffffffff, 0):
            with self.subTest(flags=flags):
                self.k.reset()
                self.k.profile(flags, 0)
                info = (C.c_ulonglong * 2)(0x10, 0xa5a5a5a5a5a5a5a5)
                self.k.allow(info, 16, 1)
                self.assertEqual(self.k.proc_type_info(info), 0)
                self.assertEqual(list(info), [0x10, flags << 32])

    def test_proc_type_info_profile_error_writes_nothing(self):
        self.k.profile(0x90, errno.ESRCH)
        info = (C.c_ulonglong * 2)(0x10, 7)
        self.k.allow(info, 16, 1)
        self.assertEqual(self.k.proc_type_info(info), errno.ESRCH)
        self.assertEqual((list(info), self.k.copyouts()), ([0x10, 7], 0))
        self.assertEqual(self.k.retval(), 0xdead)

    def test_proc_type_info_other_sizes_are_einval_without_output(self):
        for size in (0, 8, 0xf, 0x11, 0x40, 0xffffffffffffffff):
            with self.subTest(size=size):
                info = (C.c_ulonglong * 2)(size, 0x1234)
                self.k.reset()
                self.k.allow(info, 16, 1)
                self.assertEqual(self.k.proc_type_info(info), errno.EINVAL)
                self.assertEqual(list(info), [size, 0x1234])
                self.assertEqual(self.k.copyouts(), 0)

    def test_proc_type_info_faults(self):
        info = (C.c_ulonglong * 2)(0x10, 7)
        self.assertEqual(self.k.proc_type_info(None), errno.EFAULT)
        self.k.allow(info, 8, 1)       # size readable, the rest not
        self.assertEqual(self.k.proc_type_info(info), errno.EFAULT)
        self.k.reset()
        self.k.allow(info, 16, 0)      # read-only
        self.assertEqual(self.k.proc_type_info(info), errno.EFAULT)
        self.assertEqual(list(info), [0x10, 7])


class FreeBSDCompilation(unittest.TestCase):
    def test_actual_handlers_and_generated_argument_layout(self):
        cc = os.environ.get("CC") or shutil.which("clang")
        freebsd = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()
        with tempfile.TemporaryDirectory(prefix="orbis-start-stubs-headers-") as tmp:
            Path(tmp, "machine").symlink_to(freebsd / "sys/amd64/include")
            Path(tmp, "x86").symlink_to(freebsd / "sys/x86/include")
            command = [cc, "-target", "x86_64-unknown-freebsd15", "-ffreestanding",
                       "-fsyntax-only", "-std=gnu11", "-nostdinc", "-Wall", "-Wextra",
                       "-Werror", "-Wno-unused-parameter", "-D_KERNEL", "-DKLD_MODULE", "-I", tmp,
                       "-I", str(freebsd / "sys"), "-I", str(freebsd / "include"),
                       "-I", str(REPO / "kernel/sys")]
            result = subprocess.run([*command, str(SOURCE)], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            source = """
#include <sys/param.h>
#include <compat/orbis/orbis_proto.h>
_Static_assert(sizeof(struct orbis_regmgr_call_args) == 40, "532 five register slots");
_Static_assert(__offsetof(struct orbis_regmgr_call_args, id) == 8, "532 rsi");
_Static_assert(__offsetof(struct orbis_regmgr_call_args, result) == 16, "532 rdx");
_Static_assert(__offsetof(struct orbis_regmgr_call_args, value) == 24, "532 r10");
_Static_assert(__offsetof(struct orbis_regmgr_call_args, len) == 32, "532 r8");
_Static_assert(sizeof(struct orbis_workaround8849_args) == 8, "605 one slot");
_Static_assert(sizeof(struct orbis_get_proc_type_info_args) == 8, "612 one slot");
"""
            result = subprocess.run([*command, "-x", "c", "-"], input=source,
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
