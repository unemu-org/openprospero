"""ADR-015: real makefs output, immutable inputs and private provider attachment."""
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import syscore_explore as s24

REPO = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("retail_storage", REPO / "tools/build/retail-storage.py")
retail = importlib.util.module_from_spec(spec)
spec.loader.exec_module(retail)
FREEBSD = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()
OBJ = Path(os.environ.get("MAKEOBJDIRPREFIX", "~/src/orbkit-dev/obj")).expanduser()
MAKEFS = shutil.which("makefs") or str(OBJ / str(FREEBSD).lstrip("/") /
                                      "amd64.amd64/tmp/legacy/usr/sbin/makefs")


class RetailStorage(unittest.TestCase):
    def test_actual_clean_ufs_and_zero_raw_providers(self):
        if not Path(MAKEFS).exists():
            self.skipTest("bootstrapped makefs unavailable")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fw = root / "firmware"
            for sub in ("system", "system_ex", "preinst"):
                (fw / sub).mkdir(parents=True)
                (fw / sub / "original file").write_bytes(sub.encode())
            (fw / "system/link").symlink_to("original file")
            overrides = {"RETAIL_SIZE_" + name.split(".")[0].upper(): "8m"
                         for name, _, _ in retail.LAYOUT}
            real = subprocess.run
            with patch.dict(os.environ, overrides), open(os.devnull, "w") as log, patch.object(
                    retail.subprocess, "run", wraps=subprocess.run) as run:
                # Keep makefs output out of the test report.
                run.side_effect = lambda *a, **kw: real(*a, **kw, stdout=log)
                records = retail.build(fw, root / "out", MAKEFS, "1790000000")
            self.assertEqual(len(records), 10)
            for record in records:
                image = root / "out" / record["file"]
                self.assertEqual(image.stat().st_size, 8 * 1024 * 1024)
                if record["filesystem"] == "ufs2":
                    retail.check_superblock(image)
                    if record["source"]:
                        self.assertIn("original file", record["source_sha256"])
                else:
                    self.assertEqual(image.read_bytes(), bytes(8 * 1024 * 1024))
            self.assertEqual((fw / "system/original file").read_bytes(), b"system")
            self.assertTrue((fw / "system/link").is_symlink())
            drives = s24.retail_drives(root / "out")
            self.assertEqual(len(drives), 40)
            self.assertEqual(sum("snapshot=on" in arg for arg in drives), 10)
            self.assertEqual(sum("serial=op-" in arg for arg in drives), 10)
            manifest = root / "out/manifest.json"
            bad = json.loads(manifest.read_text())
            bad[0]["serial"] = "root"
            manifest.write_text(json.dumps(bad))
            with self.assertRaises(ValueError):
                s24.retail_drives(root / "out")

    def test_sizes_and_corrupt_superblocks_are_rejected(self):
        self.assertEqual(retail.capacity("2g"), 2 * 1024**3)
        for value in ("0", "-1g", "1m", "8388609", "2g,if=virtio"):
            with self.assertRaises(ValueError):
                retail.capacity(value)
        with tempfile.TemporaryDirectory() as tmp:
            image = Path(tmp, "zero")
            image.write_bytes(bytes(65536 + 8192))
            with self.assertRaises(ValueError):
                retail.check_superblock(image)

    def test_guest_refuses_missing_duplicate_or_mounted_serial(self):
        script = (REPO / "tools/build/retail-storage-guest.sh").read_text()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bindir = root / "bin"
            bindir.mkdir()
            commands = {
                "kldload": "exit 0",
                "sysctl": "echo vtbd0 vtbd1",
                "diskinfo": 'case "$SCENARIO:$2" in missing:*) echo root;; duplicate:*) echo op-da0x4.crypt;; mounted:/dev/vtbd0|partitioned:/dev/vtbd0) echo op-da0x4.crypt;; *) echo other;; esac',
                "gpart": '[ "$SCENARIO" = partitioned ]',
                "mount": "echo '/dev/vtbd0p2 / ufs rw 1 1'",
                "glabel": 'echo BAD-MUTATION; exit 99',
            }
            for name, body in commands.items():
                path = bindir / name
                path.write_text("#!/bin/sh\n" + body + "\n")
                path.chmod(0o755)
            hook = root / "guest.sh"
            hook.write_text(script)
            for scenario, message in (("missing", "missing private"), ("duplicate", "duplicate serial"),
                                      ("mounted", "refusing mounted"), ("partitioned", "refusing partitioned")):
                result = subprocess.run(["sh", str(hook)], capture_output=True, text=True,
                                        env=dict(os.environ, PATH=str(bindir)+":"+os.environ["PATH"],
                                                 SCENARIO=scenario))
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(message, result.stderr)
                self.assertNotIn("BAD-MUTATION", result.stdout)
        subprocess.run(["sh", "-n", str(REPO / "tools/build/retail-storage-guest.sh")], check=True)


if __name__ == "__main__":
    unittest.main()
