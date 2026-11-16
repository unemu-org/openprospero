#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Generate/check O6 plus the S24 signatures and QEMU's range rule."""
import argparse
import ast
import hashlib
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parent
SIGNATURE_MASK = 0x0FFF0FFF
CAPTURE_SHA256 = "9c065b44e44867adbec72137aee4093950f9710b5bd4b1ae33432b5c426d0391"


def suffix():
    tree = ast.parse((ROOT.parents[2] / "tests/orbis/syscore_explore.py").read_text())
    for node in tree.body:
        if isinstance(node, ast.Assign) and any(isinstance(t, ast.Name) and t.id == "RETAIL_CPU" for t in node.targets):
            if isinstance(node.value, ast.BinOp) and isinstance(node.value.op, ast.Add) and isinstance(node.value.right, ast.Constant):
                return node.value.right.value
    raise ValueError("S24 CPU expression changed; review overlay extraction")


def overlay(capture):
    # QEMU target/i386/cpu.c:7546-7550,7584-7585,7618-7619.
    if suffix() != ",family=22,model=19,stepping=1":
        raise ValueError("S24 overlay changed")
    family, model, stepping = 22, 19, 1
    signature = (15 << 8) | ((family - 15) << 20)
    signature |= ((model & 15) << 4) | ((model >> 4) << 16) | stepping
    found = set()
    output = []
    for line in capture.splitlines(keepends=True):
        if line.startswith("out_of_range="):
            raise ValueError("legacy O6 capture unexpectedly has a range rule")
        if line.startswith("fallback="):
            # The legacy export sampled ECX=0 only. Keep that evidence, but
            # correct the rule from QEMU 11.1.2 target/i386/cpu.c:8624-8641:
            # every range overflow redirects to cpuid_level, retaining count.
            output.append("out_of_range=highest-basic\n")
        if line.startswith("constant="):
            values = line.removeprefix("constant=").strip().split(",")
            leaf = int(values[0], 0)
            if leaf in (1, 0x80000001):
                if leaf in found:
                    raise ValueError("duplicate overlay leaf")
                found.add(leaf)
                eax = int(values[1], 0)
                values[1] = hex((eax & ~SIGNATURE_MASK) | signature)
                line = "constant=" + ",".join(values) + "\n"
        output.append(line)
    if found != {1, 0x80000001}:
        raise ValueError("missing overlay leaf")
    return "".join(output)


def check(capture, profile):
    if profile != overlay(capture):
        raise ValueError("profile differs from O6 capture plus exactly the S24 EAX overlay and QEMU range rule")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def runtime_metadata(metadata):
    fields = {
        "status": "derived-assumed",
        "source": metadata["source"],
        "capture_run": metadata["capture_run"],
        "capture_sha256": metadata["capture_sha256"],
        "cpu": metadata["cpu"],
        "qemu_version": metadata["qemu_version"],
        "machine": metadata["machine"],
        "topology": "1 socket, 8 cores, 1 thread",
        "xcr0": metadata["xcr0"],
        "missing_leaf": "zero",
        "out_of_range": "highest-basic redirect (input ECX preserved)",
        "overlay": metadata["overlay"],
        "overlay_1_eax": "ASSUMED",
        "overlay_80000001_eax": "ASSUMED",
        "sha256": metadata["sha256"],
    }
    return "".join(f"{key}={value}\n" for key, value in fields.items())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", type=Path, default=ROOT / "o6.cpuid")
    parser.add_argument("--profile", type=Path, default=ROOT / "reference.cpuid")
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    capture = args.capture.read_bytes()
    metadata = json.loads((ROOT / "reference.json").read_text())
    if digest(capture) != CAPTURE_SHA256 or metadata["capture_sha256"] != CAPTURE_SHA256:
        raise ValueError("O6 capture hash mismatch")
    expected = overlay(capture.decode()).encode()
    if args.write:
        args.profile.write_bytes(expected)
        (ROOT / "reference.sha256").write_text(digest(expected) + "\n")
        metadata["sha256"] = digest(expected)
        (ROOT / "reference.json").write_text(json.dumps(metadata, indent=2) + "\n")
        (ROOT / "reference.meta").write_text(runtime_metadata(metadata))
    check(capture.decode(), args.profile.read_text())
    actual = digest(args.profile.read_bytes())
    if actual != metadata["sha256"] or actual != (ROOT / "reference.sha256").read_text().strip():
        raise ValueError("reference hash mismatch")
    base_cpu = (ROOT.parents[2] / "tools/qemu/amd64-cpu.txt").read_text().strip()
    if metadata["cpu"] != base_cpu + suffix() or metadata["overlay"] != suffix():
        raise ValueError("O6/S24 CPU configuration drift")
    if (ROOT / "reference.meta").read_text() != runtime_metadata(metadata):
        raise ValueError("runtime provenance differs from reference.json")
    print("PASS: O6 capture + two ASSUMED signature fields + QEMU range rule; sha256=" + actual)


if __name__ == "__main__":
    main()
