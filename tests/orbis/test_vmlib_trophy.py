# SPDX-License-Identifier: BSD-2-Clause
"""Native contract and built-module checks for ADR-017 (op-q8o.17).

python3 tests/orbis/test_vmlib_trophy.py
TROPHY_BUILD_OUT=/path/to/build reuses the narrow build's staged artifact.
"""
import ctypes
import _ctypes
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/contracts"))
import contracts as C


class Trophy(unittest.TestCase):
    def test_native_contract(self):
        cc = os.environ.get("CC", shutil.which("clang") or shutil.which("cc"))
        self.assertTrue(cc, "native C compiler required")
        with tempfile.TemporaryDirectory() as work:
            exe = str(Path(work) / "trophy-test")
            subprocess.run([cc, "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-pthread",
                            "-ffreestanding", "-fno-builtin", "-I",
                            str(ROOT / "runtime/vmlib/libSceNpTrophy"),
                            str(ROOT / "tests/orbis/host/trophy_test.c"), "-o", exe], check=True)
            result = subprocess.run([exe], check=True, capture_output=True, text=True)
            self.assertIn("all native contract checks passed", result.stdout)

    def test_native_unload_reload(self):
        """A real host dlclose/dlopen cycle starts a new private ID sequence."""
        cc = os.environ.get("CC", shutil.which("clang") or shutil.which("cc"))
        self.assertTrue(cc, "native C compiler required")
        with tempfile.TemporaryDirectory() as work:
            path = str(Path(work) / "trophy.dylib")
            mode = "-dynamiclib" if sys.platform == "darwin" else "-shared"
            subprocess.run([cc, "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror",
                            "-ffreestanding", "-fno-builtin", "-fPIC", mode,
                            str(ROOT / "runtime/vmlib/libSceNpTrophy/trophy.c"),
                            "-o", path], check=True)
            for load in range(2):
                with self.subTest(load=load):
                    api = ctypes.CDLL(path)
                    try:
                        for name in ("trophy_init", "trophy_fini"):
                            fn = getattr(api, name)
                            fn.argtypes = [ctypes.c_size_t, ctypes.c_void_p, ctypes.c_void_p]
                            fn.restype = ctypes.c_int
                        api.sceNpTrophyCreateContext.argtypes = [ctypes.POINTER(ctypes.c_int32),
                            ctypes.c_int32, ctypes.c_uint32, ctypes.c_uint64]
                        api.sceNpTrophyCreateHandle.argtypes = [ctypes.POINTER(ctypes.c_int32)]
                        api.sceNpTrophyDestroyContext.argtypes = [ctypes.c_int32]
                        api.sceNpTrophyDestroyHandle.argtypes = [ctypes.c_int32]
                        api.sceNpTrophyRegisterContext.argtypes = [ctypes.c_int32,
                            ctypes.c_int32, ctypes.c_uint64]
                        context, handle = ctypes.c_int32(77), ctypes.c_int32(77)
                        self.assertEqual(api.sceNpTrophyCreateHandle(ctypes.byref(handle)),
                                         ctypes.c_int32(0x80551601).value)
                        self.assertEqual(handle.value, 77)
                        self.assertEqual(api.trophy_init(0, None, None), 0)
                        self.assertEqual(api.sceNpTrophyCreateContext(
                            ctypes.byref(context), 1, 0, 0), 0)
                        self.assertEqual(api.sceNpTrophyCreateHandle(ctypes.byref(handle)), 0)
                        self.assertEqual((context.value, handle.value), (1, 2))
                        # Registration and live tables belong to this mapping only.
                        self.assertEqual(api.sceNpTrophyRegisterContext(
                            context.value, handle.value, 0), 0)
                        self.assertEqual(api.sceNpTrophyDestroyContext(context.value), 0)
                        self.assertEqual(api.sceNpTrophyDestroyHandle(handle.value), 0)
                        self.assertEqual(api.sceNpTrophyCreateContext(
                            ctypes.byref(context), 1, 0, 0), 0)
                        self.assertEqual(api.sceNpTrophyCreateHandle(ctypes.byref(handle)), 0)
                        self.assertEqual((context.value, handle.value), (3, 4))
                        self.assertEqual(api.trophy_fini(0, None, None), 0)
                        self.assertEqual(api.sceNpTrophyCreateHandle(ctypes.byref(handle)),
                                         ctypes.c_int32(0x80551601).value)
                        self.assertEqual(handle.value, 4)
                    finally:
                        # Execute only our native C, never the Orbis artifact or firmware.
                        _ctypes.dlclose(api._handle)

    def test_built_module(self):
        with tempfile.TemporaryDirectory() as work:
            out = Path(os.environ.get("TROPHY_BUILD_OUT", work))
            if "TROPHY_BUILD_OUT" not in os.environ:
                subprocess.run([sys.executable, str(ROOT / "tests/orbis/build.py"),
                                "--vmlib-only", "--out", str(out)], check=True)
            path = out / "extra/usr/lib/orbis/libSceNpTrophy.prx"
            inp = C.open_inputs()
            try:
                image = C.check_library_image(inp.exports, inp.orbdata, inp.lock, path)
                # Prove missing/extra contracts are rejected against this real artifact.
                with self.assertRaises(C.ContractError):
                    C.check_library_image(inp.exports[1:], inp.orbdata, inp.lock, path)
                extra = dict(inp.exports[0], name="sceNpTrophySystemCreateContext")
                with self.assertRaises(C.ContractError):
                    C.check_library_image(inp.exports + [extra], inp.orbdata, inp.lock, path)
            finally:
                inp.orbdata.close()
                inp.orbsdk.close()
                inp.freebsd.close()
            self.assertEqual(image["module"][:3], ("libSceNpTrophy", 1, 1))
            self.assertEqual(list(image["libraries"].values()), [("libSceNpTrophy", 1)])
            self.assertEqual(struct.unpack_from("<H", image["data"], 16)[0], 0xfe18)
            self.assertFalse(any(t in (1, 0x6100000f, 0x61000015) for t, _ in image["dynamic"]))
            self.assertEqual({n for n, info, sh, va in image["symbols"] if not sh},
                             {"module_start", "module_stop"})  # SDK weak entry markers, no imports
            self.assertTrue(all(info == 0x20 for n, info, sh, va in image["symbols"] if not sh))
            self.assertIn(12, image["tags"])  # DT_INIT is present even if VA zero
            self.assertIn(13, image["tags"])
            for tag in (12, 13):
                va = image["tags"][tag]
                self.assertTrue(any(p[0] == 1 and p[1] & 1 and p[3] <= va < p[3] + p[5]
                                    for p in image["ph"]))
            param, = [p for p in image["ph"] if p[0] == 0x61000002]
            self.assertEqual((param[5], param[6], param[7]), (32, 32, 8))
            values = struct.unpack_from("<QIIIIQ", image["data"], param[2])
            self.assertEqual(values, (32, 0x3c13f4bf, 2, 0x11008001, 0, 0))
            self.assertLess(values[3] & 0xffff0000, 0x11000001)
            fingerprint = image["tags"][0x61000007]
            self.assertEqual(image["dynlib"][fingerprint:fingerprint + 20], bytes(20))
            self.assertTrue(any(p[0] == 1 and p[3] <= param[3] and
                                param[3] + 32 <= p[3] + p[5] for p in image["ph"]))


if __name__ == "__main__":
    unittest.main()
