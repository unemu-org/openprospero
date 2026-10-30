"""Policy validation, marker encoding, firmware pinning and drift (no private inputs)."""
from pathlib import Path
import re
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
    def test_user_policy_matches_complete_numbered_retail_fixture(self):
        fixture = REPO / 'tests/experiments/s27_regmgr_user_template.expected'
        lines = fixture.read_text().splitlines()
        self.assertEqual([int(re.search(r' seq (\d+)', line)[1]) for line in lines],
                         list(range(1, 226)))
        self.assertEqual(lines[-1], 'ut seq 225 end keys 222 records 225 calls 888 skipped 0 expected 888')
        policies = {k['id']: k for k in R.from_repo(REPO)['keys'] if k['user']}
        self.assertEqual(len(policies), 216 * 16)
        consumed = set()
        for line in lines:
            f = line.split()
            if 'id' not in f:
                continue
            ident = int(f[f.index('id') + 1], 16)
            if ident & 0xffff0000 != 0x07800000:
                continue
            typ, size = int(f[f.index('t') + 1]), int(f[f.index('n') + 1])
            left = f[f.index('l1') + 1].split('/')
            right = f[f.index('r1') + 1].split('/')
            self.assertEqual(left, f[f.index('l2') + 1].split('/'))
            self.assertEqual(right, f[f.index('r2') + 1].split('/'))
            self.assertEqual(left[:4], ['1', '00000000', '0', '7'])
            self.assertEqual(right[:5], ['0', '0', '0', '00000000', '1f'])
            self.assertEqual(left[4:], right[5:])
            self.assertEqual(f[-1], '1/1/1/1')
            shape = int(left[5], 16)
            if typ == 0:
                expected = int(left[6], 16).to_bytes(4, 'little')
            elif shape & 1:
                expected = bytes(size)
            elif shape & 2:
                expected = (b'\1' if typ == 1 else b'\1\0\x10\1').ljust(size, b'\0')
            else:
                self.fail(f'unclassified byte template {ident:x} must stay OPEN')
            for slot in range(16):
                key = policies[ident + slot * 0x10000]
                self.assertEqual((key['type'], key['size'], key['initial']), (typ, size, expected))
                self.assertEqual(key['fixture'], f'tests/experiments/s27_regmgr_user_template.expected#seq={f[2]}')
                self.assertEqual(key['current'], None if key['marker'] else expected)
                consumed.add(key['id'])
        self.assertEqual(consumed, set(policies))
        self.assertEqual(sum(k['size'] for k in policies.values()), 63520)

    def test_user_expansion_provenance_duplicates_and_storage_bounds(self):
        text = BASE.replace('"0x1234"', '"0x07800100"') + '''slots = 16
current = "unavailable"
current_source = "assumed: fresh current unknown"
fixture = "tests/experiments/s27_regmgr_user_template.expected#seq=4"
'''
        p = R.load(text, 'ps4-11.00')
        self.assertEqual([k['id'] for k in p['keys']], [0x07800100 + n * 0x10000 for n in range(16)])
        for bad in (text.replace('slots = 16', 'slots = 17'),
                    text.replace('slots = 16', 'slots = true'),
                    text.replace('0x07800100', '0x07810100'),
                    text.replace('0x07800100', '0x07800000'),
                    text.replace('current_source = "assumed: fresh current unknown"\n', ''),
                    text.replace('fixture = "tests/experiments/s27_regmgr_user_template.expected#seq=4"\n', ''),
                    text.replace('#seq=4', '#seq=0'),
                    text.replace('#seq=4', '#seq=4*/'),
                    BASE + 'current = "unavailable"\n'):
            with self.subTest(text=bad), self.assertRaises(ContractError):
                R.load(bad, 'ps4-11.00')
        explicit = BASE[BASE.index('[[key]]'):].replace('0x1234', '0x07810100')
        with self.assertRaisesRegex(ContractError, 'duplicate ID'):
            R.load(text + explicit, 'ps4-11.00')
        large = text.replace('"int"', '"bin"').replace('size = 4', 'size = 1024')
        large = large.replace('"marker"', '""')
        rest = large[large.index('[[key]]'):]
        with self.assertRaisesRegex(ContractError, 'overlay exceeds'):
            R.load(large + ''.join(rest.replace('0x07800100', f'0x07800{i}00') for i in range(2, 6)),
                   'ps4-11.00')
        fields = text[text.index('[[key]]'):]
        with self.assertRaisesRegex(ContractError, 'expanded policy exceeds'):
            R.load('firmware = "ps4-11.00"\nsource_module = "bound test"\n' +
                   ''.join(fields.replace('0x07800100', f'0x0780{i:04x}')
                           for i in range(1, 514)), 'ps4-11.00')

    def test_repository_and_markers(self):
        p = R.from_repo(REPO)
        # The original constant-only survey plus the explicitly admitted 16 slots.
        companion = {0x64800100 + slot * 0x10000 + field * 0x100: (kind, size)
                     for slot in range(16)
                     for field, kind, size in ((0, 1, 17), (1, 2, 6), (2, 2, 8))}
        self.assertEqual(len(p["keys"]), 628 + len(companion) + 216 * 16)
        self.assertEqual({k["id"]: (k["type"], k["size"]) for k in p["keys"]
                          if k["id"] in companion}, companion)
        self.assertEqual((REPO / R.HEADER).read_text(), R.gen(p))
        for k in p["keys"]:
            self.assertEqual(len(k["initial"]), k["size"])
            if k["current"] is not None:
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
            if k['user']:
                # USER marker initials deliberately have no invented current.
                self.assertEqual(k['current'] is None, k['marker'])
                self.assertTrue(k['current_source'].startswith('assumed: '))
                continue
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
