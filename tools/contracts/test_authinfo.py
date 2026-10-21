#!/usr/bin/env python3
"""Tests of the authinfo policy generator (tools/contracts/authinfo.py, op-gf6.5).

  python3 tools/contracts/test_authinfo.py
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import authinfo as A  # noqa: E402
import contracts as C  # noqa: E402
from facts import ContractError  # noqa: E402

ZERO4 = '["0x0", "0x0", "0x0", "0x0"]'
DEFAULT = f'''[default]
authid = "0x0"
caps = {ZERO4}
attrs = {ZERO4}
ptype = 0
source = "assumed: test default"
'''


def binary(path, authid="0x3800000000000010", ptype=2, source="assumed: test",
           caps='["0x4000000000000000", "0x0", "0x0", "0x1"]', attrs=ZERO4, extra=""):
    return f'''
[[binary]]
path = "{path}"
authid = "{authid}"
caps = {caps}
attrs = {attrs}
ptype = {ptype}
source = "{source}"
{extra}'''


class Load(unittest.TestCase):
    def test_repository_policy_loads_and_matches_committed_header(self):
        with open(os.path.join(C.REPO, A.POLICY), encoding="utf-8") as f:
            policy = A.load(f.read())
        with open(os.path.join(C.REPO, A.HEADER), encoding="utf-8") as f:
            self.assertEqual(f.read(), A.gen(policy))
        for path, e in policy["binaries"]:
            self.assertTrue(e[4].startswith(("store:", "assumed: ")), path)

    def test_values_sorted_and_parsed(self):
        p = A.load(DEFAULT + binary("/system/vsh/B.elf") + binary("/system/sys/A.elf", ptype=7))
        self.assertEqual([b[0] for b in p["binaries"]], ["/system/sys/A.elf", "/system/vsh/B.elf"])
        authid, caps, attrs, ptype, source, flags = p["binaries"][0][1]
        self.assertEqual((authid, caps[0], caps[3], attrs, ptype, flags),
                         (0x3800000000000010, 1 << 62, 1, [0] * 4, 7, 0))
        self.assertEqual(p["default"][:4], (0, [0] * 4, [0] * 4, 0))
        self.assertEqual(p["default"][5], 0)

    def test_proc_type_flags(self):
        p = A.load(DEFAULT + binary("/a", extra='proc_type_flags = "0xffffffff"'))
        self.assertEqual(p["binaries"][0][1][5], 0xffffffff)
        p = A.load(DEFAULT + binary("/a", source="store:x.json", extra='proc_type_flags = "0x0"'))
        self.assertEqual(p["binaries"][0][1][5], 0)

    def test_rejects(self):
        bad = {
            "no default": binary("/a"),
            "unknown table": DEFAULT + "[other]\nx = 1\n",
            "unknown key": DEFAULT + binary("/a", extra='note = "x"'),
            "missing key": DEFAULT.replace('ptype = 0\n', ''),
            "duplicate": DEFAULT + binary("/a") + binary("/a"),
            "relative path": DEFAULT + binary("a/b"),
            "dot path": DEFAULT + binary("/a/./b"),
            "dotdot path": DEFAULT + binary("/a/../b"),
            "trailing slash": DEFAULT + binary("/a/"),
            "double slash": DEFAULT + binary("/a//b"),
            "quote in path": DEFAULT + binary('/a\\"b'),
            "space in path": DEFAULT + binary("/a b"),
            "long path": DEFAULT + binary("/" + "a" * 1023),
            "decimal word": DEFAULT + binary("/a", authid="16"),
            "int word": DEFAULT.replace('authid = "0x0"', 'authid = 0'),
            "wide word": DEFAULT + binary("/a", authid="0x1" + "0" * 16),
            "three caps": DEFAULT + binary("/a", caps='["0x0", "0x0", "0x0"]'),
            "five attrs": DEFAULT + binary("/a", attrs='["0x0", "0x0", "0x0", "0x0", "0x0"]'),
            "negative ptype": DEFAULT + binary("/a", ptype=-1),
            "huge ptype": DEFAULT + binary("/a", ptype=1 << 31),
            "bool ptype": DEFAULT + binary("/a", ptype="true"),
            "no source kind": DEFAULT + binary("/a", source="measured"),
            "empty assumption": DEFAULT + binary("/a", source="assumed: "),
            "comment end": DEFAULT + binary("/a", source="assumed: x */ y"),
            "absolute store": DEFAULT + binary("/a", source="store:/etc/x.json"),
            "store dotdot": DEFAULT + binary("/a", source="store:../x.json"),
            "store default": DEFAULT.replace('"assumed: test default"', '"store:x.json"'),
            "fixture outside experiments": DEFAULT + binary(
                "/a", source="fixture:docs/x.expected#A1 587 getpid"),
            "fixture without record": DEFAULT + binary(
                "/a", source="fixture:tests/experiments/x.expected"),
            "syntax": DEFAULT + "[[binary]\n",
            "flags in default": DEFAULT + 'proc_type_flags = "0x10"\n',
            "wide flags": DEFAULT + binary("/a", extra='proc_type_flags = "0x100000000"'),
            "int flags": DEFAULT + binary("/a", extra="proc_type_flags = 16"),
            "flags from store": DEFAULT + binary("/a", source="store:x.json",
                                                 extra='proc_type_flags = "0x10"'),
            "flags from fixture": DEFAULT + binary(
                "/a", source="fixture:tests/experiments/x.expected#A1 587 getpid",
                extra='proc_type_flags = "0x10"'),
        }
        for what, text in bad.items():
            with self.subTest(what=what):
                with self.assertRaises(ContractError):
                    A.load(text)


class Generate(unittest.TestCase):
    def test_header_compiles_and_holds_the_values(self):
        cc = os.environ.get("CC") or shutil.which("clang") or shutil.which("cc")
        if cc is None:
            self.skipTest("no C compiler")
        p = A.load(DEFAULT + binary("/system/sys/A.elf", authid="0xffffffffffffffff",
                                    extra='proc_type_flags = "0x90"'))
        with tempfile.TemporaryDirectory() as tmp:
            hdr = os.path.join(tmp, "policy.h")
            with open(hdr, "w") as f:
                f.write(A.gen(p))
            src = os.path.join(tmp, "t.c")
            with open(src, "w") as f:
                f.write('#include <stdint.h>\n#include <stdio.h>\n#include <stddef.h>\n'
                        'struct sce_authinfo_policy { const char *path; uint64_t authid, '
                        'caps[4], attrs[4]; int ptype; uint32_t proc_type_flags; };\n'
                        '#include "policy.h"\n'
                        'int main(void) { const struct sce_authinfo_policy *e = '
                        '&sce_authinfo_policies[0];\n printf("%d %s %llx %llx %llx %d %d %x %x\\n", '
                        'SCE_AUTHINFO_NPOLICIES, e->path, (unsigned long long)e->authid, '
                        '(unsigned long long)e->caps[0], (unsigned long long)e->caps[3], '
                        'e->ptype, sce_authinfo_default.path == NULL, e->proc_type_flags, '
                        'sce_authinfo_default.proc_type_flags); return 0; }\n')
            exe = os.path.join(tmp, "t")
            subprocess.run([cc, "-std=c11", "-Wall", "-Wextra", "-Werror", src, "-o", exe],
                           check=True, capture_output=True)
            out = subprocess.run([exe], check=True, capture_output=True, text=True).stdout
        self.assertEqual(out.split(), ["1", "/system/sys/A.elf", "ffffffffffffffff",
                                       "4000000000000000", "1", "2", "1", "90", "0"])

    def test_empty_table(self):
        text = A.gen(A.load(DEFAULT))
        self.assertIn("#define\tSCE_AUTHINFO_NPOLICIES\t0", text)
        self.assertIn("sce_authinfo_policies = NULL;", text)

    def test_sources_become_comments(self):
        text = A.gen(A.load(DEFAULT + binary("/a", source="assumed: because")))
        self.assertIn("/* assumed: because */", text)
        self.assertIn("/* assumed: test default */", text)


class Fixture(unittest.TestCase):
    LINES = [
        "<118>sce.authinfo A1 587 getpid rc 0 failed 0 authid 0 caps 2000000000000000 0 0 0 "
        "attrs 0 0 0 0 rest-zero 1 canary a5",
        "<118>sce.authinfo A1 587 pid-1 rc 3 failed 1 authid a5a5a5a5a5a5a5a5 caps a5 a5 a5 a5 "
        "attrs a5 a5 a5 a5 rest-zero 0 canary a5",
        "<118>sce.authinfo A3 610 getpid rc 0 failed 0",
        "<118>sce.authinfo A3 610 pid0 rc 78 failed 1",
    ]

    def run_check(self, caps0="0x2000000000000000", ptype=0, records="A1 587 getpid+A3 610 getpid"):
        text = DEFAULT.replace('caps = ["0x0", "0x0", "0x0", "0x0"]',
                               f'caps = ["{caps0}", "0x0", "0x0", "0x0"]', 1)
        text = text.replace("ptype = 0", f"ptype = {ptype}").replace(
            '"assumed: test default"', f'"fixture:tests/experiments/f.expected#{records}; note"')
        with tempfile.TemporaryDirectory() as repo:
            os.makedirs(os.path.join(repo, "tests", "experiments"))
            with open(os.path.join(repo, "tests", "experiments", "f.expected"), "w") as f:
                f.write("\n".join(self.LINES) + "\n")
            return A.check_fixtures(A.load(text), repo)

    def test_repository_fixtures_hold(self):
        with open(os.path.join(C.REPO, A.POLICY), encoding="utf-8") as f:
            self.assertGreaterEqual(A.check_fixtures(A.load(f.read()), C.REPO), 1)

    def test_match(self):
        self.assertEqual(self.run_check(), 1)

    def test_every_field_must_be_covered(self):
        # A3 alone cannot vouch for fabricated authid/caps, A1 alone not for ptype 42.
        for kw in ({"records": "A3 610 getpid", "caps0": "0x4000000000000000"},
                   {"records": "A3 610 getpid"},
                   {"records": "A1 587 getpid", "ptype": 42},
                   {"records": "A1 587 getpid"}):
            with self.subTest(**kw), self.assertRaises(ContractError):
                self.run_check(**kw)

    def test_mismatches(self):
        for kw in ({"caps0": "0x0"}, {"ptype": 2}, {"records": "A1 587 pid-1"},
                   {"records": "A3 610 pid0"}, {"records": "A1 587 missing"},
                   {"records": "A2 607 x"}):
            with self.subTest(**kw), self.assertRaises(ContractError):
                self.run_check(**kw)


class Store(unittest.TestCase):
    def store(self, tmp, doc, name="m.authinfo.json"):
        with open(os.path.join(tmp, name), "w") as f:
            json.dump(doc, f)

    def doc(self, **over):
        d = {"schema": "ps4-abi-authinfo/1", "source_path": "/system/sys/A.elf",
             "authinfo": {"authid": "0x3800000000000010",
                          "caps": ["0x4000000000000000", "0x0", "0x0", "0x1"],
                          "attrs": ["0x0", "0x0", "0x0", "0x0"]}}
        d.update(over)
        return d

    def policy(self):
        return A.load(DEFAULT + binary("/system/sys/A.elf", source="store:m.authinfo.json") +
                      binary("/system/sys/B.elf"))

    def test_no_store_entries_reads_nothing(self):
        self.assertEqual(A.check_store(A.load(DEFAULT + binary("/a")), "/nonexistent"), 0)

    def test_match(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.store(tmp, self.doc())
            self.assertEqual(A.check_store(self.policy(), tmp), 1)

    def test_missing_store_fails(self):
        with self.assertRaises(ContractError):
            A.check_store(self.policy(), "/nonexistent-store")

    def test_mismatches_fail(self):
        ai = self.doc()["authinfo"]
        for what, doc in {
            "schema": self.doc(schema="x"),
            "path": self.doc(source_path="/other"),
            "authid": self.doc(authinfo=dict(ai, authid="0x1")),
            "caps": self.doc(authinfo=dict(ai, caps=["0x0"] * 4)),
            "attrs": self.doc(authinfo=dict(ai, attrs=["0x0", "0x0", "0x1", "0x0"])),
            "short": self.doc(authinfo=dict(ai, caps=["0x0"] * 3)),
            "no authinfo": self.doc(authinfo=None),
        }.items():
            with self.subTest(what=what), tempfile.TemporaryDirectory() as tmp:
                self.store(tmp, doc)
                with self.assertRaises(ContractError):
                    A.check_store(self.policy(), tmp)
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaises(ContractError):
                A.check_store(self.policy(), tmp)


if __name__ == "__main__":
    unittest.main()
