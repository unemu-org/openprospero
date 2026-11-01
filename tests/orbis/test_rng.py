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
SOURCE = REPO / "kernel/sys/compat/sce/sce_rng.c"
FREEBSD = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()


class Rng(unittest.TestCase):
    def test_production_layout_randomness_sizes_isolation_and_lifetime(self):
        text = SOURCE.read_text()
        handlers = text[text.index("/* Start of the handlers"):text.index("/* End of the handlers")]
        with tempfile.TemporaryDirectory(prefix="orbis-rng-") as tmp:
            source, exe = Path(tmp, "test.c"), Path(tmp, "test")
            source.write_text((REPO / "tests/orbis/host/rng_shim.h").read_text()
                              + '#include <compat/sce/sce_rng.h>\n' + handlers
                              + (REPO / "tests/orbis/host/rng.c").read_text())
            subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-O1", "-g",
                            *KERNEL_WARNINGS, "-fsanitize=address,undefined",
                            "-I", str(REPO / "kernel/sys"), str(source), "-o", str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=15)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("rollback PASS", result.stdout)

    def test_real_kernel_headers(self):
        with tempfile.TemporaryDirectory(prefix="orbis-rng-headers-") as tmp:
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
        with tempfile.TemporaryDirectory(prefix="orbis-rng-images-") as tmp:
            build.build_image(cc, lld, "rng", [str(Path(build.IMAGES, name)) for name in
                              ("sce_crt.S", "rng.c")], tmp)
            build.build_native(cc, lld, "rng_native", [str(Path(build.IMAGES, name)) for name in
                               ("native_crt.S", "rng_native.c")], tmp)

    def test_readonly_console_probe_compiles(self):
        runtime = Path.home() / "src/orbis-ports/ps4-abi-console-run/abi-core/runtime"
        with tempfile.TemporaryDirectory(prefix="orbis-rng-console-") as tmp:
            build.build_payload(build.llvm_bin()+"/clang", build.llvm_bin()+"/ld.lld",
                                "s28_rng_readonly", str(REPO / "tests/experiments/s28_rng_readonly.c"),
                                str(runtime), "uncommitted", tmp)

    def test_jail_unhides_only_named_rng_node(self):
        rules = (REPO / "config/devfs.orbis.rules").read_text()
        self.assertIn("add path rng unhide", rules.splitlines())
        self.assertNotIn("add path 'rng*' unhide", rules)

    def test_contract_is_runnable(self):
        records = tomllib.loads((REPO / "contracts/orbis/devices.toml").read_text())["device"]
        record = next(r for r in records if r["name"] == "rng")
        plan = run.make_plan({"self": {"refused": {}}})
        self.assertIn(tuple(record["test"].split("#")), plan.anchors)
        self.assertEqual(run.select_groups(["rng.c"], plan, []), {"setup", "rng"})


if __name__ == "__main__":
    unittest.main()
