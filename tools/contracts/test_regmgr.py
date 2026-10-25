"""Policy validation, marker encoding, firmware pinning and drift (no private inputs)."""
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import regmgr as R
from facts import ContractError

REPO = Path(__file__).resolve().parents[2]
BASE = '''firmware = "ps4-11.00"
source_module = "synthetic test"
[[key]]
id = "0x1234"
name = "test"
type = "int"
size = 4
initial = "marker"
source = "measured"
'''


class Policy(unittest.TestCase):
    def test_repository_and_markers(self):
        p = R.from_repo(REPO)
        # The original constant-only survey plus the explicitly admitted 16 slots.
        companion = {0x64800100 + slot * 0x10000 + field * 0x100: (kind, size)
                     for slot in range(16)
                     for field, kind, size in ((0, 1, 17), (1, 2, 6), (2, 2, 8))}
        self.assertEqual(len(p["keys"]), 628 + len(companion))
        self.assertEqual({k["id"]: (k["type"], k["size"]) for k in p["keys"]
                          if k["id"] in companion}, companion)
        self.assertEqual((REPO / R.HEADER).read_text(), R.gen(p))
        for k in p["keys"]:
            self.assertEqual(len(k["initial"]), k["size"])
            self.assertEqual(len(k["current"]), k["size"])
            if k["id"] in companion:
                self.assertFalse(k["marker"])
                self.assertEqual(k["initial"], bytes(k["size"]))
                self.assertEqual(k["current"], bytes(k["size"]))
                self.assertEqual(k["source"] == "measured", k["type"] == 1)
                if k["type"] == 2:
                    self.assertTrue(k["source"].startswith("assumed: "))
        # Independent of the policy file: an ordinary read never returns a marker, and only
        # the three measured exceptions of the survey have a non-zero current marker key.
        marker = {0: b"\x01\0\x10\x01", 1: b"\x01", 2: b"\x01\0\x10\x01\0\0\x02\x01"}
        nonzero = set()
        for k in p["keys"]:
            m = marker[k["type"]].ljust(k["size"], b"\0")[:k["size"]]
            self.assertNotEqual(k["current"], m, hex(k["id"]))
            if k["initial"] == m and any(k["current"]):
                nonzero.add(k["id"])
        self.assertEqual(nonzero, {0x01010000, 0x01020000, 0x02860200})
        k = R.load(BASE, "ps4-11.00")["keys"][0]
        self.assertEqual((k["initial"], k["current"]), (b"\x01\0\x10\x01", bytes(4)))
        for kind, prefix in (("str", b"\x01"), ("bin", b"\x01\0\x10\x01")):
            k = R.load(BASE.replace('"int"', f'"{kind}"'), "ps4-11.00")["keys"][0]
            self.assertEqual(k["initial"], prefix.ljust(4, b"\0"))
            self.assertEqual(k["current"], bytes(4))

    def test_values_sorting_and_overrides(self):
        extra = BASE[BASE.index("[[key]]"):].replace("0x1234", "0x1")
        p = R.load(BASE.replace('"marker"', '"0xffffffff"') + extra, "ps4-11.00")
        self.assertEqual([k["id"] for k in p["keys"]], [1, 0x1234])
        self.assertEqual(p["keys"][1]["initial"], b"\xff" * 4)
        self.assertEqual(p["keys"][1]["current"], b"\xff" * 4)
        k = R.load(BASE + 'current = "0x10"\n', "ps4-11.00")["keys"][0]
        self.assertEqual(k["current"], b"\x10\0\0\0")
        for kind, initial, expected in (("str", "abc", b"abc\0"), ("bin", "ab01", b"\xab\x01\0\0")):
            text = BASE.replace('"int"', f'"{kind}"').replace('"marker"', f'"{initial}"')
            self.assertEqual(R.load(text, "ps4-11.00")["keys"][0]["initial"], expected)

    def test_bad_inputs(self):
        bad = [BASE + 'other = 1\n', BASE.replace('size = 4', 'size = true'),
               BASE.replace('size = 4', 'size = 0'), BASE.replace('size = 4', 'size = 1025'),
               BASE.replace('size = 4', 'size = 3'), BASE.replace('"int"', '"other"'),
               BASE.replace('"0x1234"', '"0x100000000"'), BASE.replace('"0x1234"', '1234'),
               BASE.replace('"marker"', '"0x100000000"'), BASE.replace('"marker"', 'true'),
               BASE.replace('"marker"', '"123"'), BASE.replace('source = "measured"', 'source = "assumed: "'),
               BASE.replace('"measured"', '"assumed: */"'), BASE.replace('name = "test"\n', ''),
               BASE + BASE[BASE.index('[[key]]'):], BASE.replace('"int"', '"bin"').replace('"marker"', '"f"'),
               BASE.replace('"int"', '"bin"').replace('"marker"', '"0xab"'),
               BASE.replace('"int"', '"bin"').replace('"marker"', '"ab cd"'),
               BASE.replace('"int"', '"bin"').replace('"marker"', '"abcdef01ab"'),
               BASE.replace('"int"', '"str"').replace('"marker"', '"abcd"'),
               BASE.replace('"int"', '"str"').replace('"marker"', '"a\\u0000b"'),
               BASE.replace('"int"', '"str"').replace('"marker"', '"é"'),
               BASE.replace('"int"', '"str"').replace('size = 4', 'size = 1'),
               BASE + 'current = "marker"\n']
        for text in bad:
            with self.subTest(text=text), self.assertRaises(ContractError):
                R.load(text, "ps4-11.00")
        with self.assertRaisesRegex(ContractError, "firmware mismatch"):
            R.load(BASE, "ps4-12.00")

    def test_check_detects_drift_and_build_firmware_mismatch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for path, text in ((R.POLICY, BASE), (R.FIRMWARE, 'firmware = "ps4-11.00"\n'),
                               (R.HEADER, R.gen(R.load(BASE, "ps4-11.00")))):
                target = root / path
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text(text)
            def check():
                return subprocess.run([sys.executable, str(REPO / "tools/contracts/regmgr.py"),
                                       "check", "--repo", tmp], capture_output=True, text=True)
            self.assertEqual(check().returncode, 0)
            (root / R.HEADER).write_text("stale")
            self.assertIn("drift", check().stderr)
            (root / R.FIRMWARE).write_text('firmware = "ps4-12.00"\n')
            self.assertIn("firmware mismatch", check().stderr)


if __name__ == "__main__":
    unittest.main()
