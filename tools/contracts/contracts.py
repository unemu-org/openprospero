#!/usr/bin/env python3
"""The contract generator (op-5xv.1, chapter 11, docs/research/m1-contracts.md).

Reads contracts/<personality>/*.toml, orbdata at the commit in contracts/orbdata.lock and
FreeBSD's sys/kern/syscalls.master at the commit in tools/pins, both only through git (never a
working copy). Generates kernel/sys/compat/<personality>/syscalls.master and, for every header
named in types.toml, a <header>_layout.h of _Static_assert lines; checks that every fact holds
and that the committed files are what the contracts generate; prints a coverage report.

  contracts.py gen      write the generated files
  contracts.py check    every fact and every generated file; exit 1 on any drift
  contracts.py report   coverage report (Markdown) on stdout

Environment: ORBDATA (default ~/src/orbkit-dev/orbdata), FREEBSD_SRC (default
~/src/orbkit-dev/freebsd-src). Standard library only (Python 3.11+, tomllib).
"""
import argparse
import json
import os
import re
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


from facts import (  # noqa: E402,F401  (the package's one other module, re-exported)
    ContractError, DictReader, GitReader, check_struct_fact, check_syscall_fact, parse_fact,
    resolve, select)


# --- Contracts ----------------------------------------------------------------------------------

def load_toml(path, key):
    with open(path, "rb") as f:
        return tomllib.load(f).get(key, [])


IDENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
AUDIT = re.compile(r"AUE_[A-Z0-9_]+")
RECORD_FIELDS = {"nr": int, "name": str, "fact": str, "class": str, "status": str, "test": str,
                 "proto": str, "freebsd": str, "audit": str, "overrides_freebsd": bool,
                 "override_reason": str}


def check_records(records, repo=REPO):
    """The contract against itself: field types, unique numbers, classes and statuses, proto
    for adapter and sony only, an override with its reason, a test file under tests/."""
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
        for k in ("name", "fact", "class", "status", "test"):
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
        if (r["class"] == "freebsd") == ("proto" in r):
            raise ContractError("contract", f"syscall {nr}: proto is for adapter and sony only")
        if "freebsd" in r and r["class"] == "sony":
            raise ContractError("contract", f"syscall {nr}: a sony call has no FreeBSD name")
        if "overrides_freebsd" in r or "override_reason" in r:
            reason = r.get("override_reason", "")
            if r.get("overrides_freebsd") is not True or not reason.strip() \
                    or any(c in reason for c in "\n\r\0"):
                raise ContractError("contract", f"syscall {nr}: overrides_freebsd = true and a "
                                                "one-line override_reason go together")
        t = r["test"]
        if not t.startswith("tests/") or ".." in t.split("/") or os.path.isabs(t):
            raise ContractError("contract", f"syscall {nr}: test {t} is not a path under tests/")
        if not os.path.isfile(os.path.join(repo, t)):
            raise ContractError("contract", f"syscall {nr}: test {t} does not exist")


# --- syscalls.master ----------------------------------------------------------------------------

ENTRY = re.compile(r"^(\d+)(?:-(\d+))?\t(AUE_\w+)\t(\S+)\s*(.*)$")
FUNC = re.compile(r"([A-Za-z_][A-Za-z0-9_]*)\s*\(")


def parse_master(text):
    """{nr: (audit, [flags], body lines or [], function name)} of a syscalls.master; ranges
    are expanded. Comments, preprocessor lines and blank lines are dropped."""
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


def gen_entry(rec, freebsd):
    """The lines of one implemented entry."""
    nr = rec["nr"]
    out = [f"; {rec['class']} {rec['fact']}"]
    fb = freebsd.get(nr)
    if rec["class"] == "freebsd":
        if fb is None:
            raise ContractError("freebsd", f"syscall {nr}: FreeBSD has no entry with this number")
        audit, flags, body, name = fb
        # Only a plain native entry: STD with CAPENABLED and NORETURN at most. COMPATn (not
        # decided yet, op-5xv.2), OBSOL, UNIMPL, RESERVED, NOSTD, NODEF, NOTSTATIC, NOLIB,
        # SYSMUX and anything else are refused.
        if "STD" not in flags or not set(flags) <= {"STD", "CAPENABLED", "NORETURN"}:
            raise ContractError("freebsd", f"syscall {nr}: FreeBSD entry is {'|'.join(flags)}; "
                                           "only STD (CAPENABLED, NORETURN) is taken; COMPATn "
                                           "entries are not decided yet (op-5xv.2)")
        want = rec.get("freebsd", rec["name"])
        if name != want:
            raise ContractError("freebsd", f"syscall {nr}: FreeBSD names it {name}, the contract {want}")
        # NOPROTO: FreeBSD's sys_<name>; CAPENABLED dropped (no capability mode for Sony
        # processes), every other flag kept.
        keep = [f for f in flags if f not in ("STD", "CAPENABLED")]
        out.append(f"{nr}\t{audit}\t{'|'.join(['NOPROTO'] + keep)} {{")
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


def gen_master(records, freebsd):
    by_nr = {r["nr"]: r for r in records}
    out, gap = [HEADER.rstrip("\n"), ""], None

    def flush(end):
        if gap is not None:
            rng = f"{gap}" if gap == end else f"{gap}-{end}"
            out.append(f"{rng}\tAUE_NULL\tUNIMPL\tnosys")

    for nr in range(NSYSCALLS):
        if nr in by_nr:
            flush(nr - 1)
            gap = None
            out.extend(gen_entry(by_nr[nr], freebsd))
        elif gap is None:
            gap = nr
    flush(NSYSCALLS - 1)
    return "\n".join(out) + "\n"


def normalized(text):
    """A syscalls.master without comments: what the table means, for comparisons."""
    return {nr: (a, sorted(f), [b.strip() for b in body], n)
            for nr, (a, f, body, n) in parse_master(text).items()}


# --- Struct layout asserts ----------------------------------------------------------------------

def gen_layout(header, structs):
    guard = "_" + re.sub(r"[^A-Za-z0-9]", "_", header).upper() + "_LAYOUT_"
    out = [f"/* GENERATED by tools/contracts from contracts/{PERSONALITY}/types.toml; do not edit.",
           f" * Included at the end of {header}: the definitions are written by hand, the",
           " * layout they must have is the contract's. */",
           f"#ifndef {guard}", f"#define {guard}", ""]
    for st in structs:
        t, n = f"struct {st['name']}", st["name"]
        out.append(f"_Static_assert(sizeof({t}) == {st['size']:#x}, \"{n}: size\");")
        if "align" in st:
            out.append(f"_Static_assert(_Alignof({t}) == {st['align']}, \"{n}: alignment\");")
        for f in st.get("field", []):
            fn = f["name"]
            out.append(f"_Static_assert(__offsetof({t}, {fn}) == {f['offset']:#x}, "
                       f"\"{n}.{fn}: offset\");")
            out.append(f"_Static_assert(sizeof((({t} *)0)->{fn}) == {f['size']:#x}, "
                       f"\"{n}.{fn}: size\");")
        out.append("")
    out.append(f"#endif /* {guard} */")
    return "\n".join(out) + "\n"


def layout_path(header):
    stem, _ = os.path.splitext(header)
    return f"kernel/sys/{stem}_layout.h"


STRUCT_KEYS = {"name", "header", "size", "align", "fact", "field"}
FIELD_KEYS = {"name", "offset", "size"}
HEADER_PATH = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_/.-]*\.h")


def is_int(x, least):
    return type(x) is int and x >= least


def check_structs(structs):
    """types.toml against itself: known keys only, C identifiers, positive integers (not
    bools), a header path under kernel/sys, one-line facts, fields unique, not overlapping and
    inside the size."""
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
        h = st["header"]
        if not isinstance(h, str) or not HEADER_PATH.fullmatch(h) or ".." in h.split("/") \
                or os.path.isabs(h):
            raise ContractError("contract", f"struct {name}: header {h!r} is not a relative .h "
                                            "path under kernel/sys")
        facts = st["fact"] if isinstance(st["fact"], list) else [st["fact"]]
        if not facts or not all(isinstance(f, str) for f in facts):
            raise ContractError("contract", f"struct {name}: fact is a string or a list of them")
        for f in facts:
            parse_fact(f)
        if name in seen:
            raise ContractError("contract", f"struct {name} twice")
        seen.add(name)
        fields = st.get("field", [])
        if not isinstance(fields, list):
            raise ContractError("contract", f"struct {name}: field is not a list of tables")
        names, spans = set(), []
        for f in fields:
            if not isinstance(f, dict) or set(f) != FIELD_KEYS:
                raise ContractError("contract", f"struct {name}: a field needs exactly name, "
                                                f"offset and size: {f!r}")
            if not isinstance(f["name"], str) or not IDENT.fullmatch(f["name"]) \
                    or not is_int(f["offset"], 0) or not is_int(f["size"], 1):
                raise ContractError("contract", f"struct {name}: malformed field {f!r}")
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


# --- The whole: inputs, generation, checks ------------------------------------------------------

class Inputs:
    def __init__(self, repo, orbdata, freebsd_reader, lock):
        self.repo, self.orbdata, self.freebsd, self.lock = repo, orbdata, freebsd_reader, lock
        cdir = os.path.join(repo, "contracts", PERSONALITY)
        self.records = load_toml(os.path.join(cdir, "syscalls.toml"), "syscall")
        types = os.path.join(cdir, "types.toml")
        self.structs = load_toml(types, "struct") if os.path.exists(types) else []

    def freebsd_master(self):
        return parse_master(self.freebsd.read("sys/kern/syscalls.master").decode())


def read_lock(repo):
    with open(os.path.join(repo, "contracts", "orbdata.lock"), "rb") as f:
        lock = tomllib.load(f).get("orbdata")
    if not isinstance(lock, str) or not re.fullmatch(r"[0-9a-f]{40}", lock):
        raise ContractError("source", f"contracts/orbdata.lock: orbdata = {lock!r} is not a "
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
    return Inputs(repo, orbdata, freebsd, lock)


def generate(inp):
    """{repo-relative path: text} of every generated file."""
    check_records(inp.records, inp.repo)
    check_structs(inp.structs)
    files = {f"kernel/sys/compat/{PERSONALITY}/syscalls.master":
             gen_master(inp.records, inp.freebsd_master())}
    headers = {}
    for st in inp.structs:
        headers.setdefault(st["header"], []).append(st)
    for header, structs in headers.items():
        files[layout_path(header)] = gen_layout(header, structs)
    return files


def check_facts(inp):
    for r in inp.records:
        check_syscall_fact(r, inp.orbdata, inp.lock)
    for st in inp.structs:
        facts = st["fact"] if isinstance(st["fact"], list) else [st["fact"]]
        for fact in facts:
            check_struct_fact(st, fact, inp.orbdata, inp.lock)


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


def cmd_check(inp):
    errors = []

    def attempt(fn, *args):
        try:
            return fn(*args)
        except ContractError as e:
            errors.append(str(e))

    files = attempt(generate, inp) or {}
    attempt(check_facts, inp)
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
    print(f"contracts: {len(inp.records)} syscalls, {len(inp.structs)} structs, orbdata "
          f"{inp.lock[:12]}, FreeBSD {inp.freebsd.commit[:12]}: "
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


def report(inp, libraries):
    measured = measured_numbers(inp, libraries)
    by_nr = {r["nr"]: r for r in inp.records}
    rows = ["| nr | name | libraries | class | status | fact |", "|---|---|---|---|---|---|"]
    for nr in sorted(set(measured) | set(by_nr)):
        r = by_nr.get(nr)
        libs = measured.get(nr, set())
        kind = "" if r is None else ("read:" if r["fact"].startswith("read:") else "orbdata")
        rows.append(f"| {nr} | {r['name'] if r else ''} | {len(libs)} | "
                    f"{r['class'] if r else ''} | {r['status'] if r else 'missing'} | {kind} |")
    counts = {}
    for r in inp.records:
        counts[(r["class"], r["status"])] = counts.get((r["class"], r["status"]), 0) + 1
    summary = [f"# Coverage of {PERSONALITY} system calls (orbdata {inp.lock[:12]})", "",
               f"- numbers reached in orbdata ({len(libraries)} libraries): {len(measured)}",
               f"- with a contract: {len(by_nr)}; reached but without one (missing): "
               f"{len(set(measured) - set(by_nr))}",
               f"- contracts on numbers orbdata does not reach: {len(set(by_nr) - set(measured))}",
               f"- read: facts: {sum(1 for r in inp.records if r['fact'].startswith('read:'))}"]
    for (c, s), n in sorted(counts.items()):
        summary.append(f"- {c} {s}: {n}")
    return "\n".join(summary + [""] + rows) + "\n"


def cmd_report(inp):
    sys.stdout.write(report(inp, list_libraries(inp)))
    return 0


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("command", choices=["gen", "check", "report"])
    a = ap.parse_args(argv)
    try:
        inp = open_inputs()
    except ContractError as e:
        print(f"contracts: {e}", file=sys.stderr)
        return 1
    try:
        return {"gen": cmd_gen, "check": cmd_check, "report": cmd_report}[a.command](inp)
    except ContractError as e:
        print(f"contracts: {e}", file=sys.stderr)
        return 1
    finally:
        inp.orbdata.close()
        inp.freebsd.close()


if __name__ == "__main__":
    sys.exit(main())
