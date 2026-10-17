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
    with open(os.path.join(DATA, "cfg_corpus.txt"), "w") as fh:
        fh.write(f"# generated by graphics/gcn/oracle/cfg_corpus.py; {version}, -mcpu={CPU}, seed {SEED}\n")
        fh.write("# <name>\\t<loops in the source, or ->\\t<dwords>\n")
        for name, loops, words in out:
            fh.write(f"{name}\t{loops}\t{' '.join(f'{w:08x}' for w in words)}\n")
    print(len(out), "programs")


if __name__ == "__main__":
    main()
