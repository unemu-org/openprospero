"""Readers and facts of tools/contracts (op-5xv.1): a file of a git repository at one commit,
and the checks that a fact names what its contract claims. Split out of contracts.py, which
imports everything from here (docs/research/m1-contracts.md)."""
import json
import os
import re
import subprocess

import source


class ContractError(Exception):
    """A named failure: `kind` says which check, the message what is wrong."""

    def __init__(self, kind, message):
        super().__init__(f"{kind}: {message}")
        self.kind = kind


# --- Readers: a file of a git repository at one commit ----------------------------------------

class GitReader:
    """read(path) -> bytes of <commit>:<path> from `git cat-file --batch`.

    It runs only git; it never opens a path under the repository, so the working copy (for
    orbdata: uncommitted names/ changes) cannot change what it reads.
    """

    def __init__(self, repo, commit, what):
        self.repo, self.commit, self.what = repo, commit, what
        if not os.path.isdir(repo):
            raise ContractError("source", f"no {what} checkout at {repo}")
        ok = subprocess.run(["git", "-C", repo, "cat-file", "-e", f"{commit}^{{commit}}"],
                            capture_output=True)
        if ok.returncode != 0:
            raise ContractError("source", f"{what} commit {commit} is not in {repo}")
        self._git = subprocess.Popen(["git", "-C", repo, "cat-file", "--batch"],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self._cache = {}

    def read(self, path):
        if path in self._cache:
            return self._cache[path]
        # One request per line: a newline in the path would be a second request, a NUL is no
        # path git accepts (review round 1).
        if "\n" in path or "\0" in path or "\r" in path:
            raise ContractError("fact", f"path {path!r} holds a newline or NUL")
        try:
            self._git.stdin.write(f"{self.commit}:{path}\n".encode())
            self._git.stdin.flush()
            line = self._git.stdout.readline()
        except (BrokenPipeError, OSError) as e:
            raise ContractError("source", f"git cat-file on {self.what} died ({e})")
        if not line:
            raise ContractError("source", f"git cat-file on {self.what} died (no reply)")
        header = line.decode().split()
        if len(header) == 3 and header[1].isalpha() and header[2].isdigit():
            size = int(header[2])
            data = self._git.stdout.read(size)
            self._git.stdout.read(1)  # the newline after the object
            if len(data) != size:
                raise ContractError("source", f"git cat-file on {self.what} died mid-object")
            if header[1] == "blob":
                self._cache[path] = data
                return data
            # Another object (a tree): drained above, so the stream stays in step.
        raise ContractError("fact", f"{self.what} {self.commit[:12]} has no file {path}")

    def list_dir(self, path):
        out = subprocess.run(["git", "-C", self.repo, "ls-tree", "--name-only",
                              f"{self.commit}:{path}"], capture_output=True, text=True)
        if out.returncode != 0:
            raise ContractError("fact", f"{self.what} {self.commit[:12]} has no directory {path}")
        return out.stdout.split()

    def close(self):
        try:
            self._git.stdin.close()
        except OSError:
            pass  # git already gone: the pipe has nobody to flush to
        self._git.wait()
        self._git.stdout.close()


class DictReader:
    """The same interface over a dict {path: bytes}, for tests."""

    def __init__(self, files, commit, what="orbdata"):
        self.files, self.commit, self.what = files, commit, what

    def list_dir(self, path):
        pre = path.rstrip("/") + "/"
        return sorted({k[len(pre):].split("/")[0] for k in self.files if k.startswith(pre)})

    def read(self, path):
        if path not in self.files:
            raise ContractError("fact", f"{self.what} {self.commit[:12]} has no file {path}")
        return self.files[path]

    def close(self):
        pass


# --- Facts --------------------------------------------------------------------------------------

# One line each, no control character (a fact is copied into a generated comment).
FACT_ORBDATA = re.compile(r"orbdata@([0-9a-f]{7,40}):([^#\s]+)#(\S+)")
FACT_READ = re.compile(r"read:([^@#\s]+)@([^@#\s]+)#(0x[0-9a-f]+)")
FACT_ORBSDK = re.compile(r"orbsdk@([0-9a-f]{7,40}):([^#\s]+)#([A-Za-z_][A-Za-z0-9_]*)")
SEGMENT = re.compile(r"^([^\[\]]+)(?:\[([^=\]]+)=([^\]]+)\])?$")


def parse_fact(fact):
    """('orbdata', short commit, path, selector), ('orbsdk', short commit, path, constant) or
    ('read', image, firmware, address). A fact is quoted in generated C strings, so it holds no
    quote or backslash either."""
    if not isinstance(fact, str) or any(c in fact for c in "\n\r\0"):
        raise ContractError("fact", f"fact {fact!r} holds a newline or NUL")
    if '"' in fact or "\\" in fact:
        raise ContractError("fact", f"fact {fact!r} holds a quote or backslash")
    m = FACT_ORBDATA.fullmatch(fact)
    if m:
        return ("orbdata",) + m.groups()
    m = FACT_ORBSDK.fullmatch(fact)
    if m:
        return ("orbsdk",) + m.groups()
    m = FACT_READ.fullmatch(fact)
    if m:
        return ("read",) + m.groups()
    raise ContractError("fact", f"cannot parse fact {fact!r}")


def select(doc, selector, fact):
    """Walk a dotted selector; a segment key[field=value] picks the one list element whose
    field equals value."""
    cur = doc
    for seg in selector.split("."):
        m = SEGMENT.match(seg)
        if not m or not isinstance(cur, dict) or m.group(1) not in cur:
            raise ContractError("fact", f"{fact}: no {seg!r}")
        cur = cur[m.group(1)]
        if m.group(2):
            hits = [x for x in cur if isinstance(x, dict) and str(x.get(m.group(2))) == m.group(3)]
            if len(hits) != 1:
                raise ContractError("fact", f"{fact}: {len(hits)} elements match {seg!r}")
            cur = hits[0]
    if not isinstance(cur, dict):
        raise ContractError("fact", f"{fact}: names a {type(cur).__name__}, not a record")
    return cur


def resolve(fact, reader, lock):
    """The JSON value a fact names, or None for a read: fact."""
    parsed = parse_fact(fact)
    if parsed[0] == "read":
        return None
    if parsed[0] != "orbdata":
        raise ContractError("fact", f"{fact}: not an orbdata fact")
    _, short, path, selector = parsed
    if not lock.startswith(short):
        raise ContractError("fact", f"{fact}: commit {short} is not the lock {lock[:12]}")
    try:
        doc = json.loads(reader.read(path))
    except json.JSONDecodeError as e:
        raise ContractError("fact", f"{fact}: {path} is not JSON ({e})")
    return select(doc, selector, fact)


STUB_FACT = re.compile(r"^measured/[a-z0-9]+/[^/#]+/kernel\.json$")
STUB_SEL = re.compile(r"^kernel\.stubs\.found\[address=0x[0-9a-f]+\]$")
EXPORT_FACT = re.compile(r"^measured/[a-z0-9]+/[^/#]+/core\.json$")
EXPORT_SEL = re.compile(r"^functions\.[A-Za-z0-9+\-_]{11}$")


def check_syscall_fact(rec, reader, lock):
    """Two forms only: a stub (kernel.json, selected by its address) must have the record's
    number; an export (core.json, selected by its NID) must reach exactly that one number
    (ABI-5). Selecting on the checked key itself would prove nothing, so it is not allowed."""
    fact = rec["fact"]
    parsed = parse_fact(fact)
    if parsed[0] == "read":
        return
    if parsed[0] != "orbdata":
        raise ContractError("fact", f"syscall {rec['nr']}: {fact} is not an orbdata fact")
    _, _, path, selector = parsed
    nr = rec["nr"]
    if STUB_FACT.match(path) and STUB_SEL.match(selector):
        value = resolve(fact, reader, lock)
        got = {value.get("nr")}
    elif EXPORT_FACT.match(path) and EXPORT_SEL.match(selector):
        value = resolve(fact, reader, lock)
        calls = value.get("syscalls")
        if not isinstance(calls, list) or not calls:
            raise ContractError("fact", f"syscall {nr}: {fact} reaches no syscall")
        got = {c.get("nr") if isinstance(c, dict) else None for c in calls}
    else:
        raise ContractError("fact", f"syscall {nr}: {fact} is neither a stub "
                                    "(kernel.json#kernel.stubs.found[address=…]) nor an export "
                                    "(core.json#functions.<NID>)")
    if got != {nr}:
        raise ContractError("fact", f"syscall {nr}: {fact} names {sorted(got, key=str)}")


STRUCT_FACT = re.compile(r"^measured/[a-z0-9]+/([^/#]+)/structures\.json$")
STRUCT_SEL = re.compile(r"^structures\.([^:.]+):([A-Za-z0-9+\-_]{11}):arg(\d+)$")


def check_struct_fact(st, fact, reader, lock):
    """A structures.json record of one function argument: the record must be the one the
    selector names (library, NID, argument), carry an access extent and its accesses, the extent
    must fit the declared size and every access must lie inside it. That bounds the size from
    below and says nothing about field offsets (a record of zero-fill writes, as here, only
    shows how far the function cleared). Anything else is a named error."""
    parsed = parse_fact(fact)
    if parsed[0] == "read":
        return
    if parsed[0] == "orbsdk":
        raise ContractError("fact", f"struct {st['name']}: {fact} is checked by "
                                    "check_orbsdk_fact, not as a structures.json record")
    _, _, path, selector = parsed
    pm, sm = STRUCT_FACT.match(path), STRUCT_SEL.match(selector)
    if not pm or not sm:
        raise ContractError("fact", f"struct {st['name']}: {fact} is not a structures.json "
                                    "record (…/structures.json#structures.<lib>:<NID>:arg<N>)")
    if pm.group(1) != sm.group(1):
        raise ContractError("fact", f"struct {st['name']}: {fact} names a record of "
                                    f"{sm.group(1)} in {pm.group(1)}'s file, not of its own")
    value = resolve(fact, reader, lock)
    size, name = st["size"], st["name"]
    origin = value.get("from")
    if (not isinstance(origin, dict)
            or origin.get("function_nid") != sm.group(2) or origin.get("arg") != int(sm.group(3))):
        raise ContractError("fact", f"struct {name}: {fact} is the record of {origin!r}, not of "
                                    f"{sm.group(2)} argument {sm.group(3)}")
    extent = value.get("access_extent")
    accesses = value.get("accesses")
    if not isinstance(extent, dict) or not isinstance(extent.get("bytes"), int):
        raise ContractError("fact", f"struct {name}: {fact} has no access extent")
    if not isinstance(accesses, list) or not accesses:
        raise ContractError("fact", f"struct {name}: {fact} has no accesses")
    if extent["bytes"] > size:
        raise ContractError("fact", f"struct {name}: {fact} accesses {extent['bytes']} bytes, "
                                    f"size {size}")
    for a in accesses:
        if not isinstance(a, dict) or not isinstance(a.get("offset"), int) \
                or not isinstance(a.get("width"), int):
            raise ContractError("fact", f"struct {name}: {fact} has a malformed access {a!r}")
        lo, hi = a["offset"], a["offset"] + a["width"]
        if lo < 0 or hi > size:
            raise ContractError("fact", f"struct {name}: {fact} access {lo:#x}+{a['width']} "
                                        f"lies outside size {size:#x}")
    return value


KNOWN_NAMES = "external/ps4libdoc/known-names.json"


def nid_name(nid, reader, lock):
    """The name orbdata gives a NID at the lock (external/ps4libdoc/known-names.json), or None."""
    try:
        names = json.loads(reader.read(KNOWN_NAMES)).get("names", {})
    except json.JSONDecodeError as e:
        raise ContractError("fact", f"{KNOWN_NAMES} at {lock[:12]} is not JSON ({e})")
    return names.get(nid) if isinstance(names, dict) else None


def check_field_fact(st, field, fact, reader, lock):
    """An orbdata structures.json record as the fact of one field: the record of an accessor,
    a function that reads or writes that field. The record passes check_struct_fact; its
    function is named in orbdata at the lock exactly as the field's `accessor` says; it has an
    access at exactly the field's offset with exactly its width, and that access is not a
    zero-fill write (a memset says how far a function cleared, never where a field is: such a
    record is a struct size lower bound only). The access is measured; that it is this field
    rests on the accessor's name, so the report counts such fields apart, as access-named."""
    what = f"struct {st['name']}.{field['name']}"
    value = check_struct_fact(st, fact, reader, lock)
    if value is None:
        return
    nid = STRUCT_SEL.match(parse_fact(fact)[3]).group(2)
    want = field.get("accessor")
    if not want:
        raise ContractError("fact", f"{what}: an orbdata field fact needs `accessor`, the "
                                    "function the record measures")
    got = nid_name(nid, reader, lock)
    if got != want:
        raise ContractError("fact", f"{what}: {fact} is the record of {got or 'an unnamed NID'}"
                                    f" ({nid}), not of the accessor {want}")
    at = [a for a in value["accesses"]
          if a["offset"] == field["offset"] and a["width"] == field["size"]]
    if not at:
        raise ContractError("fact", f"{what}: {fact} has no access at {field['offset']:#x} of "
                                    f"width {field['size']}")
    if all(a.get("zero") is True for a in at):
        raise ContractError("fact", f"{what}: {fact} is a zero-fill write there; it bounds the "
                                    "struct's size, it is no field's fact")


# orbsdk's abi/orbis_abi.h is the only orbsdk file whose constants are facts, and only those of
# its [KERNEL] sections (measured on the console from what the kernel or libkernel wrote).
# Refused although [KERNEL]: the dirent section, by title and by constant prefix, because it says
# of itself that it asserts the sysroot header's shape and the kernel side is unmeasured.
ORBSDK_PATH = "abi/orbis_abi.h"
ORBSDK_REFUSED = {"struct dirent": "the section asserts the sysroot header's shape; it says the "
                                   "kernel side is unmeasured"}
ORBSDK_REFUSED_PREFIXES = {"ORBIS_ABI_DIRENT_": ORBSDK_REFUSED["struct dirent"]}


def orbsdk_constant(fact, reader, lock):
    """The value of the [KERNEL] constant an orbsdk fact names, read at the lock."""
    parsed = parse_fact(fact)
    if parsed[0] != "orbsdk":
        raise ContractError("fact", f"{fact}: not an orbsdk fact")
    _, short, path, name = parsed
    if path != ORBSDK_PATH:
        raise ContractError("fact", f"{fact}: orbsdk facts come from {ORBSDK_PATH} only")
    if not lock.startswith(short):
        raise ContractError("fact", f"{fact}: commit {short} is not the lock {lock[:12]}")
    for prefix, why in ORBSDK_REFUSED_PREFIXES.items():
        if name.startswith(prefix):
            raise ContractError("fact", f"{fact}: {prefix}* is refused: {why}")
    consts = source.enum_constants(reader.read(path).decode())
    if name not in consts:
        raise ContractError("fact", f"{fact}: {path} at {lock[:12]} has no enumerator {name}")
    value, tag, title = consts[name]
    if tag != "KERNEL":
        raise ContractError("fact", f"{fact}: {name} is in a [{tag or 'no tag'}] section "
                                    f"({title or 'none'}); only [KERNEL] constants are facts")
    if title in ORBSDK_REFUSED:
        raise ContractError("fact", f"{fact}: section [{tag}] {title} is refused: "
                                    f"{ORBSDK_REFUSED[title]}")
    if value is None:
        raise ContractError("fact", f"{fact}: {name} is not one C integer constant")
    return value


def check_orbsdk_fact(what, fact, want, reader, lock, name):
    """An orbsdk fact must be the constant `name` (what the contract says it means: the
    struct's <prefix>SIZE, a field's <prefix><FIELD> or its orbsdk_name) and state `want`."""
    parsed = parse_fact(fact)
    if parsed[0] == "orbsdk" and parsed[3] != name:
        raise ContractError("fact", f"{what}: {fact} names {parsed[3]}, but this number's "
                                    f"constant is {name}")
    got = orbsdk_constant(fact, reader, lock)
    if got != want:
        raise ContractError("fact", f"{what}: {fact} says {got:#x}, the contract {want:#x}")
