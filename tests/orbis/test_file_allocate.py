"""Execute the production allocation adapter/dispatcher; build both guest personalities."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib
import unittest

import build
import run

REPO = Path(__file__).resolve().parents[2]
SCE = REPO / "kernel/sys/compat/sce"


class FileAllocate(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-file-allocate-")
        cls.addClassCleanup(cls.tmp.cleanup)
        production = re.sub(r'^#include .*\n', '', (SCE / "sce_file.c").read_text(), flags=re.M)
        dmem = (SCE / "sce_dmem.c").read_text()
        dispatch = dmem[dmem.index('int\nsys_orbis_ioctl('):dmem.index('static int\nsce_dmem_range(')]
        harness = (REPO / "tests/orbis/host/file_allocate.c").read_text()
        source = Path(cls.tmp.name, "test.c")
        source.write_text(harness.replace('/* Production sce_file.c and sys_orbis_ioctl are inserted here by Python. */',
                                          production).replace('/* DISPATCH */', dispatch))
        cls.executables = []
        for caps in (False, True):
            exe = Path(cls.tmp.name, "caps" if caps else "nocaps")
            subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-O1", "-g",
                            "-Wall", "-Wextra", "-Werror", "-fsanitize=address,undefined",
                            *(["-DCAPABILITIES"] if caps else []), "-I", str(REPO / "kernel/sys"),
                            str(source), "-o", str(exe)], check=True)
            cls.executables.append(exe)

    def scenario(self, name):
        for exe in self.executables:
            with self.subTest(capabilities=exe.name):
                result = subprocess.run([str(exe), name], capture_output=True, text=True, timeout=15)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn("file allocate host PASS", result.stdout)

    def test_preallocation_copyback_and_descriptor_reuse(self):
        self.scenario("success")

    def test_argument_rejection_without_allocation(self):
        self.scenario("invalid")

    def test_file_types_write_access_capabilities_and_reference_cleanup(self):
        self.scenario("descriptors")

    def test_native_errors_and_user_copy_faults(self):
        self.scenario("failures")

    def test_dispatch_full_command_and_personality_isolation(self):
        self.scenario("dispatch")

    def test_contract_and_guest_selection(self):
        records = tomllib.loads((REPO / "contracts/orbis/syscalls.toml").read_text())["file_ioctl"]
        record, = records
        self.assertEqual((record["syscall"], record["command"], record["direction"], record["size"]),
                         (54, 0xc02066a1, "inout", 32))
        self.assertEqual(record["status"], "implemented")
        self.assertIn("EINVAL", record["assumed"])
        plan = run.make_plan({"self": {"refused": {}}})
        self.assertIn(tuple(record["test"].split("#")), plan.anchors)
        for image in ("file_allocate.c", "file_allocate_native.c"):
            self.assertEqual(run.select_groups([image], plan, []), {"setup", "file_allocate"})

    def test_guest_probes_compile(self):
        cc = os.environ.get("CC") or shutil.which("clang")
        lld = shutil.which("ld.lld") or "/opt/homebrew/opt/lld/bin/ld.lld"
        with tempfile.TemporaryDirectory(prefix="orbis-file-allocate-images-") as tmp:
            build.build_image(cc, lld, "file_allocate", [str(Path(build.IMAGES, name)) for name in
                              ("sce_crt.S", "file_allocate.c")], tmp)
            build.build_native(cc, lld, "file_allocate_native", [str(Path(build.IMAGES, name)) for name in
                               ("native_crt.S", "file_allocate_native.c")], tmp)


if __name__ == "__main__":
    unittest.main()
