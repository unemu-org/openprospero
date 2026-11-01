"""Execute the production MAC check and mount-record lifecycle under ASan/UBSan."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]


class PfsCreate(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-pfs-create-")
        cls.addClassCleanup(cls.tmp.cleanup)
        production = (REPO / "kernel/sys/compat/sce/sce_mount.c").read_text()
        records = production[production.index("#define SCE_MOUNT_LIMIT"):production.index(
            "static bool\nsce_mount_owned")]
        policy = production[production.index("/* Retail PFS create rule"):]
        harness = (REPO / "tests/orbis/host/pfs_create.c").read_text()
        source = Path(cls.tmp.name, "test.c")
        source.write_text(harness.replace("/* RECORDS */", records).replace("/* POLICY */", policy))
        cls.exe = Path(cls.tmp.name, "test")
        subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-O1", "-g",
                        "-Wall", "-Wextra", "-Werror", "-Wno-unused-function", "-pthread",
                        "-fsanitize=address,undefined", str(source), "-o", str(cls.exe)], check=True)

    def scenario(self, name):
        result = subprocess.run([str(self.exe), name], capture_output=True, text=True, timeout=15)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("PFS create host PASS", result.stdout)

    def test_retail_modes_and_open_flags(self):
        self.scenario("matrix")

    def test_mount_and_personality_and_vnode_type_isolation(self):
        self.scenario("isolation")

    def test_system_creates_succeed_and_title_creates_fail_on_pfs(self):
        self.scenario("process-class")

    def test_nullfs_over_pfs(self):
        self.scenario("nullfs-pfs")

    def test_nullfs_over_non_pfs_and_no_other_filesystem_unwrap(self):
        self.scenario("nullfs-native")

    def test_double_nullfs_over_pfs(self):
        self.scenario("double-nullfs")

    def test_pending_cancel_unmount_fsid_and_pointer_identity(self):
        self.scenario("lifetime")

    def test_existing_file_and_exclusive_create_dispatch(self):
        self.scenario("existing")

    def test_effective_mode_after_umask(self):
        self.scenario("umask")

    def test_explicit_registration_failure_and_unload(self):
        self.scenario("registration")


if __name__ == "__main__":
    unittest.main()
