"""Execute production handlers; compile real kernel headers and guest probes."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import unittest

import build
import run
from test_metadbg import KERNEL_WARNINGS

REPO = Path(__file__).resolve().parents[2]
SOURCE = REPO / "kernel/sys/compat/sce/sce_hid.c"
FREEBSD = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()


class Hid(unittest.TestCase):
    def test_production_focus_jails_faults_lifetime_waits_and_diagnostics(self):
        text = SOURCE.read_text()
        handlers = text[text.index("/* Start of the handlers"):text.index("/* End of the handlers")]
        with tempfile.TemporaryDirectory(prefix="orbis-hid-") as tmp:
            # Exercise the shared logger and FreeBSD limiter, with only ticks
            # and the final kernel log sink supplied by the host shim.
            timing = (FREEBSD / "sys/kern/kern_time.c").read_text()
            limiter = timing[timing.index("int\neventratecheck("):timing.index(
                "\nstatic void\nitimer_start", timing.index("int\neventratecheck("))]
            logging = (REPO / "kernel/sys/compat/sce/sce_mdbg.c").read_text()
            logger = logging[logging.index("bool\nsce_unsupported("):logging.index(
                "\nvoid\nsce_rdup_log_failure(", logging.index("bool\nsce_unsupported("))]
            source, exe = Path(tmp, "test.c"), Path(tmp, "test")
            source.write_text((REPO / "tests/orbis/host/hid_shim.h").read_text()
                              + limiter + logger + '#include <compat/sce/sce_hid.h>\n'
                              + handlers + (REPO / "tests/orbis/host/hid.c").read_text())
            subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-pthread", "-O1", "-g",
                            *KERNEL_WARNINGS, "-fsanitize=address,undefined",
                            "-I", tmp, "-I", str(REPO / "tests/orbis/host"),
                            "-I", str(REPO / "kernel/sys"), str(source), "-o", str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=15)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("diagnostics PASS", result.stdout)
            self.assertIn("hid process restart isolation PASS", result.stdout)

    def test_real_kernel_headers(self):
        with tempfile.TemporaryDirectory(prefix="orbis-hid-headers-") as tmp:
            Path(tmp, "machine").symlink_to(FREEBSD / "sys/amd64/include")
            Path(tmp, "x86").symlink_to(FREEBSD / "sys/x86/include")
            result = subprocess.run([
                os.environ.get("CC") or shutil.which("clang"), "-target", "x86_64-unknown-freebsd15",
                "-ffreestanding", "-fsyntax-only", "-std=gnu17", "-nostdinc", *KERNEL_WARNINGS,
                "-I", tmp, "-I", str(FREEBSD / "sys"), "-I", str(FREEBSD / "include"),
                "-I", str(REPO / "kernel/sys"), "-D_KERNEL", "-DKLD_MODULE", "-DWITNESS", "-DINVARIANTS",
                "-D__printf__=__freebsd_kprintf__", str(SOURCE)], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_guest_probes_compile(self):
        cc = os.environ.get("CC") or shutil.which("clang")
        lld = shutil.which("ld.lld") or "/opt/homebrew/opt/lld/bin/ld.lld"
        with tempfile.TemporaryDirectory(prefix="orbis-hid-images-") as tmp:
            build.build_image(cc, lld, "hid", [str(Path(build.IMAGES, name)) for name in
                              ("sce_crt.S", "hid.c")], tmp)
            build.build_native(cc, lld, "hid_native", [str(Path(build.IMAGES, name)) for name in
                               ("native_crt.S", "hid_native.c")], tmp)
            build.build_image(cc, lld, "hid_pad", [str(Path(build.IMAGES, name)) for name in
                              ("sce_crt.S", "hid_pad.c")], tmp)
            build.build_hid_state_module(cc, lld, tmp)

    def test_wait_harness_syntax(self):
        subprocess.run(["sh", "-n", str(REPO / "tests/orbis/hid_guest.sh")], check=True)
        subprocess.run(["sh", "-n", str(REPO / "tests/orbis/hid_state_guest.sh")], check=True)

    def test_readonly_console_probe_compiles(self):
        runtime = Path.home() / "src/orbis-ports/ps4-abi-console-run/abi-core/runtime"
        with tempfile.TemporaryDirectory(prefix="orbis-hid-console-") as tmp:
            build.build_payload(build.llvm_bin()+"/clang", build.llvm_bin()+"/ld.lld",
                                "t2_hid_readonly", str(REPO / "tests/experiments/t2_hid_readonly.c"),
                                str(runtime), "uncommitted", tmp)

    def test_contract_is_runnable(self):
        records = tomllib.loads((REPO / "contracts/orbis/devices.toml").read_text())["device"]
        record = next(r for r in records if r["name"] == "hid")
        plan = run.make_plan({"self": {"refused": {}}})
        self.assertIn(tuple(record["test"].split("#")), plan.anchors)
        self.assertEqual(run.select_groups(["hid.c"], plan, []), {"setup", "hid"})


if __name__ == "__main__":
    unittest.main()
