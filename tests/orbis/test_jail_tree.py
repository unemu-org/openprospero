"""Exercise the actual image layout installer without FreeBSD or host root."""
from pathlib import Path
import subprocess
import tempfile
import unittest

import run

REPO = Path(__file__).resolve().parents[2]
# Independent oracle transcribed from the retail root inventory (b04a924).
RETAIL = dict.fromkeys("adm app_tmp data eap_user eap_vsh hdd host hostapp mnt "
                       "preinst preinst2 system system_ex update usb".split(), 0o777)
RETAIL.update(dict.fromkeys("system_data system_tmp user".split(), 0o755))


class JailTree(unittest.TestCase):
    def test_image_installer_creates_empty_directories_with_exact_metadata(self):
        with tempfile.TemporaryDirectory(prefix="sony-tree-") as tmp:
            stage = Path(tmp)
            # A base-world entry must be replaced, not left as an ambiguous duplicate.
            (stage / "METALOG").write_text(
                "./mnt type=dir uname=root gname=wheel mode=0755\n"
                "./etc type=dir uname=root gname=wheel mode=0755\n")
            script = REPO / "tools/build/sony-tree.sh"
            layout = REPO / "config/sony-tree.mtree"
            subprocess.run(["sh", str(script), tmp, str(layout)], check=True)
            metadata = {}
            for line in (stage / "METALOG").read_text().splitlines():
                if not line or line.startswith("#"):
                    continue
                path, *fields = line.split()
                self.assertNotIn(path, metadata)
                metadata[path] = dict(field.split("=", 1) for field in fields)
            for path, mode in (RETAIL | {"user/data": 0o755}).items():
                with self.subTest(path=path):
                    directory = stage / path
                    self.assertTrue(directory.is_dir())
                    self.assertEqual(directory.stat().st_mode & 0o7777, mode)
                    self.assertEqual(metadata["./" + path], dict(
                        type="dir", uid="0", gid="0", mode=f"0{mode:o}"))
                    self.assertEqual(list(directory.iterdir()),
                                     [stage / "user/data"] if path == "user" else [])
            # Reapplying metadata must preserve firmware and persistent state.
            for name in ("system/firmware", "system_data/state", "system_tmp/state"):
                (stage / name).write_text(name)
            subprocess.run(["sh", str(script), tmp, str(layout)], check=True)
            for name in ("system/firmware", "system_data/state", "system_tmp/state"):
                self.assertEqual((stage / name).read_text(), name)
            self.assertEqual(metadata["./etc"]["mode"], "0755")

    def test_guest_group_is_selectable_and_checks_without_creating_paths(self):
        plan = run.make_plan({"self": {"refused": {}}})
        self.assertEqual(run.select_groups(["jail_tree"], plan, []), {"setup", "jail_tree"})
        script = REPO / "tests/orbis/jail_tree_guest.sh"
        subprocess.run(["sh", "-n", str(script)], check=True)
        self.assertNotIn("mkdir", script.read_text())


if __name__ == "__main__":
    unittest.main()
