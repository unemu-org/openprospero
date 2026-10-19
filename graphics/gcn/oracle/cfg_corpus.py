#!/usr/bin/env python3
# Copyright (c) 2026 Mikołaj Mikołajczyk
# SPDX-License-Identifier: BSD-2-Clause
"""Build the control-flow corpus for graphics/gcn (tests/cfg.rs).

Three sources, all assembled for GFX7 by LLVM (`-mcpu=gfx701`):

* tests/data/cfg/*.s: hand-written programs, one per branch form and nesting shape, with the
  expected region tree in `; expect:` lines (read by the Rust test, not here);
* tests/data/cfg/*.ll: hand-written LLVM IR pixel shaders compiled by `llc -O2`, i.e. the
  shapes LLVM's AMDGPU backend (StructurizeCFG, SILowerControlFlow, kill lowering) emits;
* RANDOM programs: random structured pixel shaders (nested if/else, counted loops with
  break and continue, kills; uniform and divergent conditions), written as IR with allocas,
  promoted by `opt -passes=mem2reg` and compiled by `llc -O2`.

Each program is assembled to an object with llvm-mc and its .text extracted with
llvm-objcopy. Output: tests/data/cfg_corpus.txt, one program per line,
`<name>\\t<loops in the source, or ->\\t<hex dwords>`. Regeneration is deterministic.

A second set (port 8d of graphics/gcn-spirv) goes to tests/data/buffer_corpus.txt in the
same format: BUFFERS random compute shaders with LLVM's buffer intrinsics (raw and struct
buffer loads of dwords, bytes, shorts and formats, typed buffer loads, scalar buffer loads,
some under a divergent condition), then stores of a result to per-lane slots of an output
buffer (no load after a store: rule R-M1 of port 8d). The arguments fix the registers:
s[0:3] the input V#, s[4:7] the output V#, s8 SOFFSET, v0 an index, v1 an offset, v2 a
float.

    LLVM=/opt/homebrew/opt/llvm@21/bin python3 -I oracle/cfg_corpus.py
"""
import os
import random
import re
import subprocess
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.dirname(HERE)
DATA = os.path.join(CRATE, "tests/data")
LLVM = os.environ.get("LLVM", "/opt/homebrew/opt/llvm@21/bin")
CPU = "gfx701"
RANDOM = 150
SEED = 20261017
BUFFERS = 60
BUFFER_SEED = 20261019


def run(*args, stdin=None):
    return subprocess.run(args, input=stdin, capture_output=True, text=True, check=True).stdout


def assemble(asm, tmp):
    src = os.path.join(tmp, "x.s")
    obj = os.path.join(tmp, "x.o")
    binf = os.path.join(tmp, "x.bin")
    open(src, "w").write(asm)
    run(f"{LLVM}/llvm-mc", "-triple=amdgcn", f"-mcpu={CPU}", "-filetype=obj", src, "-o", obj)
    run(f"{LLVM}/llvm-objcopy", "-O", "binary", "--only-section=.text", obj, binf)
    b = open(binf, "rb").read()
    assert len(b) % 4 == 0
    return [int.from_bytes(b[i:i + 4], "little") for i in range(0, len(b), 4)]


def compile_ll(ir, tmp, mem2reg=False):
    if mem2reg:
        ir = run(f"{LLVM}/opt", "-S", "-passes=mem2reg", stdin=ir)
    return run(f"{LLVM}/llc", "-mtriple=amdgcn", f"-mcpu={CPU}", "-O2", "-o", "-", stdin=ir)


class Gen:
    """Random structured IR. Locals live in allocas; conditions are uniform (SGPR argument)
    or divergent (VGPR values)."""

    def __init__(self, rng):
        self.rng = rng
        self.lines = []
        self.n = 0
        self.loops = 0
        self.counters = 0

    def tmp(self):
        self.n += 1
        return f"%t{self.n}"

    def label(self, what):
        self.n += 1
        return f"{what}{self.n}"

    def emit(self, s):
        self.lines.append("  " + s if not s.endswith(":") else s)

    def cond(self):
        r = self.rng.random()
        if r < 0.35:
            t = self.tmp()
            self.emit(f"{t} = icmp {self.rng.choice(['eq', 'slt', 'ugt'])} i32 %u, {self.rng.randint(0, 9)}")
            return t
        v = self.tmp()
        self.emit(f"{v} = load float, ptr %acc")
        t = self.tmp()
        rhs = self.rng.choice(["%a", "%b", "0.5", "2.0"])
        self.emit(f"{t} = fcmp {self.rng.choice(['olt', 'ogt'])} float {v}, {rhs}")
        return t

    def assign(self):
        v = self.tmp()
        w = self.tmp()
        self.emit(f"{v} = load float, ptr %acc")
        self.emit(f"{w} = {self.rng.choice(['fadd', 'fmul', 'fsub'])} float {v}, {self.rng.choice(['%a', '%b', '1.5'])}")
        self.emit(f"store float {w}, ptr %acc")

    def block(self, depth, loop):
        """Emit statements; returns False if control left (break/continue) and the
        current block is closed."""
        for _ in range(self.rng.randint(1, 3)):
            r = self.rng.random()
            if depth >= 3 or r < 0.3:
                self.assign()
            elif r < 0.55:
                self.if_(depth, loop)
            elif r < 0.75:
                self.loop(depth)
            elif r < 0.85:
                self.emit(f"call void @llvm.amdgcn.kill(i1 {self.cond()})")
            elif loop is not None and r < 0.95:
                # break or continue under a condition
                c = self.cond()
                go = loop[0] if self.rng.random() < 0.5 else loop[1]
                rest = self.label("rest")
                self.emit(f"br i1 {c}, label %{go}, label %{rest}")
                self.emit(f"{rest}:")
            else:
                self.assign()
        return True

    def if_(self, depth, loop):
        c = self.cond()
        then, els, end = self.label("then"), self.label("else"), self.label("endif")
        has_else = self.rng.random() < 0.5
        self.emit(f"br i1 {c}, label %{then}, label %{els if has_else else end}")
        self.emit(f"{then}:")
        self.block(depth + 1, loop)
        self.emit(f"br label %{end}")
        if has_else:
            self.emit(f"{els}:")
            self.block(depth + 1, loop)
            self.emit(f"br label %{end}")
        self.emit(f"{end}:")

    def loop(self, depth):
        self.loops += 1
        self.counters += 1
        i = f"%i{self.counters}"
        self.counters_decl.append(i)
        head, body, latch, exit_ = (self.label(x) for x in ("head", "body", "latch", "exit"))
        bound = "%u" if self.rng.random() < 0.5 else "%v"
        self.emit(f"store i32 0, ptr {i}")
        self.emit(f"br label %{head}")
        self.emit(f"{head}:")
        x = self.tmp()
        c = self.tmp()
        self.emit(f"{x} = load i32, ptr {i}")
        self.emit(f"{c} = icmp slt i32 {x}, {bound}")
        self.emit(f"br i1 {c}, label %{body}, label %{exit_}")
        self.emit(f"{body}:")
        self.block(depth + 1, (exit_, latch))
        self.emit(f"br label %{latch}")
        self.emit(f"{latch}:")
        y = self.tmp()
        z = self.tmp()
        self.emit(f"{y} = load i32, ptr {i}")
        self.emit(f"{z} = add i32 {y}, 1")
        self.emit(f"store i32 {z}, ptr {i}")
        self.emit(f"br label %{head}")
        self.emit(f"{exit_}:")

    def program(self):
        self.counters_decl = []
        body_start = len(self.lines)
        self.block(0, None)
        r = self.tmp()
        self.emit(f"{r} = load float, ptr %acc")
        self.emit(f"call void @llvm.amdgcn.exp.f32(i32 0, i32 15, float {r}, float {r}, float {r}, float {r}, i1 true, i1 true)")
        self.emit("ret void")
        body = self.lines[body_start:]
        head = ["define amdgpu_ps void @main(float %a, float %b, i32 inreg %u, i32 %v) {", "entry:",
                "  %acc = alloca float, addrspace(5)"]
        head += [f"  {i} = alloca i32, addrspace(5)" for i in self.counters_decl]
        head += ["  store float %a, ptr addrspace(5) %acc"]
        text = "\n".join(head + body) + "\n}\n"
        # allocas live in the private address space
        text = text.replace("ptr %", "ptr addrspace(5) %")
        decl = ("declare void @llvm.amdgcn.kill(i1)\n"
                "declare void @llvm.amdgcn.exp.f32(i32, i32, float, float, float, float, i1, i1)\n")
        return text + decl


# Typed (MTBUF) formats LLVM's GFX7 encoding takes as dfmt | nfmt << 4: (dfmt, components)
# with every readable number format; and the writable ones of 4 bytes for the store slot.
TBUF_READ = [(1, 1), (2, 1), (3, 2), (4, 1), (5, 2), (10, 4), (11, 2), (12, 4), (13, 3), (14, 4)]
TBUF_WRITE = [(5, 2, [0, 1, 4, 5, 7]), (10, 4, [0, 1, 4, 5])]


def vec(n):
    return "float" if n == 1 else f"<{n} x float>"


def suffix(n):
    return "f32" if n == 1 else f"v{n}f32"


def buffer_program(rng):
    """A random buffer compute shader (see the module docs)."""
    lines, decls, vals = [], set(), []
    n = [0]

    def t():
        n[0] += 1
        return f"%t{n[0]}"

    def scalar_of(v, k):
        if k == 1:
            return v
        e = t()
        lines.append(f"  {e} = extractelement <{k} x float> {v}, i32 {rng.randrange(k)}")
        return e

    def load():
        kind = rng.choice(["raw", "rawv", "byte", "short", "fmt", "tbuf", "sbuf", "sbufs", "struct"])
        v = t()
        if kind == "raw":
            lines.append(f"  {v} = call float @llvm.amdgcn.raw.buffer.load.f32(<4 x i32> %in, i32 %voff, i32 %soff, i32 0)")
            decls.add("declare float @llvm.amdgcn.raw.buffer.load.f32(<4 x i32>, i32, i32, i32)")
            return v
        if kind == "rawv":
            k = rng.choice([2, 3, 4])
            lines.append(f"  {v} = call {vec(k)} @llvm.amdgcn.raw.buffer.load.{suffix(k)}(<4 x i32> %in, i32 %voff, i32 %soff, i32 0)")
            decls.add(f"declare {vec(k)} @llvm.amdgcn.raw.buffer.load.{suffix(k)}(<4 x i32>, i32, i32, i32)")
            return scalar_of(v, k)
        if kind in ("byte", "short"):
            ty = "i8" if kind == "byte" else "i16"
            lines.append(f"  {v} = call {ty} @llvm.amdgcn.raw.buffer.load.{ty}(<4 x i32> %in, i32 %voff, i32 %soff, i32 0)")
            decls.add(f"declare {ty} @llvm.amdgcn.raw.buffer.load.{ty}(<4 x i32>, i32, i32, i32)")
            f = t()
            lines.append(f"  {f} = {rng.choice(['uitofp', 'sitofp'])} {ty} {v} to float")
            return f
        if kind == "fmt":
            k = rng.choice([1, 2, 3, 4])
            lines.append(f"  {v} = call {vec(k)} @llvm.amdgcn.struct.buffer.load.format.{suffix(k)}(<4 x i32> %in, i32 %vidx, i32 0, i32 %soff, i32 0)")
            decls.add(f"declare {vec(k)} @llvm.amdgcn.struct.buffer.load.format.{suffix(k)}(<4 x i32>, i32, i32, i32, i32)")
            return scalar_of(v, k)
        if kind == "tbuf":
            d, k = rng.choice(TBUF_READ)
            nf = rng.choice([4, 5, 7]) if d in (4, 11, 13, 14) else rng.choice([0, 1, 2, 3, 4, 5, 6] + ([7] if d in (2, 5, 12) else []))
            lines.append(f"  {v} = call {vec(k)} @llvm.amdgcn.raw.tbuffer.load.{suffix(k)}(<4 x i32> %in, i32 %voff, i32 %soff, i32 {d | nf << 4}, i32 0)")
            decls.add(f"declare {vec(k)} @llvm.amdgcn.raw.tbuffer.load.{suffix(k)}(<4 x i32>, i32, i32, i32, i32)")
            return scalar_of(v, k)
        if kind in ("sbuf", "sbufs"):
            off = f"i32 {4 * rng.randrange(16)}" if kind == "sbuf" else "i32 %soff"
            lines.append(f"  {v} = call float @llvm.amdgcn.s.buffer.load.f32(<4 x i32> %in, {off}, i32 0)")
            decls.add("declare float @llvm.amdgcn.s.buffer.load.f32(<4 x i32>, i32, i32)")
            return v
        lines.append(f"  {v} = call float @llvm.amdgcn.struct.buffer.load.f32(<4 x i32> %in, i32 %vidx, i32 %voff, i32 %soff, i32 0)")
        decls.add("declare float @llvm.amdgcn.struct.buffer.load.f32(<4 x i32>, i32, i32, i32, i32)")
        return v

    for _ in range(rng.randint(1, 5)):
        if rng.random() < 0.3:
            # under a divergent condition
            c, then, end = t(), f"then{n[0]}", f"end{n[0]}"
            lines.append(f"  {c} = fcmp olt float %f, 0.5")
            pre = lines[-1]
            here = f"pre{n[0]}"
            lines.append(f"  br label %{here}")
            lines.append(f"{here}:")
            lines.append(f"  br i1 {c}, label %{then}, label %{end}")
            lines.append(f"{then}:")
            x = load()
            lines.append(f"  br label %{end}")
            lines.append(f"{end}:")
            ph = t()
            lines.append(f"  {ph} = phi float [ {x}, %{then} ], [ 0.0, %{here} ]")
            vals.append(ph)
            del pre
        else:
            vals.append(load())
    acc = vals[0]
    for x in vals[1:]:
        a = t()
        lines.append(f"  {a} = fadd float {acc}, {x}")
        acc = a
    o = t()
    lines.append(f"  {o} = mul i32 %vidx, 16")
    if rng.random() < 0.25:
        q = t()
        lines.append(f"  {q} = insertelement <4 x float> <float 1.0, float 2.0, float 3.0, float 4.0>, float {acc}, i32 {rng.randrange(4)}")
        lines.append(f"  call void @llvm.amdgcn.struct.buffer.store.format.v4f32(<4 x float> {q}, <4 x i32> %out, i32 %vidx, i32 0, i32 0, i32 0)")
        decls.add("declare void @llvm.amdgcn.struct.buffer.store.format.v4f32(<4 x float>, <4 x i32>, i32, i32, i32, i32)")
    else:
        slots = rng.sample(["f32", "tbuf", "i8", "i16", "f32b"], rng.randint(1, 4))
        for sl in slots:
            if sl in ("f32", "f32b"):
                k = 0 if sl == "f32" else 12
                lines.append(f"  call void @llvm.amdgcn.raw.buffer.store.f32(float {acc}, <4 x i32> %out, i32 {o}, i32 {k}, i32 0)")
                decls.add("declare void @llvm.amdgcn.raw.buffer.store.f32(float, <4 x i32>, i32, i32, i32)")
            elif sl == "tbuf":
                d, k, nfs = rng.choice(TBUF_WRITE)
                nf = rng.choice(nfs)
                q = t()
                lines.append(f"  {q} = insertelement {vec(k)} zeroinitializer, float {acc}, i32 0")
                lines.append(f"  call void @llvm.amdgcn.raw.tbuffer.store.{suffix(k)}({vec(k)} {q}, <4 x i32> %out, i32 {o}, i32 4, i32 {d | nf << 4}, i32 0)")
                decls.add(f"declare void @llvm.amdgcn.raw.tbuffer.store.{suffix(k)}({vec(k)}, <4 x i32>, i32, i32, i32, i32)")
            else:
                ty, k = ("i8", 8) if sl == "i8" else ("i16", 10)
                b = t()
                c = t()
                lines.append(f"  {b} = bitcast float {acc} to i32")
                lines.append(f"  {c} = trunc i32 {b} to {ty}")
                lines.append(f"  call void @llvm.amdgcn.raw.buffer.store.{ty}({ty} {c}, <4 x i32> %out, i32 {o}, i32 {k}, i32 0)")
                decls.add(f"declare void @llvm.amdgcn.raw.buffer.store.{ty}({ty}, <4 x i32>, i32, i32, i32)")
    head = ("define amdgpu_cs void @main(<4 x i32> inreg %in, <4 x i32> inreg %out, i32 inreg %soff, "
            "i32 %vidx, i32 %voff, float %f) {\nentry:\n")
    return head + "\n".join(lines) + "\n  ret void\n}\n" + "\n".join(sorted(decls)) + "\n"


def buffers(tmp, version):
    rng = random.Random(BUFFER_SEED)
    out = []
    for k in range(BUFFERS):
        ir = buffer_program(rng)
        words = assemble(compile_ll(ir, tmp), tmp)
        out.append((f"buffer_{k:03}", "-", words))
    with open(os.path.join(DATA, "buffer_corpus.txt"), "w") as fh:
        fh.write(f"# generated by graphics/gcn/oracle/cfg_corpus.py; {version}, -mcpu={CPU}, seed {BUFFER_SEED}\n")
        fh.write("# compute shaders: s[0:3] input V#, s[4:7] output V#, s8 SOFFSET, v0 index, v1 offset, v2 float\n")
        fh.write("# <name>\\t-\\t<dwords>\n")
        for name, loops, words in out:
            fh.write(f"{name}\t{loops}\t{' '.join(f'{w:08x}' for w in words)}\n")
    print(len(out), "buffer programs")


def main():
    out = []
    cfg = os.path.join(DATA, "cfg")
    with tempfile.TemporaryDirectory() as tmp:
        for f in sorted(os.listdir(cfg)):
            path = os.path.join(cfg, f)
            name, ext = os.path.splitext(f)
            if ext == ".s":
                words = assemble(open(path).read(), tmp)
                out.append((name, "-", words))
            elif ext == ".ll":
                src = open(path).read()
                loops = re.search(r"^; expect-loops: (\d+)$", src, re.M).group(1)
                words = assemble(compile_ll(src, tmp), tmp)
                out.append((name, loops, words))
        rng = random.Random(SEED)
        for k in range(RANDOM):
            g = Gen(rng)
            ir = g.program()
            words = assemble(compile_ll(ir, tmp, mem2reg=True), tmp)
            out.append((f"random_{k:03}", str(g.loops), words))
    version = "LLVM " + re.search(r"LLVM version (\S+)", run(f"{LLVM}/llc", "--version")).group(1)
    # The corpora are LLVM 21.1.8's output; another llc would silently change them.
    assert version == "LLVM 21.1.8", f"{version}: set LLVM to an llvm@21 (21.1.8) bin directory"
    with tempfile.TemporaryDirectory() as tmp:
        buffers(tmp, version)
    with open(os.path.join(DATA, "cfg_corpus.txt"), "w") as fh:
        fh.write(f"# generated by graphics/gcn/oracle/cfg_corpus.py; {version}, -mcpu={CPU}, seed {SEED}\n")
        fh.write("# <name>\\t<loops in the source, or ->\\t<dwords>\n")
        for name, loops, words in out:
            fh.write(f"{name}\t{loops}\t{' '.join(f'{w:08x}' for w in words)}\n")
    print(len(out), "programs")


if __name__ == "__main__":
    main()
