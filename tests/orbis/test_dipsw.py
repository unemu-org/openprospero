"""Host execution of the production /dev/dipsw command handler (op-gf6.12).

Only copyout, sce_unsupported and atomic_testandset_int are replaced. No VM, Sony image or
console is needed. Evidence and assumptions: docs/research/t1-dipsw.md.
"""
import ctypes as C
import errno
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest

REPO = Path(__file__).resolve().parents[2]
SOURCE = REPO / "kernel/sys/compat/sce/sce_dipsw.c"
HEADER = REPO / "kernel/sys/compat/sce/sce_dipsw.h"
SHIM = r"""
#include <errno.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
typedef unsigned int u_int;
typedef unsigned long u_long;
typedef char *caddr_t;
struct thread { int unused; };
static struct thread td;
static uintptr_t region; static size_t region_len;
static int writes, logs;
static char last_log[256];
static int atomic_testandset_int(volatile u_int *p, u_int bit) {
 u_int mask=1u<<bit, old=*p; *p=old|mask; return (old&mask)!=0;
}
static int copyout(const void *k, void *u, size_t n) {
 uintptr_t p=(uintptr_t)u;
 if (p<region || p-region>region_len || n>region_len-(p-region)) return EFAULT;
 writes++; memcpy(u,k,n); return 0;
}
static void sce_unsupported(struct thread *t, const char *what, const char *fmt, ...) {
 va_list ap; int n; (void)t;
 logs++; n=snprintf(last_log, sizeof(last_log), "%s: ", what);
 va_start(ap, fmt); vsnprintf(last_log+n, sizeof(last_log)-n, fmt, ap); va_end(ap);
}
"""
API = r"""
void reset(void) { writes=0; logs=0; last_log[0]=0; region=0; region_len=0; }
void allow(void *p, size_t n) { region=(uintptr_t)p; region_len=n; }
int command(unsigned long cmd, void *data) { return sce_dipsw_command(&td, cmd, data); }
int copyouts(void) { return writes; }
int log_count(void) { return logs; }
const char *log_text(void) { return last_log; }
"""


def header_defines():
    text = HEADER.read_text()
    return {m[1]: int(m[2], 16) for m in re.finditer(r"#define\s+(SCE_DIPSW_\w+)\s+0x([0-9a-f]+)UL",
                                                     text)}


class Dipsw(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-dipsw-")
        cls.addClassCleanup(cls.tmp.cleanup)
        cc = os.environ.get("CC") or shutil.which("clang")
        if not cc:
            raise RuntimeError("host clang required (CC)")
        text = SOURCE.read_text()
        handlers = text[text.index("/* Start of the handlers"):text.index("/* End of the handlers")]
        defines = "".join(f"#define {k} {v:#x}UL\n" for k, v in header_defines().items())
        header = HEADER.read_text()
        structs = header[header.index("struct sce_dipsw_check_args"):header.index("#include")]
        src, lib = Path(cls.tmp.name, "dipsw.c"), Path(cls.tmp.name, "dipsw.so")
        src.write_text(SHIM + defines + "#define SCE_DIPSW_COUNT 256\n#define SCE_DIPSW_BYTES 32\n"
                       + structs + handlers + API)
        result = subprocess.run([cc, "-shared", "-fPIC", "-Wall", "-Wextra", "-Werror",
                                 str(src), "-o", str(lib)], capture_output=True, text=True)
        if result.returncode:
            raise RuntimeError(result.stderr)
        cls.k = C.CDLL(str(lib))
        cls.k.allow.argtypes = [C.c_void_p, C.c_size_t]
        cls.k.command.argtypes = [C.c_ulong, C.c_void_p]
        cls.k.log_text.restype = C.c_char_p
        cls.cmd = header_defines()

    def setUp(self):
        self.k.reset()

    def test_devmode_and_value7_read_zero(self):
        for name in ("SCE_DIPSW_DEVMODE", "SCE_DIPSW_VALUE7"):
            value = C.c_int32(0x5a5a5a5a)
            self.assertEqual(self.k.command(self.cmd[name], C.byref(value)), 0)
            self.assertEqual(value.value, 0)

    def test_value8_and_value9_read_two_zero_dwords(self):
        for name in ("SCE_DIPSW_VALUE8", "SCE_DIPSW_VALUE9"):
            value = (C.c_uint32 * 2)(0xa5a5a5a5, 0xa5a5a5a5)
            self.assertEqual(self.k.command(self.cmd[name], value), 0)
            self.assertEqual(list(value), [0, 0])

    def test_check_reports_every_switch_off_and_keeps_the_index(self):
        for index in (0, 2, 0x18, 0x1e, 0x61, 0xff):
            arg = (C.c_uint16 * 4)(index, 0x1234, 0xa5a5, 0xa5a5)
            self.assertEqual(self.k.command(self.cmd["SCE_DIPSW_CHECK"], arg), 0)
            self.assertEqual(list(arg), [index, 0x1234, 0, 0])

    def test_check_rejects_switch_256_and_above(self):
        for index in (0x100, 0xffff):
            arg = (C.c_uint16 * 4)(index, 0, 0xa5a5, 0xa5a5)
            self.assertEqual(self.k.command(self.cmd["SCE_DIPSW_CHECK"], arg), errno.EINVAL)
            self.assertEqual(list(arg), [index, 0, 0xa5a5, 0xa5a5])

    def test_switches_copy_out_32_zero_bytes(self):
        buf = (C.c_ubyte * 48)(*([0xa5] * 48))
        self.k.allow(buf, 48)
        arg = (C.c_uint64 * 2)(C.addressof(buf), 32)
        self.assertEqual(self.k.command(self.cmd["SCE_DIPSW_SWITCHES"], arg), 0)
        self.assertEqual(bytes(buf), b"\0" * 32 + b"\xa5" * 16)

    def test_switches_other_sizes_einval_and_bad_buffer_efault(self):
        buf = (C.c_ubyte * 48)(*([0xa5] * 48))
        self.k.allow(buf, 48)
        for size in (0, 16, 31, 33, 48, 2**64 - 1):
            arg = (C.c_uint64 * 2)(C.addressof(buf), size)
            self.assertEqual(self.k.command(self.cmd["SCE_DIPSW_SWITCHES"], arg), errno.EINVAL)
        self.assertEqual(self.k.copyouts(), 0)
        arg = (C.c_uint64 * 2)(C.addressof(buf) + 32, 32)
        self.assertEqual(self.k.command(self.cmd["SCE_DIPSW_SWITCHES"], arg), errno.EFAULT)
        self.assertEqual(bytes(buf), b"\xa5" * 48)

    def test_other_commands_enotty_and_log_once_per_command(self):
        data = (C.c_ubyte * 16)()
        syscore = (0x20008800, 0x80028801, 0x80028802, 0x80108804, 0x80108805)
        for cmd in syscore:
            for _ in range(3):
                self.assertEqual(self.k.command(cmd, data), errno.ENOTTY)
        self.assertEqual(self.k.log_count(), len(syscore))
        self.assertEqual(self.k.log_text(), b"dipsw: ioctl 0x80108805: not implemented, ENOTTY")
        # Commands of another group share one slot: only the first is logged.
        for cmd in (0x4004ff01, 0x40046601):
            self.assertEqual(self.k.command(cmd, data), errno.ENOTTY)
        self.assertEqual(self.k.log_count(), len(syscore) + 1)
        self.assertEqual(bytes(data), b"\0" * 16)


class Contract(unittest.TestCase):
    def test_device_record_matches_header_layouts_and_runner_anchor(self):
        sys.path.insert(0, str(REPO / "tools/contracts"))
        import contracts
        records = tomllib.loads((REPO / "contracts/orbis/devices.toml").read_text())["device"]
        record = next(d for d in records if d["name"] == "dipsw")
        contracts.check_test("dipsw", record["test"], str(REPO))
        layouts = tomllib.loads((REPO / "contracts/orbis/types.toml").read_text())["struct"]
        sizes = {s["name"]: s["size"] for s in layouts}
        sizes["int32_t"] = 4
        defines = header_defines()
        self.assertEqual(len(record["ioctl"]), 6)
        for command in record["ioctl"]:
            self.assertEqual(command["size"], sizes[command["payload"]])
            self.assertEqual((command["command"] >> 16) & 0x1fff, command["size"])
            self.assertEqual((command["command"] >> 8) & 0xff, 0x88)
            self.assertEqual(command["command"] >> 29,
                             {"out": 2, "in": 4, "inout": 6}[command["direction"]])
            self.assertEqual(defines["SCE_DIPSW_" + command["name"].upper()], command["command"])

    def test_jail_ruleset_unhides_dipsw_and_keeps_host_console_hidden(self):
        rules = (REPO / "config/devfs.orbis.rules").read_text()
        self.assertRegex(rules, r"(?m)^add path dipsw unhide$")
        self.assertRegex(rules, r"(?m)^add path console type tty hide$")
        self.assertLess(rules.index("add path console unhide"),
                        rules.index("add path console type tty hide"))


class FreeBSDCompilation(unittest.TestCase):
    def test_actual_driver_compiles_with_freebsd_headers(self):
        cc = os.environ.get("CC") or shutil.which("clang")
        freebsd = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()
        with tempfile.TemporaryDirectory(prefix="orbis-dipsw-headers-") as tmp:
            Path(tmp, "machine").symlink_to(freebsd / "sys/amd64/include")
            Path(tmp, "x86").symlink_to(freebsd / "sys/x86/include")
            command = [cc, "-target", "x86_64-unknown-freebsd15", "-ffreestanding",
                       "-fsyntax-only", "-std=gnu11", "-nostdinc", "-Wall", "-Wextra",
                       "-Werror", "-Wno-unused-parameter", "-D_KERNEL", "-DKLD_MODULE", "-I", tmp,
                       "-I", str(freebsd / "sys"), "-I", str(freebsd / "include"),
                       "-I", str(REPO / "kernel/sys")]
            result = subprocess.run([*command, str(SOURCE)], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
