#!/usr/bin/env python3
# Copyright (c) 2026 Mikołaj Mikołajczyk
# SPDX-License-Identifier: BSD-2-Clause
"""Generate graphics/gcn/src/opcodes.rs from AMD's "Sea Islands Series Instruction Set
Architecture" reference guide (December 2013), chapter 13 "Microcode Formats".

    CI_ISA_PDF=~/src/unemu-org/unemups4/oracles/amd/ci-isa.pdf python3 -I gen/isa_tables.py

The PDF is read in place and converted with poppler's `pdftotext -layout`; nothing from it is
copied into the repository except opcode numbers and instruction names (facts). The VOPC
opcodes are built from the guide's family table (opcode base + compare-operation offset).
"""
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.dirname(HERE)
PDF = os.path.expanduser(os.environ.get("CI_ISA_PDF", "~/src/unemu-org/unemups4/oracles/amd/ci-isa.pdf"))

# Name prefix each format's opcode list uses; anything else in a section is an operand code.
PREFIX = {
    "SOP2": "S_", "SOPK": "S_", "SOP1": "S_", "SOPC": "S_", "SOPP": "S_", "SMRD": "S_",
    "VOP2": "V_", "VOP1": "V_", "VOP3": "V_", "VINTRP": "V_INTERP", "DS": "DS_",
    "MUBUF": "BUFFER_", "MTBUF": "TBUFFER_", "MIMG": "IMAGE_", "FLAT": "FLAT_",
}


def text():
    out = subprocess.run(["pdftotext", "-layout", PDF, "-"], capture_output=True, text=True, check=True)
    return out.stdout.split("\n")


def sections(lines):
    starts = [(i, l.split()[-1]) for i, l in enumerate(lines) if re.match(r"^Format\s+[A-Z0-9]+\s*$", l)]
    starts.append((len(lines), "END"))
    out = {}
    for k, (i, f) in enumerate(starts[:-1]):
        key = "VOP3b" if f == "VOP3" and "VOP3" in out else f
        out[key] = lines[i:starts[k + 1][0]]
    return out


# Text-extraction artefacts of the PDF: a name run into the next column.
FIXUP = {"DS_GWS_SEMA_RELEASE_ALLGDS": "DS_GWS_SEMA_RELEASE_ALL"}


def opcodes(fmt, lines):
    ops = {}
    for line in lines:
        m = re.match(r"^\s*(\d+)\s+(?:\(0x[0-9a-fA-F]+\)\s+)?([A-Z][A-Z0-9_]+)\b", line)
        if m and m.group(2).startswith(PREFIX[fmt]):
            v, name = int(m.group(1)), FIXUP.get(m.group(2), m.group(2))
            if ops.get(v, name) != name:
                sys.exit(f"{fmt} opcode {v}: {ops[v]} and {name}")
            ops[v] = name
    return ops


def vopc(lines):
    """The VOPC opcodes from the guide's compare tables: OP16/OP8 operation offsets and the
    opcode family bases."""
    op16, op8, cur = {}, {}, None
    families = []
    for line in lines:
        if "Sixteen Compare Operations" in line:
            cur = op16
        elif "Eight Compare Operations" in line:
            cur = op8
        elif "Single Vector Compare Operations" in line:
            cur = None
        m = re.match(r"^\s+([A-Z]+)\s+(\d+)\s+D\.u", line)
        if m and cur is not None:
            cur[int(m.group(2))] = m.group(1)
        m = re.match(r"^\s+(V_CMP[A-Z_{}0-9]+)\s+0x([0-9A-F]{2})\b", line)
        if m:
            families.append((m.group(1), int(m.group(2), 16)))
    if len(op16) != 16 or len(op8) != 8 or len(families) != 20:
        sys.exit(f"VOPC tables: {len(op16)} OP16, {len(op8)} OP8, {len(families)} families")
    ops = {}
    for fam, base in families:
        if "{OP16}" in fam:
            for off, n in op16.items():
                ops[base + off] = fam.replace("{OP16}", n)
        elif "{OP8}" in fam:
            for off, n in op8.items():
                ops[base + off] = fam.replace("{OP8}", n)
        else:
            ops[base] = fam
    return ops


# Opcodes where the guide disagrees with both LLVM (AMDGPU MC, GFX7) and Mesa ACO
# (aco_opcodes.py, which notes "following instructions have different opcodes according to
# ISA sheet"); both compilers run on GFX7 hardware, so their numbers are taken.
ERRATA = {
    "MIMG": {"IMAGE_GATHER4_L": 68, "IMAGE_GATHER4_B": 69, "IMAGE_GATHER4_B_CL": 70,
             "IMAGE_GATHER4_LZ": 71, "IMAGE_GATHER4_C": 72, "IMAGE_GATHER4_C_CL": 73},
    "DS": {"DS_WRITE_SRC2_B32": 141, "DS_WRITE_SRC2_B64": 205},
}


def apply_errata(fmt, ops):
    fixes = ERRATA.get(fmt, {})
    by_name = {n: v for v, n in ops.items()}
    for name, new in fixes.items():
        old = by_name.get(name)
        if old is None:
            sys.exit(f"erratum for {name}: not in the guide's {fmt} list")
        del ops[old]
    for name, new in fixes.items():
        if new in ops:
            sys.exit(f"erratum for {name}: {new} already holds {ops[new]}")
        ops[new] = name
    return ops


def main():
    secs = sections(text())
    tables = {f: apply_errata(f, opcodes(f, secs[f])) for f in PREFIX}
    tables["VOPC"] = vopc(secs["VOPC"])
    tables["EXP"] = {0: "EXP"}
    # VOP3 opcode space: 0-255 the VOPC opcodes, then what the guide's VOP3 sections list.
    vop3 = dict(tables["VOP3"])
    for v, n in opcodes("VOP3", secs["VOP3b"]).items():
        if vop3.get(v, n) != n:
            sys.exit(f"VOP3 {v}: {vop3[v]} and {n}")
        vop3[v] = n
    vop3.update(tables["VOPC"])
    # The CI additions to VOP1 (V_TRUNC/CEIL/RNDNE/FLOOR_F64, V_LOG/EXP_LEGACY_F32) are missing
    # from the guide's VOP3 list; their VOP3 forms (VOP1 opcode + 384) are what LLVM and ACO
    # encode.
    for v, n in tables["VOP1"].items():
        if 384 + v not in vop3 and n in ("V_TRUNC_F64", "V_CEIL_F64", "V_RNDNE_F64", "V_FLOOR_F64",
                                          "V_LOG_LEGACY_F32", "V_EXP_LEGACY_F32"):
            vop3[384 + v] = n
    tables["VOP3"] = vop3
    vop3b = opcodes("VOP3", secs["VOP3b"])
    # V_MAD_U64_U32 / V_MAD_I64_I32 write a carry out ("{vcc_out,D.u64} = ..." in the guide's
    # VOP3 opcode list), so they take the VOP3b layout, but the guide's VOP3b section does not
    # list them.
    for v in (374, 375):
        if "vcc_out" not in "".join(l for l in secs["VOP3"] if re.match(rf"^\s*{v}\s", l)):
            sys.exit(f"VOP3 {v}: no vcc_out in the guide's description")
        vop3b[v] = vop3[v]

    out = []
    w = out.append
    w("// Copyright (c) 2026 Mikołaj Mikołajczyk")
    w("// SPDX-License-Identifier: BSD-2-Clause")
    w("//")
    w("// Opcode numbers and instruction names from AMD, \"Sea Islands Series Instruction Set")
    w("// Architecture\" reference guide (December 2013), chapter 13 \"Microcode Formats\". The")
    w("// VOPC opcodes are built from the guide's compare family table (base + operation offset).")
    w("// Corrections to the guide, each confirmed by LLVM 21 and Mesa ACO (gen/isa_tables.py):")
    w("// IMAGE_GATHER4_L/B/B_CL/LZ/C/C_CL are 68-73 (guide: 66-71); DS_WRITE_SRC2_B32/B64 are")
    w("// 141/205 (guide: 140/204); the VOP3 forms of the CI additions to VOP1 are added;")
    w("// V_MAD_U64_U32/V_MAD_I64_I32 use the VOP3b layout.")
    w("")
    w("// @generated by graphics/gcn/gen/isa_tables.py. Do not edit; regenerate.")
    w("")
    w("//! GFX7 opcode tables: `(opcode, lower-case name)` per encoding, sorted by opcode.")
    w("")
    order = ["SOP2", "SOPK", "SOP1", "SOPC", "SOPP", "SMRD", "VOP2", "VOP1", "VOPC", "VOP3",
             "VINTRP", "DS", "MUBUF", "MTBUF", "MIMG", "EXP", "FLAT"]
    for f in order:
        t = tables[f]
        w(f"/// {f} opcodes ({len(t)}).")
        w(f"pub const {f}: &[(u16, &str)] = &[")
        for v in sorted(t):
            w(f'    ({v}, "{t[v].lower()}"),')
        w("];")
        w("")
    w("/// VOP3 opcodes with the VOP3b layout (a scalar destination in place of ABS/CLAMP).")
    w("pub const VOP3B: &[u16] = &[" + ", ".join(str(v) for v in sorted(vop3b)) + "];")
    path = os.path.join(CRATE, "src/opcodes.rs")
    open(path, "w").write("\n".join(out) + "\n")
    subprocess.run(["rustfmt", "--edition", "2021", path], check=True)
    print(", ".join(f"{f} {len(tables[f])}" for f in order), "| VOP3b", sorted(vop3b))


if __name__ == "__main__":
    main()
