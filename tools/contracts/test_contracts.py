#!/usr/bin/env python3
"""Tests of tools/contracts (op-5xv.1). Unit tests use DictReader (in memory); the git path is
tested against the real orbdata at the lock commit and skipped when $ORBDATA is absent.

  python3 tools/contracts/test_contracts.py
"""
import builtins
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import contracts as C  # noqa: E402

LOCK = "f35563c2bf5ff4bf8baf0e474a01c445674bab7f"
KJ = "measured/ps4/libkernel/kernel.json"
CORE = "measured/ps4/libkernel/core.json"
STRUCTS = "measured/ps4/libkernel/structures.json"


NID1 = "oneNIDaaaaa"  # 11 characters, as a NID
NID2 = "twoNIDaaaaa"
NID0 = "emptyNIDaaa"
SNID = "structNIDaa"


def orbdata():
    kernel = {"kernel": {"stubs": {"found": [
        {"address": "0x28b0", "nids": ["exitNID"], "nr": 1},
        {"address": "0x9f0", "nr": 73},
        {"address": "0x1d50", "nr": 596},
        {"address": "0x5000", "nr": 454},
        {"address": "0x5000", "nr": 455},
    ], "count": 5}}}
    core = {"functions": {
        NID1: {"syscalls": [{"nr": 73}]},
        NID2: {"syscalls": [{"nr": 73}, {"nr": 74}]},
        NID0: {"syscalls": []},
    }}
    structs = {"structures": {
        f"libkernel:{SNID}:arg2": {
            "from": {"arg": 2, "function_nid": SNID},
            "access_extent": {"bytes": 16},
            "accesses": [{"offset": 0, "width": 8}, {"offset": 8, "width": 8}],
        },
        "libkernel:noextentNID:arg0": {"from": {"arg": 0, "function_nid": "noextentNID"},
                                       "accesses": [{"offset": 0, "width": 8}]},
        "libkernel:wrongfromNI:arg1": {"from": {"arg": 2, "function_nid": "wrongfromNI"},
                                       "access_extent": {"bytes": 8},
                                       "accesses": [{"offset": 0, "width": 8}]},
    }}
    return C.DictReader({KJ: json.dumps(kernel).encode(), CORE: json.dumps(core).encode(),
                         STRUCTS: json.dumps(structs).encode()}, LOCK)


def fact(sel, path=KJ, commit=LOCK[:12]):
    return f"orbdata@{commit}:{path}#{sel}"


FREEBSD_MASTER = """\
; FreeBSD
0\tAUE_NULL\tSYSMUX {
\t\tint syscall(
\t\t    int number
\t\t);
\t}
1\tAUE_EXIT\tSTD|CAPENABLED|NORETURN {
\t\tvoid _exit(
\t\t    int rval
\t\t);
\t}
4\tAUE_WRITE\tSTD|CAPENABLED {
\t\tssize_t write(
\t\t    int fd
\t\t);
\t}
8\tAUE_NULL\tOBSOL\told_creat
9\tAUE_NULL\tUNIMPL\tnosys
10\tAUE_NULL\tRESERVED\tnosys
11\tAUE_NULL\tSTD|NOSTD {
\t\tint nostd(void);
\t}
73\tAUE_MUNMAP\tSTD|CAPENABLED {
\t\tint munmap(
\t\t    _In_ void *addr,
\t\t    size_t len
\t\t);
\t}
188\tAUE_STAT\tCOMPAT11 {
\t\tint stat(
\t\t    _In_z_ const char *path
\t\t);
\t}
"""


def rec(nr, cls="sony", **kw):
    r = {"nr": nr, "name": kw.pop("name", f"call{nr}"), "fact": kw.pop("fact", "read:x@1#0x1"),
         "class": cls, "status": "partial", "test": "tests/orbis/run.py"}
    if cls != "freebsd" and "proto" not in kw:
        r["proto"] = f"int call{nr}(void);"
    r.update(kw)
    return r


class Facts(unittest.TestCase):
    def setUp(self):
        self.r = orbdata()

    def ok(self, nr, f):
        C.check_syscall_fact({"nr": nr, "fact": f}, self.r, LOCK)

    def bad(self, nr, f, text):
        with self.assertRaises(C.ContractError) as e:
            self.ok(nr, f)
        self.assertIn(text, str(e.exception))

    def test_stub_and_export(self):
        self.ok(1, fact("kernel.stubs.found[address=0x28b0]"))
        self.ok(596, fact("kernel.stubs.found[address=0x1d50]"))
        self.ok(73, fact(f"functions.{NID1}", CORE))
        self.ok(73, "read:libkernel.sprx@11.00#0x1d50")

    def test_wrong_number(self):
        self.bad(4, fact("kernel.stubs.found[address=0x28b0]"), "names [1]")

    def test_export_with_two_syscalls(self):
        self.bad(73, fact(f"functions.{NID2}", CORE), "names [73, 74]")

    def test_export_with_no_syscall(self):
        self.bad(73, fact(f"functions.{NID0}", CORE), "reaches no syscall")

    def test_wrong_commit(self):
        self.bad(1, fact("kernel.stubs.found[address=0x28b0]", commit="e00305260c5f"),
                 "is not the lock")

    def test_missing_path_and_selector(self):
        self.bad(1, fact("kernel.stubs.found[address=0x28b0]",
                         path="measured/ps4/nolib/kernel.json"), "has no file")
        self.bad(1, fact("kernel.stubs.found[address=0x1]"), "0 elements match")

    def test_multi_match(self):
        self.bad(454, fact("kernel.stubs.found[address=0x5000]"), "2 elements match")

    def test_only_two_forms(self):
        # The checked key itself, a scalar target, another file, another key.
        self.bad(1, fact("kernel.stubs.found[nr=1]"), "neither a stub")
        self.bad(1, fact("kernel.stubs.count"), "neither a stub")
        self.bad(1, fact("kernel.stubs.found[address=0x28b0]", path=STRUCTS), "neither a stub")
        self.bad(1, fact("kernel"), "neither a stub")

    def test_scalar_target_is_named(self):
        with self.assertRaises(C.ContractError) as e:
            C.resolve(fact("kernel.stubs.count"), self.r, LOCK)
        self.assertIn("not a record", str(e.exception))

    def test_unparsable(self):
        self.bad(1, "orbdata:nothing", "cannot parse")


class Structs(unittest.TestCase):
    ST = {"name": "s", "size": 16, "header": "compat/x/x.h",
          "fact": fact(f"structures.libkernel:{SNID}:arg2", STRUCTS),
          "field": [{"name": "a", "offset": 0, "size": 8}, {"name": "b", "offset": 8, "size": 8}]}

    def bad(self, st, f, text):
        with self.assertRaises(C.ContractError) as e:
            C.check_struct_fact(st, f, orbdata(), LOCK)
        self.assertIn(text, str(e.exception))

    def test_fact_fits(self):
        C.check_struct_fact(self.ST, self.ST["fact"], orbdata(), LOCK)

    def test_extent_past_size(self):
        self.bad(dict(self.ST, size=12), self.ST["fact"], "accesses 16 bytes")

    def test_not_a_structures_record(self):
        self.bad(self.ST, fact("kernel.stubs.found[address=0x28b0]"), "not a structures.json")
        self.bad(self.ST, fact("kernel", KJ), "not a structures.json")
        self.bad(self.ST, fact(f"structures.libc:{SNID}:arg2", STRUCTS), "not of")

    def test_identity(self):
        self.bad(self.ST, fact("structures.libkernel:wrongfromNI:arg1", STRUCTS), "not of")

    def test_no_extent(self):
        self.bad(self.ST, fact("structures.libkernel:noextentNID:arg0", STRUCTS),
                 "no access extent")

    def test_fields(self):
        for fields in ([{"name": "a", "offset": 12, "size": 8}],
                       [{"name": "a", "offset": 0, "size": 8}, {"name": "a", "offset": 8, "size": 4}],
                       [{"name": "a", "offset": 0, "size": 8}, {"name": "b", "offset": 4, "size": 4}],
                       [{"name": "a", "offset": "0", "size": 8}]):
            with self.assertRaises(C.ContractError, msg=fields):
                C.check_structs([dict(self.ST, field=fields)])


def clang():
    for c in ("clang", "/opt/homebrew/opt/llvm@21/bin/clang", "/opt/homebrew/opt/llvm/bin/clang"):
        if shutil.which(c):
            return shutil.which(c)
    return None


class Layout(unittest.TestCase):
    DEF = """#include <stdint.h>
#define __offsetof(t, m) __builtin_offsetof(t, m)
struct seg { uint64_t addr; uint32_t size; uint32_t prot; };
struct s { uint64_t size; char name[256]; uint32_t handle; uint32_t pad;
           struct seg segs[2]; };
"""
    ST = {"name": "s", "size": 0x130, "align": 8, "header": "compat/x/x.h", "fact": "read:x@1#0x1",
          "field": [{"name": "handle", "offset": 0x108, "size": 4},
                    {"name": "segs", "offset": 0x110, "size": 0x20}]}

    def compile(self, st):
        cc = clang()
        if cc is None:
            self.skipTest("no clang")
        with tempfile.TemporaryDirectory() as d:
            with open(os.path.join(d, "t.c"), "w") as f:
                f.write(self.DEF + C.gen_layout("compat/x/x.h", [st]))
            return subprocess.run([cc, "-target", "x86_64-unknown-freebsd14", "-ffreestanding",
                                   "-fsyntax-only", "-std=c11", os.path.join(d, "t.c")],
                                  capture_output=True, text=True)

    def test_asserts_hold(self):
        r = self.compile(self.ST)
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_wrong_offset_fails_to_compile(self):
        st = dict(self.ST, field=[{"name": "handle", "offset": 0x10c, "size": 4}])
        r = self.compile(st)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("s.handle: offset", r.stderr)

    def test_wrong_size_fails_to_compile(self):
        r = self.compile(dict(self.ST, size=0x138))
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("s: size", r.stderr)


class Master(unittest.TestCase):
    def setUp(self):
        self.fb = C.parse_master(FREEBSD_MASTER)

    def test_golden(self):
        records = [rec(1, "freebsd", freebsd="_exit"),
                   rec(73, "adapter", proto="int orbis_munmap(_In_ void *addr, size_t len);",
                       overrides_freebsd=True, override_reason="test")]
        text = C.gen_master(records, self.fb)
        body = text[len(C.HEADER):]
        self.assertEqual(body, """\
0\tAUE_NULL\tUNIMPL\tnosys
; freebsd read:x@1#0x1
1\tAUE_EXIT\tNOPROTO|NORETURN {
\t\tvoid _exit(
\t\t    int rval
\t\t);
\t}
2-72\tAUE_NULL\tUNIMPL\tnosys
; adapter read:x@1#0x1
73\tAUE_MUNMAP\tSTD {
\t\tint orbis_munmap(
\t\t    _In_ void *addr,
\t\t    size_t len
\t\t);
\t}
74-1023\tAUE_NULL\tUNIMPL\tnosys
""")

    def test_edges(self):
        text = C.gen_master([rec(0), rec(1022), rec(1023)], self.fb)
        n = C.normalized(text)
        self.assertEqual(n[0][1], ["STD"])
        self.assertEqual(n[1][1], ["UNIMPL"])
        self.assertEqual(n[1021][1], ["UNIMPL"])
        self.assertEqual(n[1023][1], ["STD"])
        self.assertIn("1-1021\tAUE_NULL\tUNIMPL\tnosys", text)

    def test_compat_is_refused(self):
        with self.assertRaises(C.ContractError) as e:
            C.gen_master([rec(188, "freebsd", name="stat")], self.fb)
        self.assertIn("op-5xv.2", str(e.exception))

    def test_other_flags_are_refused(self):
        for nr, name in ((0, "syscall"), (8, "old_creat"), (9, "nosys"), (10, "nosys"),
                         (11, "nostd")):
            with self.assertRaises(C.ContractError, msg=nr) as e:
                C.gen_master([rec(nr, "freebsd", name=name)], self.fb)
            self.assertIn("only STD", str(e.exception))

    def test_override_of_a_live_entry(self):
        with self.assertRaises(C.ContractError) as e:
            C.gen_master([rec(73, "adapter")], self.fb)
        self.assertIn("overrides_freebsd", str(e.exception))
        C.gen_master([rec(73, "adapter", overrides_freebsd=True, override_reason="r")], self.fb)
        C.gen_master([rec(188, "adapter")], self.fb)  # COMPAT11: not a live STD entry
        with self.assertRaises(C.ContractError):
            C.check_records([rec(73, "adapter", overrides_freebsd=True)])

    def test_name_mismatch(self):
        with self.assertRaises(C.ContractError):
            C.gen_master([rec(1, "freebsd", name="exit")], self.fb)

    def test_contract_rules(self):
        no_proto = rec(4)
        del no_proto["proto"]
        for bad in ([rec(4), rec(4)], [rec(4, "freebsd", proto="x")], [no_proto],
                    [rec(4, test="tests/no/such/file")], [rec(4, test="tools/check.sh")],
                    [rec(4, test="tests/../tools/check.sh")], [rec(4, status="done")],
                    [rec(1024)], [dict(rec(4), nr="4")], [rec(4, unknown=1)], [rec(4, proto=3)],
                    ["not a table"]):
            with self.assertRaises(C.ContractError, msg=bad):
                C.check_records(bad)

    def test_hand_edit_is_drift(self):
        records = [rec(73, "adapter", overrides_freebsd=True, override_reason="r")]
        text = C.gen_master(records, self.fb)
        edited = text.replace("int call73(void);", "int call73(int x);")
        self.assertNotEqual(C.normalized(text), C.normalized(edited))


class Round3(unittest.TestCase):
    """Validation gaps the reviewer measured with ty.py (review round 2), one test per item."""
    BASE = dict(name="s", header="compat/sce/x.h", size=16, fact="read:a@b#0x1")

    def refused(self, fn, text):
        with self.assertRaises(C.ContractError) as e:
            fn()
        self.assertIn(text, str(e.exception))

    def test_1_keys_and_integers(self):
        self.refused(lambda: C.check_structs([dict(self.BASE, algin=4)]), "unknown key algin")
        self.refused(lambda: C.check_structs([dict(self.BASE, field=[
            dict(name="a", offset=0, size=4, ofset=8)])]), "exactly name, offset and size")
        for bad in (dict(size=True), dict(size=0), dict(align=False), dict(align=0)):
            self.refused(lambda: C.check_structs([dict(self.BASE, **bad)]), "positive integers")
        for f in (dict(name="a", offset=True, size=4), dict(name="a", offset=-1, size=4),
                  dict(name="a", offset=0, size=0), dict(name="a", offset=0, size=True)):
            self.refused(lambda: C.check_structs([dict(self.BASE, field=[f])]), "malformed field")

    def test_2_identifiers_and_audit(self):
        inj = 'a, b) == 0, "x"); int z; _Static_assert(1'
        self.refused(lambda: C.check_structs([dict(self.BASE, field=[
            dict(name=inj, offset=0, size=4)])]), "malformed field")
        self.refused(lambda: C.check_structs([dict(self.BASE, name="s x")]), "C identifier")
        self.refused(lambda: C.check_records([rec(4, name="")]), "C identifier")
        self.refused(lambda: C.check_records([rec(4, name="a b")]), "C identifier")
        self.refused(lambda: C.check_records([rec(4, audit="AUE_X\tNOPROTO")]), "is not AUE_*")
        C.check_records([rec(4, audit="AUE_OPEN_RWTC")])

    def test_3_proto_is_one_prototype(self):
        for bad in ("int x(void);\n597\tAUE_NULL\tSTD { int evil(void); }",
                    "int x(void);\tAUE_NULL", "int x(void); int y(void);", "int x(void) { }",
                    "int x(int a, );", "int x((int a);", "int x(void)", "x(void);"):
            self.refused(lambda: C.check_records([rec(4, proto=bad)]), "proto")
        self.assertEqual(C.format_proto("int x(void);", 4), ["\t\tint x(void);"])
        self.assertEqual(C.format_proto("void *x(_In_reads_(n) const int *a, size_t n);", 4),
                         ["\t\tvoid *x(", "\t\t    _In_reads_(n) const int *a,",
                          "\t\t    size_t n", "\t\t);"])

    def test_4_header_under_kernel_sys(self):
        for h in ("../../../../tmp/evil.h", "/tmp/evil.h", "compat/../../x.h", "compat/x.c",
                  "compat/x y.h"):
            self.refused(lambda: C.check_structs([dict(self.BASE, header=h)]), "header")

    def test_5_facts_are_one_line(self):
        evil = "read:a\n597\tAUE_NULL\tSTD { int evil(void); }\n;@11.00#0x1"
        self.refused(lambda: C.check_records([rec(596, fact=evil)]), "newline or NUL")
        for f in ("read:a b@11.00#0x1", "read:a@1#0x1\n", "read:a@b@c#0x1",
                  "orbdata@f35563c2bf5f:a b.json#x", "orbdata@f35563c2bf5f:a.json#x y",
                  "read:a@b#0x1\0"):
            self.refused(lambda: C.parse_fact(f), "fact")
        self.refused(lambda: C.check_structs([dict(self.BASE, fact=["read:a\n@b#0x1"])]), "fact")

    def test_6_override_pairs_and_liveness(self):
        fb = C.parse_master(FREEBSD_MASTER)
        for bad in (rec(73, "adapter", override_reason="r"),
                    rec(73, "adapter", overrides_freebsd=False, override_reason="r"),
                    rec(73, "adapter", overrides_freebsd=True, override_reason=" "),
                    rec(73, "adapter", overrides_freebsd=True, override_reason="a\nb")):
            self.refused(lambda: C.check_records([bad]), "go together")
        # 188 is COMPAT11 and 599 has no entry: an override there is refused.
        for nr in (188, 599):
            self.refused(lambda: C.gen_master([rec(nr, "adapter", overrides_freebsd=True,
                                                   override_reason="r")], fb), "no live STD")


class Lock(unittest.TestCase):
    def test_lock_must_be_a_full_commit(self):
        for text in ('orbdata = "f35563c2bf5f"\n', 'orbdata = "F35563C2BF5FF4BF8BAF0E474A01C445674BAB7F"\n',
                     'other = 1\n'):
            with tempfile.TemporaryDirectory() as d:
                os.makedirs(os.path.join(d, "contracts"))
                with open(os.path.join(d, "contracts", "orbdata.lock"), "w") as f:
                    f.write(text)
                with self.assertRaises(C.ContractError, msg=text):
                    C.read_lock(d)


def sysent_repo(d):
    """A copy of what check_sysent reads: tools/build/sysent.sh, tools/pins and the
    personality's directory."""
    for sub in ("tools/build", "kernel/sys/compat/orbis"):
        os.makedirs(os.path.join(d, sub))
    shutil.copy(os.path.join(C.REPO, "tools/build/sysent.sh"), os.path.join(d, "tools/build"))
    shutil.copy(os.path.join(C.REPO, "tools/pins"), os.path.join(d, "tools"))
    src = os.path.join(C.REPO, "kernel/sys/compat/orbis")
    for n in os.listdir(src):
        shutil.copy(os.path.join(src, n), os.path.join(d, "kernel/sys/compat/orbis"))
    with open(os.path.join(src, "syscalls.master")) as f:
        return f.read()


@unittest.skipUnless(os.path.isdir(os.environ.get("FREEBSD_SRC", os.path.expanduser(
    "~/src/orbkit-dev/freebsd-src"))), "no FreeBSD checkout")
class Sysent(unittest.TestCase):
    def test_committed_tables_match(self):
        with tempfile.TemporaryDirectory() as d:
            C.check_sysent(d, sysent_repo(d))

    def test_sysent_failure_is_named(self):
        with tempfile.TemporaryDirectory() as d:
            master = sysent_repo(d)
            old = os.environ.get("LUA")
            os.environ["LUA"] = "/nonexistent/lua"
            try:
                with self.assertRaises(C.ContractError) as e:
                    C.check_sysent(d, master)
            finally:
                if old is None:
                    del os.environ["LUA"]
                else:
                    os.environ["LUA"] = old
            self.assertIn("sysent.sh failed", str(e.exception))

    def test_stale_generated_file(self):
        with tempfile.TemporaryDirectory() as d:
            master = sysent_repo(d)
            with open(os.path.join(d, "kernel/sys/compat/orbis/orbis_old.c"), "w") as f:
                f.write("/*\n * DO NOT EDIT-- this file is automatically @generated.\n */\n")
            with self.assertRaises(C.ContractError) as e:
                C.check_sysent(d, master)
            self.assertIn("orbis_old.c", str(e.exception))


class Repo(unittest.TestCase):
    """The committed contracts against the committed generated files, without orbdata."""

    def test_master_is_generated(self):
        inp = C.Inputs(C.REPO, orbdata(), None, LOCK)
        fb_text = subprocess.run(["git", "-C", os.environ.get("FREEBSD_SRC", os.path.expanduser(
            "~/src/orbkit-dev/freebsd-src")), "show",
            f"{C.read_freebsd_pin(C.REPO)}:sys/kern/syscalls.master"],
            capture_output=True).stdout
        if not fb_text:
            self.skipTest("no FreeBSD checkout")
        inp.freebsd = C.DictReader({"sys/kern/syscalls.master": fb_text}, "x", "FreeBSD")
        files = C.generate(inp)
        for path, text in files.items():
            with open(os.path.join(C.REPO, path)) as f:
                self.assertEqual(f.read(), text, path)


ORBDATA = os.environ.get("ORBDATA", os.path.expanduser("~/src/orbkit-dev/orbdata"))


@unittest.skipUnless(os.path.isdir(os.path.join(ORBDATA, ".git")), "no orbdata checkout")
class Git(unittest.TestCase):
    def test_reads_the_lock_commit(self):
        lock = C.read_lock(C.REPO)
        r = C.GitReader(ORBDATA, lock, "orbdata")
        try:
            got = r.read(KJ)
            want = subprocess.run(["git", "-C", ORBDATA, "show", f"{lock}:{KJ}"],
                                  capture_output=True, check=True).stdout
            self.assertEqual(got, want)
            self.assertIn("libkernel", r.list_dir("measured/ps4"))
        finally:
            r.close()

    def test_path_framing(self):
        """nl.py (review round 1): a newline in a path must not become a second request, and the
        stream must stay in step after a refusal and after a non-blob object."""
        lock = C.read_lock(C.REPO)
        r = C.GitReader(ORBDATA, lock, "orbdata")
        try:
            for bad in ("nosuch\nHEAD~5:README.md", "a\0b"):
                with self.assertRaises(C.ContractError) as e:
                    r.read(bad)
                self.assertIn("newline or NUL", str(e.exception))
            with self.assertRaises(C.ContractError) as e:
                r.read("measured")  # a tree
            self.assertIn("has no file", str(e.exception))
            with self.assertRaises(C.ContractError):
                r.read("no/such/file")
            want = subprocess.run(["git", "-C", ORBDATA, "show", f"{lock}:{KJ}"],
                                  capture_output=True, check=True).stdout
            self.assertEqual(r.read(KJ), want)
        finally:
            r.close()

    def test_git_death_is_named(self):
        r = C.GitReader(ORBDATA, C.read_lock(C.REPO), "orbdata")
        r._git.kill()
        r._git.wait()
        with self.assertRaises(C.ContractError) as e:
            r.read(KJ)
        self.assertIn("died", str(e.exception))
        r.close()

    def test_missing_commit_is_named(self):
        with self.assertRaises(C.ContractError) as e:
            C.GitReader(ORBDATA, "0" * 40, "orbdata")
        self.assertIn("is not in", str(e.exception))

    def test_missing_checkout_is_named(self):
        with self.assertRaises(C.ContractError) as e:
            C.GitReader(os.path.join(ORBDATA, "no-such-dir"), "0" * 40, "orbdata")
        self.assertIn("no orbdata checkout", str(e.exception))

    def test_working_copy_does_not_matter(self):
        """The reader opens no path under $ORBDATA (only git runs), and reads <lock>:<path>:
        names/libkernel.yaml has uncommitted changes in the working copy, and the reader gives
        the committed text, not the file on disk. Nothing is written to orbdata."""
        lock = C.read_lock(C.REPO)
        root = os.path.realpath(ORBDATA)
        real_open, real_os_open = builtins.open, os.open

        def guard(path, *a, **k):
            p = os.path.realpath(os.fspath(path)) if isinstance(path, (str, bytes, os.PathLike)) else ""
            if isinstance(p, str) and p.startswith(root):
                raise AssertionError(f"opened {p}")
            return real_open(path, *a, **k)

        def guard_os(path, *a, **k):
            p = os.path.realpath(os.fspath(path))
            if isinstance(p, str) and p.startswith(root):
                raise AssertionError(f"os.open {p}")
            return real_os_open(path, *a, **k)

        r = C.GitReader(ORBDATA, lock, "orbdata")
        builtins.open, os.open = guard, guard_os
        try:
            got = r.read("names/libkernel.yaml")
        finally:
            builtins.open, os.open = real_open, real_os_open
            r.close()
        want = subprocess.run(["git", "-C", ORBDATA, "show", f"{lock}:names/libkernel.yaml"],
                              capture_output=True, check=True).stdout
        self.assertEqual(got, want)
        with open(os.path.join(ORBDATA, "names", "libkernel.yaml"), "rb") as f:
            on_disk = f.read()
        if on_disk == want:
            self.skipTest("the working copy equals the commit; only the open() guard ran")
        self.assertNotEqual(got, on_disk)


if __name__ == "__main__":
    unittest.main()
