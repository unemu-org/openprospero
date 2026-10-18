#!/usr/bin/env python3
# Copyright (c) 2026 Mikołaj Mikołajczyk
# SPDX-License-Identifier: BSD-2-Clause
"""Build the launch-register corpus for graphics/drawstate (tests/launch.rs) with LLVM.

LLVM's AMDGPU backend for gfx701 decides where each system value lives and writes the
matching PGM_RSRC words, so it is an independent statement of the SPI's register order:

* compute: `amdgpu_kernel`s for `amdgcn-amd-amdhsa`. Each kernel uses a subset of the
  workgroup ids, thread ids y/z and (through a dynamically indexed alloca) scratch, and
  turns HSA user SGPRs on and off with `amdgpu-no-*` attributes; a `reqd_work_group_size`
  of 8x8x1 or 64x1x1 lets LLVM drop thread-id components. COMPUTE_PGM_RSRC1/2 are
  read from the kernel descriptor (bytes 48 and 52); the register each value is read from
  is found through a tag: the value is multiplied by a distinct constant, so the
  `s_mul_i32`/`s_mulk_i32`/`v_mul_u32_u24` with that constant names the source register,
  and the scratch wave offset is the SOFFSET of the private buffer accesses.
* pixel: `amdgpu_ps` functions for `amdgcn--amdpal` that declare all 16 SPI_PS_INPUT
  groups as arguments and use a subset. SPI_PS_INPUT_ENA/ADDR and PGM_RSRC1 come from the
  PAL metadata; each used component is multiplied by a distinct float constant.

Output: tests/data/launch_llvm.txt, one program per line (all numbers hex):

    CS <name> rsrc1=<x> rsrc2=<x> threads=<x,y,z> <abi> <value>=<reg> ...
    PS <name> rsrc1=<x> ena=<x> addr=<x> <abi> <group>.<component>=<reg> ...
    PSS <name> rsrc1=<x> rsrc2=<x> ena=<x> addr=<x> args=<n> scratch=<reg> <abi>

Values: wg_x wg_y wg_z tid_x tid_y tid_z scratch. <abi> is what LLVM states it enabled
and allocated: `user`, `en_wg`, `en_info`, `en_offset`, `en_tid` (the `.amdhsa_*`
directives, kernels only) and `sgpr_blocks`, `vgpr_blocks`, `num_sgprs`, `num_vgprs` (its
register-count comments). A tag must be found exactly once. PSS: pixel shaders with `args`
SGPR arguments and scratch; the scratch wave offset's SGPR. Regeneration is deterministic.

    LLVM=/opt/homebrew/opt/llvm@21/bin python3 -I oracle/launch_corpus.py
"""
import itertools
import os
import random
import re
import subprocess
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.dirname(HERE)
OUT = os.path.join(CRATE, "tests/data/launch_llvm.txt")
LLVM = os.environ.get("LLVM", "/opt/homebrew/opt/llvm@21/bin")
CPU = "gfx701"
SEED = 20261018
PS_RANDOM = 48

# Tag constants: non-inline so they stay literals in the instruction that reads the value.
CS_TAGS = {"wg_x": 1001, "wg_y": 1003, "wg_z": 1005, "tid_x": 1009, "tid_y": 1011, "tid_z": 1013}
CS_INTRINSIC = {
    "wg_x": "workgroup.id.x", "wg_y": "workgroup.id.y", "wg_z": "workgroup.id.z",
    "tid_x": "workitem.id.x", "tid_y": "workitem.id.y", "tid_z": "workitem.id.z",
}
# HSA user-SGPR inputs, switched off unless chosen.
HSA_INPUTS = ["dispatch-ptr", "queue-ptr", "dispatch-id"]

PS_GROUPS = [
    ("persp_sample", "<2 x float>", 2), ("persp_center", "<2 x float>", 2),
    ("persp_centroid", "<2 x float>", 2), ("persp_pull_model", "<3 x float>", 3),
    ("linear_sample", "<2 x float>", 2), ("linear_center", "<2 x float>", 2),
    ("linear_centroid", "<2 x float>", 2), ("line_stipple_tex", "float", 1),
    ("pos_x_float", "float", 1), ("pos_y_float", "float", 1), ("pos_z_float", "float", 1),
    ("pos_w_float", "float", 1), ("front_face", "i32", 1), ("ancillary", "i32", 1),
    ("sample_coverage", "i32", 1), ("pos_fixed_pt", "i32", 1),
]


def run(*args, stdin=None):
    return subprocess.run(args, input=stdin, capture_output=True, text=True, check=True).stdout


def llc(ir, triple):
    return run(os.path.join(LLVM, "llc"), "-O2", "-mtriple=" + triple, "-mcpu=" + CPU, stdin=ir)


def cs_kernel(values, scratch, hsa, reqd=None):
    decls = "".join("declare i32 @llvm.amdgcn.%s()\n" % CS_INTRINSIC[v] for v in values)
    body, terms = [], []
    for v in values:
        body.append("  %%%s = call i32 @llvm.amdgcn.%s()" % (v, CS_INTRINSIC[v]))
        body.append("  %%t_%s = mul i32 %%%s, %d" % (v, v, CS_TAGS[v]))
        terms.append("%t_" + v)
    acc = "0"
    for i, t in enumerate(terms):
        body.append("  %%acc%d = xor i32 %s, %s" % (i, acc, t))
        acc = "%%acc%d" % i
    if scratch:
        body += [
            "  %buf = alloca [16 x i32], align 4, addrspace(5)",
            "  %slot = and i32 %idx, 15",
            "  %p = getelementptr [16 x i32], ptr addrspace(5) %buf, i32 0, i32 %slot",
            "  store volatile i32 %s, ptr addrspace(5) %%p" % acc,
            "  %q = getelementptr [16 x i32], ptr addrspace(5) %buf, i32 0, i32 %idx",
            "  %r = load volatile i32, ptr addrspace(5) %q",
        ]
        acc = "%r"
    body.append("  store i32 %s, ptr addrspace(1) %%out" % acc)
    no = ["amdgpu-no-%s" % i for i in HSA_INPUTS if i not in hsa]
    no += ["amdgpu-no-implicitarg-ptr", "amdgpu-no-hostcall-ptr", "amdgpu-no-heap-ptr",
           "amdgpu-no-multigrid-sync-arg", "amdgpu-no-default-queue",
           "amdgpu-no-completion-action", "amdgpu-no-lds-kernel-id"]
    for v in CS_TAGS:
        if v not in values and v.startswith("wg_"):
            no.append("amdgpu-no-workgroup-id-" + v[-1])
    if not scratch:
        no.append("amdgpu-no-flat-scratch-init")
    attrs = " ".join('"%s"' % a for a in no) + ' "uniform-work-group-size"="true"'
    md, meta = "", ""
    if reqd:
        md = " !reqd_work_group_size !0"
        meta = "!0 = !{i32 %d, i32 %d, i32 %d}\n" % reqd
    return "%sdefine amdgpu_kernel void @k(ptr addrspace(1) %%out, i32 %%idx) #0%s {\n%s\n  ret void\n}\nattributes #0 = { %s }\n%s" % (
        decls, md, "\n".join(body), attrs, meta)


def one(pattern, asm, what):
    """The single register `pattern` (one or more alternatives) finds; anything else fails."""
    found = [m for p in pattern for m in re.findall(p, asm)]
    assert len(found) == 1, (what, found)
    return found[0]


def cs_parse(asm, values, scratch):
    regs = {}
    for v in values:
        tag = "0x%x" % CS_TAGS[v]
        if v.startswith("wg_"):
            n = one([r"s_mul_i32 s\d+, s(\d+), %s\b" % tag,
                     r"s_mul_i32 s\d+, %s, s(\d+)\b" % tag,
                     r"s_mulk_i32 s(\d+), %s\b" % tag], asm, v)
            regs[v] = "s%s" % n
        else:
            n = one([r"v_mul_u32_u24_e32 v\d+, %s, v(\d+)\b" % tag], asm, v)
            regs[v] = "v%s" % n
    if scratch:
        regs["scratch"] = "s%s" % scratch_offset(asm)
    return regs


def scratch_offset(asm):
    """LLVM folds the wave offset into the private buffer's base address
    (`s_add_u32 sQ, sQ, <offset>` on the first dword of the buffer resource)."""
    quads = set(re.findall(r"buffer_(?:store|load)_dword \S+, \S+, s\[(\d+):\d+\]", asm))
    assert len(quads) == 1, quads
    q = quads.pop()
    k = one([r"s_add_u32 s%s, s%s, s(\d+)" % (q, q)], asm, "scratch")
    # Follow `s_mov_b32` copies back to the register the value arrived in.
    code = [l.strip() for l in asm.splitlines() if re.match(r"\s+[sv]_", l)]
    at = next(i for i, l in enumerate(code) if l.startswith("s_add_u32 s%s, s%s, s%s" % (q, q, k)))
    for l in reversed(code[:at]):
        m = re.match(r"s_mov_b32 s(\d+), s(\d+)$", l)
        if m and m.group(1) == k:
            k = m.group(2)
        elif re.match(r"s_\w+ s(\[%s:|%s\b)" % (k, k), l):
            raise AssertionError("scratch offset s%s written by %r" % (k, l))
    return k


def abi(asm, kernel):
    """What LLVM says it enabled and allocated: the `.amdhsa_*` directives (kernels) and the
    register counts it prints as comments (both)."""
    num = lambda pat: int(re.search(pat, asm).group(1))
    out = {
        "sgpr_blocks": num(r"; SGPRBlocks: (\d+)"),
        "vgpr_blocks": num(r"; VGPRBlocks: (\d+)"),
        "num_sgprs": num(r"; (?:Total)?NumSgprs: (\d+)"),
        "num_vgprs": num(r"; NumVgprs: (\d+)"),
    }
    if kernel:
        d = lambda name: num(r"\.amdhsa_%s (\d+)" % name)
        out["user"] = d("user_sgpr_count")
        out["en_wg"] = "".join(a for a in "xyz" if d("system_sgpr_workgroup_id_" + a)) or "-"
        out["en_info"] = d("system_sgpr_workgroup_info")
        out["en_offset"] = d("system_sgpr_private_segment_wavefront_offset")
        out["en_tid"] = d("system_vgpr_workitem_id")
    return out


def kd_words(asm):
    with tempfile.TemporaryDirectory() as d:
        s, o = os.path.join(d, "k.s"), os.path.join(d, "k.o")
        open(s, "w").write(asm)
        run(os.path.join(LLVM, "llvm-mc"), "-triple=amdgcn-amd-amdhsa", "-mcpu=" + CPU,
            "-filetype=obj", s, "-o", o)
        b = os.path.join(d, "kd.bin")
        run(os.path.join(LLVM, "llvm-objcopy"), "-O", "binary", "--only-section=.rodata", o, b)
        kd = open(b, "rb").read()
    word = lambda off: int.from_bytes(kd[off:off + 4], "little")
    return word(48), word(52)


def ps_function(used):
    params, body, terms = [], [], []
    k = 0
    for gi, (name, ty, n) in enumerate(PS_GROUPS):
        params.append("%s %%%s" % (ty, name))
        for c in range(n):
            if (gi, c) not in used:
                continue
            k += 1
            src = "%" + name
            if ty.startswith("<"):
                body.append("  %%%s_%d = extractelement %s %%%s, i32 %d" % (name, c, ty, name, c))
                src = "%%%s_%d" % (name, c)
            elif ty == "i32":
                body.append("  %%%s_f = bitcast i32 %%%s to float" % (name, name))
                src = "%%%s_f" % name
            body.append("  %%m%d = fmul float %s, %s.0" % (k, src, 2 * k + 1))
            terms.append("%%m%d" % k)
    acc = terms[0]
    for i, t in enumerate(terms[1:]):
        body.append("  %%a%d = fadd float %s, %s" % (i, acc, t))
        acc = "%%a%d" % i
    return ("declare void @llvm.amdgcn.exp.f32(i32, i32, float, float, float, float, i1, i1)\n"
            "define amdgpu_ps void @main(i32 inreg %%u0, %s) {\n%s\n"
            "  call void @llvm.amdgcn.exp.f32(i32 0, i32 1, float %s, float %s, float %s, float %s, i1 true, i1 true)\n"
            "  ret void\n}\n") % (", ".join(params), "\n".join(body), acc, acc, acc, acc)


def ps_parse(asm, used):
    regs = {}
    k = 0
    for gi, (name, _, n) in enumerate(PS_GROUPS):
        for c in range(n):
            if (gi, c) not in used:
                continue
            k += 1
            bits = "0x%08x" % int.from_bytes(__import__("struct").pack("<f", float(2 * k + 1)), "little")
            n = one([r"v_mul_f32_e32 v\d+, %s, v(\d+)\b" % bits], asm, name)
            regs["%s.%d" % (name, c)] = "v%s" % n
    return pal(asm, "0x2c0a"), pal(asm, "0xa1b3"), pal(asm, "0xa1b4"), regs


def pal(asm, reg):
    return int(re.search(r"'%s \([A-Z0-9_]+\)': (0x[0-9a-f]+|\d+)" % reg, asm).group(1), 0)


def ps_scratch_function(args):
    """A pixel shader with `args` SGPR arguments and a dynamically indexed alloca."""
    sargs = ", ".join("i32 inreg %%u%d" % i for i in range(args))
    return ("declare void @llvm.amdgcn.exp.f32(i32, i32, float, float, float, float, i1, i1)\n"
            "define amdgpu_ps void @main(%s, <2 x float> %%pc, i32 %%idx) {\n"
            "  %%buf = alloca [16 x float], align 4, addrspace(5)\n"
            "  %%a = extractelement <2 x float> %%pc, i32 0\n"
            "  %%slot = and i32 %%idx, 15\n"
            "  %%p = getelementptr [16 x float], ptr addrspace(5) %%buf, i32 0, i32 %%slot\n"
            "  store volatile float %%a, ptr addrspace(5) %%p\n"
            "  %%q = getelementptr [16 x float], ptr addrspace(5) %%buf, i32 0, i32 %%u0\n"
            "  %%r = load volatile float, ptr addrspace(5) %%q\n"
            "  call void @llvm.amdgcn.exp.f32(i32 0, i32 1, float %%r, float %%r, float %%r, float %%r, i1 true, i1 true)\n"
            "  ret void\n}\n") % sargs


def main():
    rng = random.Random(SEED)
    lines = []
    names = list(CS_TAGS)
    n = 0
    for r in range(0, len(names) + 1):
        for values in itertools.combinations(names, r):
            # A required workgroup size lets LLVM drop the thread-id components that are
            # known to be zero, which is how TIDIG_COMP_CNT 0 and 1 arise.
            sizes = [(4, 4, 4)]
            if "tid_z" not in values:
                sizes.append((8, 8, 1))
            if "tid_y" not in values and "tid_z" not in values:
                sizes.append((64, 1, 1))
            for scratch, reqd in itertools.product((False, True), sizes):
                hsa = [i for i in HSA_INPUTS if rng.random() < 0.5]
                ir = cs_kernel(values, scratch, hsa, reqd)
                asm = llc(ir, "amdgcn-amd-amdhsa")
                rsrc1, rsrc2 = kd_words(asm)
                info = abi(asm, True)
                try:
                    regs = cs_parse(asm, values, scratch)
                except Exception:
                    print(ir)
                    print(asm)
                    raise
                n += 1
                fields = " ".join("%s=%s" % kv for kv in sorted({**info, **regs}.items()))
                lines.append("CS cs%03d rsrc1=%x rsrc2=%x threads=%d,%d,%d %s"
                             % ((n, rsrc1, rsrc2) + reqd + (fields,)))
    comps = [(gi, c) for gi, (_, _, k) in enumerate(PS_GROUPS) for c in range(k)]
    sets = [{x} for x in comps] + [set(rng.sample(comps, rng.randint(2, 10))) for _ in range(PS_RANDOM)]
    for i, used in enumerate(sets):
        asm = llc(ps_function(used), "amdgcn--amdpal")
        rsrc1, ena, addr, regs = ps_parse(asm, used)
        fields = " ".join("%s=%s" % kv for kv in sorted({**abi(asm, False), **regs}.items()))
        lines.append("PS ps%03d rsrc1=%x ena=%x addr=%x %s" % (i + 1, rsrc1, ena, addr, fields))
    # Scratch in a pixel shader: where LLVM puts the wave offset relative to the SGPR
    # arguments.
    for args in range(1, 17):
        asm = llc(ps_scratch_function(args), "amdgcn--amdpal")
        fields = " ".join("%s=%s" % kv for kv in sorted(abi(asm, False).items()))
        lines.append("PSS pss%02d rsrc1=%x rsrc2=%x ena=%x addr=%x args=%d scratch=s%s %s" % (
            args, pal(asm, "0x2c0a"), pal(asm, "0x2c0b"), pal(asm, "0xa1b3"), pal(asm, "0xa1b4"),
            args, scratch_offset(asm), fields))
    ver = [l.strip() for l in run(os.path.join(LLVM, "llc"), "--version").splitlines() if "LLVM version" in l][0]
    with open(OUT, "w") as f:
        f.write("# generated by graphics/drawstate/oracle/launch_corpus.py; %s, -mcpu=%s, seed %d\n"
                % (ver, CPU, SEED))
        f.write("\n".join(lines) + "\n")
    print("%d programs -> %s" % (len(lines), OUT))


if __name__ == "__main__":
    main()
