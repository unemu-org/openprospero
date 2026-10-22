"""Production metadbg waits/lifetime with host doubles; real ABI is guest-tested."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest

import build
import run

REPO = Path(__file__).resolve().parents[2]
SOURCE = REPO / "kernel/sys/compat/sce/sce_metadbg.c"
# Module warning flags from the real build (bsd.sys.mk), including the gate's
# qualifier diagnostic. Keep these on both host execution and kernel-header
# compilation; -Wall alone does not enable -Wcast-qual.
KERNEL_WARNINGS = [
    "-Werror", "-Wall", "-Wstrict-prototypes", "-Wmissing-prototypes",
    "-Wpointer-arith", "-Wcast-qual", "-Wundef", "-Wno-pointer-sign",
    "-Wmissing-include-dirs", "-fdiagnostics-show-option", "-Wno-unknown-pragmas",
    "-Wswitch", "-Wno-error=tautological-compare", "-Wno-error=empty-body",
    "-Wno-error=parentheses-equality", "-Wno-error=unused-function",
    "-Wno-error=pointer-sign", "-Wno-error=shift-negative-value",
    "-Wno-address-of-packed-member", "-Wno-format-zero-length",
]


class Metadbg(unittest.TestCase):
    def test_production_waits_signals_unload_and_failure_cleanup(self):
        cc = os.environ.get("CC") or shutil.which("clang")
        text = SOURCE.read_text()
        handlers = text[text.index("/* Start of the handlers"):text.index("/* End of the handlers")]
        with tempfile.TemporaryDirectory(prefix="orbis-metadbg-") as tmp:
            source, exe = Path(tmp, "test.c"), Path(tmp, "test")
            source.write_text((REPO / "tests/orbis/host/metadbg_shim.h").read_text()
                              + handlers + (REPO / "tests/orbis/host/metadbg.c").read_text())
            subprocess.run([cc, "-pthread", "-O1", "-g", *KERNEL_WARNINGS,
                            "-fsanitize=address,undefined", str(source), "-o", str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("metadbg host: waits signals shutdown errors isolation PASS", result.stdout)

    def test_driver_and_native_signal_frame_offsets_against_freebsd_headers(self):
        cc = os.environ.get("CC") or shutil.which("clang")
        freebsd = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()
        with tempfile.TemporaryDirectory(prefix="orbis-metadbg-headers-") as tmp:
            Path(tmp, "machine").symlink_to(freebsd / "sys/amd64/include")
            Path(tmp, "x86").symlink_to(freebsd / "sys/x86/include")
            flags = [cc, "-target", "x86_64-unknown-freebsd15", "-ffreestanding", "-fsyntax-only",
                     "-std=gnu17", "-nostdinc", *KERNEL_WARNINGS,
                     "-I", tmp, "-I", str(freebsd / "sys"), "-I", str(freebsd / "include"),
                     "-I", str(REPO / "kernel/sys")]
            kernel_flags = [*flags, "-D_KERNEL", "-DKLD_MODULE", "-DWITNESS", "-DINVARIANTS",
                            "-D__printf__=__freebsd_kprintf__"]
            result = subprocess.run([*kernel_flags, str(SOURCE)],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            # Regression control: the original qualifier-erasing pattern
            # must fail this compile check, not merely the full kernel gate.
            bad = Path(tmp, "qualifier.c")
            bad.write_text(SOURCE.read_text().replace(
                "static u_int sce_metadbg_logged", "static volatile u_int sce_metadbg_logged").replace(
                "bzero(sce_metadbg_logged,", "bzero((void *)sce_metadbg_logged,"))
            result = subprocess.run([*kernel_flags, str(bad)], capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("-Wcast-qual", result.stderr)
            source = Path(tmp, "context.c")
            source.write_text('#include <sys/types.h>\n#include <sys/ucontext.h>\n'
                              '_Static_assert(__offsetof(ucontext_t,uc_mcontext.mc_rax)==16+7*8,"rax");\n'
                              '_Static_assert(__offsetof(ucontext_t,uc_mcontext.mc_rflags)==16+22*8,"flags");\n')
            result = subprocess.run([*flags, str(source)], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_guest_images_compile(self):
        cc = os.environ.get("CC") or shutil.which("clang")
        lld = shutil.which("ld.lld") or "/opt/homebrew/opt/lld/bin/ld.lld"
        with tempfile.TemporaryDirectory(prefix="orbis-metadbg-images-") as tmp:
            build.build_image(cc, lld, "metadbg", [str(Path(build.IMAGES, name)) for name in
                              ("sce_crt.S", "metadbg.c")], tmp)
            build.build_native(cc, lld, "metadbg_native", [str(Path(build.IMAGES, name)) for name in
                               ("native_crt.S", "metadbg_native.c")], tmp)
        subprocess.run(["sh", "-n", str(REPO / "tests/orbis/metadbg_guest.sh")], check=True)

    def test_guest_harness_reaps_waiters_and_rejects_stopped_process(self):
        # Real child processes/signals; ps is doubled because this host has
        # no metadbg kernel wait channel. This tests the harness, not the cdev.
        with tempfile.TemporaryDirectory(prefix="metadbg-harness-") as tmp:
            child, ps = Path(tmp, "metadbg"), Path(tmp, "ps")
            child.write_text(f"#!{sys.executable}\n"
                             "import signal, sys, time\n"
                             "def caught(sig, frame):\n"
                             " print('ok   interrupted', flush=True)\n"
                             " sys.exit(0)\n"
                             "signal.signal(signal.SIGUSR1, caught)\n"
                             "print('metadbg READY', flush=True)\n"
                             "while True: time.sleep(10)\n")
            ps.write_text('#!/bin/sh\nprintf "%s\\n" "$METADBG_TEST_STATE"\n')
            child.chmod(0o755)
            ps.chmod(0o755)
            env = dict(os.environ, PATH=tmp + os.pathsep + os.environ["PATH"])
            for state, expected in (("S metadbg", 0), ("T metadbg", 1)):
                result = subprocess.run(["sh", str(REPO / "tests/orbis/metadbg_guest.sh")],
                                        cwd=tmp, env=dict(env, METADBG_TEST_STATE=state),
                                        capture_output=True, text=True, timeout=10)
                self.assertEqual(result.returncode, expected, result.stdout + result.stderr)
                if expected == 0:
                    self.assertIn("killed sleeping reader exits and is reaped", result.stdout)
                else:
                    self.assertIn("FAIL metadbg read did not enter an interruptible sleep", result.stdout)

    def test_device_record_and_plan_require_guest_results(self):
        records = tomllib.loads((REPO / "contracts/orbis/devices.toml").read_text())["device"]
        record = next(r for r in records if r["name"] == "metadbg")
        self.assertEqual(record["status"], "partial")
        self.assertNotIn("ioctl", record)
        plan = run.make_plan({"self": {"refused": {}}})
        self.assertIn(tuple(record["test"].split("#")), plan.anchors)
        self.assertEqual(run.select_groups(["metadbg.c"], plan, []), {"setup", "metadbg"})


if __name__ == "__main__":
    unittest.main()
