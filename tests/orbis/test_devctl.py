"""Native devctl policy, runnable contract and guest-probe build checks."""
import fnmatch
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import tempfile
import tomllib
import unittest

import build
import run

REPO = Path(__file__).resolve().parents[2]


class Devctl(unittest.TestCase):
    def test_rule_exposes_only_native_event_device_and_image_disables_devd(self):
        rules = (REPO / "config/devfs.orbis.rules").read_text()
        paths = [shlex.split(line) for line in rules.splitlines()
                 if line.startswith("add path ") and "unhide" in line]
        self.assertEqual([parts for parts in paths if parts[2] == "devctl"],
                         [["add", "path", "devctl", "unhide"]])
        self.assertFalse(any(fnmatch.fnmatchcase("devctl2", parts[2]) for parts in paths))
        self.assertFalse(any("orbis_devctl" in parts[2] for parts in paths))
        image = (REPO / "tools/build/mkimage.sh").read_text()
        rc = re.search(r"add etc/rc.conf 0644 <<'EOT'\n(.*?)\nEOT", image, re.S)
        self.assertIsNotNone(rc)
        self.assertEqual(re.findall(r'^devd_enable="([^"]+)"$', rc[1], re.M), ["NO"])
        service = re.search(r"add etc/rc.conf.d/devd 0644 <<'EOT'\n(.*?)\nEOT", image, re.S)
        self.assertIsNotNone(service)
        self.assertEqual(re.findall(r'^devd_offcmd="([^"]+)"$', service[1], re.M), [":"])
        self.assertIn("single reader", rules)
        self.assertIn("devctl has one reader", rc[1])

    def test_guest_build_and_contract_anchor(self):
        cc = os.environ.get("CC") or shutil.which("clang")
        lld = shutil.which("ld.lld") or "/opt/homebrew/opt/lld/bin/ld.lld"
        with tempfile.TemporaryDirectory(prefix="orbis-devctl-images-") as tmp:
            for name in ("devctl", "devctl_native"):
                native = name.endswith("_native")
                function = build.build_native if native else build.build_image
                function(cc, lld, name, [str(Path(build.IMAGES, source)) for source in
                         ("native_crt.S" if native else "sce_crt.S", name + ".c")], tmp)
        subprocess.run(["sh", "-n", str(REPO / "tests/orbis/devctl_guest.sh")], check=True)
        records = tomllib.loads((REPO / "contracts/orbis/devices.toml").read_text())["device"]
        record = next(r for r in records if r["name"] == "devctl")
        self.assertEqual(record["class"], "freebsd")
        self.assertEqual(record["paths"], ["/dev/devctl"])
        plan = run.make_plan({"self": {"refused": {}}})
        self.assertIn(tuple(record["test"].split("#")), plan.anchors)
        self.assertEqual(run.select_groups(["devctl.c"], plan, []), {"setup", "devctl"})


if __name__ == "__main__":
    unittest.main()
