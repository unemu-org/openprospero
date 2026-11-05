#!/usr/bin/env python3
"""Tests of tools/contracts (op-5xv.1, op-5xv.2). Unit tests use DictReader (in memory); the git path is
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
import facts as F  # noqa: E402

LOCK = "f35563c2bf5ff4bf8baf0e474a01c445674bab7f"
KJ = "measured/ps4/libkernel/kernel.json"
CORE = "measured/ps4/libkernel/core.json"
STRUCTS = "measured/ps4/libkernel/structures.json"


NID1 = "oneNIDaaaaa"  # 11 characters, as a NID
NID2 = "twoNIDaaaaa"
NID0 = "emptyNIDaaa"
SNID = "structNIDaa"
MNID = "memsetNIDaa"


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
    structs["structures"][f"libkernel:{MNID}:arg0"] = {
        "from": {"arg": 0, "function_nid": MNID}, "access_extent": {"bytes": 64},
        "accesses": [{"offset": 0, "width": 32, "zero": True},
                     {"offset": 32, "width": 32, "zero": True}]}
    names = {"names": {SNID: "sceStructAccessor", MNID: "sceMemsetFunction"}}
    return C.DictReader({KJ: json.dumps(kernel).encode(), CORE: json.dumps(core).encode(),
                         STRUCTS: json.dumps(structs).encode(),
                         F.KNOWN_NAMES: json.dumps(names).encode()}, LOCK)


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
189\tAUE_FSTAT\tCOMPAT11|CAPENABLED|NORETURN {
\t\tint fstat(
\t\t    int fd
\t\t);
\t}
400\tAUE_SEMCLOSE\tNOSTD {
\t\tint ksem_close(
\t\t    semid_t id
\t\t);
\t}
"""


class FakeEnv:
    """Env for unit tests: what live COMPATn and NOSTD entries need, given directly."""

    def __init__(self, compat_set="native", options=("COMPAT_FREEBSD11",), depends=("sem",),
                 static=()):
        self._compat, self._options = compat_set, set(options)
        self._depends, self._static = set(depends), set(static)

    def compat_set(self):
        return self._compat

    def options(self):
        return self._options

    def module_depends(self):
        return self._depends

    def visibility(self, module, func):
        return "static" if func in self._static else "extern"


ENV = FakeEnv()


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


FREEBSD_SYS = os.path.join(os.environ.get("FREEBSD_SRC", os.path.expanduser(
    "~/src/orbkit-dev/freebsd-src")), "sys")


@unittest.skipUnless(os.path.isdir(FREEBSD_SYS), "no FreeBSD checkout")
class RealLayouts(unittest.TestCase):
    """The generated layout headers against the real definitions: the personality's headers in
    kernel/sys and FreeBSD's own types, compiled as the kernel sees them (-D_KERNEL, FreeBSD's
    sys/ and machine/ headers). Positive: the committed headers compile. Negative: one number
    changed in the contract fails to compile, and the message names the fact."""

    def setUp(self):
        self.cc = clang()
        if self.cc is None:
            self.skipTest("no clang")
        self.inp = C.Inputs(C.REPO, orbdata(), None, LOCK)
        self.tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.tmp)
        os.symlink(os.path.join(FREEBSD_SYS, "amd64", "include"), os.path.join(self.tmp, "machine"))
        os.symlink(os.path.join(FREEBSD_SYS, "x86", "include"), os.path.join(self.tmp, "x86"))

    def compile(self, text, overlay=None):
        over = os.path.join(self.tmp, "over")
        if overlay:
            for rel, body in overlay.items():
                os.makedirs(os.path.dirname(os.path.join(over, rel)), exist_ok=True)
                with open(os.path.join(over, rel), "w") as f:
                    f.write(body)
        src = os.path.join(self.tmp, "t.c")
        with open(src, "w") as f:
            f.write(text)
        return subprocess.run([self.cc, "-target", "x86_64-unknown-freebsd15", "-ffreestanding",
                               "-fsyntax-only", "-std=gnu11", "-nostdinc", "-D_KERNEL",
                               "-I", over, "-I", self.tmp, "-I", FREEBSD_SYS,
                               "-I", os.path.join(C.REPO, "kernel", "sys"), src],
                              capture_output=True, text=True)

    def structs(self, by):
        return [st for st in self.inp.structs if st.get("defined_by", "personality") == by]

    PERSONALITY = ("#include <sys/param.h>\n#include <compat/sce/sce_dynlib.h>\n"
                   "#include <compat/sce/sce_event.h>\n")

    def test_committed_headers_compile(self):
        r = self.compile(self.PERSONALITY)
        self.assertEqual(r.returncode, 0, r.stderr)
        r = self.compile(f"#include <{C.FREEBSD_LAYOUT}>\n")
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_wrong_personality_layout_fails(self):
        st = next(x for x in self.structs("personality") if x["name"] == "sce_kevent")
        bad = dict(st, field=[dict(f, offset=0xa) if f["name"] == "filter" else f
                              for f in st["field"]])
        r = self.compile(self.PERSONALITY, {"compat/sce/sce_event_layout.h":
                                            C.gen_layout(st["header"], [bad])})
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("sce_kevent.filter: offset 0xa (orbsdk@", r.stderr)
        st = next(x for x in self.structs("personality") if x["name"] == "sce_module_info_ex")
        r = self.compile(self.PERSONALITY, {"compat/sce/sce_dynlib_layout.h": C.gen_layout(
            st["header"], [dict(st, size=0x1b0), *[x for x in self.structs("personality")
                                                   if x["name"] == "sce_module_segment"]])})
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("sce_module_info_ex: size 0x1b0 (orbdata@", r.stderr)

    def test_wrong_freebsd_layout_fails(self):
        fb = self.structs("freebsd")
        for name, change, want in (("freebsd11_kevent", dict(size=0x40), "freebsd11_kevent: size 0x40"),
                                   ("timespec", None, "timespec.tv_nsec: offset 0x4"),
                                   ("bintime", None, "bintime.frac: size 0x4")):
            bad = []
            for st in fb:
                if st["name"] == name and change:
                    st = dict(st, **change)
                elif st["name"] == name == "timespec":
                    st = dict(st, field=[dict(f, offset=4) if f["name"] == "tv_nsec" else f
                                         for f in st["field"]])
                elif st["name"] == name == "bintime":
                    st = dict(st, field=[dict(f, size=4) if f["name"] == "frac" else f
                                         for f in st["field"]])
                bad.append(st)
            r = self.compile(f"#include <{C.FREEBSD_LAYOUT}>\n",
                             {C.FREEBSD_LAYOUT: C.gen_freebsd_layout(bad)})
            self.assertNotEqual(r.returncode, 0, name)
            self.assertIn(want, r.stderr)

    def test_wrong_module_info_layout_fails(self):
        """593's independent layout must catch both extent and field drift."""
        structs = [s for s in self.structs("personality")
                   if s["header"] == "compat/sce/sce_dynlib.h"]
        for field, value in ((None, 0x168), ("name", 0x10), ("segments", 0x110),
                             ("segment_count", 0x150), ("fingerprint", 0x150)):
            with self.subTest(field=field):
                bad = []
                for st in structs:
                    if st["name"] == "sce_module_info":
                        st = dict(st, size=value) if field is None else dict(
                            st, field=[dict(f, offset=value) if f["name"] == field else f
                                       for f in st["field"]])
                    bad.append(st)
                r = self.compile(self.PERSONALITY, {"compat/sce/sce_dynlib_layout.h":
                                                    C.gen_layout(structs[0]["header"], bad)})
                self.assertNotEqual(r.returncode, 0, r.stderr)
                self.assertIn("sce_module_info" + (f".{field}" if field else ": size"), r.stderr)


SDK_LOCK = "aab618d819231da9a916c70bcc7f1a5c5400db9f"
SDK_H = """/* ------------------------------------------------------------------ [KERNEL] struct stat
 * text with [HEADER] in it and = signs */
enum {
  ORBIS_ABI_STAT_MODE = 0x08, /* uint16 */
  ORBIS_ABI_STAT_SIZE = 72
};
/* ------------------------------------------------------------------ [KERNEL] struct dirent */
enum { ORBIS_ABI_DIRENT_NAME = 8 };
/* ------------------------------------------------------------------ [SONY] memory */
enum { ORBIS_ABI_DIRECT_ALIGN = 0x200000 };
/* ------------------------------------------------------------------ [KERNEL] structs libkernel writes */
enum {
  ORBIS_ABI_KEVENT_SIZE = 32, /* FreeBSD 11; 12 grew it to 64 */
  ORBIS_ABI_KEVENT_FILTER = 8,
  ORBIS_ABI_EXPR = 2 * 8,
  ORBIS_ABI_TWICE = 1,
  ORBIS_ABI_TWICE = 1
};
/* enum { ORBIS_ABI_COMMENTED = 1 }; */
"""


def sdk_fact(name, commit=SDK_LOCK[:12]):
    return f"orbsdk@{commit}:abi/orbis_abi.h#{name}"


class Orbsdk(unittest.TestCase):
    def setUp(self):
        self.r = C.DictReader({"abi/orbis_abi.h": SDK_H.encode()}, SDK_LOCK, "orbsdk")

    def value(self, name, **kw):
        return C.orbsdk_constant(sdk_fact(name, **kw), self.r, SDK_LOCK)

    def test_kernel_constants(self):
        self.assertEqual(self.value("ORBIS_ABI_STAT_MODE"), 8)
        self.assertEqual(self.value("ORBIS_ABI_KEVENT_FILTER"), 8)
        C.check_orbsdk_fact("s", sdk_fact("ORBIS_ABI_KEVENT_SIZE"), 32, self.r, SDK_LOCK,
                            "ORBIS_ABI_KEVENT_SIZE")
        with self.assertRaises(C.ContractError) as e:
            C.check_orbsdk_fact("s", sdk_fact("ORBIS_ABI_KEVENT_SIZE"), 64, self.r, SDK_LOCK,
                                "ORBIS_ABI_KEVENT_SIZE")
        self.assertIn("says 0x20, the contract 0x40", str(e.exception))

    def test_meaning_not_value(self):
        """Measured by the reviewer: a constant with the right value but another meaning."""
        h = SDK_H + ("/* ------------------------------------------------------------------ "
                     "[KERNEL] more\n */\nenum { ORBIS_ABI_DATA_ST_DEV = 0, "
                     "ORBIS_ABI_TIMESPEC_SIZE = 16 };\n")
        r = C.DictReader({"abi/orbis_abi.h": h.encode()}, SDK_LOCK, "orbsdk")
        self.assertEqual(C.orbsdk_constant(sdk_fact("ORBIS_ABI_DATA_ST_DEV"), r, SDK_LOCK), 0)
        seg = {"name": "sce_module_segment", "size": 16, "orbsdk_prefix": "ORBIS_ABI_SEGMENT_"}
        addr = {"name": "addr", "offset": 0, "size": 8}
        for what, fct, want, name in (
                ("offset", "ORBIS_ABI_DATA_ST_DEV", 0, C.orbsdk_name(seg, addr)),
                ("size", "ORBIS_ABI_TIMESPEC_SIZE", 16, C.orbsdk_name(seg, None))):
            with self.assertRaises(C.ContractError, msg=fct) as e:
                C.check_orbsdk_fact(what, sdk_fact(fct), want, r, SDK_LOCK, name)
            self.assertIn(f"but this number's constant is {name}", str(e.exception))
        self.assertEqual(C.orbsdk_name(seg, addr), "ORBIS_ABI_SEGMENT_ADDR")
        self.assertEqual(C.orbsdk_name(seg, dict(addr, orbsdk_name="ORBIS_ABI_X")), "ORBIS_ABI_X")
        with self.assertRaises(C.ContractError):
            C.orbsdk_name({"name": "t"}, None)
        with self.assertRaises(C.ContractError) as e:
            C.orbsdk_constant("orbsdk@aab618d81923:abi/other.h#ORBIS_ABI_KEVENT_SIZE", self.r,
                              SDK_LOCK)
        self.assertIn("from abi/orbis_abi.h only", str(e.exception))

    def test_dirent_prefix_refused_under_any_title(self):
        h = ("/* ------------------------------------------------------------------ [KERNEL] "
             "renamed\n */\nenum { ORBIS_ABI_DIRENT_SIZE = 264 };\n")
        r = C.DictReader({"abi/orbis_abi.h": h.encode()}, SDK_LOCK, "orbsdk")
        with self.assertRaises(C.ContractError) as e:
            C.orbsdk_constant(sdk_fact("ORBIS_ABI_DIRENT_SIZE"), r, SDK_LOCK)
        self.assertIn("ORBIS_ABI_DIRENT_* is refused", str(e.exception))

    def test_section_headers_only_real(self):
        hdr = "/* ------------------------------------------------------------------ [{}] {}\n */\n"
        E = C.source.enum_constants
        self.assertEqual(E(hdr.format("HEADER", "x") + 'const char *s =\n"/* -------------------'
                           '------------------------------------------------- [KERNEL] fake";\n'
                           "enum { A = 4 };\n")["A"], (4, "HEADER", "x"))
        self.assertEqual(E(hdr.format("HEADER", "x") + "/* prose\n/* ---------------------------"
                           "--------------------------------------- [KERNEL] fake\n */\n"
                           "enum { B = 4 };\n")["B"], (4, "HEADER", "x"))
        self.assertEqual(E(hdr.format("HEADER", "x") + " " + hdr.format("KERNEL", "indented") +
                           "enum { I = 4 };\n")["I"], (4, "HEADER", "x"))
        got = E("#if 0\n" + hdr.format("KERNEL", "x") + "enum { C0 = 4 };\n#endif\n"
                + "#ifdef X\nenum { C1 = 4 };\n#endif\n")
        self.assertNotIn("C0", got)
        self.assertNotIn("C1", got)
        guarded = ("#ifndef G_H\n#define G_H\n#if 0\nenum { C2 = 1 };\n#endif\n"
                   + hdr.format("KERNEL", "in guard") + "enum { D = 8 };\n#endif\n")
        got = E(guarded)
        self.assertEqual(got["D"], (8, "KERNEL", "in guard"))
        self.assertNotIn("C2", got)

    def test_refused(self):
        for name, what in (("ORBIS_ABI_DIRENT_NAME", "is refused"),
                           ("ORBIS_ABI_DIRECT_ALIGN", "[SONY]"),
                           ("ORBIS_ABI_EXPR", "not one C integer"),
                           ("ORBIS_ABI_TWICE", "not one C integer"),
                           ("ORBIS_ABI_COMMENTED", "no enumerator"),
                           ("ORBIS_ABI_NOSUCH", "no enumerator")):
            with self.assertRaises(C.ContractError, msg=name) as e:
                self.value(name)
            self.assertIn(what, str(e.exception))
        with self.assertRaises(C.ContractError) as e:
            self.value("ORBIS_ABI_STAT_MODE", commit="0123456789ab")
        self.assertIn("is not the lock", str(e.exception))

    def test_fact_form(self):
        self.assertEqual(C.parse_fact(sdk_fact("X_1"))[0], "orbsdk")
        for bad in ("orbsdk@aab618d:abi/orbis_abi.h#1X", "orbsdk@aab618d:abi/x.h",
                    'read:a"b@1#0x1', "read:a\\b@1#0x1"):
            with self.assertRaises(C.ContractError, msg=bad):
                C.parse_fact(bad)
        with self.assertRaises(C.ContractError):
            C.check_syscall_fact({"nr": 1, "fact": sdk_fact("X")}, orbdata(), LOCK)

    def test_lock(self):
        with tempfile.TemporaryDirectory() as d:
            os.makedirs(os.path.join(d, "contracts"))
            with self.assertRaises(C.ContractError) as e:
                C.read_lock(d, "orbsdk")
            self.assertIn("orbsdk.lock", str(e.exception))
            for text in ('orbsdk = "aab618d"\n', 'orbdata = "' + SDK_LOCK + '"\n'):
                with open(os.path.join(d, "contracts", "orbsdk.lock"), "w") as f:
                    f.write(text)
                with self.assertRaises(C.ContractError, msg=text):
                    C.read_lock(d, "orbsdk")
            with open(os.path.join(d, "contracts", "orbsdk.lock"), "w") as f:
                f.write(f'orbsdk = "{SDK_LOCK}"\n')
            self.assertEqual(C.read_lock(d, "orbsdk"), SDK_LOCK)

    def test_no_checkout_fails_closed(self):
        old = os.environ.get("ORBSDK")
        os.environ["ORBSDK"] = os.path.join(tempfile.gettempdir(), "no-such-orbsdk")
        try:
            with self.assertRaises(C.ContractError) as e:
                C.open_inputs()
            self.assertIn("no orbsdk checkout", str(e.exception))
        except C.ContractError as e:  # pragma: no cover  (no orbdata or FreeBSD here)
            self.skipTest(str(e))
        finally:
            if old is None:
                del os.environ["ORBSDK"]
            else:
                os.environ["ORBSDK"] = old


class FieldFacts(unittest.TestCase):
    """D2: an orbdata accessor record is a field's fact only with an access at exactly its
    offset and width."""
    ST = {"name": "s", "size": 16, "header": "compat/x/x.h", "fact": "read:x@1#0x1"}

    def test_access_at_offset_and_width(self):
        r = orbdata()
        f = fact(f"structures.libkernel:{SNID}:arg2", STRUCTS)
        acc = "sceStructAccessor"
        C.check_field_fact(self.ST, {"name": "b", "offset": 8, "size": 8, "accessor": acc}, f, r,
                           LOCK)
        for field in ({"name": "b", "offset": 8, "size": 4, "accessor": acc},
                      {"name": "b", "offset": 4, "size": 8, "accessor": acc}):
            with self.assertRaises(C.ContractError, msg=field) as e:
                C.check_field_fact(self.ST, field, f, r, LOCK)
            self.assertIn("has no access", str(e.exception))
        with self.assertRaises(C.ContractError):  # the struct rules still hold: extent 16 > 8
            C.check_field_fact(dict(self.ST, size=8), {"name": "a", "offset": 0, "size": 8,
                                                       "accessor": acc}, f, r, LOCK)
        C.check_field_fact(self.ST, {"name": "a", "offset": 0, "size": 8}, "read:x@1#0x1", r, LOCK)

    def test_accessor_is_named(self):
        """Measured by the reviewer: the GetEventId record passed for sce_module_segment.addr,
        which no accessor of that name reads."""
        r = orbdata()
        f = fact(f"structures.libkernel:{SNID}:arg2", STRUCTS)
        for field, what in (({"name": "addr", "offset": 0, "size": 8}, "needs `accessor`"),
                            ({"name": "addr", "offset": 0, "size": 8,
                              "accessor": "sceKernelGetModuleSegmentAddr"},
                             "is the record of sceStructAccessor")):
            with self.assertRaises(C.ContractError, msg=field) as e:
                C.check_field_fact(self.ST, field, f, r, LOCK)
            self.assertIn(what, str(e.exception))

    def test_memset_is_no_field_fact(self):
        """Measured by the reviewer: the zero-fill record passed for any 32-byte field at a
        multiple of 0x20; it bounds a size, it locates no field."""
        r = orbdata()
        f = fact(f"structures.libkernel:{MNID}:arg0", STRUCTS)
        st = dict(self.ST, size=64)
        C.check_struct_fact(st, f, r, LOCK)
        with self.assertRaises(C.ContractError) as e:
            C.check_field_fact(st, {"name": "x", "offset": 0x20, "size": 32,
                                    "accessor": "sceMemsetFunction"}, f, r, LOCK)
        self.assertIn("zero-fill", str(e.exception))

    def test_struct_schema(self):
        base = dict(self.ST, field=[{"name": "a", "offset": 0, "size": 8,
                                     "fact": sdk_fact("ORBIS_ABI_KEVENT_IDENT")}])
        C.check_structs([base, dict(self.ST, name="t", defined_by="freebsd", header="sys/event.h",
                                    requires_define="_WANT_X")])
        for bad in (dict(base, defined_by="kernel"),
                    dict(base, requires_define="_WANT_X"),
                    dict(base, name="t", defined_by="freebsd", header="compat/x/x.h"),
                    dict(base, name="t", defined_by="freebsd", header="sys/e.h",
                         requires_define="a b"),
                    dict(base, field=[{"name": "a", "offset": 0, "size": 8, "fact": 3}]),
                    dict(base, field=[{"name": "a", "offset": 0, "size": 8, "fact": "x"}]),
                    dict(base, field=[{"name": "a", "offset": 0, "size": 8, "note": "x"}])):
            with self.assertRaises(C.ContractError, msg=bad):
                C.check_structs([bad])

    def test_freebsd_types(self):
        fb = C.DictReader({"sys/sys/event.h": b"struct freebsd11_kevent {\n};\n"}, "x", "FreeBSD")
        st = dict(self.ST, name="freebsd11_kevent", defined_by="freebsd", header="sys/event.h")
        C.check_freebsd_types([st], fb)
        for bad in (dict(st, name="kevent"), dict(st, header="sys/nosuch.h")):
            with self.assertRaises(C.ContractError, msg=bad):
                C.check_freebsd_types([bad], fb)

    def test_freebsd_layout_included_first(self):
        want = f"#include <{C.FREEBSD_LAYOUT}>\n"
        mk = ".PATH:\t${.CURDIR}/../../compat/orbis\nSRCS=\torbis_sysvec.c a.c\n"
        with tempfile.TemporaryDirectory() as d:
            k = Kernel()
            k.module_tree(d, {"compat/orbis/orbis_sysvec.c": "/* c */\n\n" + want +
                              "#include <sys/param.h>\n", "compat/orbis/a.c": ""}, mk)
            C.check_freebsd_layout_included(d)
            for text in ("#include <sys/param.h>\n" + want,       # not first
                         "/* " + want + " */\n",                    # in a comment
                         "#if 0\n" + want + "#endif\n",             # under #if 0 (reviewer 3a)
                         "#define _KERNEL_X 1\nstruct kevent;\n" + want,  # code first (3b)
                         ""):
                k.module_tree(d, {"compat/orbis/orbis_sysvec.c": text, "compat/orbis/a.c": want},
                              mk)
                with self.assertRaises(C.ContractError, msg=text):
                    C.check_freebsd_layout_included(d)
            # In another source only, or orbis_sysvec.c not in SRCS: refused.
            k.module_tree(d, {"compat/orbis/orbis_sysvec.c": want, "compat/orbis/a.c": ""},
                          ".PATH:\t${.CURDIR}/../../compat/orbis\nSRCS=\ta.c\n")
            with self.assertRaises(C.ContractError):
                C.check_freebsd_layout_included(d)

    def test_messages_name_facts(self):
        st = dict(self.ST, field=[{"name": "a", "offset": 0, "size": 8, "fact": [
            sdk_fact("ORBIS_ABI_A"), "read:y@2#0x2"]}, {"name": "b", "offset": 8, "size": 8}])
        text = C.gen_layout("compat/x/x.h", [st])
        self.assertIn('"s: size 0x10 (read:x@1#0x1)"', text)
        self.assertIn(f'"s.a: offset 0x0 ({sdk_fact("ORBIS_ABI_A")}; read:y@2#0x2)"', text)
        self.assertIn('"s.b: offset 0x8 (read:x@1#0x1)"', text)
        fbh = C.gen_freebsd_layout([dict(st, defined_by="freebsd", header="sys/event.h",
                                         requires_define="_WANT_X")])
        self.assertLess(fbh.index("#define\t_WANT_X"), fbh.index("#include <sys/param.h>"))
        self.assertLess(fbh.index("#include <sys/param.h>"), fbh.index("#include <sys/event.h>"))

    def test_summary(self):
        sts = [dict(self.ST, field=[{"name": "a", "offset": 0, "size": 8},
                                    {"name": "b", "offset": 8, "size": 8,
                                     "fact": [sdk_fact("X"), fact("structures.libkernel:x:arg0",
                                                                  STRUCTS)]}]),
               dict(self.ST, name="t", defined_by="freebsd",
                    field=[{"name": "c", "offset": 0, "size": 8, "fact": "read:z@1#0x1"}])]
        self.assertEqual(C.struct_summary(sts), [
            "- structs: 2 (1 FreeBSD's); fields: 3; with an orbsdk fact: 1; access-named "
            "(orbdata accessor): 1; no measured offset (read: or none): 2"])


class Master(unittest.TestCase):
    def setUp(self):
        self.fb = C.parse_master(FREEBSD_MASTER)

    def test_golden(self):
        records = [rec(1, "freebsd", freebsd="_exit"),
                   rec(73, "adapter", proto="int orbis_munmap(_In_ void *addr, size_t len);",
                       overrides_freebsd=True, override_reason="test")]
        text = C.gen_master(records, self.fb, ENV)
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
        text = C.gen_master([rec(0), rec(1022), rec(1023)], self.fb, ENV)
        n = C.normalized(text)
        self.assertEqual(n[0][1], ["STD"])
        self.assertEqual(n[1][1], ["UNIMPL"])
        self.assertEqual(n[1021][1], ["UNIMPL"])
        self.assertEqual(n[1023][1], ["STD"])
        self.assertIn("1-1021\tAUE_NULL\tUNIMPL\tnosys", text)

    def test_compat_entry(self):
        text = C.gen_master([rec(188, "freebsd", name="stat"), rec(189, "freebsd", name="fstat")],
                            self.fb, ENV)
        self.assertIn("188\tAUE_STAT\tCOMPAT11|NOPROTO {\n\t\tint stat(", text)
        self.assertIn("189\tAUE_FSTAT\tCOMPAT11|NOPROTO|NORETURN {", text)
        for env, what in ((FakeEnv(compat_set=""), 'compat_set="native"'),
                          (FakeEnv(options=("COMPAT_FREEBSD12",)), "options COMPAT_FREEBSD11")):
            with self.assertRaises(C.ContractError) as e:
                C.gen_master([rec(188, "freebsd", name="stat")], self.fb, env)
            self.assertIn(what, str(e.exception))
        # A missing record over COMPATn asks nothing of the kernel: it stays UNIMPL.
        C.gen_master([rec(188, "freebsd", name="stat", status="missing")], self.fb,
                     FakeEnv(compat_set="", options=()))

    def test_nostd_entry(self):
        r = rec(400, "freebsd", name="ksem_close", requires_module="sem")
        text = C.gen_master([r], self.fb, ENV)
        self.assertIn("400\tAUE_SEMCLOSE\tNOPROTO {\n\t\tint ksem_close(", text)
        for env, what in ((FakeEnv(depends=()), "MODULE_DEPEND(orbis, sem, 1, 1, 1)"),
                          (FakeEnv(static=("sys_ksem_close",)), "static")):
            with self.assertRaises(C.ContractError) as e:
                C.gen_master([r], self.fb, env)
            self.assertIn(what, str(e.exception))
        # requires_module goes with NOSTD, whatever the status.
        for bad in (rec(400, "freebsd", name="ksem_close", status="missing"),
                    rec(4, "freebsd", name="write", status="missing", requires_module="sem")):
            with self.assertRaises(C.ContractError) as e:
                C.gen_master([bad], self.fb, ENV)
            self.assertIn("requires_module", str(e.exception))
        C.gen_master([dict(r, status="missing")], self.fb, FakeEnv(depends=()))
        for bad in (rec(4, requires_module="sem"),
                    rec(400, "freebsd", name="ksem_close", requires_module="ksem")):
            with self.assertRaises(C.ContractError):
                C.check_records([bad])

    def test_missing_is_unimpl(self):
        """A missing record gives the same table as no record at all."""
        bare = C.gen_master([], self.fb, ENV)
        for r in (rec(73, "adapter", status="missing"), rec(4, "freebsd", name="write",
                                                            status="missing"),
                  rec(650, status="missing")):
            self.assertEqual(C.gen_master([r], self.fb, ENV), bare, r)
        self.assertNotEqual(C.gen_master([rec(650)], self.fb, ENV), bare)

    def test_missing_needs_less(self):
        """proto and test are needed for live records only; the name check holds for all."""
        bare = {k: v for k, v in rec(650, status="missing").items() if k not in ("proto", "test")}
        C.check_records([bare])
        for status in C.LIVE:
            for drop in ("proto", "test"):
                r = dict(bare, status=status, proto="int x(void);", test="tests/orbis/run.py")
                del r[drop]
                with self.assertRaises(C.ContractError, msg=(status, drop)):
                    C.check_records([r])
        with self.assertRaises(C.ContractError):
            C.gen_master([rec(1, "freebsd", name="exit", status="missing")], self.fb, ENV)

    def test_other_flags_are_refused(self):
        for nr, name in ((0, "syscall"), (8, "old_creat"), (9, "nosys"), (10, "nosys"),
                         (11, "nostd")):
            with self.assertRaises(C.ContractError, msg=nr) as e:
                C.gen_master([rec(nr, "freebsd", name=name)], self.fb, ENV)
            self.assertIn("only STD, COMPATn and NOSTD", str(e.exception))

    def test_override_of_a_live_entry(self):
        with self.assertRaises(C.ContractError) as e:
            C.gen_master([rec(73, "adapter")], self.fb, ENV)
        self.assertIn("overrides_freebsd", str(e.exception))
        C.gen_master([rec(73, "adapter", overrides_freebsd=True, override_reason="r")], self.fb, ENV)
        C.gen_master([rec(188, "adapter")], self.fb, ENV)  # COMPAT11: not a live STD entry
        C.gen_master([rec(400, "sony")], self.fb, ENV)  # NOSTD: not a live STD entry either
        with self.assertRaises(C.ContractError):
            C.check_records([rec(73, "adapter", overrides_freebsd=True)])

    def test_name_mismatch(self):
        with self.assertRaises(C.ContractError):
            C.gen_master([rec(1, "freebsd", name="exit")], self.fb, ENV)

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
        text = C.gen_master(records, self.fb, ENV)
        edited = text.replace("int call73(void);", "int call73(int x);")
        self.assertNotEqual(C.normalized(text), C.normalized(edited))


class ParseMaster(unittest.TestCase):
    def test_column_whitespace(self):
        """The three shapes FreeBSD's file has at the pin (41, 554, 600): two tabs, a space,
        spaces."""
        text = ("41\tAUE_DUP\t\tSTD|CAPENABLED {\n\t\tint dup(\n\t\t    u_int fd\n\t\t);\n\t}\n"
                "554\tAUE_GETDIRENTRIES STD|CAPENABLED {\n\t\tssize_t getdirentries(void);\n\t}\n"
                "600     AUE_PDRFORK     STD|CAPENABLED {\n\t\tint pdrfork(void);\n\t}\n"
                "601-602\tAUE_NULL  UNIMPL\tnosys\n")
        got = C.parse_master(text)
        self.assertEqual(sorted(got), [41, 554, 600, 601, 602])
        self.assertEqual(got[41][3], "dup")
        self.assertEqual(got[554][1], ["STD", "CAPENABLED"])
        self.assertEqual(got[600][3], "pdrfork")

    def test_unread_entry_is_an_error(self):
        for line in ("42\tAUE NULL\tUNIMPL\tnosys", "43-44\tnoaudit\tSTD", "45 ", "77",
                     "12abc AUE_NULL STD", "46-"):
            with self.assertRaises(C.ContractError, msg=line) as e:
                C.parse_master(FREEBSD_MASTER + line + "\n")
            self.assertIn("did not read", str(e.exception))


class Withheld(unittest.TestCase):
    """op-5xv.8: a withheld record stays missing; the field is a one-line reason, freebsd only."""

    def test_withheld(self):
        w = rec(304, "freebsd", name="kldload", status="missing", withheld="kernel modules")
        del w["test"]
        C.check_records([w])
        for status in C.LIVE:
            with self.assertRaises(C.ContractError) as e:
                C.check_records([dict(w, status=status, test="tests/orbis/run.py")])
            self.assertIn("withheld from Sony processes", str(e.exception))
        for bad in (dict(w, withheld=""), dict(w, withheld="a\nb"),
                    dict(rec(650, status="missing"), withheld="x"), dict(w, withheld=3)):
            with self.assertRaises(C.ContractError, msg=bad):
                C.check_records([bad])


class Anchors(unittest.TestCase):
    def test_anchor_names_a_check(self):
        C.check_test(4, "tests/orbis/images/syscalls.c#write(1, 16 bytes) = 16", C.REPO)
        C.check_test(4, "tests/orbis/run.py#dtrace starts", C.REPO)
        C.check_test(4, "tests/orbis/run.py", C.REPO)
        for bad, what in (("tests/orbis/images/syscalls.c#no such check", "no check named"),
                          ("tests/orbis/images/syscalls.c#write(1", "no check named"),
                          ("tests/orbis/images/syscalls.c#", "not a check name"),
                          ('tests/orbis/run.py#a"b', "not a check name"),
                          ("tests/orbis/run.py# dtrace starts", "not a check name"),
                          ("tests/orbis/nosuch.c#x", "does not exist"),
                          ("tools/check.sh#x", "not a path under tests/")):
            with self.assertRaises(C.ContractError, msg=bad) as e:
                C.check_test(4, bad, C.REPO)
            self.assertIn(what, str(e.exception))
        self.assertEqual(C.split_test("tests/a.c#x#y"), ("tests/a.c", "x#y"))

    def test_only_the_check_name_position(self):
        c = ('#include "x.h"\n'
             'static void check(int bit, int ok, const char *what) { out(what); }\n'
             'int main(void) {\n'
             '    check(1, f(a, ")"), "real one");\n'
             '    check(2, ok,\n          "with newline\\n");\n'
             '    printf("in printf");\n'
             '    /* check(3, ok, "in a comment"); */\n'
             '    // check(4, ok, "line comment");\n'
             '    out("check(5, ok, \\"in a string\\")");\n'
             '    check(6, ok, "first" "concatenated");\n'
             '    check(7, ok, "syscall " STR(650) " macro-built");\n'
             '    check("first position", ok, x);\n'
             '    mycheck(8, ok, "other function");\n'
             '    s.check(9, ok, "member");\n'
             '}\n')
        self.assertEqual(C.check_names("tests/x.c", c), {"real one", "with newline"})
        py = ('r.check("py real", ok)\n'
              'r.check(f"dynlib hardening: {what}", ok)\n'
              'r.check(name, ok, "detail literal")\n'
              'print("printed")\n'
              '# r.check("commented", ok)\n'
              'x = \'r.check("in a string", ok)\'\n'
              'other.check("other object", ok)\n'
              'r.check(\'single quoted\', ok)\n')
        self.assertEqual(C.check_names("tests/x.py", py), {"py real", "single quoted"})
        with self.assertRaises(C.ContractError):
            C.check_names("tests/x.sh", "")
        # The real files: a printf-only or detail literal is not a check name.
        for bad in ("tests/orbis/images/syscalls.c#FAIL ", "tests/orbis/run.py#rc=0",
                    "tests/orbis/images/syscalls.c#syscalls: write\\n",
                    "tests/orbis/images/syscalls.c#syscall 650 (inside the table) fails ENOSYS"):
            with self.assertRaises(C.ContractError, msg=bad):
                C.check_test(4, bad, C.REPO)
        C.check_test(4, "tests/orbis/dynlib/main.c#sysarch(AMD64_SET_FSBASE)", C.REPO)


class Probes(unittest.TestCase):
    def test_probes_come_from_the_tests(self):
        probes = C.enosys_probes(C.REPO)
        self.assertEqual(sorted(probes), [304, 421, 422, 423, 1023, 5000])
        self.assertEqual(probes[304], "tests/orbis/images/parallel_orbis.c")
        self.assertEqual(probes[1023], "tests/orbis/images/syscalls.c")
        for nr in (421, 422, 423):
            self.assertEqual(probes[nr], "tests/orbis/images/start_syscalls.c")

    def test_live_record_on_a_probe(self):
        C.check_probes([rec(650, status="missing")], {650: "t.c"})
        for status in C.LIVE:
            with self.assertRaises(C.ContractError) as e:
                C.check_probes([rec(650, status=status)], {650: "t.c"})
            self.assertIn("ENOSYS probe", str(e.exception))

    def probes_in(self, files):
        with tempfile.TemporaryDirectory() as d:
            os.makedirs(os.path.join(d, C.PROBE_SOURCES))
            for n, text in files.items():
                with open(os.path.join(d, C.PROBE_SOURCES, n), "w") as f:
                    f.write(text)
            return C.probe_defines(d)

    def test_probe_syntax(self):
        got = self.probes_in({
            "a.c": "#define ENOSYS_PROBE_DEC 650\n  #  define ENOSYS_PROBE_HEX 0x28a /* c */\n"
                   "#define ENOSYS_PROBE_OCT 01212u\n",
            "b.h": "#define ENOSYS_PROBE_H 700UL // c\n", "c.txt": "#define ENOSYS_PROBE_T x\n"})
        self.assertEqual({k: v[0] for k, v in got.items()},
                         {"ENOSYS_PROBE_DEC": 650, "ENOSYS_PROBE_HEX": 650,
                          "ENOSYS_PROBE_OCT": 650, "ENOSYS_PROBE_H": 700})
        self.assertEqual(got["ENOSYS_PROBE_H"][1], C.PROBE_SOURCES + "/b.h")
        for bad in ("#define ENOSYS_PROBE_X\n", "#define ENOSYS_PROBE_X 6x5\n",
                    "#define ENOSYS_PROBE_X (650)\n", "#define ENOSYS_PROBE_X(a) 650\n",
                    "#define ENOSYS_PROBE_X 0x\n", "#define ENOSYS_PROBE_X 089\n",
                    "#define ENOSYS_PROBE_X 650 + 1\n",
                    "#define ENOSYS_PROBE_X 1\n#define ENOSYS_PROBE_X 2\n"):
            with self.assertRaises(C.ContractError, msg=bad):
                self.probes_in({"x.c": bad})

    def test_no_probes_is_an_error(self):
        for text in ("/* #define ENOSYS_PROBE_X 1 in a comment */\n",
                     "// #define ENOSYS_PROBE_X 1\n", "#define OTHER 650\n"):
            with self.assertRaises(C.ContractError, msg=text) as e:
                self.probes_in({"x.c": text})
            self.assertIn("nothing to check", str(e.exception))

    def test_undecided(self):
        C.check_undecided([417, 454], [rec(4)])
        for bad in ([417, 417], [1024], ["417"], 417, [True]):
            with self.assertRaises(C.ContractError, msg=bad):
                C.check_undecided(bad, [])
        with self.assertRaises(C.ContractError):
            C.check_undecided([4], [rec(4)])


class Kernel(unittest.TestCase):
    """The effective kernel configuration, the personality's MODULE_DEPENDs and a module
    function's visibility."""

    def conf(self, d, text, name="OPENPROSPERO", sub="kernel/conf"):
        os.makedirs(os.path.join(d, sub), exist_ok=True)
        with open(os.path.join(d, sub, name), "w") as f:
            f.write(text)

    def test_kernel_options(self):
        fb = C.DictReader({
            "sys/amd64/conf/DEFAULTS": b"options \tGEOM_PART_BSD\n",
            "sys/amd64/conf/GENERIC": b"include \"BASE\"\noptions \tCOMPAT_FREEBSD10\t# c\n"
                                      b"options \tCOMPAT_FREEBSD12, NFS=1, Q=\"a, b # c\"\n"
                                      b"#options COMPAT_FREEBSD13\noption COMPAT_FREEBSD9\n",
            "sys/conf/BASE": b"options COMPAT_FREEBSD14\n"}, "x", "FreeBSD")
        with tempfile.TemporaryDirectory() as d:
            self.conf(d, "include \tGENERIC\nident X\noptions COMPAT_FREEBSD11\n"
                         "nooptions COMPAT_FREEBSD12\nnooption COMPAT_FREEBSD9\n")
            self.assertEqual(C.kernel_options(d, fb),
                             {"GEOM_PART_BSD", "COMPAT_FREEBSD10", "COMPAT_FREEBSD11",
                              "COMPAT_FREEBSD14", "NFS", "Q"})
            for bad in ("include ../../etc/passwd\n", "include .hidden\n", "include NOSUCH\n",
                        'options A="unterminated\n', "options A B\n"):
                self.conf(d, bad)
                with self.assertRaises(C.ContractError, msg=bad):
                    C.kernel_options(d, fb)

    def test_include_order(self):
        """config(8) in sys/amd64/conf with -I kernel/conf -I sys/amd64/conf: the current
        directory, then sys/conf, then sys/amd64/conf, then kernel/conf. A kernel/conf file
        never shadows FreeBSD's; it is found only when FreeBSD has no file of that name."""
        files = {"sys/amd64/conf/GENERIC": b"options FROM_AMD64\n",
                 "sys/conf/GENERIC": b"options FROM_SYS_CONF\n",
                 "sys/conf/ONLY_SYS": b"options FROM_SYS_CONF\n"}
        fb = C.DictReader(files, "x", "FreeBSD")
        with tempfile.TemporaryDirectory() as d:
            self.conf(d, "options FROM_KERNEL_CONF\n", name="GENERIC")
            self.conf(d, "options FROM_KERNEL_CONF\n", name="ONLY_SYS")
            self.conf(d, "options FROM_KERNEL_CONF\n", name="OURS")
            for inc, want in (("GENERIC", "FROM_AMD64"), ("ONLY_SYS", "FROM_SYS_CONF"),
                              ("OURS", "FROM_KERNEL_CONF")):
                self.conf(d, f"include {inc}\n")
                self.assertEqual(C.kernel_options(d, fb), {want}, inc)
            # No DEFAULTS in sys/amd64/conf: config reads none (main.cc).
            self.conf(d, "options X\n", name="DEFAULTS")
            self.conf(d, "options Y\n")
            self.assertEqual(C.kernel_options(d, fb), {"Y"})

    def test_arm64_kernel_options(self):
        fb = C.DictReader({
            "sys/arm64/conf/DEFAULTS": b"options ARM64_DEFAULT\n",
            "sys/arm64/conf/GENERIC": b"include std.arm64\noptions ARM64_GENERIC\n",
            "sys/arm64/conf/std.arm64": b"options COMPAT_FREEBSD11\n",
            "sys/amd64/conf/DEFAULTS": b"options AMD64_DEFAULT\n",
            "sys/amd64/conf/GENERIC": b"options COMPAT_FREEBSD10\n"}, "x", "FreeBSD")
        with tempfile.TemporaryDirectory() as d:
            self.conf(d, "include GENERIC\n")
            self.conf(d, "include OPENPROSPERO\nident OPENPROSPERO_ARM64\n"
                         "options COMPAT_FREEBSD10\n", name="OPENPROSPERO_ARM64")
            self.assertEqual(C.kernel_options(d, fb, name="OPENPROSPERO_ARM64", arch="arm64"),
                             {"ARM64_DEFAULT", "ARM64_GENERIC", "COMPAT_FREEBSD10",
                              "COMPAT_FREEBSD11"})

    def test_arm64_include_order(self):
        fb = C.DictReader({
            "sys/arm64/conf/GENERIC": b"options FROM_ARM64\n",
            "sys/amd64/conf/GENERIC": b"options FROM_AMD64\n",
            "sys/conf/GENERIC": b"options FROM_SYS_CONF\n",
            "sys/conf/ONLY_SYS": b"options FROM_SYS_CONF\n"}, "x", "FreeBSD")
        with tempfile.TemporaryDirectory() as d:
            for name in ("GENERIC", "ONLY_SYS", "OURS", "DEFAULTS"):
                self.conf(d, "options FROM_KERNEL_CONF\n", name=name)
            for inc, want in (("GENERIC", "FROM_ARM64"), ("ONLY_SYS", "FROM_SYS_CONF"),
                              ("OURS", "FROM_KERNEL_CONF")):
                self.conf(d, f"include {inc}\n", name="OPENPROSPERO_ARM64")
                self.assertEqual(C.kernel_options(d, fb, name="OPENPROSPERO_ARM64", arch="arm64"),
                                 {want}, inc)
            # A repository DEFAULTS is not read when the arm64 tree has none.
            self.conf(d, "options Y\n", name="OPENPROSPERO_ARM64")
            self.assertEqual(C.kernel_options(d, fb, name="OPENPROSPERO_ARM64", arch="arm64"),
                             {"Y"})

    def test_compat_option_required_on_both_arches(self):
        fb = C.DictReader({
            "sys/amd64/conf/GENERIC": b"options COMPAT_FREEBSD10\n",
            "sys/arm64/conf/GENERIC": b"options COMPAT_FREEBSD11\n"}, "x", "FreeBSD")
        with tempfile.TemporaryDirectory() as d:
            self.conf(d, "include GENERIC\n")
            self.conf(d, "include OPENPROSPERO\n", name="OPENPROSPERO_ARM64")
            self.conf(d, 'compat_set="native"\n', name="syscalls.conf",
                      sub="kernel/sys/compat/orbis")
            env = C.Env(d, fb)
            with self.assertRaises(C.ContractError) as e:
                C.check_compat(42, "COMPAT10", env)
            for text in ("syscall 42", "options COMPAT_FREEBSD10", "amd64", "arm64"):
                self.assertIn(text, str(e.exception))
            # The arm64 overlay supplies what amd64 already gets from GENERIC.
            self.conf(d, "include OPENPROSPERO\noptions COMPAT_FREEBSD10\n",
                      name="OPENPROSPERO_ARM64")
            C.check_compat(42, "COMPAT10", C.Env(d, fb))

    def test_compat10_434_and_435_need_arm64_option(self):
        fb = C.DictReader({
            "sys/amd64/conf/GENERIC": b"options COMPAT_FREEBSD10\n",
            "sys/arm64/conf/GENERIC": b"options COMPAT_FREEBSD11\n"}, "x", "FreeBSD")
        with tempfile.TemporaryDirectory() as d:
            self.conf(d, "include GENERIC\n")
            self.conf(d, "include OPENPROSPERO\n", name="OPENPROSPERO_ARM64")
            self.conf(d, 'compat_set="native"\n', name="syscalls.conf",
                      sub="kernel/sys/compat/orbis")
            for nr in (434, 435):
                with self.subTest(nr=nr), self.assertRaises(C.ContractError) as e:
                    C.check_compat(nr, "COMPAT10", C.Env(d, fb))
                self.assertIn(f"syscall {nr}", str(e.exception))
                self.assertIn("options COMPAT_FREEBSD10", str(e.exception))

    def test_module_sources_inside_make_conditional(self):
        with tempfile.TemporaryDirectory() as d:
            self.module_tree(d, {"compat/orbis/a.c": "", "compat/orbis/b.c": ""},
                             '.PATH: ${.CURDIR}/../../compat/orbis\nSRCS= a.c\n'
                             '.if ${MACHINE_CPUARCH} == "amd64"\nSRCS+= b.c\n'
                             '.elif ${MACHINE_CPUARCH} != "aarch64"\n.error unsupported\n.endif\n')
            self.assertEqual(C.module_sources(d),
                             [os.path.join(d, "kernel/sys/compat/orbis", n) for n in ("a.c", "b.c")])

    def test_module_sources_refuses_indented_srcs(self):
        with tempfile.TemporaryDirectory() as d:
            for indent in (" ", "\t"):
                with self.subTest(indent=indent):
                    self.module_tree(d, {"compat/orbis/a.c": "", "compat/orbis/b.c": ""},
                                     '.PATH: ${.CURDIR}/../../compat/orbis\nSRCS= a.c\n'
                                     + indent + 'SRCS+= b.c\n')
                    with self.assertRaisesRegex(C.ContractError, "indented SRCS"):
                        C.module_sources(d)

    def module_tree(self, d, files, makefile=None):
        mdir = os.path.join(d, "kernel", "sys", "modules", "orbis")
        os.makedirs(mdir, exist_ok=True)
        for sub in ("compat/orbis", "compat/sce"):
            os.makedirs(os.path.join(d, "kernel", "sys", sub), exist_ok=True)
        with open(os.path.join(mdir, "Makefile"), "w") as f:
            f.write(makefile or ".PATH:\t${.CURDIR}/../../compat/orbis ${.CURDIR}/../../compat/sce\n"
                    "KMOD=\torbis\nSRCS=\ta.c \\\n\tb.c\nSRCS+=\topt_x.h\n")
        for rel, text in files.items():
            with open(os.path.join(d, "kernel", "sys", rel), "w") as f:
                f.write(text)

    def test_module_depends(self):
        ok = "MODULE_DEPEND(orbis, sem, 1, 1, 1);\n"
        with tempfile.TemporaryDirectory() as d:
            # A source of the kld outside compat/orbis counts (compat/sce/b.c).
            self.module_tree(d, {"compat/orbis/a.c": "", "compat/sce/b.c": ok})
            self.assertEqual(C.module_depends(d), {"sem"})
            # A file in compat/orbis that is not in SRCS does not.
            self.module_tree(d, {"compat/orbis/a.c": "", "compat/sce/b.c": "",
                                 "compat/orbis/c.c": ok})
            self.assertEqual(C.module_depends(d), set())
            with self.assertRaises(C.ContractError):
                self.module_tree(d, {}, ".PATH: /elsewhere\nSRCS= a.c\n")
                C.module_depends(d)
        for fool in ("#if 0\n" + ok + "#endif\n",
                     "#ifdef NEVER\n" + ok + "#else\n#endif\n",
                     "#if 1\n#else\n" + ok + "#endif\n",
                     'static const char *s = "MODULE_DEPEND(orbis, sem, 1, 1, 1)";\n',
                     'const char *a = "/*"; ' + ok + 'const char *b = "*/";\n',
                     "/* " + ok + " */\n", "// " + ok,
                     "\t" + ok, "x; " + ok,
                     "MODULE_DEPEND(orbis, sem, 1, 2, 3);\n", "MODULE_DEPEND(sce, sem, 1, 1, 1);\n",
                     "#define D \\\n" + ok):
            self.assertEqual(C.module_depends_in(fool), set(), fool)
        self.assertEqual(C.module_depends_in("#if 0\n#endif\n" + ok), {"sem"})
        self.assertEqual(C.module_depends_in(
            'const char *a = "*/";\nMODULE_DEPEND(orbis, mqueuefs, 1, 1, 1);\n'), {"mqueuefs"})

    def test_compat_set(self):
        for text, want in (('compat_set=""\n', ""), ('compat_set="native"  # x\n', "native"),
                           ("compat_set=native # x\n", "native"), ("compat_set = native\n", "native"),
                           ("# compat_set=x\nsysnames=\"a\"\n", "native"), ("", "native")):
            self.assertEqual(C.read_compat_set(text), want, text)
        for bad in ('compat_set=""\ncompat_set="native"\n', "compat_set=a b\n",
                    'compat_set="a" b\n', "not a config line\n"):
            with self.assertRaises(C.ContractError, msg=bad):
                C.read_compat_set(bad)

    def test_visibility(self):
        src = (b"DECLARE_MODULE(sem, sem_mod, SI_SUB_SYSV_SEM, SI_ORDER_FIRST);\n"
               b"MODULE_VERSION(sem, 1);\n"
               b"int\nsys_ksem_close(struct thread *td, struct ksem_close_args *uap)\n{\n"
               b"\treturn (sys_ksem_post(td, NULL));\n}\n"
               b"static int\nsys_ksem_post(struct thread *td, void *uap)\n{\n}\n"
               b"static int sys_ksem_wait(struct thread *, void *);\n"
               b"int\nsys_ksem_wait(struct thread *td, void *uap)\n{\n}\n")
        fb = C.DictReader({"sys/kern/uipc_sem.c": src}, "x", "FreeBSD")
        self.assertEqual(C.function_visibility(fb, "sem", "sys_ksem_close"), "extern")
        self.assertEqual(C.function_visibility(fb, "sem", "sys_ksem_post"), "static")
        self.assertEqual(C.function_visibility(fb, "sem", "sys_ksem_wait"), "static")
        with self.assertRaises(C.ContractError):
            C.function_visibility(fb, "sem", "sys_ksem_open")
        fb = C.DictReader({"sys/kern/uipc_sem.c": src.replace(b"(sem, 1)", b"(sem, 2)")}, "x")
        with self.assertRaises(C.ContractError):
            C.function_visibility(fb, "sem", "sys_ksem_close")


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
            dict(name="a", offset=0, size=4, ofset=8)])]), "may have fact, orbsdk_name and accessor")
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
                                                   override_reason="r")], fb, ENV),
                          "no live STD")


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
        # sysent reads files in this directory, not driver subdirectories.
        if os.path.isfile(os.path.join(src, n)):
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
        try:
            inp.freebsd = C.GitReader(os.environ.get("FREEBSD_SRC", os.path.expanduser(
                "~/src/orbkit-dev/freebsd-src")), C.read_freebsd_pin(C.REPO), "FreeBSD")
        except C.ContractError:
            self.skipTest("no FreeBSD checkout at the pin")
        # Live COMPATn entries also read DEFAULTS/GENERIC and their includes to
        # check the effective kernel options; use the complete pinned reader.
        try:
            files = C.generate(inp)
        finally:
            inp.freebsd.close()
        for path, text in files.items():
            with open(os.path.join(C.REPO, path)) as f:
                self.assertEqual(f.read(), text, path)

    def test_report(self):
        inp = C.Inputs(C.REPO, orbdata(), None, LOCK)
        fb_text = subprocess.run(["git", "-C", os.environ.get("FREEBSD_SRC", os.path.expanduser(
            "~/src/orbkit-dev/freebsd-src")), "show",
            f"{C.read_freebsd_pin(C.REPO)}:sys/kern/syscalls.master"],
            capture_output=True).stdout
        if not fb_text:
            self.skipTest("no FreeBSD checkout")
        inp.freebsd = C.DictReader({"sys/kern/syscalls.master": fb_text}, "x", "FreeBSD")
        text = C.report(inp, ["libkernel"])
        self.assertIn("| nr | name | libraries | class | status | live | fact | FreeBSD entry "
                      "| test |", text)
        self.assertIn("| 1 | exit | 1 | freebsd | implemented | yes | stub | STD | "
                      "tests/orbis/images/syscalls.c |", text)
        self.assertIn("| 188 | stat | 0 | freebsd | partial | yes | stub | COMPAT11 | "
                      "tests/orbis/images/freebsd_files.c#188 COMPAT11 stat writes the old layout and reports ENOENT |", text)
        self.assertIn("| 400 | ksem_close | 0 | freebsd | partial | yes | stub | NOSTD | "
                      "tests/orbis/images/freebsd_ipc.c#400 ksem_close closes a named semaphore descriptor |", text)
        self.assertIn("| 417 | sigreturn | 0 | adapter | partial | yes | stub | STD | "
                      "tests/orbis/images/signal_frame.c#417 Sony signal context returns to edited RIP with preserved state |", text)
        self.assertIn("| 454 | _umtx_op | 1 | adapter | partial | yes | stub | STD | "
                      "tests/orbis/images/umtx.c#Orbis umtx operation family |", text)
        self.assertIn("- reached, no class (no record, not undecided): 0 (none)", text)
        self.assertIn("- undecided (S06), no record: 3 (421, 422, 423)", text)
        self.assertIn("- freebsd records over a NOSTD entry, not live yet: 1 (461)", text)
        inp.records = [r for r in inp.records if r["nr"] != 454]
        text = C.report(inp, ["libkernel"])
        self.assertIn("| 454 |  | 1 | no class |  | no |  | STD |  |", text)
        self.assertIn("- reached, no class (no record, not undecided): 1 (454)", text)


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


class LibraryContracts(unittest.TestCase):
    SOURCE = "external/ps4libdoc/system/common/lib/libSceNpTrophy.sprx.json"

    def setUp(self):
        import copy
        inp = C.Inputs(C.REPO, orbdata(), None, LOCK)
        self.record = copy.deepcopy(inp.exports[0])
        self.doc = {"libraries": [{"module": self.record["module"],
                                  "library": self.record["library"], "export": True,
                                  "symbols": [[NID1, "1.05-9.00", self.record["name"]]]}]}

    def reader(self):
        return C.DictReader({self.SOURCE: json.dumps(self.doc).encode()}, LOCK)

    def test_named_export_at_lock_no_stored_nid(self):
        C.check_library_records([self.record])
        got = C.library_nids([self.record], self.reader(), LOCK)
        self.assertEqual(list(got.values()), [NID1])
        for key, value in (("nid", NID1), ("status", "measured"),
                           ("behaviour", "read:docs/research/t6-vm-trophy-library.md#absent"),
                           ("test", "tests/absent.py")):
            with self.subTest(key=key), self.assertRaises(C.ContractError):
                C.check_library_records([dict(self.record, **{key: value})])
        with self.assertRaises(C.ContractError):
            C.check_library_records([self.record, self.record])
        with self.assertRaises(C.ContractError):
            C.check_library_records({})

    def test_wrong_source_name_identity_type_and_pin_refused(self):
        import copy
        for key, value in (("name", "absent"), ("module", "other"),
                           ("library", "other"),
                           ("fact", self.record["fact"].replace(LOCK[:12], "deadbee")),
                           ("fact", "read:libSceNpTrophy.sprx@11.00#0x12a0")):
            with self.subTest(key=key, value=value), self.assertRaises(C.ContractError):
                C.library_nids([dict(self.record, **{key: value})], self.reader(), LOCK)
        for mode in ("import", "object", "duplicate"):
            doc = copy.deepcopy(self.doc)
            lib = doc["libraries"][0]
            if mode == "import":
                lib["export"] = False
            elif mode == "object":
                lib["symbols"][0].append("Object")
            else:
                lib["symbols"] *= 2
            reader = C.DictReader({self.SOURCE: json.dumps(doc).encode()}, LOCK)
            with self.subTest(mode=mode), self.assertRaises(C.ContractError):
                C.library_nids([self.record], reader, LOCK)

    def test_runtime_structure_assertions_and_paths(self):
        st = dict(name="own_record", header="runtime/vmlib/own/abi.h", size=16,
                  defined_by="userspace", fact="read:libSceNpTrophy.sprx@11.00#0x1e49",
                  field=[dict(name="size", offset=0, size=8)])
        C.check_structs([st])
        self.assertEqual(C.layout_path(st["header"]), "runtime/vmlib/own/abi_layout.h")
        self.assertIn("__builtin_offsetof(struct own_record, size)", C.gen_layout(st["header"], [st]))
        for change in (dict(header="compat/own.h"), dict(header="runtime/../own.h"),
                       dict(defined_by="personality")):
            with self.subTest(change=change), self.assertRaises(C.ContractError):
                C.check_structs([dict(st, **change)])


if __name__ == "__main__":
    unittest.main()
