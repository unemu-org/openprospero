#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Check the translator rules of XI v1 section 5.5, without third party packages."""
from pathlib import Path
import struct
import sys

# READ: sce_xi.h:46-47 (amd64); research/s32-arm64-x86jit.md section 3.3 (arm64).
# A1: EM_AARCH64 uses the same bounded host image interval as sce_xi.h.
ARM64_IMAGE_BASE = 1 << 47
ARM64_IMAGE_HI = ARM64_IMAGE_BASE + 0x0e000000


def check(path):
    data = Path(path).read_bytes()
    assert 64 <= len(data) <= 128 * 1024 * 1024, "ELF file size"
    assert data[:7] == b"\x7fELF\x02\x01\x01", "ELF64 little endian header"
    typ, machine = struct.unpack_from("<HH", data, 16)
    assert typ == 2 and machine in (62, 183), "ET_EXEC amd64 or aarch64 required"
    image_lo, image_hi = ((0x70000000, 0x7e000000) if machine == 62
                          else (ARM64_IMAGE_BASE, ARM64_IMAGE_HI))
    entry, phoff = struct.unpack_from("<QQ", data, 24)
    phentsize, phnum = struct.unpack_from("<HH", data, 54)
    assert phentsize == 56 and 1 <= phnum <= 16, "program header layout"
    phend = phoff + phnum * phentsize
    assert phend <= len(data), "program header bounds"
    loads = []
    for i in range(phnum):
        kind, flags, off, va, _, filesz, memsz, _ = struct.unpack_from("<IIQQQQQQ", data, phoff + i * 56)
        assert kind not in (2, 3), "PT_DYNAMIC or PT_INTERP"
        if kind != 1:
            continue
        assert filesz <= memsz and off + filesz <= len(data), "PT_LOAD file bounds"
        assert va % 4096 == off % 4096, "PT_LOAD page congruence"
        lo, hi = va & ~4095, (va + memsz + 4095) & ~4095
        assert image_lo <= lo < hi <= image_hi, "PT_LOAD outside translator image range"
        assert all(hi <= prior[0] or prior[1] <= lo for prior in loads), "overlapping PT_LOAD pages"
        loads.append((lo, hi, off, va, filesz, memsz, flags))
    assert loads and loads[0][2] == 0, "first PT_LOAD must map file headers"
    assert any(flags & 1 and va <= entry < va + memsz for _, _, _, va, _, memsz, flags in loads), "entry outside executable PT_LOAD"
    header_loads = [load for load in loads if load[2] <= phoff and phend <= load[2] + load[4]]
    assert header_loads, "program headers not mapped"
    load = header_loads[0]
    print(f"ELF checks: pass; {len(loads)} disjoint PT_LOADs; AT_PHDR={load[3] + phoff - load[2]:#x}")


if __name__ == "__main__":
    check(sys.argv[1])
