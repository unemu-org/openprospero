"""Compile the owner-reviewed RegMgr policy; no firmware files or console logs are read.

Used by contracts.py gen/check, and standalone `regmgr.py check` at kernel build entry.
The single build firmware selection is contracts/orbis/firmware.toml.
"""
import argparse
from pathlib import Path
import re
import sys
import tomllib

from facts import ContractError

POLICY = "runtime/policies/regmgr.toml"
HEADER = "kernel/sys/compat/sce/sce_regmgr_policy.h"
FIRMWARE = "contracts/orbis/firmware.toml"
MAX_SIZE = 1024
MAX_KEYS = 8192
MAX_USER_BYTES = 65536
TYPES = {"int": 0, "str": 1, "bin": 2}


def fail(message):
    raise ContractError("regmgr", message)


def parse(text):
    try:
        return tomllib.loads(text)
    except tomllib.TOMLDecodeError as e:
        fail(str(e))


def firmware(text):
    doc = parse(text)
    if set(doc) != {"firmware"} or not isinstance(doc["firmware"], str) or not re.fullmatch(
            r"ps4-[0-9]+\.[0-9]{2}", doc["firmware"]):
        fail(f"{FIRMWARE}: expected one ps4-<version> firmware setting")
    return doc["firmware"]


def word(value):
    if not isinstance(value, str) or not re.fullmatch(r"0x[0-9a-fA-F]{1,8}", value):
        fail(f"expected u32 hex string, got {value!r}")
    return int(value, 16)


def value_bytes(value, kind, size):
    if not isinstance(value, str):
        fail("values must be strings")
    if kind == "int":
        return word(value).to_bytes(4, "little")
    if kind == "str":
        # Policy strings represent bytes up to NUL, not a locale-dependent encoding.
        # Use printable ASCII only; control-byte initials are expressed by 'marker'.
        if any(not 0x20 <= ord(c) <= 0x7e for c in value):
            fail("string value must be printable ASCII without embedded NUL")
        data = value.encode("ascii") + b"\0"
    else:
        if not re.fullmatch(r"(?:[0-9a-fA-F]{2})*", value):
            fail("binary value must be even-length hex without prefix or whitespace")
        data = bytes.fromhex(value)
    if len(data) > size:
        fail("value exceeds declared capacity (strings require a NUL byte)")
    return data.ljust(size, b"\0")


def load(text, pinned):
    doc = parse(text)
    if set(doc) != {"firmware", "source_module", "key"}:
        fail("expected firmware, source_module and [[key]] only")
    if doc["firmware"] != pinned:
        fail(f"firmware mismatch: policy {doc['firmware']!r}, build {pinned!r}")
    if not isinstance(doc["source_module"], str) or not doc["source_module"].strip():
        fail("source_module must be nonempty")
    keys = doc["key"]
    if not isinstance(keys, list) or not 1 <= len(keys) <= MAX_KEYS:
        fail(f"expected 1..{MAX_KEYS} keys")
    entries, seen = [], set()
    required = {"id", "name", "type", "size", "initial", "source"}
    for key in keys:
        if not isinstance(key, dict) or set(key) - required - {
                "current", "current_source", "fixture", "slots"} or required - set(key):
            fail("unknown or missing key fields")
        ident = word(key["id"])
        slots = key.get("slots", 1)
        if type(slots) is not int or slots not in (1, 16):
            fail("slots must be 1 or 16")
        if slots == 16 and (ident & 0xffff0000 != 0x07800000 or ident & 0xffff == 0):
            fail("16-slot expansion requires a canonical USER field ID")
        if not isinstance(key["name"], str) or not re.fullmatch(r"[A-Za-z0-9_]+", key["name"]):
            fail("key name must be an identifier")
        kind, size = key["type"], key["size"]
        if not isinstance(kind, str) or kind not in TYPES or type(size) is not int or not 1 <= size <= MAX_SIZE:
            fail("unsupported type or size")
        if kind == "int" and size != 4:
            fail("integers require size 4")
        source = key["source"]
        if not isinstance(source, str) or not re.fullmatch(
                r"measured|(?:assumed|synthetic|excluded): [^\s].*", source) or any(
                    c in source for c in ("*/", "\n", "\r")):
            fail("invalid source label")
        current_source = key.get("current_source", source)
        if not isinstance(current_source, str) or not re.fullmatch(
                r"measured|(?:assumed|synthetic|excluded): [^\s].*", current_source) or any(
                    c in current_source for c in ("*/", "\n", "\r")):
            fail("invalid current source label")
        fixture = key.get("fixture", "")
        if not isinstance(fixture, str) or (fixture and not re.fullmatch(
                r"tests/experiments/[A-Za-z0-9_]+\.expected#seq=[1-9][0-9]*", fixture)):
            fail("invalid fixture anchor")
        if slots == 16 and (not fixture or "current_source" not in key or
                            "current" not in key):
            fail("USER templates require fixture and explicit current provenance/value")
        marker = key["initial"] == "marker"
        if marker:
            prefix = b"\x01" if kind == "str" else b"\x01\x00\x10\x01"
            if size < len(prefix) or (kind == "str" and size < 2):
                fail("marker does not fit declared capacity")
            initial = prefix.ljust(size, b"\0")
            current = bytes(size)
        else:
            initial = current = value_bytes(key["initial"], kind, size)
        if "current" in key:
            if key["current"] == "unavailable":
                if slots != 16:
                    fail("unavailable current is only supported for USER templates")
                current = None
            else:
                current = value_bytes(key["current"], kind, size)
        for slot in range(slots):
            expanded_id = ident + slot * 0x10000
            if expanded_id in seen:
                fail(f"duplicate ID {expanded_id:#x}")
            seen.add(expanded_id)
            entries.append(dict(id=expanded_id, type=TYPES[kind], size=size, marker=marker,
                                initial=initial, current=current, source=source,
                                current_source=current_source, fixture=fixture,
                                user=slots == 16))
            if len(entries) > MAX_KEYS:
                fail(f"expanded policy exceeds {MAX_KEYS} keys")
    if sum(k["size"] for k in entries if k["user"]) > MAX_USER_BYTES:
        fail(f"USER overlay exceeds {MAX_USER_BYTES} bytes")
    return dict(firmware=pinned, keys=sorted(entries, key=lambda k: k["id"]))


def gen(policy):
    user_bytes = sum(k["size"] for k in policy["keys"] if k["user"])
    lines = ["/* Generated by tools/contracts/contracts.py gen; do not edit.",
             f" * {POLICY}; build firmware {policy['firmware']}.",
             " * Immutable initial and fresh-boot current bytes; no per-jail state.",
             " */", "#ifndef _SCE_REGMGR_POLICY_H_", "#define _SCE_REGMGR_POLICY_H_",
             f"#define SCE_REGMGR_MAX_SIZE {MAX_SIZE}",
             f"#define SCE_REGMGR_NPOLICIES {len(policy['keys'])}",
             f"#define SCE_REGMGR_USER_BYTES {user_bytes}",
             f"#define SCE_REGMGR_POLICY_BYTES {sum(k['size'] for k in policy['keys'])}",
             f'#define SCE_REGMGR_FIRMWARE "{policy["firmware"]}"']
    # Share identical byte arrays (including their zero padding), rather than
    # reserving two maximum-sized buffers for every policy key.
    arrays = {}
    for k in policy["keys"]:
        for field in ("initial", "current"):
            data = k[field]
            if data is None:
                continue
            if data not in arrays:
                name = f"sce_regmgr_bytes_{len(arrays)}"
                arrays[data] = name
                literal = "{ " + (", ".join(f"0x{b:02x}" for b in data.rstrip(b"\0")) or "0") + " }"
                lines.append(f"static const unsigned char {name}[{len(data)}] = {literal};")
    lines.append("static const struct sce_regmgr_policy sce_regmgr_policies[] = {")
    offset = 0
    for k in policy["keys"]:
        provenance = k["source"]
        if k["fixture"]:
            provenance += f"; fixture: {k['fixture']}"
        if k["user"] or k["current_source"] != k["source"]:
            provenance += f"; current: {k['current_source']}"
        if k["user"]:
            provenance += "; slots 1..16: assumed template reuse"
        current = "0" if k["current"] is None else arrays[k["current"]]
        position = f"{offset}U" if k["user"] else "SCE_REGMGR_NO_OVERLAY"
        lines += [f"\t/* {provenance} */",
                  f"\t{{ 0x{k['id']:08x}U, {k['type']}, {k['size']}, {int(k['marker'])}, {position},",
                  f"\t    {arrays[k['initial']]}, {current} }},"]
        if k["user"]:
            offset += k["size"]
    return "\n".join(lines + ["};", "#endif", ""])


def from_repo(repo):
    repo = Path(repo)
    return load((repo / POLICY).read_text(), firmware((repo / FIRMWARE).read_text()))


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("action", choices=("gen", "check"))
    ap.add_argument("--repo", type=Path, default=Path(__file__).resolve().parents[2])
    a = ap.parse_args()
    try:
        expected = gen(from_repo(a.repo))
        path = a.repo / HEADER
        if a.action == "gen":
            path.write_text(expected)
        elif not path.exists() or path.read_text() != expected:
            fail(f"{HEADER} drift; run contracts.py gen")
    except (ContractError, OSError) as e:
        print(e, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
