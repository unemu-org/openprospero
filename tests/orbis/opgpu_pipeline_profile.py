#!/usr/bin/env python3
# Copyright (c) 2026 Mikołaj Mikołajczyk
# SPDX-License-Identifier: BSD-2-Clause
"""Join opgpu pipeline timings to private MoltenVK SPIR-V/MSL dump sizes.

Reports numeric metadata only. Shader material stays in the supplied private
directory. Wall time covers vkCreateGraphicsPipelines, including conversion and
library/native compilation; it is not an isolated Metal compiler measurement.
"""

import argparse
import json
from pathlib import Path
import re
import subprocess
import struct
import time


PIPELINE = re.compile(
    r"phase=pipeline_compile PipelineCompilation \{ ordinal: (\d+), "
    r"shaders: \[(.*?)\], compile_us: (\d+), success: (true|false) \}"
)
SHADER = re.compile(
    r"PipelineShaderInput \{ module_id: (\d+), stage: (\d+), "
    r"spirv_bytes: (\d+), spirv_fingerprint: (\d+) \}"
)


def fingerprint(data):
    value = 0xCBF29CE484222325
    for byte in data:
        value = ((value ^ byte) * 0x100000001B3) & ((1 << 64) - 1)
    return value


def msl_features(source):
    helpers = {}
    names = {"graphics_mem_read", "graphics_buffer_read", "buffer_to_reg",
                 "graphics_publish_faults", "graphics_record_fault", "graphics_feedback",
                 "buffer_offset", "buffer_in_range", "buffer_in_range_indexed",
             "fp_mul_native", "fp_add_native"}
    names.update(re.findall(r"\b(buffer_load32_\w+)\(", source))
    for name in sorted(names):
        definitions = list(re.finditer(
            r"^[\w :<>,*&]+\b" + name + r"\([^;{}]*\)\s*\{", source, re.M))
        if definitions:
            helpers[name] = {
                "definitions": len(definitions),
                "calls": max(0, source.count(name + "(") - len(definitions)),
                "forced_inline": any("always_inline" in source[:d.start()].rstrip().split("\n")[-1]
                                     for d in definitions),
            }
    return {"helpers": helpers,
            "atomic_or_sites": source.count("atomic_fetch_or_explicit("),
            "forced_inline_functions": source.count("always_inline"),
            "uint_array_lengths": sorted(set(map(int, re.findall(r"spvUnsafeArray<uint, (\d+)>", source)))),
            "ulong_conversions": source.count("ulong(")}


def profile(log, shader_dir):
    dumped = {}
    for path in sorted(shader_dir.glob("*.spv")):
        data = path.read_bytes()
        metal = path.with_suffix(".metal")
        dumped[fingerprint(data)] = {
            "spirv_bytes": len(data),
            "msl_bytes": metal.stat().st_size if metal.is_file() else None,
            "msl_lines": len(metal.read_text().splitlines()) if metal.is_file() else None,
            "dump": path.name,
            "msl_features": msl_features(metal.read_text()) if metal.is_file() else None,
        }
    rows = []
    modules = {}
    device, previous = 0, 0
    for match in PIPELINE.finditer(log):
        ordinal, inputs, micros, success = match.groups()
        ordinal = int(ordinal)
        if ordinal <= previous:
            device += 1
        previous = ordinal
        shaders = []
        for fields in SHADER.findall(inputs):
            module, stage, size, key = map(int, fields)
            item = {
                "module_id": module, "stage": stage, "spirv_bytes": size,
                "fingerprint": f"{key:016x}", "msl_bytes": None, "msl_lines": None,
            }
            if key in dumped:
                assert dumped[key]["spirv_bytes"] == size, "dump size mismatch"
                item.update(dumped[key])
            shaders.append(item)
            if key not in modules:
                modules[key] = {**item, "pipeline_creations": [],
                                "isolated_module_compile_us": None}
            # Vulkan times both stages together. Never attribute the pair's
            # wall time to one module or claim an isolated Metal measurement.
            modules[key]["pipeline_creations"].append({
                "device": device, "pipeline": ordinal, "pair_compile_us": int(micros)})
        if not shaders:
            raise ValueError("pipeline measurement has no recognized shader inputs")
        rows.append({
            "device": device, "pipeline": ordinal, "compile_us": int(micros),
            "success": success == "true", "shaders": shaders,
        })
    if not rows:
        raise ValueError("no phase=pipeline_compile measurements found")
    return {
        "pipelines": rows,
        "modules": list(modules.values()),
        "summary": {
            "creations": len(rows),
            "failures": sum(not r["success"] for r in rows),
            "compile_us": sum(r["compile_us"] for r in rows),
            "max_compile_us": max(r["compile_us"] for r in rows),
            "distinct_modules": len(modules),
            "distinct_spirv_bytes": sum(m["spirv_bytes"] for m in modules.values()),
            "distinct_msl_bytes": sum(m["msl_bytes"] or 0 for m in modules.values()),
            "distinct_msl_lines": sum(m["msl_lines"] or 0 for m in modules.values()),
            "modules_without_msl": sum(m["msl_bytes"] is None for m in modules.values()),
        },
    }


def spirv_features(data):
    words = struct.unpack("<" + "I" * (len(data) // 4), data)
    if len(words) < 5 or words[0] != 0x07230203:
        raise ValueError("invalid SPIR-V module")
    counts = {"loop_merges": 0, "selection_merges": 0}
    at = 5
    while at < len(words):
        size, op = words[at] >> 16, words[at] & 0xFFFF
        if not size or at + size > len(words):
            raise ValueError("invalid SPIR-V instruction length")
        if op == 246:  # OpLoopMerge (SPIR-V core instruction numbers).
            counts["loop_merges"] += 1
        elif op == 247:  # OpSelectionMerge.
            counts["selection_merges"] += 1
        at += size
    return counts


def private_output(path):
    path = path.resolve()
    if any((p / ".git").exists() for p in (path, *path.parents)):
        raise ValueError("shader/compiler output must be outside a git worktree")
    return path


def metal_compile(path, compiler, output, cache):
    report = output / (path.stem + ".report.txt")
    started = time.perf_counter()
    with report.open("x") as log:
        try:
            result = subprocess.run([str(compiler), "-c", str(path), "-o",
                str(output / (path.stem + ".air")), "-ftime-report",
                "-fmodules-cache-path=" + str(cache)],
                stdout=log, stderr=subprocess.STDOUT, timeout=300)
            status = result.returncode
        except subprocess.TimeoutExpired:
            status = "timeout"
    return {"metal_compile_seconds": time.perf_counter() - started,
            "metal_compile_exit_code": status, "metal_time_report": report.name}


def audit(shader_dir, converter=None, compiler=None, output=None, cache=None):
    """Report private audit modules, optionally converting MSL and compiling Metal."""
    shader_dir = shader_dir.resolve()
    if converter:
        private_output(shader_dir)
    if compiler:
        output = private_output(output)
        cache = private_output(cache if cache else output / "modules")
        output.mkdir(parents=True, exist_ok=False)
        cache.mkdir(parents=True, exist_ok=True)
    modules = []
    for path in sorted(shader_dir.glob("*.spv")):
        metal = path.with_suffix(".metal")
        if converter:
            subprocess.run([str(converter), "-si", str(path), "-mo", str(metal),
                            "-mv", "3.0", "-q"], check=True,
                           stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        source = metal.read_text() if metal.is_file() else None
        item = {"module": path.stem, "spirv_bytes": path.stat().st_size,
                        "spirv_features": spirv_features(path.read_bytes()),
                        "msl_bytes": metal.stat().st_size if source is not None else None,
                        "msl_lines": len(source.splitlines()) if source is not None else None,
                        "msl_features": msl_features(source) if source is not None else None}
        if compiler:
            if source is None:
                raise ValueError("missing MSL; provide --converter or existing .metal files")
            item.update(metal_compile(metal, compiler, output, cache))
        modules.append(item)
    if not modules:
        raise ValueError("no audit SPIR-V modules found")
    return {"modules": modules, "summary": {
        "distinct_modules": len(modules),
        "distinct_spirv_bytes": sum(m["spirv_bytes"] for m in modules),
        "distinct_msl_bytes": sum(m["msl_bytes"] or 0 for m in modules),
        "distinct_msl_lines": sum(m["msl_lines"] or 0 for m in modules),
        "modules_without_msl": sum(m["msl_bytes"] is None for m in modules)}}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path, nargs="?")
    parser.add_argument("shader_dir", type=Path, nargs="?")
    parser.add_argument("--audit-dir", type=Path, help="private CPU module audit directory")
    parser.add_argument("--converter", type=Path, help="MoltenVKShaderConverter for --audit-dir")
    parser.add_argument("--metal-compiler", type=Path, help="offline metal executable for --audit-dir")
    parser.add_argument("--metal-output-dir", type=Path, help="fresh private directory for AIR and timing reports")
    parser.add_argument("--metal-module-cache", type=Path, help="private SDK module cache; warm before comparing times")
    parser.add_argument("--max-metal-compile-seconds", type=float, help="fail after reporting if any module exceeds this budget")
    args = parser.parse_args()
    if args.max_metal_compile_seconds is not None and args.max_metal_compile_seconds <= 0:
        parser.error("--max-metal-compile-seconds must be positive")
    if bool(args.metal_compiler) != bool(args.metal_output_dir):
        parser.error("--metal-compiler and --metal-output-dir must be used together")
    if (args.metal_module_cache or args.max_metal_compile_seconds) and not args.metal_compiler:
        parser.error("Metal cache/budget options require --metal-compiler")
    if args.audit_dir:
        if args.log or args.shader_dir:
            parser.error("--audit-dir cannot be combined with log/dump arguments")
        result = audit(args.audit_dir, args.converter, args.metal_compiler,
                       args.metal_output_dir, args.metal_module_cache)
    else:
        if not args.log or not args.shader_dir or args.converter or args.metal_compiler:
            parser.error("provide log and shader_dir, or --audit-dir [--converter]")
        result = profile(args.log.read_text(), args.shader_dir)
    print(json.dumps(result, indent=2))
    if args.metal_compiler:
        if any(m["metal_compile_exit_code"] != 0 for m in result["modules"]):
            raise SystemExit(1)
        if args.max_metal_compile_seconds is not None and any(
                m["metal_compile_seconds"] > args.max_metal_compile_seconds
                for m in result["modules"]):
            raise SystemExit(1)


if __name__ == "__main__":
    main()
