#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Generate/check O6 plus S24 signatures, KVM alignment and QEMU's range rule."""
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
    rdseed_found = False
    output = []
    for line in capture.splitlines(keepends=True):
        if line.startswith("out_of_range="):
            raise ValueError("legacy O6 capture unexpectedly has a range rule")
        if line.startswith("fallback="):
            # The legacy export sampled ECX=0 only. Keep that evidence, but
            # correct the rule from QEMU 11.1.2 target/i386/cpu.c:8624-8641:
            # every range overflow redirects to cpuid_level, retaining count.
            output.append("out_of_range=highest-basic\n")
            # level=0xe: the highest basic leaf is reserved and returns zero.
            # This aligns TCG redirection with AMD KVM's undefined-leaf zeros.
            line = "fallback=0x0,0x0,0x0,0x0\n"
        if line.startswith("constant="):
            values = line.removeprefix("constant=").strip().split(",")
            leaf = int(values[0], 0)
            if leaf == 0xe:
                raise ValueError("O6 capture unexpectedly contains the added terminal leaf")
            if leaf in (0, 1, 0x80000001, 0x8000000a, 0x80000008, 0x40000000, 0x40000001):
                if leaf in found:
                    raise ValueError("duplicate overlay leaf")
                found.add(leaf)
                if leaf == 0:
                    # cpu.c:8646-8650,10802: explicit level, vendor unchanged.
                    values[1] = "0xe"
                elif leaf in (0x8000000a, 0x40000000, 0x40000001):
                    # QEMU cpu.c:9236-9248: SVM off zeros the dependent leaf.
                    # cpu.c:9072-9094 and kvm/kvm.c:2383-2397: disabling
                    # both accelerator signatures removes their private leaves.
                    values[1:] = ["0x0"] * 4
                elif leaf == 0x80000008:
                    # kvm-cpu.c:90-93: explicit zero skips host-width inference.
                    # cpu.c:9203-9211: EAX[23:16] carries guest-phys-bits.
                    values[1] = hex(int(values[1], 0) & ~0x00ff0000)
                else:
                    eax = int(values[1], 0)
                    values[1] = hex((eax & ~SIGNATURE_MASK) | signature)
                    # QEMU kvm/kvm-cpu.c:175-187 defaults; cpu.c:880-890
                    # omits VME from TCG; :10150-10156 mirrors AMD EDX aliases.
                    ecx_mask = (1 << 3) | (1 << 21) if leaf == 1 else 1 << 2
                    values[3] = hex(int(values[3], 0) & ~ecx_mask)
                    values[4] = hex(int(values[4], 0) & ~(1 << 1))
                line = "constant=" + ",".join(values) + "\n"
        if line.startswith("indexed=0x7,0x0,"):
            if rdseed_found:
                raise ValueError("duplicate RDSEED overlay subleaf")
            rdseed_found = True
            values = line.removeprefix("indexed=").strip().split(",")
            # QEMU cpu.c:1185-1202 maps rdseed to CPUID[7,0].EBX[18].
            values[3] = hex(int(values[3], 0) & ~(1 << 18))
            line = "indexed=" + ",".join(values) + "\n"
        output.append(line)
    if not rdseed_found:
        raise ValueError("missing RDSEED overlay subleaf")
    if found != {0, 1, 0x80000001, 0x8000000a, 0x80000008, 0x40000000, 0x40000001}:
        raise ValueError("missing overlay leaf")
    output.append("constant=0xe,0x0,0x0,0x0,0x0\n")
    return "".join(output)


def check(capture, profile):
    if profile != overlay(capture):
        raise ValueError("profile differs from O6 capture plus exactly the S24 EAX overlay, disabled RDSEED/MONITOR/X2APIC/VME/SVM, accelerator leaves/guest physical width/zero terminal leaf and QEMU range rule")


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
        "overlay_7_0_ebx_rdseed": "ASSUMED",
        "overlay_1_ecx_monitor_x2apic": "ASSUMED",
        "overlay_1_edx_vme": "ASSUMED",
        "overlay_80000001_ecx_svm": "ASSUMED",
        "overlay_80000001_edx_vme": "ASSUMED",
        "overlay_8000000a_svm": "ASSUMED",
        "overlay_40000000_hypervisor": "ASSUMED",
        "overlay_40000001_hypervisor": "ASSUMED",
        "overlay_80000008_guest_phys_bits": "ASSUMED",
        "overlay_0_eax_level": "ASSUMED",
        "overlay_e_terminal": "ASSUMED",
        "overlay_fallback_terminal": "ASSUMED",
        "inactive_xsave_policy": metadata["inactive_xsave"]["policy"],
        "inactive_xsave_board_rows": metadata["inactive_xsave"]["board_rows"],
        "inactive_xsave_source": metadata["inactive_xsave"]["source"],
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
    base_cpu = (ROOT.parents[2] / "tools/qemu/amd64-cpu.txt").read_text().strip()
    if (metadata["base_cpu"] != base_cpu or metadata["cpu"] != base_cpu + suffix()
            or metadata["overlay"] != suffix()):
        raise ValueError("O6/S24 CPU configuration drift")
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
    if (ROOT / "reference.meta").read_text() != runtime_metadata(metadata):
        raise ValueError("runtime provenance differs from reference.json")
    print("PASS: O6 capture + two ASSUMED signatures + ASSUMED shared-profile removals/guest width + zero terminal leaf/range rule; inactive XSAVE reference-or-zero admission with host passthrough; sha256=" + actual)


if __name__ == "__main__":
    main()
