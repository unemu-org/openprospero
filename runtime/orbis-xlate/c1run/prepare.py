#!/usr/bin/env python3
"""SPDX-License-Identifier: BSD-2-Clause

Narrow packet F's reviewed own-fixture JSON into c1run's dependency-free manifest.
Reads only our own source/images. No build, VM, Sony loader or disassembly.
"""
import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import struct

ROOT = Path(__file__).resolve().parents[3]
MAX_FILE = 16 * 1024 * 1024


def bounded(path, limit):
    with Path(path).open("rb") as stream:
        data = stream.read(limit + 1)
    if len(data) > limit:
        raise ValueError("input exceeds size limit")
    return data


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate JSON key")
        result[key] = value
    return result


def reject_constant(_):
    raise ValueError("nonfinite JSON")


def prepare(raw_manifest, image, workload, temperature, reference):
    manifest = json.loads(raw_manifest, object_pairs_hook=unique_object,
                          parse_constant=reject_constant)
    for key, value in reference.source_contract().items():
        if json.dumps(manifest.get(key), sort_keys=True) != json.dumps(value, sort_keys=True):
            raise ValueError("packet F contract mismatch: " + key)
    matches = [spec for spec in manifest["fixtures"]
               if spec["workload"] == workload and spec["mode"] == temperature]
    if len(matches) != 1:
        raise ValueError("missing or duplicate fixture cell")
    spec = matches[0]
    expected = reference.fixture_spec(workload, spec["iterations"], spec["warmup"])
    for key, value in expected.items():
        # bool is not an integer contract value, even though Python compares them equally.
        if type(spec.get(key)) is not type(value) or spec[key] != value:
            raise ValueError("fixture reference mismatch: " + key)
    digest = hashlib.sha256(image).hexdigest()
    if digest != spec["images"]["static"]["sha256"]:
        raise ValueError("static image hash mismatch")
    if len(image) < 64 or len(image) > MAX_FILE or image[:7] != b"\x7fELF\x02\x01\x01":
        raise ValueError("unsupported ELF")
    entry, phoff = struct.unpack_from("<QQ", image, 24)
    phsize, count = struct.unpack_from("<HH", image, 54)
    if phsize != 56 or not 1 <= count <= 16 or phoff < 64 or phoff + count * 56 > len(image):
        raise ValueError("invalid ELF program table")
    rows = ["c1_manifest=1", "fixture=xlate_c1_static", "protocol=" + spec.get("protocol", "c1-f1"),
            "elf_sha256=" + digest,
            "fixture_manifest_sha256=" + hashlib.sha256(raw_manifest).hexdigest(),
            f"payload_instructions={spec['payload_guest_instructions']}",
            f"entry={entry}", f"workload={spec['workload_id']}",
            f"iterations={spec['iterations']}", f"expected_work={spec['work_items']}",
            f"expected_checksum={spec['expected_checksum']}", f"temperature={temperature}"]
    loads = 0
    for i in range(count):
        kind, flags, offset, address, _, filesz, memsz, _ = struct.unpack_from("<IIQQQQQQ", image, phoff + i * 56)
        if kind == 1:
            rows.append("load=" + ",".join(map(str, (offset, address, filesz, memsz, flags))))
            loads += 1
    if not loads:
        raise ValueError("ELF has no LOAD segments")
    return "\n".join(rows) + "\n"


CONTRACT_SOURCES = {"c1_fixtures.py", "build.py", "c1-fixtures.md", "c1.py", "c1.d", "c1-harness.md"}


def validate_sources(source_manifest, reference):
    for group, folder, approved in (
            ("sources", ROOT / "tests/orbis/images", set(reference.SOURCE_FILES)),
            ("contract_sources", ROOT / "tests/orbis", CONTRACT_SOURCES)):
        hashes = source_manifest[group]
        if set(hashes) != approved:
            raise ValueError("incomplete " + group + " hash set")
        for name, expected in hashes.items():
            if Path(name).name != name or hashlib.sha256(bounded(folder / name, MAX_FILE)).hexdigest() != expected:
                raise ValueError("source hash mismatch: " + name)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fixtures", required=True, type=Path)
    parser.add_argument("--elf", required=True, type=Path)
    parser.add_argument("--workload", required=True)
    parser.add_argument("--temperature", required=True, choices=("warm", "cold"))
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    module_spec = importlib.util.spec_from_file_location("c1_fixtures", ROOT / "tests/orbis/c1_fixtures.py")
    reference = importlib.util.module_from_spec(module_spec)
    module_spec.loader.exec_module(reference)
    raw = bounded(args.fixtures, 1024 * 1024)
    source_manifest = json.loads(raw, object_pairs_hook=unique_object)
    validate_sources(source_manifest, reference)
    result = prepare(raw, bounded(args.elf, MAX_FILE), args.workload, args.temperature, reference)
    # Every run uses a fresh path. The caller must honor preparation failure.
    # Exclusive creation prevents overwriting an existing run's plan.
    with args.out.open("x", encoding="utf-8") as stream:
        stream.write(result)


if __name__ == "__main__":
    main()
