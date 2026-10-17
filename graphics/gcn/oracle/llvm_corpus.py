#!/usr/bin/env python3
# Copyright (c) 2026 Mikołaj Mikołajczyk
# SPDX-License-Identifier: BSD-2-Clause
"""Build the LLVM known-answer corpus for graphics/gcn.

LLVM cannot disassemble GFX6/7 (its AMDGPU disassembler stops with "disassembly not yet
supported for subtarget"), but it assembles GFX7 and prints every instruction it accepts in
canonical syntax next to its encoding (`llvm-mc -show-encoding`). So the corpus is made the
other way round: for every opcode in the ISA guide's tables (src/opcodes.rs) this script
writes candidate assembly in several operand shapes and widths, lets LLVM accept or reject
each line, and keeps (encoding, LLVM's canonical text) for every accepted one. The Rust test
decodes the encoding and requires our disassembly to equal LLVM's text.

    LLVM_MC=/opt/homebrew/opt/llvm@21/bin/llvm-mc python3 -I oracle/llvm_corpus.py

Writes tests/data/llvm_corpus.txt (`<hex dwords>\\t<llvm text>`) and
tests/data/llvm_names.txt (`<format> <opcode> <name> <accepted lines>`).
"""
import itertools
import os
import re
import subprocess
import sys
from collections import OrderedDict

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.dirname(HERE)
LLVM_MC = os.environ.get("LLVM_MC", "/opt/homebrew/opt/llvm@21/bin/llvm-mc")
CPU = os.environ.get("LLVM_CPU", "gfx701")


def tables():
    src = open(os.path.join(CRATE, "src/opcodes.rs")).read()
    out = {}
    for m in re.finditer(r"pub const ([A-Z0-9]+): &\[\(u16, &str\)\] = &\[(.*?)\];", src, re.S):
        out[m.group(1)] = [(int(a), b) for a, b in re.findall(r'\((\d+), "([a-z0-9_]+)"\)', m.group(2))]
    vop3b = [int(x) for x in re.search(r"pub const VOP3B: &\[u16\] = &\[(.*?)\];", src).group(1).split(",")]
    return out, vop3b


def llvm_name(name):
    """LLVM's spelling: the guide's integer compares LG and TRU are NE and T in LLVM."""
    m = re.match(r"^(v_cmpx?_)(lg|tru)(_[iu](32|64))$", name)
    if m:
        return m.group(1) + {"lg": "ne", "tru": "t"}[m.group(2)] + m.group(3)
    return name


def mimg_addr_dwords(name, da):
    """Same convention as src/disasm.rs mimg_addr_dwords (the width is not encoded)."""
    if name == "image_get_resinfo":
        return 1
    n = 2 + int(da)
    for p in name.split("_")[2:]:
        n += {"mip": 1, "o": 1, "b": 1, "c": 1, "l": 1, "cl": 1, "d": 4, "cd": 4}.get(p, 0)
    return n


def s(n, w):
    return f"s{n}" if w == 1 else f"s[{n}:{n + w - 1}]"


def v(n, w):
    return f"v{n}" if w == 1 else f"v[{n}:{n + w - 1}]"


def sdst64(w):
    return "vcc" if w == 2 else "vcc_lo"


W12 = (1, 2)


def scalar_srcs(w):
    """Scalar source kinds for one source of width w."""
    out = [s(8, w), "-1", "64", "0.5", "-4.0", "0x12345678"]
    out += ["vcc", "exec", "flat_scratch", "tba", "tma", "ttmp[4:5]"] if w == 2 else [
        "vcc_lo", "exec_hi", "m0", "flat_scratch_lo", "tma_hi", "ttmp7", "src_scc", "src_vccz", "src_execz"]
    return out


def vector_srcs(w, literal=True):
    out = [v(9, w), s(8, w), "-16", "1.0", "-0.5"]
    if literal:
        out.append("0x3f800001")
    out += ["vcc", "exec"] if w == 2 else ["vcc_hi", "m0", "src_lds_direct"]
    return out


def candidates(fmt, op, name, vop3b):
    """(group, line) pairs. Within a group the first line LLVM accepts fixes the operand
    widths, and the rest of the group varies operand kinds at those widths."""
    c = []
    if fmt == "SOP2":
        for d, a, b in itertools.product(W12, W12, W12):
            c.append(("w", f"{name} {s(0, d)}, {s(2, a)}, {s(4, b)}", (d, a, b)))
        for a, b in itertools.product(W12, W12):
            c.append(("w", f"{name} {s(2, a)}, {s(4, b)}", (None, a, b)))
    elif fmt == "SOP1":
        for d, a in itertools.product(W12, W12):
            c.append(("w", f"{name} {s(0, d)}, {s(2, a)}", (d, a)))
        for d in W12:
            c.append(("w", f"{name} {s(0, d)}", (d, None)))
            c.append(("w", f"{name} {s(2, d)}", (None, d)))
        c.append(("w", f"{name}", (None, None)))
    elif fmt == "SOPC":
        for a, b in itertools.product(W12, W12):
            c.append(("w", f"{name} {s(2, a)}, {s(4, b)}", (a, b)))
        c.append(("w", f"{name} 5", None))
    elif fmt == "SOPK":
        for d in W12:
            for imm in ["0x1234", "0xfffe", "-2", "16"]:
                c.append(("f", f"{name} {s(0, d)}, {imm}", None))
        for hw in ["hwreg(HW_REG_MODE)", "hwreg(HW_REG_HW_ID, 4, 8)", "hwreg(HW_REG_GPR_ALLOC, 0, 32)", "hwreg(5, 1, 2)"]:
            c.append(("f", f"{name} s3, {hw}", None))
            c.append(("f", f"{name} {hw}, s3", None))
            c.append(("f", f"{name} {hw}, 0x12345678", None))
    elif fmt == "SOPP":
        # LLVM prints a SOPP immediate as it was written, so the corpus spells them the way
        # src/disasm.rs prints them: branch offsets signed, everything else unsigned decimal.
        c.append(("f", f"{name}", None))
        branch = name.startswith("s_branch") or name.startswith("s_cbranch")
        for imm in (["0", "1", "5", "-3", "4660", "-1"] if branch else ["0", "1", "5", "4660", "65535"]):
            c.append(("f", f"{name} {imm}", None))
        if name == "s_waitcnt":
            for t in ["vmcnt(0)", "expcnt(3)", "lgkmcnt(14)", "vmcnt(1) expcnt(2) lgkmcnt(3)", "vmcnt(14) lgkmcnt(0)"]:
                c.append(("f", f"{name} {t}", None))
        if name in ("s_sendmsg", "s_sendmsghalt"):
            for m in ["sendmsg(MSG_INTERRUPT)", "sendmsg(MSG_GS, GS_OP_EMIT, 1)", "sendmsg(MSG_GS, GS_OP_CUT, 2)",
                      "sendmsg(MSG_GS_DONE, GS_OP_NOP)", "sendmsg(MSG_SYSMSG, SYSMSG_OP_ECC_ERR_INTERRUPT)", "sendmsg(15)"]:
                c.append(("f", f"{name} {m}", None))
    elif fmt == "SMRD":
        for d, b in itertools.product((1, 2, 4, 8, 16), (2, 4)):
            c.append(("w", f"{name} {s(12, d)}, {s(4, b)}, 0x10", (d, b)))
        for d in (1, 2):
            c.append(("w", f"{name} {s(12, d)}", (d, None)))
        c.append(("w", f"{name}", (None, None)))
    elif fmt in ("VOP2", "VOP1", "VOPC"):
        c += vop_candidates(fmt, op, name)
    elif fmt == "VOP3":
        c += vop3_candidates(op, name, vop3b)
    elif fmt == "VINTRP":
        for src in ["v1", "p10", "p20", "p0"]:
            for at in ["attr0.x", "attr31.w", "attr5.z"]:
                c.append(("f", f"{name} v0, {src}, {at}", None))
    elif fmt == "DS":
        for d, a, b in itertools.product((None, 1, 2, 3, 4), (None, 1, 2, 3, 4), (None, 1, 2, 3, 4)):
            ops = ([v(0, d)] if d else []) + ["v10"] + ([v(12, a)] if a else []) + ([v(16, b)] if b else [])
            c.append(("w", f"{name} " + ", ".join(ops), (d, a, b)))
        c.append(("w", f"{name}", None))
        c.append(("w", f"{name} v0", None))
        for g in [" gds", " offset:4 gds", " offset:65535 gds"]:
            c.append(("f", f"{name}{g}", None))
            c.append(("f", f"{name} v1{g}", None))
            c.append(("f", f"{name} v0, v1{g}", None))
    elif fmt in ("MUBUF", "MTBUF"):
        tf = " format:[BUF_DATA_FORMAT_32,BUF_NUM_FORMAT_FLOAT]" if fmt == "MTBUF" else ""
        for d in (1, 2, 3, 4, 5, 8):
            c.append(("w", f"{name} {v(1, d)}, off, s[4:7], s5{tf}", (d,)))
        c.append(("w", f"{name} off, s[4:7], s5{tf}", (None,)))
        c.append(("w", f"{name}", None))
    elif fmt == "MIMG":
        a0 = mimg_addr_dwords(name, False)
        for d, a in itertools.product((1, 2, 3, 4, 5), (a0,)):
            for samp in (", s[16:19]", ""):
                c.append(("w", f"{name} {v(0, d)}, {v(8, a)}, s[20:27]{samp} dmask:{(1 << d) - 1 if d < 5 else 15:#x}", (d, a, samp)))
                for dm in ("0x1", "0x2", "0x4", "0x8"):
                    c.append(("f", f"{name} {v(0, d)}, {v(8, a)}, s[20:27]{samp} dmask:{dm}", None))
    elif fmt == "FLAT":
        for d in (1, 2, 3, 4):
            c.append(("w", f"{name} {v(0, d)}, v[4:5]", (d, "load")))
            c.append(("w", f"{name} v[4:5], {v(0, d)}", (d, "store")))
            c.append(("w", f"{name} {v(0, d)}, v[4:5], {v(8, d)} glc", (d, "rtn")))
            c.append(("w", f"{name} {v(0, d)}, v[4:5], {v(8, 2 * d)} glc", (d, "rtn2")))
            c.append(("w", f"{name} v[4:5], {v(8, 2 * d)}", (d, "cmp")))
    elif fmt == "EXP":
        for t in ["mrt0", "mrt7", "mrtz", "null", "pos0", "pos3", "param0", "param31"]:
            for srcs in ["v0, v1, v2, v3", "v0, off, v2, off", "off, off, off, v3"]:
                for fl in ["", " done", " vm", " done vm"]:
                    c.append(("f", f"exp {t} {srcs}{fl}", None))
            c.append(("f", f"exp {t} v0, v0, v1, v1 compr", None))
    return c


def vop_candidates(fmt, op, name):
    c = []
    if fmt == "VOP2":
        for d, a, b in itertools.product(W12, W12, W12):
            c.append(("w", f"{name} {v(0, d)}, {v(2, a)}, {v(4, b)}", ("plain", d, a, b)))
            c.append(("w", f"{name} {v(0, d)}, vcc, {v(2, a)}, {v(4, b)}", ("carry", d, a, b)))
            c.append(("w", f"{name} {v(0, d)}, vcc, {v(2, a)}, {v(4, b)}, vcc", ("carryin", d, a, b)))
            c.append(("w", f"{name} {v(0, d)}, {v(2, a)}, {v(4, b)}, vcc", ("cnd", d, a, b)))
        c.append(("w", f"{name} s1, v2, s3", ("readlane",)))
        c.append(("w", f"{name} v1, s2, m0", ("writelane",)))
        c.append(("w", f"{name} v0, v1, 0x41200000, v2", ("madmk",)))
        c.append(("w", f"{name} v0, v1, v2, 0x41200000", ("madak",)))
    elif fmt == "VOP1":
        for d, a in itertools.product(W12, W12):
            c.append(("w", f"{name} {v(0, d)}, {v(2, a)}", ("plain", d, a)))
        c.append(("w", f"{name} s5, v2", ("readfirst",)))
        c.append(("w", f"{name}", ("none",)))
    else:
        for a, b in itertools.product(W12, W12):
            c.append(("w", f"{name} vcc, {v(2, a)}, {v(4, b)}", ("cmp", a, b)))
    return c


def vop3_candidates(op, name, vop3b):
    c = []
    suffix = "_e64" if op < 320 or op >= 384 else ""
    n = name + suffix
    for d, a, b, e in itertools.product((1, 2, 4), (1, 2, 4), W12, (None, 1, 2, 4)):
        srcs = [v(10, a), v(14, b)] + ([v(20, e)] if e else [])
        if op < 256:
            c.append(("w", f"{n} {s(4, d)}, " + ", ".join(srcs), ("cmp", d, a, b, e)))
        elif op in vop3b:
            c.append(("w", f"{n} {v(0, d)}, s[6:7], " + ", ".join(srcs), ("b", d, a, b, e)))
        else:
            c.append(("w", f"{n} {v(0, d)}, " + ", ".join(srcs), ("plain", d, a, b, e)))
    for d, a in itertools.product((1, 2), (1, 2)):
        c.append(("w", f"{n} {v(0, d)}, {v(10, a)}", ("one", d, a, None, None)))
    c.append(("w", f"{n} s1, v2, s3", ("readlane", 1, 1, 1, None)))
    c.append(("w", f"{n} v1, s2, s3", ("writelane", 1, 1, 1, None)))
    c.append(("w", f"{n} v0, v1, v2, s[4:5]", ("cnd", 1, 1, 1, 2)))
    c.append(("w", f"{n} v0, s[4:5], v1, v2, s[6:7]", ("carryin", 1, 1, 1, 2)))
    c.append(("w", f"{n}", ("none", None, None, None, None)))
    return c


def variants(fmt, op, name, line, key, vop3b):
    """Operand-kind variants of an accepted line."""
    out = []
    if fmt in ("SOP2", "SOP1", "SOPC") and key is not None:
        parts = line.split(" ", 1)
        if len(parts) < 2:
            return out
        ops = [o.strip() for o in parts[1].split(",")]
        first_src = 1 if fmt in ("SOP2", "SOP1") and key[0] is not None else 0
        widths = [k for k in key if k is not None][first_src:] if fmt != "SOPC" else list(key)
        for i in range(first_src, len(ops)):
            w = widths[i - first_src] if i - first_src < len(widths) else 1
            for k in scalar_srcs(w):
                o = list(ops)
                o[i] = k
                out.append(f"{parts[0]} " + ", ".join(o))
        if first_src == 1:
            w = key[0]
            for k in (["vcc", "exec", "s[100:101]", "ttmp[10:11]", "tba", "flat_scratch"] if w == 2 else
                      ["vcc_hi", "m0", "exec_lo", "s103", "ttmp11", "tma_lo", "flat_scratch_hi"]):
                o = list(ops)
                o[0] = k
                out.append(f"{parts[0]} " + ", ".join(o))
    elif fmt == "SMRD" and key and key[1]:
        d, b = key
        for off in ["0", "0xff", "s9", "m0", "0x100", "0xfffff"]:
            out.append(f"{name} {s(12, d)}, {s(4, b)}, {off}")
        out.append(f"{name} {s(96, d)}, {s(98, b) if b == 2 else s(96, b)}, 4")
        out.append(f"{name} {s(12, d)}, {s(4, b)}, 0x10")
        out.append(f"{name} {'vcc' if d == 2 else 'vcc_lo'}, {s(4, b)}, 4")
    elif fmt in ("VOP2", "VOP1", "VOPC") and key and key[0] in ("plain", "carry", "carryin", "cnd", "cmp"):
        parts = line.split(" ", 1)
        ops = [o.strip() for o in parts[1].split(",")]
        src0 = {"plain": 1, "carry": 2, "carryin": 2, "cnd": 1, "cmp": 1}[key[0]]
        w = key[2] if key[0] != "cmp" else key[1]
        for k in vector_srcs(w):
            o = list(ops)
            o[src0] = k
            out.append(f"{parts[0]} " + ", ".join(o))
        o = list(ops)
        o[0] = v(255 - (key[1] if key[0] != "cmp" else 1) + 1, key[1]) if key[0] != "cmp" else "vcc"
        out.append(f"{parts[0]} " + ", ".join(o))
        if key[0] != "cmp" and len(ops) > src0 + 1:
            o = list(ops)
            o[src0 + 1] = v(200, key[3] if len(key) > 3 else 1)
            out.append(f"{parts[0]} " + ", ".join(o))
    elif fmt == "VOP3" and key and key[0] in ("plain", "cmp", "b", "one"):
        parts = line.split(" ", 1)
        ops = [o.strip() for o in parts[1].split(",")]
        first = 2 if key[0] == "b" else 1
        widths = [key[2], key[3], key[4]]
        for i in range(first, len(ops)):
            w = widths[i - first] or 1
            for k in vector_srcs(w, literal=False):
                o = list(ops)
                o[i] = k
                out.append(f"{parts[0]} " + ", ".join(o))
            for m in (["-", "|", "-|"] if "f" in name.split("_")[-1] or "mad" in name else []):
                o = list(ops)
                o[i] = (f"{m}{o[i]}|" if "|" in m else f"{m}{o[i]}")
                out.append(f"{parts[0]} " + ", ".join(o))
        for tail in [" clamp", " mul:2", " mul:4", " div:2", " clamp mul:2"]:
            out.append(line + tail)
        if key[0] == "cmp":
            for d in ["vcc", "exec", "s[100:101]", "ttmp[0:1]"]:
                o = list(ops)
                o[0] = d
                out.append(f"{parts[0]} " + ", ".join(o))
    elif fmt in ("MUBUF", "MTBUF") and key and key[0]:
        d = key[0]
        base = line.split(" off, ")
        head, tail = base[0], base[1]
        rsrc, rest = tail.split(", ", 1)
        soff, *fmtpart = rest.split(" ", 1)
        fm = (" " + fmtpart[0]) if fmtpart else ""
        for va, mode in [("v2", " offen"), ("v2", " idxen"), ("v[2:3]", " idxen offen"), ("v[2:3]", " addr64")]:
            out.append(f"{head} {va}, s[8:11], s6{mode}{fm}")
        for soff2 in ["0", "64", "-1", "m0", "vcc_lo", "s101", "ttmp3", "0.5"]:
            out.append(f"{head} off, s[4:7], {soff2}{fm}")
        for fl in [" offset:4095", " offset:1", " glc", " slc", " glc slc", " lds", " tfe", " offset:12 glc slc tfe"]:
            out.append(f"{head} off, s[4:7], s5{fm}{fl}")
        if fmt == "MTBUF":
            for df, nf in [("BUF_DATA_FORMAT_8", "BUF_NUM_FORMAT_UNORM"), ("BUF_DATA_FORMAT_32_32_32_32", "BUF_NUM_FORMAT_UINT"),
                           ("BUF_DATA_FORMAT_10_11_11", "BUF_NUM_FORMAT_SNORM"), ("BUF_DATA_FORMAT_INVALID", "BUF_NUM_FORMAT_UNORM")]:
                out.append(f"{head} off, s[4:7], s5 format:[{df},{nf}]")
    elif fmt == "MIMG" and key:
        d, a, samp = key
        dm = f"dmask:{(1 << d) - 1 if d < 5 else 15:#x}"
        head = f"{name} {v(0, d)}, {v(8, a)}, s[20:27]{samp}"
        ada = mimg_addr_dwords(name, True)
        for fl in [" unorm", " glc", " slc", " da", " r128", " lwe", " tfe", " unorm glc slc da"]:
            aa = ada if "da" in fl else a
            rs = "s[20:23]" if "r128" in fl else "s[20:27]"
            out.append(f"{name} {v(0, d + (1 if 'tfe' in fl else 0))}, {v(8, aa)}, {rs}{samp} {dm}{fl}")
        for dmk in ["0x1", "0x2", "0x5", "0x8", "0xf"]:
            n = bin(int(dmk, 16)).count("1")
            out.append(f"{name} {v(0, n)}, {v(8, a)}, s[96:103]{', s[100:103]' if samp else ''} dmask:{dmk}")
    elif fmt == "DS" and key:
        for fl in [" offset:65535", " offset:4", " gds", " offset:8 gds", " offset:0x8055", " offset:0x041f", " offset:0x001f",
                   " offset:0x00e0", " offset:0x7fff"]:
            out.append(line + fl)
        for fl in [" offset0:1 offset1:255", " offset0:255", " offset1:7 gds"]:
            out.append(line + fl)
    elif fmt == "FLAT" and key:
        for fl in [" glc", " slc", " tfe", " glc slc tfe"]:
            out.append(line + fl)
    return out


def assemble(lines):
    """Run llvm-mc over lines; return {index: (text, bytes)} for accepted lines."""
    src = "\n".join(lines) + "\n"
    p = subprocess.run([LLVM_MC, f"-triple=amdgcn", f"-mcpu={CPU}", "-show-encoding"], input=src,
                       capture_output=True, text=True)
    bad = set()
    for m in re.finditer(r"<stdin>:(\d+):\d+: error", p.stderr):
        bad.add(int(m.group(1)) - 1)
    good = [i for i in range(len(lines)) if i not in bad]
    outs = [l for l in p.stdout.split("\n") if "; encoding:" in l]
    if len(outs) != len(good):
        sys.exit(f"llvm-mc printed {len(outs)} instructions for {len(good)} accepted lines")
    res = {}
    for i, l in zip(good, outs):
        text, enc = l.split("; encoding:")
        bs = [int(x, 16) for x in re.findall(r"0x([0-9a-f]{2})", enc)]
        res[i] = (" ".join(text.split()), bs)
    return res


def main():
    tabs, vop3b = tables()
    ver = subprocess.run([LLVM_MC, "--version"], capture_output=True, text=True).stdout
    ver = re.search(r"LLVM version ([0-9.]+\S*)", ver).group(1)
    # Pass 1: shapes and widths.
    entries = []
    for fmt, ops in tabs.items():
        for op, name in ops:
            for group, line, key in candidates(fmt, op, llvm_name(name), vop3b):
                entries.append((fmt, op, name, group, line, key))
    res = assemble([e[4] for e in entries])
    accepted = OrderedDict()
    chosen = {}
    for i, (fmt, op, name, group, line, key) in enumerate(entries):
        if i not in res:
            continue
        accepted.setdefault((fmt, op, name), []).append(res[i])
        if group == "w":
            chosen.setdefault((fmt, op, name), []).append((line, key))
    # Pass 2: operand-kind variants of every accepted width shape.
    extra = []
    for (fmt, op, name), shapes in chosen.items():
        for line, key in shapes:
            for vline in variants(fmt, op, llvm_name(name), line, key, vop3b):
                extra.append(((fmt, op, name), vline))
    res2 = assemble([x[1] for x in extra])
    for i, (k, line) in enumerate(extra):
        if i in res2:
            accepted.setdefault(k, []).append(res2[i])
    corpus = OrderedDict()
    for (fmt, op, name), items in accepted.items():
        for text, bs in items:
            words = [int.from_bytes(bytes(bs[j:j + 4]), "little") for j in range(0, len(bs), 4)]
            key = " ".join(f"{w:08x}" for w in words)
            corpus.setdefault(key, (fmt, text))
    with open(os.path.join(CRATE, "tests/data/llvm_corpus.txt"), "w") as f:
        f.write(f"# Generated by graphics/gcn/oracle/llvm_corpus.py with LLVM {ver} llvm-mc -mcpu={CPU}, do not edit.\n")
        f.write("# <format>\\t<dwords>\\t<LLVM canonical text>\n")
        for key, (fmt, text) in corpus.items():
            f.write(f"{fmt}\t{key}\t{text}\n")
    with open(os.path.join(CRATE, "tests/data/llvm_names.txt"), "w") as f:
        f.write(f"# Generated by graphics/gcn/oracle/llvm_corpus.py with LLVM {ver} llvm-mc -mcpu={CPU}, do not edit.\n")
        f.write("# <format> <opcode> <ISA guide name> <lines LLVM accepted>\n")
        for fmt, ops in tabs.items():
            for op, name in ops:
                f.write(f"{fmt} {op} {name} {len(accepted.get((fmt, op, name), []))}\n")
    print(f"LLVM {ver}: {len(corpus)} distinct encodings, {sum(1 for k in accepted)} opcodes accepted "
          f"of {sum(len(o) for o in tabs.values())}")


if __name__ == "__main__":
    main()
