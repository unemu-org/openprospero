#!/usr/bin/env python3
# Copyright (c) 2026 Mikołaj Mikołajczyk
# SPDX-License-Identifier: BSD-2-Clause
"""Count selected x86-64 instructions in the executable segments of ELF modules.

S19 (op-5ry.24). Prints per-module counts only (TSV on stdout); never copies module bytes.
Linear sweep with capstone over every PT_LOAD with PF_X; an undecodable byte is skipped. A linear
sweep can decode data inside code segments, so every hit of a rare instruction is also listed with
its offset (--hits) for manual checking.

  insn_census.py [--hits FILE] [-j N] ROOT...      (needs: pip install capstone)
"""
import argparse, os, re, struct, sys
from concurrent.futures import ProcessPoolExecutor

RARE = ["extrq", "insertq", "movntss", "movntsd", "xsavec", "xsaves", "xrstors", "xsavec64",
        "xsaves64", "xrstors64", "clzero", "xsave", "xsave64", "xsaveopt", "xsaveopt64", "xrstor",
        "xrstor64", "fxsave", "fxsave64", "fxrstor", "fxrstor64", "ldmxcsr", "stmxcsr",
        "vldmxcsr", "vstmxcsr"]
# Legacy-SSE instructions whose 16-byte memory operand may be unaligned by definition.
UNALIGNED_OK = {"movups", "movupd", "movdqu", "lddqu", "maskmovdqu", "movntdqa", "fxsave",
                "fxrstor", "fxsave64", "fxrstor64", "pcmpestri", "pcmpestrm", "pcmpistri",
                "pcmpistrm"}  # SSE4.2 string ops tolerate unaligned operands
HEX = re.compile(r"\b0x([0-9a-f]{5})\b")


def mxcsr_mm(ops):
    """An immediate that looks like an MXCSR value with MM (bit 17) set: 0x2xxxx, masks 0x1f80 set."""
    for h in HEX.findall(ops):
        v = int(h, 16)
        if v >> 16 == 2 and v & 0x1f80 == 0x1f80 and not v & 0xc000:
            return True
    return False
COLS = RARE + ["sse_m128_aligned", "mxcsr_mm_imm", "insns", "bad_bytes"]


def segments(path):
    with open(path, "rb") as f:
        d = f.read()
    if d[:4] != b"\x7fELF" or d[4] != 2:
        return d, []
    phoff, = struct.unpack_from("<Q", d, 0x20)
    phentsize, phnum = struct.unpack_from("<HH", d, 0x36)
    out = []
    for i in range(phnum):
        p_type, p_flags, p_off, p_vaddr, _, p_filesz = struct.unpack_from("<IIQQQQ", d, phoff + i * phentsize)
        if p_type == 1 and p_flags & 1 and p_filesz:
            out.append((p_off, p_vaddr, min(p_filesz, len(d) - p_off)))
    return d, out


def scan(path):
    import capstone
    md = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_64)
    md.skipdata = False
    c = dict.fromkeys(COLS, 0)
    hits = []
    d, segs = segments(path)
    for off, vaddr, size in segs:
        code = memoryview(d)[off:off + size]
        pos = 0
        while pos < size:
            last = pos
            for addr, sz, mn, ops in md.disasm_lite(code[pos:], vaddr + pos):
                c["insns"] += 1
                last = addr - vaddr + sz
                if mn in c:
                    c[mn] += 1
                    if mn not in ("ldmxcsr", "stmxcsr", "vldmxcsr", "vstmxcsr", "fxsave", "fxsave64",
                                  "fxrstor", "fxrstor64"):
                        hits.append((addr, mn, ops))
                elif "xmmword ptr" in ops and not mn.startswith("v") and mn not in UNALIGNED_OK:
                    c["sse_m128_aligned"] += 1
                if mn.startswith("mov") and mxcsr_mm(ops):
                    c["mxcsr_mm_imm"] += 1
                    hits.append((addr, mn, ops))
            if last > pos:
                pos = last
            else:  # undecodable byte: skip it and resynchronise
                c["bad_bytes"] += 1
                pos += 1
    return path, c, hits


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("roots", nargs="+")
    ap.add_argument("--hits")
    ap.add_argument("-j", type=int, default=os.cpu_count())
    a = ap.parse_args()
    exts = (".sprx", ".prx", ".self", ".elf", ".sexe", ".bin")
    files = sorted({root for root in a.roots if os.path.isfile(root)} |
                   {os.path.join(r, n) for root in a.roots for r, _, ns in os.walk(root) for n in ns
                    if n.endswith(exts)})
    hf = open(a.hits, "w") if a.hits else None
    print("module\t" + "\t".join(COLS))
    with ProcessPoolExecutor(a.j) as ex:
        for path, c, hits in ex.map(scan, files, chunksize=1):
            print(path + "\t" + "\t".join(str(c[k]) for k in COLS), flush=True)
            if hf:
                for addr, mn, ops in hits:
                    hf.write(f"{path}\t{addr:#x}\t{mn}\t{ops}\n")
    if hf:
        hf.close()


if __name__ == "__main__":
    sys.exit(main())
