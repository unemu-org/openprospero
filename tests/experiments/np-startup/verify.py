#!/usr/bin/env python3
"""Verify ordinary title imports and stage the main-entry-only calibration."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import struct
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "orbis"))
from dynlib_oracle import Image, NID_ALPHA, nid

def identity(image, tag, encoded):
    value = 0
    for c in encoded:
        value = value * 64 + NID_ALPHA.index(c)
    names = [image.cstr(v & 0xffffffff) for t, v in image.tags
             if t == tag and v >> 48 == value]
    if len(names) != 1: raise ValueError("missing or ambiguous import/export identity")
    return names[0]

def binding(image, symbol, library, module):
    matches = [(s, v) for s, sh, v in image.syms
               if not sh and s.startswith(nid(symbol) + "#")]
    if len(matches) != 1: raise ValueError(f"missing or duplicate symbol {symbol}")
    encoded, value = matches[0]
    _, libid, modid = encoded.split("#")
    if (identity(image, 0x61000015, libid) != library or
            identity(image, 0x6100000f, modid) != module):
        raise ValueError(f"wrong library/module identity for {symbol}")
    return value

def inspect(elf):
    e = Image(elf)
    needed = [e.cstr(v) for t, v in e.tags if t == 1]
    modules = {"libkernel", "libSceNpManager", "libSceNpCommon", "libSceSysmodule"}
    if len(needed) != len(modules) or set(needed) != {n + ".prx" for n in modules}:
        raise ValueError(f"unexpected title dependencies (no app-local observer allowed): {needed}")
    if {e.cstr(v & 0xffffffff) for t, v in e.tags if t == 0x6100000f} != modules:
        raise ValueError("unexpected title module identities")
    if any(s.startswith(nid("opNpObserverRead") + "#") for s, sh, v in e.syms):
        raise ValueError("obsolete observer symbol remains in title")
    for name, provider in (("sceNpArchInit", "libSceNpCommon"),
                           ("sceNpCheckNpAvailability", "libSceNpManager"),
                           ("sceSysmoduleLoadModuleInternal", "libSceSysmodule")):
        binding(e, name, provider, provider)
    return needed

def inspect_plt(elf):
    """Probe imports must not force eager DATA dependency handling."""
    e = Image(elf)
    tags = dict(e.tags)
    for name in ("sceNpArchInit", "sceNpCheckNpAvailability"):
        index = next(i for i, (s, sh, _) in enumerate(e.syms)
                     if not sh and s.startswith(nid(name) + "#"))
        uses = []
        for ptr, size, jump in ((0x61000029, 0x6100002d, True), (0x6100002f, 0x61000031, False)):
            for at in range(tags.get(ptr, 0), tags.get(ptr, 0) + tags.get(size, 0), 24):
                _, info, _ = struct.unpack_from("<QQq", e.dynlib, at)
                if info >> 32 == index:
                    uses.append((jump, info & 0xffffffff))
        if uses != [(True, 7)]:
            raise ValueError("NP probe reference must be one JUMP_SLOT, never DATA: " + name)

if __name__ == "__main__":
    p = argparse.ArgumentParser()
    for name in ("elf", "eboot", "out"):
        p.add_argument("--" + name, required=True, type=Path)
    p.add_argument("--sdk", required=True, type=Path)
    a = p.parse_args()
    needed = inspect(a.elf)
    inspect_plt(a.elf)
    module_hashes = {n + ".prx": hashlib.sha256((a.sdk / "src/modules" / (n + ".prx")).read_bytes()).hexdigest()
                     for n in ("libc", "libSceFios2")}
    a.out.write_text(json.dumps({"schema": 2, "experiment": "t2_np_startup", "title_id": "TMPS10055",
        "capture": "main-entry", "phases": [2, 4, 3], "needed": needed,
        "eboot_sha256": hashlib.sha256(a.eboot.read_bytes()).hexdigest(),
        "modules_sha256": module_hashes}, indent=2) + "\n")
    stage = a.out.parent / "pkg-stage"
    (stage / "sce_module").mkdir(parents=True, exist_ok=True)
    shutil.copy2(a.eboot, stage / "eboot.bin")
    (stage / "eboot.bin").chmod(0o755)
    # A supervisor may reuse the old build tree. Never package its stale observer.
    for old in (stage / "sce_module/libOpNpObserver.prx", stage / "libOpNpObserver.prx"):
        old.unlink(missing_ok=True)
    shutil.copy2(a.out, stage / "np-startup.json")
    for name in ("libc", "libSceFios2"):
        shutil.copy2(a.sdk / "src/modules" / (name + ".prx"), stage / "sce_module" / (name + ".prx"))
    print("np-startup: verified system imports, no observer, main-entry manifest/staging")
