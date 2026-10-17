#!/usr/bin/env python3
# Copyright (c) 2026 Mikołaj Mikołajczyk
# SPDX-License-Identifier: BSD-2-Clause
"""S16 (op-5ry.20): classify module files as plain ELF or SELF container, without decrypting.

Prints one TSV line per file: container kind, ELF e_type, SCE program header types, whether a SELF
magic occurs anywhere, bytes after the last ELF structure, and (for a SELF) the header fields that
precede the encrypted body. Only offsets, sizes and counts; never file contents.

  self_probe.py ROOT_OR_FILE...

SELF layout used here (public descriptions: psdevwiki "SELF File Format", and orbsdk
tools/orbis-elf.py which writes fake SELFs):
  0x00 magic (PS4 4F 15 3D 1D, PS5 54 14 F5 EE), version/mode/endian/attrs bytes
  0x08 u32 key type, u16 header size, u16 metadata size, u64 file size, u16 entry count, u16 flags
  0x20 entries (32 bytes each), then the embedded ELF header + program headers, then (aligned to
  16) the SCE extended info: u64 authority id, u64 program type, u64 app version, u64 fw version,
  32-byte digest. NPDRM control blocks may follow.
"""
import os
import struct
import sys

MAGICS = {b"\x4f\x15\x3d\x1d": "self-ps4", b"\x54\x14\xf5\xee": "self-ps5"}
PT_NAMES = {0x61000000: "SCE_DYNLIBDATA", 0x61000001: "SCE_PROCPARAM", 0x61000002: "SCE_MODULE_PARAM",
            0x61000010: "SCE_RELRO", 0x6fffff00: "SCE_COMMENT", 0x6fffff01: "SCE_VERSION",
            0x6474e550: "GNU_EH_FRAME", 0x6474e552: "GNU_RELRO"}
EXTS = (".sprx", ".prx", ".self", ".elf", ".sexe", ".bin", ".sdll", ".dll")


def elf_info(d, base=0):
    if d[base:base + 4] != b"\x7fELF":
        return None
    e_type, = struct.unpack_from("<H", d, base + 0x10)
    phoff, shoff = struct.unpack_from("<QQ", d, base + 0x20)
    phentsize, phnum, shentsize, shnum = struct.unpack_from("<HHHH", d, base + 0x36)
    types, end = [], phoff + phnum * phentsize
    for i in range(phnum):
        o = base + phoff + i * phentsize
        if o + 56 > len(d):
            break
        p_type, _, p_off, _, _, p_filesz = struct.unpack_from("<IIQQQQ", d, o)
        types.append(p_type)
        end = max(end, p_off + p_filesz)
    if shnum:
        end = max(end, shoff + shnum * shentsize)
    return {"e_type": e_type, "phnum": phnum, "shnum": shnum, "types": types, "end": end}


def probe(path):
    d = open(path, "rb").read()
    kind = MAGICS.get(d[:4]) or ("elf" if d[:4] == b"\x7fELF" else "other")
    anywhere = sorted({k for m, k in MAGICS.items() if d.find(m) >= 0})
    row = {"path": path, "size": len(d), "kind": kind, "self_magic_anywhere": ",".join(anywhere) or "-"}
    if kind == "elf":
        e = elf_info(d)
        row.update(e_type=hex(e["e_type"]), phnum=e["phnum"], shnum=e["shnum"],
                   sce_phdrs=",".join(sorted({PT_NAMES.get(t, hex(t)) for t in e["types"] if t >= 0x60000000})),
                   trailing=len(d) - e["end"])
    elif kind.startswith("self"):
        hsize, msize = struct.unpack_from("<HH", d, 0x0c)
        nent, = struct.unpack_from("<H", d, 0x18)
        elf_off = 0x20 + nent * 0x20
        e = elf_info(d, elf_off)
        row.update(header_size=hsize, meta_size=msize, entries=nent)
        if e:
            ext = (elf_off + 0x40 + e["phnum"] * 0x38 + 15) & ~15
            authid, ptype = struct.unpack_from("<QQ", d, ext)
            row.update(e_type=hex(e["e_type"]), phnum=e["phnum"], ext_info_off=hex(ext),
                       authid_class=hex(authid >> 56), program_type=hex(ptype))
    return row


def main():
    files = []
    for root in sys.argv[1:]:
        if os.path.isfile(root):
            files.append(root)
        for r, _, ns in os.walk(root):
            files += [os.path.join(r, n) for n in ns if n.endswith(EXTS)]
    cols = ["path", "size", "kind", "e_type", "phnum", "shnum", "sce_phdrs", "trailing",
            "self_magic_anywhere", "header_size", "meta_size", "entries", "ext_info_off",
            "authid_class", "program_type"]
    print("\t".join(cols))
    for f in sorted(files):
        r = probe(f)
        print("\t".join(str(r.get(c, "")) for c in cols))


if __name__ == "__main__":
    sys.exit(main())
