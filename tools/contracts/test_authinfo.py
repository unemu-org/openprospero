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
    def test_development_launch_requester_contract(self):
        with open(os.path.join(C.REPO, A.POLICY), encoding="utf-8") as f:
            policy = A.load(f.read())
        profiles = dict(policy["binaries"])
        profile = profiles["/lnc_kick/eboot.bin"]
        self.assertEqual(profile[:4], (0, [1 << 62, 0, 0, 0], [0] * 4, 2))
        self.assertEqual(profile[5], 0)
        self.assertTrue(profile[4].startswith("assumed: "))
        self.assertIn("not a retail identity", profile[4])
        self.assertIn("+0x681360", profile[4])
        for path in ("/app0/eboot.bin", "/system_ex/app/TMPS10070/eboot.bin",
                     "/tmp/lnc_kick/eboot.bin", "/lnc_kick/other.bin"):
            self.assertNotIn(path, profiles)
        self.assertEqual(policy["default"][3], 0)
        self.assertFalse(policy["default"][1][0] & (1 << 62))

    def test_repository_policy_loads_and_matches_committed_header(self):
        with open(os.path.join(C.REPO, A.POLICY), encoding="utf-8") as f:
            policy = A.load(f.read())
        with open(os.path.join(C.REPO, A.HEADER), encoding="utf-8") as f:
            self.assertEqual(f.read(), A.gen(policy))
        for path, e in policy["binaries"]:
            self.assertTrue(e[4].startswith(("store:", "fixture:", "assumed: ")), path)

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


class ServiceFixture(unittest.TestCase):
    """Exercise raw-word parsing and mixed measured/assumed fields, including errno 2."""
    SOURCE = ("fixture:tests/experiments/f.expected#SceSysCore.elf pid 38 587+"
              "SceSysCore.elf pid 38 610; assumed: proc_type_flags=0x20 VM preload choice")
    WORDS = [0x3800000000000007, 0x40001c0000000000, 0x800000000000ff00, 0, 0,
             0x4000400080000000, 0x8000000000000000, 0x0800000000000000,
             0xf0000000ffff4000] + [0] * 8
    LINES = (["SceSysCore.elf pid 38 587 rc 0 failed 0"] +
             [f"SceSysCore.elf +0x{i * 8:x} {word:#x}" for i, word in enumerate(WORDS)] +
             ["SceSysCore.elf pid 38 610 rc 2 failed 0"])

    def run_check(self, lines=None, source=None, path="/system/sys/SceSysCore.elf", **over):
        args = dict(authid="0x3800000000000007",
                    caps='["0x40001c0000000000", "0x800000000000ff00", "0x0", "0x0"]',
                    attrs='["0x4000400080000000", "0x8000000000000000", '
                          '"0x800000000000000", "0xf0000000ffff4000"]',
                    source=self.SOURCE if source is None else source,
                    extra='proc_type_flags = "0x20"')
        args.update(over)
        policy = A.load(DEFAULT + binary(path, **args))
        with tempfile.TemporaryDirectory() as repo:
            os.makedirs(os.path.join(repo, "tests", "experiments"))
            with open(os.path.join(repo, "tests", "experiments", "f.expected"), "w") as f:
                f.write("\n".join(self.LINES if lines is None else lines) + "\n")
            return A.check_fixtures(policy, repo)

    def test_match(self):
        self.assertEqual(self.run_check(), 1)

    def test_rejects_mismatched_process_or_pid(self):
        for other in ("SceSysCore.elf pid 39 610", "mini-syscore.elf pid 38 610"):
            with self.subTest(other=other):
                source = self.SOURCE.replace("SceSysCore.elf pid 38 610", other)
                lines = self.LINES + [f"{other} rc 2 failed 0"]
                with self.assertRaisesRegex(ContractError, "same process and pid"):
                    self.run_check(lines=lines, source=source)

    def test_service_process_must_match_binary_path(self):
        with self.assertRaisesRegex(ContractError, "does not match the binary path"):
            self.run_check(path="/mini-syscore.elf")

    def test_shellcore_comm_alias(self):
        lines = [ln.replace("SceSysCore.elf", "SceShellCore") for ln in self.LINES]
        source = self.SOURCE.replace("SceSysCore.elf", "SceShellCore")
        self.assertEqual(self.run_check(lines=lines, source=source,
                                       path="/system/vsh/SceShellCore.elf"), 1)

    def test_service_citation_order(self):
        source = self.SOURCE.replace("SceSysCore.elf pid 38 587+SceSysCore.elf pid 38 610",
                                     "SceSysCore.elf pid 38 610+SceSysCore.elf pid 38 587")
        self.assertEqual(self.run_check(source=source), 1)

    def test_failed_610_citation_is_rejected_even_with_assumption(self):
        lines = [ln.replace("rc 2 failed 0", "rc 2 failed 1") for ln in self.LINES]
        for note in ("", "; assumed: ptype=2 retained compatibility value"):
            with self.subTest(note=note):
                with self.assertRaisesRegex(ContractError, "no successful.*610"):
                    self.run_check(lines=lines, source=self.SOURCE + note)

    def test_mini_syscore_cannot_borrow_syscore_ptype(self):
        with open(os.path.join(C.REPO, A.POLICY), encoding="utf-8") as f:
            policy = A.load(f.read())
        for i, (path, entry) in enumerate(policy["binaries"]):
            if path == "/mini-syscore.elf":
                source = ("fixture:tests/experiments/t2_authinfo_services.expected#"
                          "mini-syscore.elf pid 1 587+SceSysCore.elf pid 38 610; "
                          "assumed: proc_type_flags=0x20 retained VM preload choice")
                policy["binaries"][i] = (path, (*entry[:4], source, entry[5]))
                break
        else:
            self.fail("repository policy has no mini-syscore entry")
        with self.assertRaisesRegex(ContractError, "same process and pid"):
            A.check_fixtures(policy, C.REPO)

    def test_rejects_corrupt_or_incomplete_measurements(self):
        for lines in (
                self.LINES[1:], self.LINES[:-1], self.LINES + self.LINES[:1],
                self.LINES + self.LINES[1:2], self.LINES[:4] + self.LINES[5:],
                [ln.replace("+0x28 0x4000400080000000", "+0x28 0x0") for ln in self.LINES],
                [ln.replace("rc 0 failed 0", "rc 0 failed 1") for ln in self.LINES],
                [ln.replace("rc 2 failed 0", "rc 2 failed 1") for ln in self.LINES],
                [ln.replace("+0x8 0x40001c0000000000", "+0x8 0x10000000000000000")
                 for ln in self.LINES],
                self.LINES + ["SceSysCore.elf +0x88 0x0"]):
            with self.subTest(lines=lines), self.assertRaises(ContractError):
                self.run_check(lines=lines)
        for over in ({"authid": "0x0"}, {"caps": ZERO4}, {"attrs": ZERO4}, {"ptype": 0}):
            with self.subTest(over=over), self.assertRaises(ContractError):
                self.run_check(**over)

    def test_opaque_tail_is_not_policy(self):
        lines = [ln.replace('+0x48 0x0', '+0x48 0x1234') for ln in self.LINES]
        self.assertEqual(self.run_check(lines=lines), 1)

    def test_assumptions_must_name_field_value_and_reason(self):
        for note in ("assumed: flags from VM", "assumed: proc_type_flags=0x10 VM preload",
                     "assumed: proc_type_flags=0x20", "assumed: proc_type_flags=0x20 ; note"):
            with self.subTest(note=note), self.assertRaises(ContractError):
                self.run_check(source=self.SOURCE.split("; ")[0] + "; " + note)

    def test_unmeasured_ptype_requires_explicit_assumption(self):
        source = self.SOURCE.replace("+SceSysCore.elf pid 38 610", "")
        # mini-syscore's actual error case: rc=2 with carry set must not certify ptype=2.
        lines = [ln.replace("rc 2 failed 0", "rc 2 failed 1") for ln in self.LINES]
        with self.assertRaises(ContractError):
            self.run_check(lines=lines, source=source)
        self.assertEqual(self.run_check(lines=lines, source=source +
                                       "; assumed: ptype=2 retained compatibility value"), 1)
        for note in ("; assumed: ptype=0 retained", "; assumed: ptype=2",
                     "; assumed: ptype=2 ; note"):
            with self.subTest(note=note), self.assertRaises(ContractError):
                self.run_check(lines=lines, source=source + note)
        # Even an assumption does not turn a cited failed record into a measurement.
        with self.assertRaises(ContractError):
            self.run_check(lines=lines, source=self.SOURCE + "; assumed: ptype=2 retained")


class DaemonFixture(unittest.TestCase):
    def setUp(self):
        self.fixture = 'tests/experiments/s27_authinfo_daemons.expected'
        with open(os.path.join(C.REPO, self.fixture)) as f:
            self.lines = f.read().splitlines()
        with open(os.path.join(C.REPO, A.POLICY)) as f:
            policy = A.load(f.read())
        self.rows = [(p, e) for p, e in policy['binaries'] if self.fixture + '#' in e[4]]
        self.default = A.load(DEFAULT)['default']

    def check(self, lines=None, rows=None):
        with tempfile.TemporaryDirectory() as repo:
            os.makedirs(os.path.join(repo, 'tests/experiments'))
            with open(os.path.join(repo, self.fixture), 'w') as f:
                f.write('\n'.join(self.lines if lines is None else lines) + '\n')
            return A.check_fixtures({'default': self.default,
                                     'binaries': self.rows if rows is None else rows}, repo)

    def test_complete_rerun_and_title_path_mapping(self):
        expected = {'SceGameLiveStreamin': 'NPXS21000/eboot.bin',
                    'ScePartyDaemon': 'NPXS21002/eboot.bin',
                    'webrtc_daemon.self': 'NPXS21002/webrtc_daemon.self',
                    'SceAvCapture': 'NPXS21003/eboot.bin',
                    'SceVideoCoreServer': 'NPXS21004/eboot.bin',
                    'SceRemotePlay': 'NPXS21006/eboot.bin',
                    'SceMusicCoreServer': 'NPXS21007/eboot.bin',
                    'SceCloudClientDaemo': 'NPXS21010/eboot.bin',
                    'SceSpZeroConf': 'NPXS21016/eboot.bin',
                    'SceSocialScreenMgr': 'NPXS21019/eboot.bin',
                    'SceVoiceAndAgent': 'NPXS21020/eboot.bin'}
        self.assertEqual({e[4].split('#')[1].split()[0]: p.removeprefix('/system/vsh/app/')
                          for p, e in self.rows}, expected)
        self.assertEqual(self.check(), 11)
        for _, entry in self.rows:
            self.assertEqual(entry[3], 2)  # Successful 610, not errno 2.
            self.assertEqual(entry[5], 0)  # 612 is not measured by this probe.

    def test_profiles_preserve_party_cloud_and_helper_differences(self):
        rows = dict(self.rows)
        for title in ('NPXS21002', 'NPXS21010'):
            e = rows[f'/system/vsh/app/{title}/eboot.bin']
            self.assertEqual(e[0], 0x3801000000000013)
            self.assertEqual(e[1], [(1 << 64) - 1, (1 << 64) - 1, 0, 0])
        helper = rows['/system/vsh/app/NPXS21002/webrtc_daemon.self']
        zero = rows['/system/vsh/app/NPXS21016/eboot.bin']
        self.assertEqual((helper[0], zero[0]), (0x3800000010000010, 0x380000001000000e))
        self.assertEqual(helper[1][0], 0x1000007000000000)
        self.assertEqual((helper[2][1], zero[2][1]), (0, 0x8000000000000000))

    def test_rejects_wrong_title_incomplete_appinfo_or_failed_calls(self):
        bad = (
            [x.replace('SceAvCapture pid 44 app+0x18 0xff0000020033',
                       'SceAvCapture pid 44 app+0x18 0xff0000020034') for x in self.lines],
            [x for x in self.lines if not x.startswith('SceAvCapture pid 44 app+0x40 ')],
            self.lines + ['SceAvCapture pid 44 app+0x0 0x160000302'],
            [x.replace('SceAvCapture pid 44 appinfo rc 0 failed 0 len 72',
                       'SceAvCapture pid 44 appinfo rc 0 failed 0 len 64') for x in self.lines],
            [x.replace('SceAvCapture pid 44 610 rc 2 failed 0',
                       'SceAvCapture pid 44 610 rc 2 failed 1') for x in self.lines],
            [x.replace('SceAvCapture pid 44 587 rc 0 failed 0',
                       'SceAvCapture pid 44 587 rc 0 failed 1') for x in self.lines],
            # The dropped Voice records in the superseded run cannot certify a profile.
            [x for x in self.lines if not x.startswith('SceVoiceAndAgent +0x0 ')],
            [x for x in self.lines if not x.startswith('SceVoiceAndAgent pid 54 587 ')],
        )
        for i, lines in enumerate(bad):
            with self.subTest(case=i), self.assertRaises(ContractError):
                self.check(lines=lines)

    def test_title_anchor_is_required_and_cannot_borrow_other_pid(self):
        path = '/system/vsh/app/NPXS21003/eboot.bin'
        e = dict(self.rows)[path]
        for source in (e[4].replace('+SceAvCapture pid 44 appinfo', ''),
                       e[4].replace('SceAvCapture pid 44 appinfo', 'SceAvCapture pid 45 appinfo')):
            with self.subTest(source=source), self.assertRaises(ContractError):
                self.check(rows=[(path, (*e[:4], source, e[5]))])
        helper = dict(self.rows)['/system/vsh/app/NPXS21002/webrtc_daemon.self']
        with self.assertRaisesRegex(ContractError, 'executable path'):
            self.check(rows=[('/system/vsh/app/NPXS21002/another.self', helper)])


class ShellUIFixture(unittest.TestCase):
    def setUp(self):
        with open(os.path.join(C.REPO, A.POLICY), encoding='utf-8') as f:
            self.policy = A.load(f.read())
        self.path = '/system_ex/app/NPXS20001/eboot.bin'
        self.entry = dict(self.policy['binaries'])[self.path]

    def test_measured_words_ptype_and_generated_entry(self):
        self.assertEqual(self.entry[:4], (
            0x380000000000000f, [0x40001c0000000000, 0x850000000000ff00, 0, 0],
            [0x4000400080000000, 0x8000000000000000, 0x0400000000000001,
             0xf0000000ffff4000], 2))
        self.assertEqual(self.entry[5], 0)  # No invented 612 flags.
        self.assertEqual(A.check_fixtures({'default': A.load(DEFAULT)['default'],
                                         'binaries': [(self.path, self.entry)]}, C.REPO), 1)
        # The fixture keeps no nonzero opaque tail word: each is zero or redacted.
        with open(os.path.join(C.REPO, 'tests/experiments/t2_authinfo_shellui.expected')) as f:
            tail = [line.split()[3] for line in f
                    if len(line.split()) == 4 and int(line.split()[2][1:], 16) >= 0x48]
        self.assertEqual(len(tail), 8)
        self.assertEqual(tail.count('redacted'), 2)
        self.assertTrue(all(w in ('0x0', 'redacted') for w in tail))

    def test_redacted_policy_word_is_rejected(self):
        lines = ['x +0x%x %s' % (o, 'redacted' if o == 0x40 else '0x0') for o in range(0, 0x88, 8)]
        with self.assertRaisesRegex(ContractError, 'policy word redacted'):
            A.service_words(lines, 'x', 'r')

    def test_shellui_comm_alias_is_bound_to_full_path(self):
        for path in ('/app0/eboot.bin', '/system_ex/app/NPXS20002/eboot.bin'):
            with self.subTest(path=path), self.assertRaisesRegex(
                    ContractError, 'does not match the binary path'):
                A.check_fixtures({'default': A.load(DEFAULT)['default'],
                                  'binaries': [(path, self.entry)]}, C.REPO)

    def test_shellui_measurement_rejects_policy_drift(self):
        for i, value in ((0, 0), (1, [0]*4), (2, [0]*4), (3, 0)):
            entry = list(self.entry)
            entry[i] = value
            with self.subTest(field=i), self.assertRaises(ContractError):
                A.check_fixtures({'default': A.load(DEFAULT)['default'],
                                  'binaries': [(self.path, tuple(entry))]}, C.REPO)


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
