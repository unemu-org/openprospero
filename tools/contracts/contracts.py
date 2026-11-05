#!/usr/bin/env python3
"""The contract generator (op-5xv.1, chapter 11, docs/research/m1-contracts.md).

Reads contracts/<personality>/*.toml, orbdata at the commit in contracts/orbdata.lock, orbsdk's
abi/orbis_abi.h at the commit in contracts/orbsdk.lock and FreeBSD at the commit in tools/pins,
all only through git (never a working copy). Generates kernel/sys/compat/<personality>/
syscalls.master, kernel/sys/compat/sce/sce_authinfo_policy.h from runtime/policies/authinfo.toml
(authinfo.py, op-gf6.5), sce_budget_policy.h from runtime/policies/budgets.toml
(budgets.py, op-mol.13; checked against the console fixture), for every header named in types.toml a <header>_layout.h of _Static_assert
lines, and compat/<personality>/<personality>_freebsd_layout.h for FreeBSD's own types
(docs/research/m1-struct-layouts.md); checks that every fact holds and that the committed files
are what the contracts generate; prints a coverage report.

  contracts.py gen      write the generated files
  contracts.py check    every fact and every generated file; exit 1 on any drift
  contracts.py report   coverage report (Markdown) on stdout

Environment: ORBDATA (default ~/src/orbkit-dev/orbdata), PS4ABI_STORE (authinfo store: entries,
default ~/ps4-abi-store), ORBSDK (default
~/src/orbis-ports/orbsdk), FREEBSD_SRC (default ~/src/orbkit-dev/freebsd-src). Standard library only (Python 3.11+, tomllib).
"""
import argparse
import json
import os
import re
import struct
import subprocess
import sys
import tempfile

if sys.version_info < (3, 11):
    sys.exit(f"contracts: needs Python 3.11 or later (tomllib), this is {sys.version.split()[0]}")
import tomllib  # noqa: E402

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
PERSONALITY = "orbis"
NSYSCALLS = 1024
CLASSES = ("freebsd", "adapter", "sony")
STATUSES = ("missing", "partial", "implemented")


import budgets  # runtime/policies/budgets.toml, op-mol.13
import regmgr  # runtime/policies/regmgr.toml, op-mol.26
import authinfo  # noqa: E402  (runtime/policies/authinfo.toml, op-gf6.5)
import source  # noqa: E402  (the package's C and Python source reader)
from facts import (  # noqa: E402,F401  (the package's facts module, re-exported)
    ContractError, DictReader, GitReader, check_field_fact, check_orbsdk_fact, check_struct_fact,
    check_syscall_fact, orbsdk_constant, parse_fact, resolve, select)


# --- Contracts ----------------------------------------------------------------------------------

def load_toml(path, key):
    with open(path, "rb") as f:
        return tomllib.load(f).get(key, [])


IDENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
AUDIT = re.compile(r"AUE_[A-Z0-9_]+")
RECORD_FIELDS = {"nr": int, "name": str, "fact": str, "class": str, "status": str, "test": str,
                 "proto": str, "freebsd": str, "audit": str, "overrides_freebsd": bool,
                 "override_reason": str, "requires_module": str, "withheld": str}
# Only these statuses give a live entry in the table; a `missing` record stays UNIMPL like a
# number without a record (docs/research/m1-syscall-table.md, point 2).
LIVE = ("partial", "implemented")
# The FreeBSD modules a NOSTD entry can come from, and the file that declares each (READ:
# DECLARE_MODULE and MODULE_VERSION(<module>, 1) there at the pin; check_nostd verifies it).
MODULE_SOURCES = {"sem": "sys/kern/uipc_sem.c", "mqueuefs": "sys/kern/uipc_mqueue.c"}
ANCHOR_CHARS = re.compile(r"[^\"\\\n\r\t\0]+")


def is_live(rec):
    return rec["status"] in LIVE


def split_test(test):
    """`tests/<path>` or `tests/<path>#<check name>`: (path, anchor or None)."""
    path, sep, anchor = test.partition("#")
    return path, (anchor if sep else None)


def check_names(path, text):
    """The check names a test file states as one plain string literal in the check-name
    position: the last argument of `check(...)` in C (an image's `check(bit, ok, "<name>")`),
    the first argument of `r.check(...)` in Python (run.py). A literal anywhere else (printf,
    a comment, another string) is not a check name, and neither is a name built by a macro or
    an f-string: such a check cannot be an anchor. Trailing whitespace is dropped, as the
    output reader (run.py OK_LINE) drops it."""
    lang = "py" if path.endswith(".py") else "c" if path.endswith((".c", ".h")) else None
    if lang is None:
        raise ContractError("contract", f"test {path}: anchors are read from .c and .py files only")
    masked = source.mask(text, lang)
    call = re.compile(r"\br\.check\s*\(" if lang == "py" else r"(?<![\w.>])check\s*\(")
    names = set()
    for m in call.finditer(masked):
        args = source.call_args(text, masked, m.end() - 1)
        if not args:
            continue
        orig, msk = args[0] if lang == "py" else args[-1]
        value = source.string_literal(orig, msk, "\"'" if lang == "py" else '"')
        if value is not None:
            names.add(value.rstrip())
    return names


def check_test(nr, test, repo):
    """The test file exists under tests/; an anchor, if given, is the name of a check in it
    (check_names)."""
    path, anchor = split_test(test)
    if not path.startswith("tests/") or ".." in path.split("/") or os.path.isabs(path):
        raise ContractError("contract", f"syscall {nr}: test {test} is not a path under tests/")
    full = os.path.join(repo, path)
    if not os.path.isfile(full):
        raise ContractError("contract", f"syscall {nr}: test {path} does not exist")
    if anchor is None:
        return
    if not ANCHOR_CHARS.fullmatch(anchor) or anchor != anchor.strip():
        raise ContractError("contract", f"syscall {nr}: test anchor {anchor!r} is not a check "
                                        "name (one line, no quote or backslash)")
    with open(full, encoding="utf-8") as f:
        if anchor not in check_names(path, f.read()):
            raise ContractError("contract", f"syscall {nr}: test {path} has no check named "
                                            f"{anchor!r}")


def check_records(records, repo=REPO):
    """The contract against itself: field types, unique numbers, classes and statuses; for a
    live record a test and, for adapter and sony, a proto; proto never for freebsd; an
    override with its reason; requires_module for freebsd records only; a test file under
    tests/ with an optional #anchor that names a check in it."""
    if not isinstance(records, list):
        raise ContractError("contract", "syscalls.toml: [[syscall]] is not a list of tables")
    seen = set()
    for r in records:
        if not isinstance(r, dict):
            raise ContractError("contract", f"a syscall record is not a table: {r!r}")
        for k, v in r.items():
            if k not in RECORD_FIELDS:
                raise ContractError("contract", f"syscall {r.get('nr')}: unknown field {k}")
            if type(v) is not RECORD_FIELDS[k]:
                raise ContractError("contract", f"syscall {r.get('nr')}: {k} is not "
                                                f"{RECORD_FIELDS[k].__name__}: {v!r}")
        nr = r.get("nr")
        if not isinstance(nr, int) or not 0 <= nr < NSYSCALLS:
            raise ContractError("contract", f"bad nr {nr!r}")
        if nr in seen:
            raise ContractError("contract", f"syscall {nr} twice")
        seen.add(nr)
        for k in ("name", "fact", "class", "status"):
            if k not in r:
                raise ContractError("contract", f"syscall {nr}: no {k}")
        for k in ("name", "freebsd"):
            if k in r and not IDENT.fullmatch(r[k]):
                raise ContractError("contract", f"syscall {nr}: {k} {r[k]!r} is not a C identifier")
        if "audit" in r and not AUDIT.fullmatch(r["audit"]):
            raise ContractError("contract", f"syscall {nr}: audit {r['audit']!r} is not AUE_*")
        parse_fact(r["fact"])
        if "proto" in r:
            check_proto(r["proto"], nr)
        if r["class"] not in CLASSES or r["status"] not in STATUSES:
            raise ContractError("contract", f"syscall {nr}: class/status {r['class']}/{r['status']}")
        if r["class"] == "freebsd" and "proto" in r:
            raise ContractError("contract", f"syscall {nr}: proto is for adapter and sony only")
        if r["class"] != "freebsd" and is_live(r) and "proto" not in r:
            raise ContractError("contract", f"syscall {nr}: a live {r['class']} record needs proto")
        if "freebsd" in r and r["class"] == "sony":
            raise ContractError("contract", f"syscall {nr}: a sony call has no FreeBSD name")
        if "withheld" in r:
            w = r["withheld"]
            if r["class"] != "freebsd" or not w.strip() or any(c in w for c in "\n\r\0"):
                raise ContractError("contract", f"syscall {nr}: withheld is a one-line reason, "
                                                "for freebsd records only")
            if is_live(r):
                raise ContractError("withheld", f"syscall {nr}: withheld from Sony processes "
                                                f"({w}); it cannot be {r['status']}")
        if "requires_module" in r and (r["class"] != "freebsd"
                                       or r["requires_module"] not in MODULE_SOURCES):
            raise ContractError("contract", f"syscall {nr}: requires_module is for freebsd "
                                            f"records, one of {sorted(MODULE_SOURCES)}")
        if "overrides_freebsd" in r or "override_reason" in r:
            reason = r.get("override_reason", "")
            if r.get("overrides_freebsd") is not True or not reason.strip() \
                    or any(c in reason for c in "\n\r\0"):
                raise ContractError("contract", f"syscall {nr}: overrides_freebsd = true and a "
                                                "one-line override_reason go together")
        if "test" in r:
            check_test(nr, r["test"], repo)
        elif is_live(r):
            raise ContractError("contract", f"syscall {nr}: a live record needs a test")


def check_undecided(undecided, records):
    """`undecided` lists the numbers S06 left undecided: distinct numbers below 1024 without
    a record (they stay UNIMPL until a spike decides them; the report counts them)."""
    if not isinstance(undecided, list) or not all(type(n) is int and 0 <= n < NSYSCALLS
                                                  for n in undecided) \
            or len(set(undecided)) != len(undecided):
        raise ContractError("contract", f"undecided = {undecided!r} is not a list of distinct "
                                        "syscall numbers")
    both = sorted(set(undecided) & {r["nr"] for r in records})
    if both:
        raise ContractError("contract", f"syscall {both[0]}: undecided and with a record")


# The tests' ENOSYS probes: a test calls these numbers and expects ENOSYS, the orbis_nosys log
# line and the orbis:::nosys probe. tests/orbis/images/*.c and *.h define them as
# ENOSYS_PROBE_<name>; tests/orbis/run.py reads them through probe_defines().
PROBE_DEFINE = re.compile(r"^[ \t]*#[ \t]*define[ \t]+(ENOSYS_PROBE_\w*)(.*)$", re.M)
PROBE_SOURCES = "tests/orbis/images"


def probe_defines(repo):
    """{ENOSYS_PROBE_<name>: (nr, file)} of every probe define in the test images' .c and .h
    files (comments ignored). A define whose value is not one C integer constant is an error,
    and so is no define at all: the check must not silently have nothing to check."""
    out = {}
    d = os.path.join(repo, PROBE_SOURCES)
    for n in sorted(os.listdir(d)):
        if not n.endswith((".c", ".h")):
            continue
        rel = f"{PROBE_SOURCES}/{n}"
        with open(os.path.join(d, n)) as f:
            masked = source.join_continuations(source.mask(f.read(), "c"))
        for m in PROBE_DEFINE.finditer(masked):
            name, value = m.group(1), m.group(2).strip()
            nr = source.c_int(value) if m.group(2)[:1] in (" ", "\t") else None
            if nr is None:
                raise ContractError("probe", f"{rel}: #define {name} {value!r} is not one C "
                                             "integer constant")
            if name in out and out[name][0] != nr:
                raise ContractError("probe", f"{rel}: {name} defined twice ({out[name][0]}, {nr})")
            out[name] = (nr, rel)
    if not out:
        raise ContractError("probe", f"no #define ENOSYS_PROBE_* in {PROBE_SOURCES}; the check "
                                     "that no live record takes a probe has nothing to check")
    return out


def enosys_probes(repo):
    """{nr: file} of every ENOSYS probe number."""
    return {nr: f for nr, f in probe_defines(repo).values()}


def check_probes(records, probes):
    """A live record on a number a test uses as its ENOSYS probe would make that test fail
    (or, worse, pass for the wrong reason); the test must pick another number first."""
    for r in records:
        if is_live(r) and r["nr"] in probes:
            raise ContractError("probe", f"syscall {r['nr']}: live, but {probes[r['nr']]} uses "
                                         "it as an ENOSYS probe; move the probe first")


# --- syscalls.master ----------------------------------------------------------------------------

# Columns are separated by any whitespace: FreeBSD's own file has `41\tAUE_DUP\t\tSTD`,
# `554\tAUE_GETDIRENTRIES STD` and `600     AUE_PDRFORK     STD` at the pin.
ENTRY = re.compile(r"^(\d+)(?:-(\d+))?\s+(AUE_\w+)\s+(\S+)\s*(.*)$")
# Any line that starts with a digit is an entry line, so a malformed one ("77", "12abc") is
# named by parse_master instead of skipped.
ENTRY_LINE = re.compile(r"^(\d+)(?:-(\d+))?")
FUNC = re.compile(r"([A-Za-z_][A-Za-z0-9_]*)\s*\(")


def entry_line_numbers(lines):
    """Every number an entry line (a line that starts with a digit) names, ranges expanded."""
    out = set()
    for line in lines:
        m = ENTRY_LINE.match(line)
        if m:
            out.update(range(int(m.group(1)), int(m.group(2) or m.group(1)) + 1))
    return out


def parse_master(text):
    """{nr: (audit, [flags], body lines or [], function name)} of a syscalls.master; ranges
    are expanded. Comments, preprocessor lines and blank lines are dropped. Every number an
    entry line names must be parsed: a line the parser cannot read is an error, not a gap."""
    entries, lines, i = {}, text.splitlines(), 0
    while i < len(lines):
        line = lines[i]
        i += 1
        m = ENTRY.match(line)
        if not m:
            continue
        lo, hi = int(m.group(1)), int(m.group(2) or m.group(1))
        audit, flags, rest = m.group(3), m.group(4).split("|"), m.group(5)
        body = []
        if rest.endswith("{"):
            while i < len(lines) and lines[i] != "\t}":
                body.append(lines[i])
                i += 1
            i += 1
        fm = FUNC.search(" ".join(body))
        name = fm.group(1) if fm else rest
        for nr in range(lo, hi + 1):
            entries[nr] = (audit, flags, body, name)
    lost = entry_line_numbers(lines) - set(entries)
    if lost:
        raise ContractError("freebsd", f"syscalls.master: entry lines name {len(lost)} "
                                       f"number(s) the parser did not read: {sorted(lost)[:10]}")
    return entries


HEADER = """\
; Orbis (PS4 11.00) system call table.
;
; GENERATED by tools/contracts from contracts/orbis/syscalls.toml and FreeBSD's
; sys/kern/syscalls.master at the commit in tools/pins; do not edit. Each entry
; carries its class and its fact. Every number below 1024 without a record is
; UNIMPL: it returns ENOSYS through orbis_nosys(), which logs one rate-limited
; line and fires orbis:::nosys (chapter 10). Numbers from 1024 up take the same
; path.
;
; Regenerate the orbis_*.c/h files with tools/build/sysent.sh.

#include <sys/param.h>
#include <sys/sysent.h>
#include <sys/sysproto.h>
#include <compat/orbis/orbis_proto.h>

"""


PROTO = re.compile(r"([A-Za-z_][A-Za-z0-9_ ]*?[ *]+)([A-Za-z_][A-Za-z0-9_]*)\((.*)\);")
PROTO_CHARS = re.compile(r"[A-Za-z0-9_ *,()\[\];]+")


def split_params(params, nr):
    """The top-level comma-separated parameters of a prototype's list; parentheses balanced."""
    out, depth, cur = [], 0, ""
    for c in params:
        if c == "(":
            depth += 1
        elif c == ")":
            depth -= 1
            if depth < 0:
                raise ContractError("contract", f"syscall {nr}: unbalanced parentheses in proto")
        if c == "," and depth == 0:
            out.append(cur.strip())
            cur = ""
        else:
            cur += c
    if depth != 0:
        raise ContractError("contract", f"syscall {nr}: unbalanced parentheses in proto")
    out.append(cur.strip())
    if any(not p for p in out):
        raise ContractError("contract", f"syscall {nr}: an empty parameter in proto")
    return out


def check_proto(proto, nr):
    """One C prototype on one line: `<type> <name>(<params>);` with only the characters a
    prototype needs (no tab, newline, brace or second statement), so it cannot become another
    table entry. Returns (head, params)."""
    if not PROTO_CHARS.fullmatch(proto) or proto.count(";") != 1:
        raise ContractError("contract", f"syscall {nr}: proto {proto!r} holds characters a "
                                        "prototype does not need, or more than one statement")
    m = PROTO.fullmatch(proto.strip())
    if not m:
        raise ContractError("contract", f"syscall {nr}: proto {proto!r} is not "
                                        "`<type> <name>(<params>);`")
    head = f"{m.group(1).strip()}{' ' if not m.group(1).rstrip().endswith('*') else ''}" \
           f"{m.group(2)}"
    params = split_params(m.group(3), nr)
    return head, params


def format_proto(proto, nr):
    """The prototype as syscalls.master spells it: `(void)` on one line, otherwise one
    parameter per line (FreeBSD's style)."""
    head, params = check_proto(proto, nr)
    if params == ["void"]:
        return [f"\t\t{head}(void);"]
    return [f"\t\t{head}("] + [f"\t\t    {p}{',' if i < len(params) - 1 else ''}"
                               for i, p in enumerate(params)] + ["\t\t);"]


COMPAT = re.compile(r"COMPAT(\d+)")
EXTRA_FLAGS = {"CAPENABLED", "NORETURN"}


def entry_kind(flags):
    """What a FreeBSD entry is to the personality: STD, COMPATn or NOSTD (each with
    CAPENABLED and NORETURN at most), or anything else spelled as its flags (OBSOL, UNIMPL,
    RESERVED, SYSMUX, plain COMPAT, NODEF, NOTSTATIC, NOLIB, more than one type)."""
    kinds = [f for f in flags if f not in EXTRA_FLAGS]
    if len(kinds) == 1 and (kinds[0] in ("STD", "NOSTD") or COMPAT.fullmatch(kinds[0])):
        return kinds[0]
    return "|".join(flags)


def check_freebsd_record(rec, freebsd):
    """A freebsd record of any status against FreeBSD's entry at the pin: the entry exists,
    has the record's name, is STD, COMPATn or NOSTD, and NOSTD goes with requires_module."""
    nr = rec["nr"]
    fb = freebsd.get(nr)
    if fb is None:
        raise ContractError("freebsd", f"syscall {nr}: FreeBSD has no entry with this number")
    _, flags, _, name = fb
    want = rec.get("freebsd", rec["name"])
    if name != want:
        raise ContractError("freebsd", f"syscall {nr}: FreeBSD names it {name}, the contract {want}")
    kind = entry_kind(flags)
    if kind != "STD" and kind != "NOSTD" and not COMPAT.fullmatch(kind):
        raise ContractError("freebsd", f"syscall {nr}: FreeBSD entry is {'|'.join(flags)}; only "
                                       "STD, COMPATn and NOSTD (CAPENABLED, NORETURN) are taken")
    if (kind == "NOSTD") != ("requires_module" in rec):
        raise ContractError("freebsd", f"syscall {nr}: FreeBSD entry is {'|'.join(flags)}; "
                                       "requires_module goes with NOSTD entries and only with them")
    return kind


def gen_entry(rec, freebsd, env):
    """The lines of one live entry (status partial or implemented)."""
    nr = rec["nr"]
    out = [f"; {rec['class']} {rec['fact']}"]
    fb = freebsd.get(nr)
    if rec["class"] == "freebsd":
        kind = check_freebsd_record(rec, freebsd)
        audit, flags, body, name = fb
        # NOPROTO: FreeBSD's sys_<name> (freebsd<n>_<name> for COMPATn) with the argument
        # structure from sys/sysproto.h; CAPENABLED dropped (no capability mode for Sony
        # processes), NORETURN kept.
        keep = [f for f in flags if f == "NORETURN"]
        if COMPAT.fullmatch(kind):
            check_compat(nr, kind, env)
            head = [kind, "NOPROTO"]
        elif kind == "NOSTD":
            check_nostd(nr, rec["requires_module"], f"sys_{name}", env)
            head = ["NOPROTO"]
        else:
            head = ["NOPROTO"]
        out.append(f"{nr}\t{audit}\t{'|'.join(head + keep)} {{")
        out.extend(body)
    else:
        # A personality entry of our own (STD: orbis_* or the Sony name) in a number that
        # FreeBSD's table at the pin gives a live native call must say so: adapters wrap that
        # call, sony calls reuse the number for something else (chapter 03).
        live = fb is not None and "STD" in fb[1]
        if live and not rec.get("overrides_freebsd"):
            raise ContractError("freebsd", f"syscall {nr}: FreeBSD's {fb[3]} is a live STD "
                                           "entry; set overrides_freebsd = true with a reason")
        if rec.get("overrides_freebsd") and not live:
            raise ContractError("freebsd", f"syscall {nr}: overrides_freebsd, but FreeBSD has no "
                                           "live STD entry with this number")
        audit = rec.get("audit") or (fb[0] if rec["class"] == "adapter" and fb else "AUE_NULL")
        out.append(f"{nr}\t{audit}\tSTD {{")
        out.extend(format_proto(rec["proto"], nr))
    out.append("\t}")
    return out


def check_compat(nr, kind, env):
    """A live COMPATn entry: FreeBSD's generator takes it only with compat_set="native" in
    syscalls.conf (MEASURED: a Lua error otherwise), and without COMPAT_FREEBSDn in the kernel
    configuration the entry silently becomes nosys, which bypasses orbis_nosys (no log line,
    no probe)."""
    if env.compat_set() != "native":
        raise ContractError("compat", f"syscall {nr}: a live {kind} entry needs "
                                      f'compat_set="native" in syscalls.conf')
    option = f"COMPAT_FREEBSD{COMPAT.fullmatch(kind).group(1)}"
    if option not in env.options():
        raise ContractError("compat", f"syscall {nr}: a live {kind} entry needs options "
                                      f"{option} in each kernel configuration "
                                      f"({', '.join(f'{a}: {KERNCONFS[a]}' for a in KERNEL_ARCHES)} "
                                      "and what they include)")


def check_nostd(nr, module, func, env):
    """A live NOSTD entry calls FreeBSD's function in a module, the way linux does with
    mqueuefs: the personality declares MODULE_DEPEND(orbis, <module>, 1, 1, 1) and the
    function is not static in the module's source."""
    if module not in env.module_depends():
        raise ContractError("nostd", f"syscall {nr}: a live NOSTD entry needs "
                                     f"MODULE_DEPEND({PERSONALITY}, {module}, 1, 1, 1) in "
                                     f"kernel/sys/compat/{PERSONALITY}")
    if env.visibility(module, func) != "extern":
        raise ContractError("nostd", f"syscall {nr}: {func} is static in "
                                     f"{MODULE_SOURCES[module]}; a live entry cannot reach it")


def gen_master(records, freebsd, env):
    by_nr = {r["nr"]: r for r in records if is_live(r)}
    for r in records:
        if r["class"] == "freebsd":
            check_freebsd_record(r, freebsd)
    out, gap = [HEADER.rstrip("\n"), ""], None

    def flush(end):
        if gap is not None:
            rng = f"{gap}" if gap == end else f"{gap}-{end}"
            out.append(f"{rng}\tAUE_NULL\tUNIMPL\tnosys")

    for nr in range(NSYSCALLS):
        if nr in by_nr:
            flush(nr - 1)
            gap = None
            out.extend(gen_entry(by_nr[nr], freebsd, env))
        elif gap is None:
            gap = nr
    flush(NSYSCALLS - 1)
    return "\n".join(out) + "\n"


# --- What a live COMPATn or NOSTD entry needs from outside the table ---------------------------

KERNCONF = "OPENPROSPERO"
KERNEL_ARCHES = ("amd64", "arm64")
KERNCONFS = {"amd64": KERNCONF, "arm64": "OPENPROSPERO_ARM64"}
CONF_LINE = re.compile(r"^\s*(include|options|option|nooptions|nooption)\s+(.*)$")
CONF_NAME = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_.-]*")
CONF_OPTION = re.compile(r'\s*([A-Za-z0-9_]+)(?:\s*=\s*(?:"[^"]*"|[^,\s"]+))?\s*(?:,|$)')


def conf_options(rest, where):
    """The option names of one `options A, B=1, C="x, y"` list."""
    names, i = [], 0
    rest = rest.rstrip()
    while i < len(rest):
        m = CONF_OPTION.match(rest, i)
        if not m or m.end() == i:
            raise ContractError("kernconf", f"{where}: cannot read the option list {rest!r}")
        names.append(m.group(1))
        i = m.end()
    return names


def strip_conf_comment(line):
    """The line without a `#` comment (a `#` inside double quotes is not one)."""
    quoted = False
    for i, c in enumerate(line):
        if c == '"':
            quoted = not quoted
        elif c == "#" and not quoted:
            return line[:i]
    return line


def kernel_options(repo, freebsd, name=KERNCONF, arch="amd64"):
    """The options the kernel is built with, read the way config(8) reads them when
    Makefile.inc1 runs it (`cd sys/<arch>/conf; config -I KERNCONFDIR -I KRNLCONFDIR
    KERNCONFDIR/<name>`, KERNCONFDIR = kernel/conf from tools/build/build.sh):

    - DEFAULTS from the current directory, sys/<arch>/conf, if it is there (main.cc), then
      kernel/conf/<name>;
    - an include tries the current directory, then ../../conf (sys/conf) for a name that
      does not start with . or /, then the -I paths in the order config keeps them:
      SLIST_INSERT_HEAD puts the last -I first, so sys/<arch>/conf, then kernel/conf
      (lang.l include());
    - option/options add, nooption/nooptions remove (lang.l keywords).

    FreeBSD's files are read at the pin, kernel/conf from the repository."""
    opts = set()

    def freebsd_file(path):
        try:
            return freebsd.read(path).decode()
        except ContractError:
            return None

    def repo_file(path):
        full = os.path.join(repo, path)
        if not os.path.isfile(full):
            return None
        with open(full) as f:
            return f.read()

    def find(n):
        tries = [lambda: freebsd_file(f"sys/{arch}/conf/{n}")]
        if not n.startswith((".", "/")):
            tries.append(lambda: freebsd_file(f"sys/conf/{n}"))
        tries += [lambda: freebsd_file(f"sys/{arch}/conf/{n}"),
                  lambda: repo_file(f"kernel/conf/{n}")]
        for t in tries:
            text = t()
            if text is not None:
                return text
        raise ContractError("kernconf", f"include {n}: config(8) would not find it")

    def parse(text, where, depth):
        if depth > 8:
            raise ContractError("kernconf", f"{where}: includes nested too deep")
        for line in text.splitlines():
            m = CONF_LINE.match(strip_conf_comment(line))
            if not m:
                continue
            kw, rest = m.groups()
            if kw == "include":
                n = rest.strip()
                if len(n) >= 2 and n[0] == n[-1] == '"':
                    n = n[1:-1]
                if not CONF_NAME.fullmatch(n):
                    raise ContractError("kernconf", f"{where}: include {n!r} is not a config "
                                                    "file name")
                parse(find(n), n, depth + 1)
                continue
            for o in conf_options(rest, where):
                (opts.add if kw.startswith("option") else opts.discard)(o)

    defaults = freebsd_file(f"sys/{arch}/conf/DEFAULTS")
    if defaults is not None:
        parse(defaults, "DEFAULTS", 0)
    main = repo_file(f"kernel/conf/{name}")
    if main is None:
        raise ContractError("kernconf", f"kernel/conf/{name} does not exist")
    parse(main, name, 0)
    return opts


MODULE_MAKEFILE = f"kernel/sys/modules/{PERSONALITY}/Makefile"


def module_sources(repo):
    """The .c files of the personality's kld: SRCS (= and +=) of its Makefile, each found
    through .CURDIR and then .PATH, the way make finds them."""
    with open(os.path.join(repo, MODULE_MAKEFILE)) as f:
        text = source.join_continuations(f.read())
    curdir = os.path.dirname(os.path.join(repo, MODULE_MAKEFILE))
    dirs, srcs = [curdir], []
    for line in text.splitlines():
        line = line.split("#", 1)[0]
        if re.match(r"^\s+SRCS\s*\+?=", line):
            raise ContractError("nostd", f"{MODULE_MAKEFILE}: indented SRCS line")
        m = re.match(r"^\.PATH:\s*(.*)$", line)
        if m:
            for d in m.group(1).split():
                if not d.startswith("${.CURDIR}") or "$" in d[len("${.CURDIR}"):]:
                    raise ContractError("nostd", f"{MODULE_MAKEFILE}: .PATH {d} is not under "
                                                 "${.CURDIR}")
                dirs.append(os.path.normpath(curdir + d[len("${.CURDIR}"):]))
            continue
        m = re.match(r"^SRCS\s*\+?=\s*(.*)$", line)
        if m:
            srcs += [w for w in m.group(1).split() if w.endswith(".c")]
    if not srcs:
        raise ContractError("nostd", f"{MODULE_MAKEFILE}: no .c in SRCS")
    out = []
    for n in srcs:
        found = [os.path.join(d, n) for d in dirs if os.path.isfile(os.path.join(d, n))]
        if not found:
            raise ContractError("nostd", f"{MODULE_MAKEFILE}: SRCS {n} is in no .PATH directory")
        out.append(found[0])
    return out


MODULE_DEPEND = re.compile(rf"^MODULE_DEPEND\(\s*{PERSONALITY}\s*,\s*(\w+)\s*,\s*1\s*,"
                           r"\s*1\s*,\s*1\s*\)")


def module_depends_in(text):
    """The modules one C file's MODULE_DEPEND(orbis, <m>, 1, 1, 1) lines name: in column 0,
    outside every preprocessor conditional, after comments and string literals are masked."""
    out = set()
    for line in source.unconditional_lines(source.mask(text, "c")):
        m = MODULE_DEPEND.match(line)
        if m:
            out.add(m.group(1))
    return out


def module_depends(repo):
    """The modules the personality's kld depends on, over all of its sources."""
    out = set()
    for path in module_sources(repo):
        with open(path) as f:
            out |= module_depends_in(f.read())
    return out


def function_visibility(freebsd, module, func):
    """Whether FreeBSD's <func> is "extern" or "static" in the module's source at the pin (by FreeBSD's
    style: the definition starts in column 0 with its type on the line above). The
    file must declare the module at version 1."""
    path = MODULE_SOURCES[module]
    text = freebsd.read(path).decode()
    if not re.search(rf"^DECLARE_MODULE\({module},", text, re.M) \
            or not re.search(rf"^MODULE_VERSION\({module}, 1\);", text, re.M):
        raise ContractError("nostd", f"{path} does not declare module {module} at version 1")
    lines = text.splitlines()
    defined, static = False, False
    for i, line in enumerate(lines):
        m = re.match(rf"^(.*?)\b{re.escape(func)}\s*\(", line)
        if not m:
            continue
        pre = m.group(1)
        if pre == "":
            defined = True
            pre = lines[i - 1] if i else ""
        if re.search(r"\bstatic\b", pre):
            static = True
    if not defined:
        raise ContractError("nostd", f"{path} has no definition of {func} in column 0")
    return "static" if static else "extern"


CONF_KEY = re.compile(r"^\s*([^=\s]+)\s*=(.*)$")


def read_compat_set(text):
    """compat_set from a syscalls.conf, read as sys/tools/syscalls/config.lua reads it:
    whole-line # comments dropped; `key=value` with a double-quoted value (only a comment may
    follow) or a bare one (a trailing comment dropped, no whitespace inside). Absent, it is
    config.lua's default, "native". Twice, or a line config.lua would abort on, is an error."""
    found = []
    for line in text.splitlines():
        line = re.sub(r"^\s*#.*", "", line)
        if not line.strip():
            continue
        m = CONF_KEY.match(line)
        if not m:
            raise ContractError("compat", f"syscalls.conf: malformed line {line!r}")
        if m.group(1) != "compat_set":
            continue
        v = m.group(2).strip()
        q = re.fullmatch(r'"([^"`]*)"\s*(?:#.*)?', v)
        if q:
            found.append(q.group(1))
        else:
            v = re.sub(r"#.*$", "", v).strip()
            if re.search(r"[\s\"`]", v):
                raise ContractError("compat", f"syscalls.conf: malformed line {line!r}")
            found.append(v)
    if len(found) > 1:
        raise ContractError("compat", "syscalls.conf: compat_set is set more than once")
    return found[0] if found else "native"


class Env:
    """What live COMPATn and NOSTD entries need, read only when one asks."""

    def __init__(self, repo, freebsd):
        self.repo, self.freebsd, self._cache = repo, freebsd, {}

    def _get(self, key, fn):
        if key not in self._cache:
            self._cache[key] = fn()
        return self._cache[key]

    def options(self):
        return self._get("options", lambda: set.intersection(*(
            kernel_options(self.repo, self.freebsd, name=KERNCONFS[arch], arch=arch)
            for arch in KERNEL_ARCHES)))

    def compat_set(self):
        def read():
            with open(os.path.join(self.repo, "kernel", "sys", "compat", PERSONALITY,
                                   "syscalls.conf")) as f:
                return read_compat_set(f.read())
        return self._get("compat_set", read)

    def module_depends(self):
        return self._get("module_depends", lambda: module_depends(self.repo))

    def visibility(self, module, func):
        return self._get(("vis", module, func),
                         lambda: function_visibility(self.freebsd, module, func))


def normalized(text):
    """A syscalls.master without comments: what the table means, for comparisons."""
    return {nr: (a, sorted(f), [b.strip() for b in body], n)
            for nr, (a, f, body, n) in parse_master(text).items()}


# --- Struct layout asserts ----------------------------------------------------------------------

def facts_of(rec):
    """A struct's or a field's facts as a list (a string or a list of them)."""
    f = rec.get("fact", [])
    return f if isinstance(f, list) else [f]


def cstr(text):
    """A C string literal (facts hold no quote or backslash, parse_fact)."""
    return '"' + text + '"'


def assert_lines(st):
    """The _Static_assert lines of one struct: size, alignment, each field's offset and size;
    every message names the facts the number rests on (a field without facts of its own rests
    on the struct's)."""
    t, n = f"struct {st['name']}", st["name"]
    whole = "; ".join(facts_of(st))
    size = st["size"]
    out = [f"_Static_assert(sizeof({t}) == {size:#x},",
           f"    {cstr(f'{n}: size {size:#x} ({whole})')});"]
    if "align" in st:
        align = st["align"]
        out += [f"_Static_assert(_Alignof({t}) == {align},",
                f"    {cstr(f'{n}: alignment {align} ({whole})')});"]
    for f in st.get("field", []):
        fn, off, fsize = f["name"], f["offset"], f["size"]
        why = "; ".join(facts_of(f)) or whole
        offsetof = "__builtin_offsetof" if st.get("defined_by") == "userspace" else "__offsetof"
        out += [f"_Static_assert({offsetof}({t}, {fn}) == {off:#x},",
                f"    {cstr(f'{n}.{fn}: offset {off:#x} ({why})')});",
                f"_Static_assert(sizeof((({t} *)0)->{fn}) == {fsize:#x},",
                f"    {cstr(f'{n}.{fn}: size {fsize:#x} ({why})')});"]
    out.append("")
    return out


def gen_layout(header, structs):
    guard = "_" + re.sub(r"[^A-Za-z0-9]", "_", header).upper() + "_LAYOUT_"
    out = [f"/* GENERATED by tools/contracts from contracts/{PERSONALITY}/types.toml; do not edit.",
           f" * Included at the end of {header}: the definitions are written by hand, the",
           " * layout they must have is the contract's. */",
           f"#ifndef {guard}", f"#define {guard}", ""]
    for st in structs:
        out += assert_lines(st)
    out.append(f"#endif /* {guard} */")
    return "\n".join(out) + "\n"


FREEBSD_LAYOUT = f"compat/{PERSONALITY}/{PERSONALITY}_freebsd_layout.h"


def gen_freebsd_layout(structs):
    """One header of asserts on FreeBSD's own types at the pin (defined_by = "freebsd"). It is
    self-contained: the defines that expose a type (`requires_define`), <sys/param.h>, then each
    type's header. A personality source includes it before anything else, so the defines take
    effect; asserts are compile-time only."""
    guard = "_" + re.sub(r"[^A-Za-z0-9]", "_", FREEBSD_LAYOUT).upper() + "_"
    out = [f"/* GENERATED by tools/contracts from contracts/{PERSONALITY}/types.toml; do not edit.",
           " * FreeBSD's own types the personality copies to or from a Sony process, held to the",
           " * layout the contract's facts give. Included first by orbis_sysvec.c. */",
           f"#ifndef {guard}", f"#define {guard}", ""]
    defines = sorted({st["requires_define"] for st in structs if "requires_define" in st})
    out += [f"#define\t{d}" for d in defines] + ([""] if defines else [])
    out.append("#include <sys/param.h>")
    for h in sorted({st["header"] for st in structs}):
        out.append(f"#include <{h}>")
    out.append("")
    for st in structs:
        out += assert_lines(st)
    out.append(f"#endif /* {guard} */")
    return "\n".join(out) + "\n"


def layout_path(header):
    stem, _ = os.path.splitext(header)
    if header.startswith("runtime/"):
        return f"{stem}_layout.h"
    return f"kernel/sys/{stem}_layout.h"


STRUCT_KEYS = {"name", "header", "size", "align", "fact", "field", "defined_by",
               "requires_define", "orbsdk_prefix"}
FIELD_KEYS = {"name", "offset", "size", "fact", "orbsdk_name", "accessor"}
ORBSDK_PREFIX = re.compile(r"[A-Z][A-Z0-9_]*_")
ORBSDK_CONST = re.compile(r"[A-Z][A-Z0-9_]*")
DEFINED_BY = ("personality", "freebsd", "userspace")
HEADER_PATH = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_/.-]*\.h")


def is_int(x, least):
    return type(x) is int and x >= least


def check_fact_list(what, facts):
    if not facts or not all(isinstance(f, str) for f in facts):
        raise ContractError("contract", f"{what}: fact is a string or a list of them")
    for f in facts:
        parse_fact(f)


def check_structs(structs):
    """types.toml against itself: known keys only, C identifiers, positive integers (not
    bools), a header path (under kernel/sys for the personality's types, FreeBSD's sys/ for
    FreeBSD's), one-line facts, fields unique, not overlapping and inside the size."""
    if not isinstance(structs, list):
        raise ContractError("contract", "types.toml: [[struct]] is not a list of tables")
    seen = set()
    for st in structs:
        if not isinstance(st, dict):
            raise ContractError("contract", f"a struct record is not a table: {st!r}")
        name = st.get("name")
        for k in st:
            if k not in STRUCT_KEYS:
                raise ContractError("contract", f"struct {name!r}: unknown key {k}")
        for k in ("name", "size", "header", "fact"):
            if k not in st:
                raise ContractError("contract", f"struct {name!r}: no {k}")
        if not isinstance(name, str) or not IDENT.fullmatch(name):
            raise ContractError("contract", f"struct {name!r}: name is not a C identifier")
        if not is_int(st["size"], 1) or ("align" in st and not is_int(st["align"], 1)):
            raise ContractError("contract", f"struct {name}: size and align are positive integers")
        by = st.get("defined_by", "personality")
        if by not in DEFINED_BY:
            raise ContractError("contract", f"struct {name}: defined_by {by!r} is not one of "
                                            f"{', '.join(DEFINED_BY)}")
        if "requires_define" in st and (by != "freebsd" or not isinstance(st["requires_define"], str)
                                        or not IDENT.fullmatch(st["requires_define"])):
            raise ContractError("contract", f"struct {name}: requires_define is a C identifier, "
                                            "for a FreeBSD type only")
        h = st["header"]
        if not isinstance(h, str) or not HEADER_PATH.fullmatch(h) or ".." in h.split("/") \
                or os.path.isabs(h) or (by == "freebsd" and not h.startswith("sys/")):
            raise ContractError("contract", f"struct {name}: header {h!r} is not a relative .h "
                                            "path (under sys/ for a FreeBSD type)")
        if (by == "userspace") != h.startswith("runtime/"):
            raise ContractError("contract", f"struct {name}: userspace headers must be under runtime/")
        check_fact_list(f"struct {name}", facts_of(st))
        if "orbsdk_prefix" in st and (not isinstance(st["orbsdk_prefix"], str)
                                      or not ORBSDK_PREFIX.fullmatch(st["orbsdk_prefix"])):
            raise ContractError("contract", f"struct {name}: orbsdk_prefix is an upper-case "
                                            "constant prefix ending in _")
        if name in seen:
            raise ContractError("contract", f"struct {name} twice")
        seen.add(name)
        fields = st.get("field", [])
        if not isinstance(fields, list):
            raise ContractError("contract", f"struct {name}: field is not a list of tables")
        names, spans = set(), []
        for f in fields:
            if not isinstance(f, dict) or not {"name", "offset", "size"} <= set(f) \
                    or not set(f) <= FIELD_KEYS:
                raise ContractError("contract", f"struct {name}: a field needs name, offset and "
                                                "size, and may have fact, orbsdk_name and "
                                                f"accessor: {f!r}")
            if not isinstance(f["name"], str) or not IDENT.fullmatch(f["name"]) \
                    or not is_int(f["offset"], 0) or not is_int(f["size"], 1):
                raise ContractError("contract", f"struct {name}: malformed field {f!r}")
            if "fact" in f:
                check_fact_list(f"struct {name}.{f['name']}", facts_of(f))
            if "orbsdk_name" in f and (not isinstance(f["orbsdk_name"], str)
                                       or not ORBSDK_CONST.fullmatch(f["orbsdk_name"])):
                raise ContractError("contract", f"struct {name}.{f['name']}: orbsdk_name is an "
                                                "upper-case constant name")
            if "accessor" in f and (not isinstance(f["accessor"], str)
                                    or not IDENT.fullmatch(f["accessor"])):
                raise ContractError("contract", f"struct {name}.{f['name']}: accessor is a "
                                                "function name")
            if f["name"] in names:
                raise ContractError("contract", f"struct {name}.{f['name']} twice")
            names.add(f["name"])
            if f["offset"] + f["size"] > st["size"]:
                raise ContractError("contract", f"struct {name}.{f['name']} ends past size")
            for (lo, hi, other) in spans:
                if f["offset"] < hi and lo < f["offset"] + f["size"]:
                    raise ContractError("contract", f"struct {name}.{f['name']} overlaps "
                                                    f"{other}")
            spans.append((f["offset"], f["offset"] + f["size"], f["name"]))


def check_freebsd_types(structs, freebsd):
    """Every FreeBSD type's header (an include path, so sys/<header> in the tree) exists at
    the pin and defines `struct <name> {`."""
    for st in structs:
        if st.get("defined_by") != "freebsd":
            continue
        text = freebsd.read(f"sys/{st['header']}").decode()
        if not re.search(rf"^struct\s+{st['name']}\s*\{{", text, re.M):
            raise ContractError("freebsd", f"struct {st['name']}: FreeBSD's {st['header']} at the "
                                           "pin does not define it")


FREEBSD_LAYOUT_USER = f"compat/{PERSONALITY}/{PERSONALITY}_sysvec.c"


def check_freebsd_layout_included(repo):
    """orbis_sysvec.c, a source of the personality's kld, includes orbis_freebsd_layout.h as its
    first line of code: outside every conditional, after comments, before any other directive
    or declaration (the defines the header sets must come before any system header). Otherwise
    the asserts would not be compiled, or not with their defines."""
    want = f"#include <{FREEBSD_LAYOUT}>"
    path = os.path.join(repo, "kernel", "sys", FREEBSD_LAYOUT_USER)
    if os.path.normpath(path) not in {os.path.normpath(p) for p in module_sources(repo)}:
        raise ContractError("contract", f"{FREEBSD_LAYOUT_USER} is not in {MODULE_MAKEFILE}'s SRCS")
    with open(path) as f:
        masked = source.mask(f.read(), "c")
    lines = masked.split("\n")
    for (depth, _), line in zip(source.line_depths(masked), lines):
        if not line.strip():
            continue
        if depth == 0 and re.sub(r"\s+", " ", line.strip()).replace("# include", "#include") == want:
            return
        break
    raise ContractError("contract", f"{FREEBSD_LAYOUT_USER} does not start with {want}, outside "
                                    "any conditional")


# --- Userspace library exports (chapter 11, ADR-017) --------------------------------------------

EXPORT_KEYS = {"module", "library", "name", "fact", "status", "behaviour", "test"}


def check_library_records(records, repo=REPO):
    """No stored NIDs; names resolve only through the pinned ps4libdoc source."""
    if not isinstance(records, list):
        raise ContractError("contract", "libraries.toml: export must be a list of tables")
    seen = set()
    for r in records:
        if not isinstance(r, dict) or set(r) != EXPORT_KEYS or not all(
                isinstance(v, str) and v and not any(c in v for c in "\n\r\0")
                for v in r.values()):
            raise ContractError("contract", "library export needs exactly " + ", ".join(sorted(EXPORT_KEYS)))
        key = tuple(r[k] for k in ("module", "library", "name"))
        if any(not IDENT.fullmatch(v) for v in key) or key in seen:
            raise ContractError("contract", f"library export identity invalid or duplicated: {key}")
        seen.add(key)
        if r["status"] not in STATUSES:
            raise ContractError("contract", f"library export {key}: invalid status")
        parse_fact(r["fact"])
        ref = r["behaviour"].removeprefix("read:")
        path, sep, anchor = ref.partition("#")
        if not r["behaviour"].startswith("read:") or not sep or not anchor or not (
                path.startswith("docs/research/") and path.endswith(".md")) or ".." in path.split("/"):
            raise ContractError("contract", f"library export {key}: behaviour needs a READ research section")
        try:
            with open(os.path.join(repo, path), encoding="utf-8") as f:
                text = f.read()
        except OSError as e:
            raise ContractError("contract", f"library export {key}: behaviour: {e}") from e
        anchors = {re.sub(r"[^a-z0-9_ -]", "", h.lower()).replace(" ", "-")
                   for h in re.findall(r"^#+ (.+)$", text, re.M)}
        if anchor not in anchors:
            raise ContractError("contract", f"library export {key}: missing behaviour section {anchor}")
        check_test(r["name"], r["test"], repo)


def library_nids(records, reader, lock):
    """Return {(module, library, name): NID} from export rows at the orbdata lock."""
    out = {}
    for r in records:
        parsed = parse_fact(r["fact"])
        if parsed[0] != "orbdata" or not re.fullmatch(
                r"external/ps4libdoc/[^#]+\.json", parsed[2]):
            raise ContractError("fact", f"library export {r['name']}: source must be ps4libdoc")
        lib = resolve(r["fact"], reader, lock)
        if (lib.get("export") is not True or lib.get("module") != r["module"]
                or lib.get("library") != r["library"]):
            raise ContractError("fact", f"library export {r['name']}: wrong module/library or not exported")
        hits = [row for row in lib.get("symbols", []) if isinstance(row, list) and len(row) >= 3
                and row[2] == r["name"] and (len(row) == 3 or row[3] == "Function")]
        if len(hits) != 1 or not re.fullmatch(r"[A-Za-z0-9+\-]{11}", hits[0][0]):
            raise ContractError("fact", f"library export {r['name']}: expected one named function")
        out[(r["module"], r["library"], r["name"])] = hits[0][0]
    if len(set((m, l, n) for (m, l, _), n in out.items())) != len(out):
        raise ContractError("fact", "library exports resolve to duplicate NIDs")
    return out


def library_image(path):
    """Read our built ELF64's SCE tables; no firmware or external Python dependency."""
    try:
        with open(path, "rb") as f:
            data = f.read()
        if data[:7] != b"\x7fELF\x02\x01\x01":
            raise ValueError("not little-endian ELF64")
        phoff, = struct.unpack_from("<Q", data, 32)
        entsz, count = struct.unpack_from("<HH", data, 54)
        if entsz != 56 or count > 64:
            raise ValueError("invalid program header table")
        ph = [struct.unpack_from("<IIQQQQQQ", data, phoff + i * entsz) for i in range(count)]

        def segment(kind):
            rows = [p for p in ph if p[0] == kind]
            if len(rows) != 1:
                raise ValueError(f"expected one program header {kind:#x}")
            return rows[0]

        dyn, dl = segment(2), segment(0x61000000)

        def span(start, size):
            if start < 0 or size < 0 or start + size > len(data):
                raise ValueError("table outside ELF")
            return data[start:start + size]

        tags = []
        for tag, value in struct.iter_unpack("<QQ", span(dyn[2], dyn[5])):
            if tag == 0:
                break
            tags.append((tag, value))
        tv = dict(tags)
        blob = span(dl[2], dl[5])

        def table(tag, size):
            off, n = tv[tag], tv[size]
            if off + n > len(blob):
                raise ValueError("table outside DYNLIBDATA")
            return blob[off:off + n]

        strings = table(0x61000035, 0x61000037)

        def string(off):
            return strings[off:strings.index(0, off)].decode()

        module_tags = [v for t, v in tags if t == 0x6100000d]
        if len(module_tags) != 1:
            raise ValueError("expected one module identity")
        v = module_tags[0]
        module = (string(v & 0xffffffff), (v >> 40) & 255, (v >> 32) & 255, v >> 48)
        libs = {v >> 48: (string(v & 0xffffffff), (v >> 32) & 65535)
                for t, v in tags if t == 0x61000013}
        symbols = []
        for name, info, other, sh, va, size in struct.iter_unpack(
                "<IBBHQQ", table(0x61000039, 0x6100003f)):
            if info >> 4:
                symbols.append((string(name), info, sh, va))
        return dict(data=data, ph=ph, tags=tv, dynamic=tags, module=module, libraries=libs,
                    symbols=symbols, dynlib=blob)
    except (OSError, ValueError, KeyError, IndexError, struct.error) as e:
        raise ContractError("library-image", f"{path}: {e}") from e


def check_library_image(records, reader, lock, path):
    image = library_image(path)
    module = image["module"][0]
    expected = {(m, l, nid) for (m, l, _), nid in library_nids(records, reader, lock).items()
                if m == module}
    if not expected:
        raise ContractError("library-image", f"{path}: no export contracts for {module}")
    actual = []
    alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+-"
    try:
        for name, info, sh, _ in image["symbols"]:
            if not sh:
                continue
            nid, lid, mid = name.split("#")
            def ident(s):
                value = 0
                for c in s:
                    value = value * 64 + alphabet.index(c)
                return value
            if info & 15 != 2 or ident(mid) != image["module"][3]:
                raise ValueError("non-function export or foreign module id")
            actual.append((module, image["libraries"][ident(lid)][0], nid))
    except (ValueError, KeyError) as e:
        raise ContractError("library-image", f"{path}: malformed export: {e}") from e
    if len(actual) != len(expected) or set(actual) != expected:
        raise ContractError("library-image", f"{path}: exports differ from {module}'s contracts")
    return image


# --- The whole: inputs, generation, checks ------------------------------------------------------

class Inputs:
    def __init__(self, repo, orbdata, freebsd_reader, lock, orbsdk=None, orbsdk_lock=None):
        self.repo, self.orbdata, self.freebsd, self.lock = repo, orbdata, freebsd_reader, lock
        self.orbsdk, self.orbsdk_lock = orbsdk, orbsdk_lock
        cdir = os.path.join(repo, "contracts", PERSONALITY)
        self.records = load_toml(os.path.join(cdir, "syscalls.toml"), "syscall")
        self.undecided = load_toml(os.path.join(cdir, "syscalls.toml"), "undecided")
        types = os.path.join(cdir, "types.toml")
        self.structs = load_toml(types, "struct") if os.path.exists(types) else []
        libraries = os.path.join(cdir, "libraries.toml")
        self.exports = load_toml(libraries, "export") if os.path.exists(libraries) else []
        with open(os.path.join(repo, authinfo.POLICY), encoding="utf-8") as f:
            self.authinfo = f.read()
        with open(os.path.join(repo, budgets.POLICY), encoding="utf-8") as f:
            self.budgets = f.read()

    def freebsd_master(self):
        return parse_master(self.freebsd.read("sys/kern/syscalls.master").decode())


def read_lock(repo, what="orbdata"):
    """The commit contracts/<what>.lock pins: `<what> = "<40 hex digits>"`."""
    path = os.path.join(repo, "contracts", f"{what}.lock")
    try:
        with open(path, "rb") as f:
            lock = tomllib.load(f).get(what)
    except (OSError, tomllib.TOMLDecodeError) as e:
        raise ContractError("source", f"contracts/{what}.lock: {e}")
    if not isinstance(lock, str) or not re.fullmatch(r"[0-9a-f]{40}", lock):
        raise ContractError("source", f"contracts/{what}.lock: {what} = {lock!r} is not a "
                                      "full 40-digit commit")
    return lock


def read_freebsd_pin(repo):
    with open(os.path.join(repo, "tools", "pins")) as f:
        m = re.search(r"^FREEBSD_COMMIT=([0-9a-f]{40})$", f.read(), re.M)
    if not m:
        raise ContractError("source", "no FREEBSD_COMMIT in tools/pins")
    return m.group(1)


def open_inputs(repo=REPO):
    lock = read_lock(repo)
    orbdata = GitReader(os.environ.get("ORBDATA", os.path.expanduser("~/src/orbkit-dev/orbdata")),
                        lock, "orbdata")
    freebsd = GitReader(os.environ.get("FREEBSD_SRC",
                                       os.path.expanduser("~/src/orbkit-dev/freebsd-src")),
                        read_freebsd_pin(repo), "FreeBSD")
    # orbsdk's abi/orbis_abi.h, the second fact source (console measurements, op-5xv.3); read
    # only through git at its lock, like orbdata. No checkout fails closed.
    orbsdk_lock = read_lock(repo, "orbsdk")
    orbsdk = GitReader(os.environ.get("ORBSDK", os.path.expanduser("~/src/orbis-ports/orbsdk")),
                       orbsdk_lock, "orbsdk")
    return Inputs(repo, orbdata, freebsd, lock, orbsdk, orbsdk_lock)


def generate(inp):
    """{repo-relative path: text} of every generated file."""
    check_records(inp.records, inp.repo)
    check_undecided(inp.undecided, inp.records)
    check_probes(inp.records, enosys_probes(inp.repo))
    check_structs(inp.structs)
    check_library_records(inp.exports, inp.repo)
    files = {f"kernel/sys/compat/{PERSONALITY}/syscalls.master":
             gen_master(inp.records, inp.freebsd_master(), Env(inp.repo, inp.freebsd))}
    headers, fb = {}, []
    for st in inp.structs:
        if st.get("defined_by") == "freebsd":
            fb.append(st)
        else:
            headers.setdefault(st["header"], []).append(st)
    if fb:
        check_freebsd_types(fb, inp.freebsd)
        check_freebsd_layout_included(inp.repo)
        files[f"kernel/sys/{FREEBSD_LAYOUT}"] = gen_freebsd_layout(fb)
    for header, structs in headers.items():
        files[layout_path(header)] = gen_layout(header, structs)
    policy = authinfo.load(inp.authinfo)
    authinfo.check_fixtures(policy, inp.repo)
    if any(e[3] not in range(4) for e in [policy["default"],
                                          *(e for _, e in policy["binaries"])]):
        raise ContractError("budgets", "authinfo policy type must have a budget limit table (0..3)")
    files[authinfo.HEADER] = authinfo.gen(policy)
    files[budgets.HEADER] = budgets.gen(budgets.load(inp.budgets, inp.repo))
    files[regmgr.HEADER] = regmgr.gen(regmgr.from_repo(inp.repo))
    return files


def check_facts(inp):
    library_nids(inp.exports, inp.orbdata, inp.lock)
    for r in inp.records:
        check_syscall_fact(r, inp.orbdata, inp.lock)
    for st in inp.structs:
        for fact in facts_of(st):
            if fact.startswith("orbsdk@"):
                check_orbsdk_fact(f"struct {st['name']}: size", fact, st["size"],
                                  orbsdk_reader(inp), inp.orbsdk_lock,
                                  orbsdk_name(st, None))
            else:
                check_struct_fact(st, fact, inp.orbdata, inp.lock)
        for f in st.get("field", []):
            for fact in facts_of(f):
                if fact.startswith("orbsdk@"):
                    check_orbsdk_fact(f"struct {st['name']}.{f['name']}: offset", fact,
                                      f["offset"], orbsdk_reader(inp), inp.orbsdk_lock,
                                      orbsdk_name(st, f))
                else:
                    check_field_fact(st, f, fact, inp.orbdata, inp.lock)


def orbsdk_name(st, field):
    """The orbsdk constant a struct's size (field None) or a field's offset must come from:
    <orbsdk_prefix>SIZE, <orbsdk_prefix><FIELD>, or the field's explicit orbsdk_name."""
    if field is not None and "orbsdk_name" in field:
        return field["orbsdk_name"]
    if "orbsdk_prefix" not in st:
        raise ContractError("contract", f"struct {st['name']}: an orbsdk fact needs orbsdk_prefix")
    return st["orbsdk_prefix"] + ("SIZE" if field is None else field["name"].upper())


def orbsdk_reader(inp):
    if inp.orbsdk is None:
        raise ContractError("source", "an orbsdk fact, but no orbsdk reader")
    return inp.orbsdk


def check_freebsd_tree(repo):
    """sysent.sh runs FreeBSD's sys/tools/syscalls/main.lua from the FreeBSD working tree, so
    that tree must be at the pin (tools/pins pin_check: OP_PIN_OVERRIDE=1 turns it into a
    warning)."""
    run = subprocess.run(["sh", "-c", '. "$1/tools/pins" && pin_check FreeBSD "$2" '
                          '"$FREEBSD_COMMIT"', "sh", repo,
                          os.environ.get("FREEBSD_SRC",
                                         os.path.expanduser("~/src/orbkit-dev/freebsd-src"))],
                         capture_output=True, text=True)
    if run.stderr.strip():
        print(run.stderr.strip(), file=sys.stderr)
    if run.returncode != 0:
        raise ContractError("sysent", "the FreeBSD tree is not at the pin in tools/pins")


def check_sysent(repo, master_text):
    """syscalls.master against the committed orbis_*.c/h: tools/build/sysent.sh (the Lua the
    build uses) in a temporary directory, every output compared, and the set of generated
    files (the ones marked "automatically @generated") compared too."""
    check_freebsd_tree(repo)
    cdir = os.path.join(repo, "kernel", "sys", "compat", PERSONALITY)
    with tempfile.TemporaryDirectory() as tmp:
        with open(os.path.join(tmp, "syscalls.master"), "w") as f:
            f.write(master_text)
        with open(os.path.join(cdir, "syscalls.conf")) as src, \
                open(os.path.join(tmp, "syscalls.conf"), "w") as dst:
            dst.write(src.read())
        run = subprocess.run([os.path.join(repo, "tools", "build", "sysent.sh"), tmp],
                             capture_output=True, text=True)
        if run.returncode != 0:
            raise ContractError("sysent", f"tools/build/sysent.sh failed: {run.stderr.strip()}")
        fresh_set = {n for n in os.listdir(tmp) if not n.startswith("syscalls.")}
        committed_set = set()
        for n in os.listdir(cdir):
            if not os.path.isfile(os.path.join(cdir, n)):
                continue
            with open(os.path.join(cdir, n), "rb") as f:
                if b"automatically @generated" in f.read(512):
                    committed_set.add(n)
        if committed_set != fresh_set:
            raise ContractError("sysent", f"generated files: committed {sorted(committed_set)}, "
                                          f"sysent.sh writes {sorted(fresh_set)}")
        for name in sorted(fresh_set):
            with open(os.path.join(tmp, name), "rb") as a:
                fresh = a.read()
            try:
                with open(os.path.join(cdir, name), "rb") as b:
                    committed = b.read()
            except FileNotFoundError:
                raise ContractError("sysent", f"{name} is generated but not committed")
            if fresh != committed:
                raise ContractError("sysent", f"{name} differs from syscalls.master's output; "
                                              "run tools/build/sysent.sh")


def cmd_gen(inp):
    for path, text in generate(inp).items():
        with open(os.path.join(inp.repo, path), "w") as f:
            f.write(text)
        print(f"wrote {path}")
    return 0


def cmd_check(inp, library_images=()):
    errors = []

    def attempt(fn, *args):
        try:
            return fn(*args)
        except ContractError as e:
            errors.append(str(e))

    files = attempt(generate, inp) or {}
    attempt(check_facts, inp)
    for path in library_images:
        attempt(check_library_image, inp.exports, inp.orbdata, inp.lock, path)
    policy = attempt(authinfo.load, inp.authinfo)
    stored = attempt(authinfo.check_store, policy) if policy is not None else None
    fixed = attempt(authinfo.check_fixtures, policy, inp.repo) if policy is not None else None
    for path, text in files.items():
        try:
            with open(os.path.join(inp.repo, path)) as f:
                on_disk = f.read()
        except FileNotFoundError:
            errors.append(f"generated: {path} is missing; run tools/contracts/contracts.py gen")
            continue
        if on_disk != text:
            errors.append(f"generated: {path} differs from the contracts; "
                          "run tools/contracts/contracts.py gen")
    master = files.get(f"kernel/sys/compat/{PERSONALITY}/syscalls.master")
    if master is not None:
        attempt(check_sysent, inp.repo, master)
    for e in errors:
        print(f"contracts: {e}", file=sys.stderr)
    sdk = f", orbsdk {inp.orbsdk_lock[:12]}" if inp.orbsdk_lock else ""
    if policy is not None:
        print(f"contracts: authinfo policy: {len(policy['binaries'])} binaries, "
              f"{stored or 0} checked against the store, {fixed or 0} against console fixtures")
    print(f"contracts: {len(inp.records)} syscalls, {len(inp.structs)} structs, "
          f"{len(inp.exports)} library exports, orbdata "
          f"{inp.lock[:12]}{sdk}, FreeBSD {inp.freebsd.commit[:12]}: "
          f"{'FAIL' if errors else 'ok'}")
    return 1 if errors else 0


# --- Coverage report ----------------------------------------------------------------------------

def measured_numbers(inp, libraries):
    """{nr: set of libraries whose kernel.json has a stub for it or calls it through one}."""
    found = {}
    for lib in libraries:
        try:
            doc = json.loads(inp.orbdata.read(f"measured/ps4/{lib}/kernel.json"))
        except ContractError:
            continue
        k = doc.get("kernel", {})
        for s in k.get("stubs", {}).get("found", []):
            found.setdefault(s["nr"], set()).add(lib)
        for fn in k.get("stub_calls", {}).get("functions", []):
            for c in fn.get("calls", []):
                found.setdefault(c["nr"], set()).add(lib)
    return found


def list_libraries(inp):
    """The libraries under measured/ps4 at the lock."""
    return [d for d in inp.orbdata.list_dir("measured/ps4")
            if d not in ("callers", "hardware", "images")]


def fact_kind(fact):
    if fact.startswith("read:"):
        return "read:"
    return "stub" if "#kernel.stubs.found[" in fact else "export"


def report(inp, libraries):
    measured = measured_numbers(inp, libraries)
    freebsd = inp.freebsd_master()
    by_nr = {r["nr"]: r for r in inp.records}
    undecided = set(inp.undecided)
    rows = ["| nr | name | libraries | class | status | live | fact | FreeBSD entry | test |",
            "|---|---|---|---|---|---|---|---|---|"]
    unclassified = []
    for nr in sorted(set(measured) | set(by_nr) | undecided):
        r = by_nr.get(nr)
        libs = measured.get(nr, set())
        fb = entry_kind(freebsd[nr][1]) if nr in freebsd else "none"
        if r is not None:
            cells = [r["name"], r["class"], r["status"], "yes" if is_live(r) else "no",
                     fact_kind(r["fact"]), fb, r.get("test", "")]
        elif nr in undecided:
            cells = ["", "undecided (S06)", "", "no", "", fb, ""]
        else:
            unclassified.append(nr)
            cells = ["", "no class", "", "no", "", fb, ""]
        rows.append(f"| {nr} | {cells[0]} | {len(libs)} | " + " | ".join(cells[1:]) + " |")
    counts = {}
    for r in inp.records:
        key = (r["class"], "live" if is_live(r) else "missing")
        counts[key] = counts.get(key, 0) + 1
    pending = {}
    for r in inp.records:
        if r["class"] == "freebsd" and not is_live(r) and r["nr"] in freebsd:
            kind = entry_kind(freebsd[r["nr"]][1])
            if kind != "STD":
                kind = "NOSTD" if kind == "NOSTD" else "COMPATn"
                pending.setdefault(kind, []).append(r["nr"])
    kinds = {}
    for r in inp.records:
        kinds[fact_kind(r["fact"])] = kinds.get(fact_kind(r["fact"]), 0) + 1
    summary = [f"# Coverage of {PERSONALITY} system calls (orbdata {inp.lock[:12]})", "",
               f"- numbers reached in orbdata ({len(libraries)} libraries): {len(measured)}",
               f"- records: {len(by_nr)}; live: {sum(is_live(r) for r in inp.records)}"]
    for c in CLASSES:
        summary.append(f"- {c}: live {counts.get((c, 'live'), 0)}, "
                       f"missing {counts.get((c, 'missing'), 0)}")
    summary += [f"- undecided (S06), no record: {len(undecided)} ({fmt_nrs(undecided)})",
                f"- reached, no class (no record, not undecided): {len(unclassified)} "
                f"({fmt_nrs(unclassified)})",
                f"- records on numbers orbdata does not reach: {len(set(by_nr) - set(measured))}",
                f"- facts: " + ", ".join(f"{k} {n}" for k, n in sorted(kinds.items()))]
    for kind in ("COMPATn", "NOSTD"):
        got = pending.get(kind, [])
        summary.append(f"- freebsd records over a {kind} entry, not live yet: {len(got)} "
                       f"({fmt_nrs(got)})")
    withheld = sorted(r["nr"] for r in inp.records if "withheld" in r)
    summary.append(f"- withheld from Sony processes (policy, op-5xv.8): {len(withheld)} "
                   f"({fmt_nrs(withheld)})")
    summary += struct_summary(inp.structs)
    return "\n".join(summary + [""] + rows) + "\n"


def struct_summary(structs):
    """Struct fields by what their offsets rest on: an orbsdk console measurement, an orbdata
    accessor record (access-named: the access is measured, the field is its accessor's name),
    or no measured fact (only read:, or no fact of its own: the struct's facts bound its size,
    not its offsets)."""
    fields = orbsdk = named = read_only = 0
    for st in structs:
        for f in st.get("field", []):
            fields += 1
            own = facts_of(f)
            orbsdk += any(x.startswith("orbsdk@") for x in own)
            named += any(x.startswith("orbdata@") for x in own)
            read_only += all(x.startswith("read:") for x in own)
    return [f"- structs: {len(structs)} ({sum(st.get('defined_by') == 'freebsd' for st in structs)}"
            f" FreeBSD's); fields: {fields}; with an orbsdk fact: {orbsdk}; access-named "
            f"(orbdata accessor): {named}; no measured offset (read: or none): {read_only}"]


def fmt_nrs(nrs):
    return ", ".join(str(n) for n in sorted(nrs)) or "none"


def cmd_report(inp):
    sys.stdout.write(report(inp, list_libraries(inp)))
    return 0


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("command", choices=["gen", "check", "report"])
    ap.add_argument("--library-image", action="append", default=[],
                    help="also check a built userspace module against its export contracts")
    a = ap.parse_args(argv)
    try:
        inp = open_inputs()
    except ContractError as e:
        print(f"contracts: {e}", file=sys.stderr)
        return 1
    try:
        if a.command == "check":
            return cmd_check(inp, a.library_image)
        return {"gen": cmd_gen, "report": cmd_report}[a.command](inp)
    except ContractError as e:
        print(f"contracts: {e}", file=sys.stderr)
        return 1
    finally:
        inp.orbdata.close()
        inp.freebsd.close()
        if inp.orbsdk is not None:
            inp.orbsdk.close()


if __name__ == "__main__":
    sys.exit(main())
