"""The authinfo policy (op-gf6.5, chapter 08, docs/research/m3-authinfo.md).

runtime/policies/authinfo.toml says which authinfo (authid, caps[4], attrs[4]) and process type
each Sony binary gets at exec. The kernel does not parse TOML: this module checks the file and
turns it into kernel/sys/compat/sce/sce_authinfo_policy.h, a table of C initialisers that
sce_authinfo.c includes. contracts.py writes it (gen) and refuses drift (check), as it does for
syscalls.master, so there is no second generator and no build step.

Entries with `source = "store:<path>"` name the dump tool's <module>.authinfo.json in the
ps4-abi store (S16 format); check_store compares the values. The store is outside the repository
($PS4ABI_STORE, default ~/ps4-abi-store) and needed only when such an entry exists. [default]
cannot come from the store (it describes no one file).

A [[binary]] entry may set `proc_type_flags` (u32 hex string, default "0x0"): the flag word 612
get_proc_type_info answers the process with (op-mol.8). [default] cannot set it (a title has no
flags, ASSUMED in sce_start.c), and a non-zero value needs an `assumed:` source, because neither
the store nor the console fixtures vouch for it.

`source = "fixture:<tests/experiments/….expected>#<record>[+<record>…][; <note>]"` names console
records of tests/experiments/m3_authinfo.c in the repository; check_fixtures compares them: an
`A1 587 …` record gives authid, caps and attrs (rc 0, the tail zero), an `A3 610 …` record the
process type. A fixture source must cover every field (at least one record of each kind).
"""
import json
import os
import re

from facts import ContractError

POLICY = "runtime/policies/authinfo.toml"
HEADER = "kernel/sys/compat/sce/sce_authinfo_policy.h"
U64 = (1 << 64) - 1
# 610 returns the type in rax as an int; libc compares it with 0 and 1, SysCore with 2.
PTYPE_MAX = 0x7fffffff
U32 = (1 << 32) - 1
# A path as the kernel compares it: absolute, normalised, printable ASCII without quote or
# backslash (it becomes a C string literal), shorter than MAXPATHLEN (1024) with its NUL.
PATH = re.compile(r"(/[!#-.0-\[\]-~]+)+")
PATH_MAX = 1023
SOURCE = re.compile(r"(store:(?P<store>[A-Za-z0-9_./+-]+)|assumed: (?P<why>\S.*)|"
                    r"fixture:(?P<fixture>tests/experiments/[A-Za-z0-9_.-]+\.expected)"
                    r"#(?P<records>[A-Za-z0-9 -]+(\+[A-Za-z0-9 -]+)*)(; (?P<note>\S.*))?)")
ENTRY_KEYS = {"authid", "caps", "attrs", "ptype", "source"}
BINARY_KEYS = ENTRY_KEYS | {"path"}
OPTIONAL_KEYS = {"proc_type_flags"}  # [[binary]] only


def u64(value, what):
    """A u64 written as a hex string ("0x…"), the form the file uses for every authinfo word."""
    if not isinstance(value, str) or not re.fullmatch(r"0x[0-9a-fA-F]{1,16}", value):
        raise ContractError("authinfo", f"{what}: {value!r} is not a hex string 0x<1-16 digits>")
    return int(value, 16)


def entry(rec, what, keys, optional=frozenset()):
    """One [default] or [[binary]] table as (authid, caps, attrs, ptype, source, flags)."""
    if not isinstance(rec, dict):
        raise ContractError("authinfo", f"{what} is not a table")
    extra, missing = set(rec) - keys - optional, keys - set(rec)
    if extra or missing:
        raise ContractError("authinfo", f"{what}: unknown keys {sorted(extra)}, missing "
                                        f"{sorted(missing)}")
    authid = u64(rec["authid"], f"{what}.authid")
    words = {}
    for k in ("caps", "attrs"):
        v = rec[k]
        if not isinstance(v, list) or len(v) != 4:
            raise ContractError("authinfo", f"{what}.{k} needs exactly 4 words")
        words[k] = [u64(w, f"{what}.{k}[{i}]") for i, w in enumerate(v)]
    ptype = rec["ptype"]
    if type(ptype) is not int or not 0 <= ptype <= PTYPE_MAX:
        raise ContractError("authinfo", f"{what}.ptype: {ptype!r} is not an int 0..{PTYPE_MAX}")
    source = rec["source"]
    if not isinstance(source, str) or not SOURCE.fullmatch(source) or "*/" in source:
        raise ContractError("authinfo", f"{what}.source: {source!r} is not "
                                        "\"store:<path>\", \"fixture:<path>#<record>\" "
                                        "or \"assumed: <why>\"")
    m = SOURCE.fullmatch(source)
    if m.group("store") is not None and (m.group("store").startswith("/") or
                                         ".." in m.group("store").split("/")):
        raise ContractError("authinfo", f"{what}.source: the store path must be relative")
    flags = u64(rec.get("proc_type_flags", "0x0"), f"{what}.proc_type_flags")
    if flags > U32:
        raise ContractError("authinfo", f"{what}.proc_type_flags: {flags:#x} is wider than "
                                        "32 bits")
    if flags and m.group("why") is None:
        raise ContractError("authinfo", f"{what}.proc_type_flags: a non-zero value is not "
                                        "covered by a store or fixture source; use assumed:")
    return authid, words["caps"], words["attrs"], ptype, source, flags


def check_path(path, what):
    if not isinstance(path, str) or len(path) > PATH_MAX or not PATH.fullmatch(path) or \
            any(c in (".", "..") for c in path.split("/")[1:]):
        raise ContractError("authinfo", f"{what}.path: {path!r} is not an absolute, normalised "
                                        f"path of printable characters (no quote, backslash, "
                                        f"'.' or '..' component, at most {PATH_MAX} bytes)")


def load(text):
    """The policy as {"default": entry, "binaries": [(path, entry), …] sorted by path}."""
    import tomllib
    try:
        doc = tomllib.loads(text)
    except tomllib.TOMLDecodeError as e:
        raise ContractError("authinfo", f"{POLICY}: {e}")
    extra = set(doc) - {"default", "binary"}
    if extra:
        raise ContractError("authinfo", f"{POLICY}: unknown tables {sorted(extra)}")
    if "default" not in doc:
        raise ContractError("authinfo", f"{POLICY}: no [default] profile")
    default = entry(doc["default"], "default", ENTRY_KEYS)
    if default[4].startswith("store:"):
        raise ContractError("authinfo", "default.source: the default profile describes no file "
                                        "in the store; use fixture: or assumed:")
    binaries, seen = [], set()
    rows = doc.get("binary", [])
    if not isinstance(rows, list):
        raise ContractError("authinfo", f"{POLICY}: binary must be an array of tables")
    for i, rec in enumerate(rows):
        what = f"binary[{i}]"
        if not isinstance(rec, dict) or "path" not in rec:
            raise ContractError("authinfo", f"{what} has no path")
        check_path(rec["path"], what)
        if rec["path"] in seen:
            raise ContractError("authinfo", f"{what}: {rec['path']} is listed twice")
        seen.add(rec["path"])
        binaries.append((rec["path"], entry(rec, f"{what} ({rec['path']})", BINARY_KEYS,
                                            OPTIONAL_KEYS)))
    binaries.sort(key=lambda b: b[0].encode())
    return {"default": default, "binaries": binaries}


def c_entry(path, e):
    authid, caps, attrs, ptype, source, flags = e
    words = lambda ws: "{ " + ", ".join(f"{w:#x}" for w in ws) + " }"  # noqa: E731
    target = "NULL" if path is None else f'"{path}"'
    return [f"\t/* {source} */",
            f"\t{{ {target}, {authid:#x}, {words(caps)},",
            f"\t    {words(attrs)}, {ptype}, {flags:#x} }},"]


def gen(policy):
    """The text of sce_authinfo_policy.h: the default profile and the per-binary table, sorted
    by path (byte order). It holds only initialisers; struct sce_authinfo_policy is defined in
    sce_authinfo.h; sce_authinfo.c includes this file."""
    out = [f"/* GENERATED by tools/contracts from {POLICY}; do not edit.",
           " * The authinfo the kernel gives a Sony process at exec (chapter 08,",
           " * docs/research/m3-authinfo.md). Included by sce_authinfo.c only. */",
           "#ifndef _COMPAT_SCE_SCE_AUTHINFO_POLICY_H_",
           "#define _COMPAT_SCE_SCE_AUTHINFO_POLICY_H_",
           ""]
    comment, first, last = c_entry(None, policy["default"])
    out += ["/* Unknown binaries. */", comment,
            "static const struct sce_authinfo_policy sce_authinfo_default =",
            first, last[:-1] + ";", ""]
    out.append(f"#define\tSCE_AUTHINFO_NPOLICIES\t{len(policy['binaries'])}")
    if policy["binaries"]:
        out.append("static const struct sce_authinfo_policy "
                   "sce_authinfo_policies[SCE_AUTHINFO_NPOLICIES] = {")
        for path, e in policy["binaries"]:
            out += c_entry(path, e)
        out.append("};")
    else:
        out.append("static const struct sce_authinfo_policy *const sce_authinfo_policies = NULL;")
    out += ["", "#endif /* !_COMPAT_SCE_SCE_AUTHINFO_POLICY_H_ */"]
    return "\n".join(out) + "\n"


def store_root():
    return os.environ.get("PS4ABI_STORE", os.path.expanduser("~/ps4-abi-store"))


def check_store(policy, root=None):
    """Every `store:` entry against its <module>.authinfo.json: schema, source path and the
    authinfo words (S16 section 4). No store entry: nothing is read. A missing store or file is a
    failure, never a skip."""
    stored = [(p, e) for p, e in policy["binaries"] if e[4].startswith("store:")]
    if not stored:
        return 0
    root = root or store_root()
    if not os.path.isdir(root):
        raise ContractError("authinfo", f"{len(stored)} store: entries, but no store at {root} "
                                        "(set PS4ABI_STORE)")
    for path, (authid, caps, attrs, _, source, _) in stored:
        rel = source[len("store:"):]
        try:
            with open(os.path.join(root, rel), encoding="utf-8") as f:
                doc = json.load(f)
        except (OSError, ValueError) as e:
            raise ContractError("authinfo", f"{path}: {source}: {e}")
        if not isinstance(doc, dict) or doc.get("schema") != "ps4-abi-authinfo/1":
            raise ContractError("authinfo", f"{path}: {source} is not ps4-abi-authinfo/1")
        if doc.get("source_path") != path:
            raise ContractError("authinfo", f"{path}: {source} describes "
                                            f"{doc.get('source_path')!r}")
        ai = doc.get("authinfo")
        if not isinstance(ai, dict):
            raise ContractError("authinfo", f"{path}: {source} has no authinfo")
        want = {"authid": authid, "caps": caps, "attrs": attrs}
        got = {"authid": u64(ai.get("authid"), f"{source} authid")}
        for k in ("caps", "attrs"):
            v = ai.get(k)
            if not isinstance(v, list) or len(v) != 4:
                raise ContractError("authinfo", f"{path}: {source} {k} is not 4 words")
            got[k] = [u64(w, f"{source} {k}[{i}]") for i, w in enumerate(v)]
        for k in ("authid", "caps", "attrs"):
            if got[k] != want[k]:
                raise ContractError("authinfo", f"{path}: {k} differs from {source}")
    return len(stored)


A1 = re.compile(r"rc 0 failed 0 authid ([0-9a-f]+) caps ([0-9a-f]+) ([0-9a-f]+) ([0-9a-f]+) "
                r"([0-9a-f]+) attrs ([0-9a-f]+) ([0-9a-f]+) ([0-9a-f]+) ([0-9a-f]+) "
                r"rest-zero 1 canary a5$")
A3 = re.compile(r"rc (\d+) failed 0$")


def check_fixtures(policy, repo):
    """Every `fixture:` source against the console records it names. Returns how many."""
    rows = [("default", policy["default"])] + list(policy["binaries"])
    n = 0
    for who, (authid, caps, attrs, ptype, source, _) in rows:
        m = SOURCE.fullmatch(source)
        if m.group("fixture") is None:
            continue
        n += 1
        try:
            with open(os.path.join(repo, m.group("fixture")), encoding="utf-8") as f:
                lines = [ln.rstrip("\n") for ln in f]
        except OSError as e:
            raise ContractError("authinfo", f"{who}: {source}: {e}")
        covered = set()
        for record in m.group("records").split("+"):
            head = f"sce.authinfo {record} "
            found = [ln.split(head, 1)[1] for ln in lines if head in ln]
            if len(found) != 1:
                raise ContractError("authinfo", f"{who}: {m.group('fixture')} has "
                                                f"{len(found)} records {record!r}, not one")
            rest = found[0]
            if record.startswith("A1 587 "):
                w = A1.fullmatch(rest)
                if not w:
                    raise ContractError("authinfo", f"{who}: {record!r} is not a successful "
                                                    "0x88-byte 587 record")
                got = [int(x, 16) for x in w.groups()]
                if got != [authid, *caps, *attrs]:
                    raise ContractError("authinfo", f"{who}: authid/caps/attrs differ from "
                                                    f"{m.group('fixture')} {record!r}")
                covered |= {"authid", "caps", "attrs"}
            elif record.startswith("A3 610 "):
                w = A3.fullmatch(rest)
                if not w or int(w.group(1)) != ptype:
                    raise ContractError("authinfo", f"{who}: ptype differs from (or no "
                                                    f"successful) {record!r}")
                covered.add("ptype")
            else:
                raise ContractError("authinfo", f"{who}: {record!r} is neither an A1 587 nor "
                                                "an A3 610 record")
        # A fixture source vouches for every field: an A1 record for authid, caps, attrs and
        # the zero tail, an A3 record for ptype. Unmeasured fields need an assumed: entry.
        missing = {"authid", "caps", "attrs", "ptype"} - covered
        if missing:
            raise ContractError("authinfo", f"{who}: {source!r} does not cover "
                                            f"{sorted(missing)}; cite an A1 587 and an A3 610 "
                                            "record or use assumed:")
    return n
