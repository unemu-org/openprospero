#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Package an own native probe capture; never synthesize or patch CPUID rows."""
import argparse
import ast
import hashlib
from pathlib import Path
import re

REPO = Path(__file__).resolve().parents[3]


def effective_cpu():
    """Use the existing O6 base and S24 overlay as the only configuration source."""
    tree = ast.parse((REPO / "tests/orbis/syscore_explore.py").read_text())
    for node in tree.body:
        if isinstance(node, ast.Assign) and any(
            isinstance(t, ast.Name) and t.id == "RETAIL_CPU" for t in node.targets
        ):
            if not (isinstance(node.value, ast.BinOp)
                    and isinstance(node.value.op, ast.Add)
                    and isinstance(node.value.right, ast.Constant)
                    and isinstance(node.value.right.value, str)):
                raise ValueError("S24 CPU expression changed; review configuration extraction")
            return ((REPO / "tools/qemu/amd64-cpu.txt").read_text().strip()
                    + node.value.right.value)
    raise ValueError("S24 CPU configuration missing")


def effective_machine():
    script = (REPO / "tools/qemu/run.sh").read_text()
    matches = re.findall(r"-machine\s+(pc-q35-[\w.]+)", script)
    if len(matches) != 1:
        raise ValueError("O6 machine configuration changed; review extraction")
    return matches[0]


def signature(cpu):
    options = dict(s.split("=", 1) for s in cpu.split(",") if "=" in s)
    family, model, stepping = (int(options[k], 0) for k in ("family", "model", "stepping"))
    base_family = min(family, 15)
    return (stepping | ((model & 15) << 4) | (base_family << 8)
            | ((model >> 4) << 16) | ((family - base_family) << 20))


def metadata(data, *, cpu, machine, qemu_version, source):
    expected_cpu = effective_cpu()
    if cpu != expected_cpu or machine != effective_machine():
        raise ValueError("capture invocation differs from the effective O6+S24 configuration")
    for field in (cpu, machine, qemu_version, source):
        if not field.strip() or "\n" in field or "\r" in field:
            raise ValueError("provenance must contain nonempty single-line values")
    text = data.decode("ascii")
    fields, constants, indexed, topology = {}, {}, {}, {}
    seen = set()
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        key, value = line.split("=", 1)
        if key in ("constant", "indexed", "invalid", "topology"):
            row = tuple(int(n, 0) for n in value.split(","))
            size = 6 if key in ("indexed", "topology") else 5
            if len(row) != size or any(n < 0 or n > 0xffffffff for n in row):
                raise ValueError("invalid CPUID row")
            identity = (key, *row[:2]) if key == "indexed" else (key, row[0])
            if identity in seen:
                raise ValueError("duplicate CPUID row")
            seen.add(identity)
            if key == "constant":
                constants[row[0]] = row[1:]
            elif key == "indexed":
                indexed[row[:2]] = row[2:]
            elif key == "topology":
                topology[row[0]] = row[1:]
        elif key in ("c1_cpuid", "profile", "xcr0", "fallback", "out_of_range"):
            if key in fields:
                raise ValueError("duplicate CPUID field")
            fields[key] = value
        else:
            raise ValueError("unknown CPUID field")
    if fields.get("c1_cpuid") != "1" or fields.get("profile") != "EPYC-Rome-v1":
        raise ValueError("not an own C1-format EPYC capture")
    fallback = tuple(int(n, 0) for n in fields["fallback"].split(","))
    if len(fallback) != 4 or any(n < 0 or n > 0xffffffff for n in fallback):
        raise ValueError("invalid fallback")
    if constants[1][0] != signature(expected_cpu):
        raise ValueError("capture lacks the S24 leaf-1 overlay; do not relabel a plain-EPYC seed")
    if (7, 0) not in indexed or indexed[(7, 0)][1] & (1 << 18):
        raise ValueError("capture must include CPUID[7,0] with RDSEED absent (-rdseed)")
    if constants[1][2] & ((1 << 3) | (1 << 21)) or constants[1][3] & (1 << 1):
        raise ValueError("KVM alignment requires MONITOR, X2APIC and VME absent in CPUID[1,0]")
    extended_features = constants.get(0x80000001)
    if (extended_features is None or extended_features[2] & (1 << 2)
            or extended_features[3] & (1 << 1)):
        raise ValueError("KVM alignment requires CPUID[0x80000001,0] with SVM and VME absent")
    if constants.get(0x8000000a) != (0, 0, 0, 0):
        raise ValueError("KVM alignment requires the SVM dependent leaf CPUID[0x8000000a,0] all zero")
    if any(constants.get(leaf) != (0, 0, 0, 0) for leaf in (0x40000000, 0x40000001)):
        raise ValueError("KVM alignment requires both disabled accelerator leaves all zero")
    if 0x80000008 not in constants or constants[0x80000008][0] & 0x00ff0000:
        raise ValueError("KVM alignment requires explicit guest-phys-bits=0 in the address-width leaf")
    if (constants[1][1] >> 16) & 255 != 8:
        raise ValueError("capture is not eight logical processors")
    if indexed.get((0xb, 1), ())[:3] != (3, 8, 0x201):
        raise ValueError("capture is not one package, eight cores, one thread/core")
    if 0xb not in topology or topology[0xb][:4] != (2, 0, 0, 2):
        raise ValueError("capture lacks the bounded topology terminator")
    basic, extended = constants[0][0], constants[0x80000000][0]
    if basic != 0xe or constants.get(0xe) != (0, 0, 0, 0):
        raise ValueError("KVM alignment requires level=0xe with a zero terminal basic leaf")
    if basic > 255 or not 0x80000000 <= extended <= 0x800000ff:
        raise ValueError("unbounded reference leaf range")
    populated = set(constants) | {leaf for leaf, sub in indexed} | set(topology)
    if any(leaf not in populated for leaf in (*range(basic + 1), *range(0x80000000, extended + 1))):
        raise ValueError("incomplete reference leaf range")
    xcr0 = int(fields["xcr0"], 0)
    supported = indexed[(0xd, 0)]
    if xcr0 & 3 != 3 or xcr0 & ~(supported[0] | (supported[3] << 32)):
        raise ValueError("inconsistent XCR0/xstate capture")
    policy = fields.get("out_of_range", "fixed")
    # Effective QEMU captures must declare the rule, rather than silently
    # treating an ECX=0 fallback sample as a reply for every ECX value.
    # QEMU 11.1.2 target/i386/cpu.c:8624-8641 applies this to all range overflows.
    if policy != "highest-basic":
        raise ValueError("effective QEMU capture requires out_of_range=highest-basic")
    if fallback != constants.get(basic, indexed.get((basic, 0))):
        raise ValueError("redirect fallback disagrees with highest basic subleaf zero")
    result = dict(status="effective", source=source, cpu=cpu,
                  qemu_version=qemu_version, machine=machine,
                  topology="1 socket, 8 cores, 1 thread", xcr0=f"0x{xcr0:x}",
                  missing_leaf="zero", out_of_range="highest-basic redirect (input ECX preserved)",
                  sha256=hashlib.sha256(data).hexdigest())
    return "".join(f"{key}={value}\n" for key, value in result.items())


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--print-config", action="store_true")
    p.add_argument("--capture", type=Path)
    p.add_argument("--cpu")
    p.add_argument("--machine")
    p.add_argument("--qemu-version")
    p.add_argument("--source", help="reviewed own-probe capture/run identifier")
    p.add_argument("--output-dir", type=Path)
    args = p.parse_args()
    if args.print_config:
        print(f"CPU={effective_cpu()}\nMACHINE={effective_machine()}")
        return
    if any(getattr(args, key) is None for key in (
        "capture", "cpu", "machine", "qemu_version", "source", "output_dir"
    )):
        p.error("capture, cpu, machine, qemu-version, source and output-dir are required")
    data = args.capture.read_bytes()
    try:
        provenance = metadata(data, cpu=args.cpu, machine=args.machine,
                              qemu_version=args.qemu_version, source=args.source)
    except (ValueError, KeyError) as error:
        p.error(str(error))
    args.output_dir.mkdir(parents=True, exist_ok=True)
    (args.output_dir / "reference.cpuid").write_bytes(data)
    (args.output_dir / "reference.meta").write_text(provenance)


if __name__ == "__main__":
    main()
