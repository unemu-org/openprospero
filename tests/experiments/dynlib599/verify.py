#!/usr/bin/env python3
"""Verify the final own OELF's uncalled JUMP_SLOT imports and stage its bytes."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import struct
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "orbis"))
from dynlib_oracle import Image, NID_ALPHA, nid

IMPORTS = (("sceRandomGetRandomNumber", "libSceRandom"),
           ("sceRtcGetTickResolution", "libSceRtc"),
           ("sceKernelGetCompiledSdkVersion", "libkernel"))

def identity(e, tag, encoded):
    value = 0
    for c in encoded:
        value = value * 64 + NID_ALPHA.index(c)
    names = [e.cstr(v & 0xffffffff) for t, v in e.tags if t == tag and v >> 48 == value]
    if len(names) != 1:
        raise ValueError("missing/ambiguous import identity")
    return names[0]

def inspect(path):
    e = Image(path)
    tags = dict(e.tags)
    needed = [e.cstr(v) for t, v in e.tags if t == 1]
    modules = {"libkernel", "libSceRandom", "libSceRtc", "libSceSysmodule"}
    if len(needed) != 4 or set(needed) != {n + ".prx" for n in modules}:
        raise ValueError(f"unexpected dependencies (no observer allowed): {needed}")
    if {e.cstr(v & 0xffffffff) for t, v in e.tags if t == 0x6100000f} != modules:
        raise ValueError("unexpected needed-module identities")
    # SCE JMPREL/PLTRELSZ, plus ordinary SCE RELA/RELASZ. All offsets refer
    # to PT_SCE_DYNLIBDATA. Reject data/weak/duplicate imports of probe names.
    relocs = []
    got_start, got_end = e.elf_symbol("op_d599_got_start"), e.elf_symbol("op_d599_got_end")
    if got_end <= got_start:
        raise ValueError("invalid own GOT bounds")
    for ptr, size, jump in ((0x61000029, 0x6100002d, True), (0x6100002f, 0x61000031, False)):
        start, length = tags.get(ptr, 0), tags.get(size, 0)
        if length % 24 or start + length > len(e.dynlib):
            raise ValueError("invalid relocation table")
        for i in range(length // 24):
            off, info, addend = struct.unpack_from("<QQq", e.dynlib, start + i * 24)
            relocs.append((jump, i, off, info >> 32, info & 0xffffffff, addend))
    rows = []
    for name, provider in IMPORTS + (("sceSysmoduleLoadModule", "libSceSysmodule"),):
        syms = [(i, s) for i, (s, sh, v) in enumerate(e.syms) if not sh and s.startswith(nid(name) + "#")]
        if len(syms) != 1:
            raise ValueError("missing/duplicate import: " + name)
        index, encoded = syms[0]
        _, libid, modid = encoded.split("#")
        if identity(e, 0x61000015, libid) != provider or identity(e, 0x6100000f, modid) != provider:
            raise ValueError("wrong provider: " + name)
        uses = [r for r in relocs if r[3] == index]
        if len(uses) != 1 or not uses[0][0] or uses[0][4:] != (7, 0):
            raise ValueError("import must be a single JUMP_SLOT: " + name)
        _, ordinal, slot, _, _, _ = uses[0]
        if not got_start <= slot <= got_end - 8:
            raise ValueError("probe slot outside linked own GOT bounds")
        if slot & 7 or not any(p[0] in (1, 0x61000010) and p[1] & 4 and
                               p[3] <= slot and slot + 8 <= p[3] + p[5] for p in e.ph):
            raise ValueError("slot outside readable own LOAD/RELRO file range")
        # Find the exact own PLT form read by snapshot.c; require the push
        # operand to equal the JMPREL ordinal, not a guessed byte offset.
        stubs = []
        for p in e.loads:
            if not p[1] & 1:
                continue
            data = e.d[p[2]:p[2] + p[5]]
            for at in range(len(data) - 15):
                if data[at:at+2] != b"\xff\x25" or data[at+6] != 0x68 or data[at+11] != 0xe9:
                    continue
                va = p[3] + at
                if va + 6 + struct.unpack_from("<i", data, at+2)[0] == slot:
                    if struct.unpack_from("<I", data, at+7)[0] != ordinal:
                        raise ValueError("PLT push does not encode JMPREL ordinal")
                    stubs.append(va)
        if len(stubs) != 1:
            raise ValueError("missing/duplicate own PLT stub: " + name)
        info = e.dynlib[tags[0x61000039] + index * 24 + 4]
        if info >> 4 != 1:
            raise ValueError("probe import is not strong")
        rows.append(dict(symbol=name, provider=provider, plt=stubs[0], slot=slot, index=ordinal))
    return needed, rows

def main():
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("elf", "eboot", "out", "sdk"):
        p.add_argument("--" + name, required=True, type=Path)
    a = p.parse_args()
    needed, imports = inspect(a.elf)
    digest = lambda p: hashlib.sha256(p.read_bytes()).hexdigest()
    mods = {n + ".prx": digest(a.sdk / "src/modules" / (n + ".prx")) for n in ("libc", "libSceFios2")}
    meta = dict(schema=1, experiment="t2_dynlib599", title_id="TMPS10056", capture="main-entry-slots",
                phases=["main", "before", "after"], needed=needed, imports=imports,
                eboot_sha256=digest(a.eboot), modules_sha256=mods)
    a.out.write_text(json.dumps(meta, indent=2) + "\n")
    stage = a.out.parent / "pkg-stage"
    (stage / "sce_module").mkdir(parents=True, exist_ok=True)
    # Refuse stale extras rather than silently packaging an observer.
    if {p.name for p in (stage / "sce_module").iterdir()} - set(mods):
        raise ValueError("unexpected staged module; use a fresh build directory")
    shutil.copy2(a.eboot, stage / "eboot.bin")
    (stage / "eboot.bin").chmod(0o755)
    shutil.copy2(a.out, stage / "dynlib599.json")
    for n in mods:
        shutil.copy2(a.sdk / "src/modules" / n, stage / "sce_module" / n)
    print("dynlib599: verified system-only dependencies and strong JUMP_SLOT/PLT identities; staged")

if __name__ == "__main__":
    main()
