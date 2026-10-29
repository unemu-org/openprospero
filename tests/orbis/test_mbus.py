"""Production HID/Mbus handlers, real kernel headers and guest probes."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import unittest

import build
import run
import test_hid
from test_hid import FREEBSD, REPO
from test_metadbg import KERNEL_WARNINGS

SOURCE = REPO / "kernel/sys/compat/sce/sce_mbus.c"


class Mbus(unittest.TestCase):
    def test_production_state_stream_readiness_faults_lifetime_and_isolation(self):
        sources = []
        for name in ("sce_hid.c", "sce_mbus.c"):
            text = (SOURCE.parent / name).read_text()
            sources.append(text[text.index("/* Start of the handlers"):text.index("/* End of the handlers")])
        with tempfile.TemporaryDirectory(prefix="orbis-mbus-") as tmp:
            # Use the same production diagnostic sink/limiter as HID tests.
            timing = (FREEBSD / "sys/kern/kern_time.c").read_text()
            limiter = timing[timing.index("int\neventratecheck("):timing.index(
                "\nstatic void\nitimer_start", timing.index("int\neventratecheck("))]
            logging = (SOURCE.parent / "sce_mdbg.c").read_text()
            logger = logging[logging.index("bool\nsce_unsupported("):logging.index(
                "\nint\nsce_mdbg_service(", logging.index("bool\nsce_unsupported("))]
            source, exe = Path(tmp, "test.c"), Path(tmp, "test")
            source.write_text('#include "mbus_shim.h"\n' + limiter + logger
                              + '#include <compat/sce/sce_hid.h>\n#include <compat/sce/sce_mbus.h>\n'
                              + '\n'.join(sources) + (REPO / "tests/orbis/host/mbus.c").read_text())
            subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-pthread", "-O1", "-g",
                            *KERNEL_WARNINGS, "-fsanitize=address,undefined",
                            "-I", str(REPO / "tests/orbis/host"), "-I", str(REPO / "kernel/sys"),
                            str(source), "-o", str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("mbus production handlers PASS", result.stdout)

    def test_real_kernel_headers(self):
        # Reuse the real-header compiler, selecting the Mbus source.
        original = test_hid.SOURCE
        try:
            test_hid.SOURCE = SOURCE
            test_hid.Hid("test_real_kernel_headers").test_real_kernel_headers()
        finally:
            test_hid.SOURCE = original

    def test_guest_probes_compile(self):
        cc = os.environ.get("CC") or shutil.which("clang")
        lld = shutil.which("ld.lld") or "/opt/homebrew/opt/lld/bin/ld.lld"
        with tempfile.TemporaryDirectory(prefix="orbis-mbus-images-") as tmp:
            build.build_image(cc, lld, "mbus", [str(Path(build.IMAGES, name)) for name in
                              ("sce_crt.S", "mbus.c")], tmp)
            build.build_native(cc, lld, "mbus_native", [str(Path(build.IMAGES, name)) for name in
                               ("native_crt.S", "mbus_native.c")], tmp)
            build.build_hid_state_module(cc, lld, tmp, name="mbus_state_test")
        subprocess.run(["sh", "-n", str(REPO / "tests/orbis/mbus_guest.sh")], check=True)

    def test_contract_is_runnable(self):
        records = tomllib.loads((REPO / "contracts/orbis/devices.toml").read_text())["device"]
        record = next(r for r in records if r["name"] == "mbus")
        plan = run.make_plan({"self": {"refused": {}}})
        self.assertIn(tuple(record["test"].split("#")), plan.anchors)
        self.assertEqual(run.select_groups(["mbus.c"], plan, []), {"setup", "mbus"})


if __name__ == "__main__":
    unittest.main()
