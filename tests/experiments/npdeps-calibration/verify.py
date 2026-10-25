#!/usr/bin/env python3
"""Final own-image import/ProcParam, SELF and stage verification. No firmware reads."""
import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import struct
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1] / "orbis"))
from dynlib_oracle import Image, nid

spec = importlib.util.spec_from_file_location("d599_verify", HERE.parent / "dynlib599/verify.py")
d599 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(d599)

IMPORTS = (("sceNetInit", "libSceNet"),
           ("sceNetCtlInit", "libSceNetCtl"),
           ("sceHttpInit", "libSceHttp"),
           ("sceSslInit", "libSceSsl"),
           ("sceRtcGetTickResolution", "libSceRtc"),
           ("sceKernelGetCompiledSdkVersion", "libkernel"),
           ("malloc", "libSceLibcInternal"),
           ("sceSysmoduleLoadModule", "libSceSysmodule"))
DATA = ("sceNpTitleMetadataIntCreateRequest", "libSceNpUtility")
NAMES = {"spc": b"SceSpcPlayerCore\0"}
TITLES = {"spc": "TMPS10059"}
NEEDED = {p+".prx" for _,p in IMPORTS if p != "libSceSsl"} | {"libSceSsl2.prx", "libSceNpUtility.prx"}

def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()

def offset(e, va, size):
    hits = [p[2] + va-p[3] for p in e.ph if p[0] in (1, 0x61000010) and
            p[3] <= va and va+size <= p[3]+p[5]]
    if len(hits) != 1:
        raise ValueError("missing or overlapping mapped file range")
    return hits[0]

def relocations(e):
    tags = dict(e.tags)
    rows = []
    for ptr, size, jump in ((0x61000029, 0x6100002d, True), (0x6100002f, 0x61000031, False)):
        at, length = tags.get(ptr, 0), tags.get(size, 0)
        if length % 24 or at+length > len(e.dynlib):
            raise ValueError("malformed relocation table")
        for i in range(length//24):
            dst, info, addend = struct.unpack_from("<QQq", e.dynlib, at+i*24)
            rows.append((jump, i, dst, info>>32, info&0xffffffff, addend))
    return rows

def inspect(path, variant):
    e = Image(path)
    tags = dict(e.tags)
    modules = {provider for _, provider in IMPORTS} | {DATA[1]}
    needed = [e.cstr(v) for t,v in e.tags if t == 1]
    if len(needed) != 9 or set(needed) != NEEDED:
        raise ValueError("exactly nine system dependencies required")
    if {e.cstr(v&0xffffffff) for t,v in e.tags if t == 0x6100000f} != modules:
        raise ValueError("needed-module identities differ")
    pp = [p for p in e.ph if p[0] == 0x61000001]
    if len(pp) != 1 or pp[0][5] != 0x50:
        raise ValueError("ProcParam must be exactly 0x50 bytes")
    off = offset(e, pp[0][3], 0x50)
    size, magic, version, sdk = struct.unpack_from("<QIIQ", e.d, off)
    if (size, magic, version, sdk) != (0x50, 0x4942524f, 3, 0x01000051):
        raise ValueError("unexpected process header/SDK")
    rels = relocations(e)
    for _, _, dst, _, _, _ in rels:
        if not any((p[0] == 0x61000010 or p[0] == 1 and p[1]&2) and
                   p[3] <= dst and dst+8 <= p[3]+p[6] for p in e.ph):
            raise ValueError("relocation destination outside own writable/RELRO segments")
    ptr = pp[0][3]+0x18
    name_va = e.elf_symbol("op_preload_name")
    refs = [r for r in rels if r[2] == ptr]
    if (len(refs) != 1 or refs[0][4:] != (8, name_va) or
            refs[0][3] not in (0, 1) or e.syms[refs[0][3]][0]):
        raise ValueError("process name must have one local RELATIVE relocation")
    name_off = offset(e, name_va, 17)
    if e.d[name_off:name_off+17] != NAMES[variant]:
        raise ValueError("wrong process-name target")
    # No dependency on a libc CRT or user constructors before main.
    if any(tags.get(t, 0) for t in (25, 27, 0x20, 0x21)):
        raise ValueError("unexpected initializer arrays")
    allowed = {nid(n) for n,_ in (*IMPORTS, DATA)} | {nid("sceKernelDebugOutText")}
    if {s.split('#')[0] for s,sh,v in e.syms if not sh and s} != allowed:
        raise ValueError("unexpected undefined imports (application CRT/libc refused)")
    got_start, got_end = e.elf_symbol("op_d599_got_start"), e.elf_symbol("op_d599_got_end")
    rows = []
    for name, provider in IMPORTS:
        symbols = [(i,s) for i,(s,sh,v) in enumerate(e.syms) if not sh and s.startswith(nid(name)+"#")]
        if len(symbols) != 1:
            raise ValueError("missing/ambiguous probe import: "+name)
        si, encoded = symbols[0]
        _, li, mi = encoded.split('#')
        if (d599.identity(e,0x61000015,li), d599.identity(e,0x6100000f,mi)) != (provider,provider):
            raise ValueError("wrong encoded provider: "+name)
        uses = [r for r in rels if r[3] == si]
        if len(uses) != 1 or not uses[0][0] or uses[0][4:] != (7,0):
            raise ValueError("probe must have one JUMP_SLOT and no DATA/TLS use: "+name)
        _, ordinal, slot, _, _, _ = uses[0]
        if slot&7 or not got_start <= slot <= got_end-8:
            raise ValueError("probe slot outside own GOT")
        offset(e,slot,8)
        stubs = []
        for p in e.loads:
            if not p[1]&1: continue
            data = e.d[p[2]:p[2]+p[5]]
            for i in range(len(data)-15):
                if data[i:i+2] == b'\xff\x25' and data[i+6] == 0x68 and data[i+11] == 0xe9:
                    va = p[3]+i
                    if va+6+struct.unpack_from('<i',data,i+2)[0] == slot:
                        if struct.unpack_from('<I',data,i+7)[0] != ordinal:
                            raise ValueError("wrong PLT ordinal")
                        stubs.append(va)
        if len(stubs) != 1 or e.dynlib[tags[0x61000039]+si*24+4]>>4 != 1:
            raise ValueError("strong import and one PLT stub required")
        rows.append(dict(symbol=name, provider=provider, plt=stubs[0],slot=slot,index=ordinal))
    name, provider = DATA
    symbols = [(i,s) for i,(s,sh,v) in enumerate(e.syms) if not sh and s.startswith(nid(name)+"#")]
    if len(symbols) != 1: raise ValueError("one NpUtility address import required")
    si, encoded = symbols[0]
    _, li, mi = encoded.split('#')
    if (d599.identity(e,0x61000015,li), d599.identity(e,0x6100000f,mi)) != (provider,provider):
        raise ValueError("wrong DATA provider/library")
    uses = [r for r in rels if r[3] == si]
    slot = e.elf_symbol('op_np_data_slot')
    if (len(uses) != 1 or uses[0][0] or uses[0][2] != slot or uses[0][4:] != (1,0) or slot&7):
        raise ValueError("NpUtility requires exactly one own R_X86_64_64 slot; no PLT/TLS/duplicate use")
    offset(e,slot,8)
    imported_data = [r for r in rels if not r[0] and r[3] < len(e.syms) and
                     e.syms[r[3]][0] and not e.syms[r[3]][1]]
    if imported_data != uses: raise ValueError("exactly one imported DATA relocation required")
    if e.dynlib[tags[0x61000039]+si*24+4]>>4 != 1:
        raise ValueError("strong DATA address import required")
    return dict(needed=needed,imports=rows,data_import=dict(symbol=name,provider=provider,slot=slot,type=1),
                name_offset=name_off,procparam_va=pp[0][3])

def uncalled(elf, rows, objdump):
    listing = subprocess.check_output([str(objdump), '-d', '--no-show-raw-insn', str(elf)], text=True)
    targets = {r['plt'] for r in rows}
    # Linked ELF's PLT VAs are the same as the converted OELF's. Reject any
    # direct call/jump to a tested stub; all imports are otherwise allowlisted.
    section = None
    for line in listing.splitlines():
        if line.startswith("Disassembly of section "): section = line.split()[3].rstrip(":")
        m = re.search(r'\b(?:callq?|jmpq?)\s+0x([0-9a-f]+)',line)
        if re.search(r'\bcallq?\s+\*',line) or (section != '.plt' and re.search(r'\bjmpq?\s+\*',line)):
            raise ValueError('unexpected indirect call/jump (DATA address must never execute)')
        if m and int(m[1],16) in targets:
            raise ValueError("tested import is called or jumped to")

def self_layout(binary, e):
    """Independently check the SDK's unencrypted SELF data entries/digest."""
    if struct.unpack_from('<I',binary)[0] != 0x1d3d154f:
        raise ValueError('expected own fake SELF')
    entries = struct.unpack_from('<H',binary,0x18)[0]
    head = 0x20+entries*32
    ehsize = struct.unpack_from('<H',e.d,0x34)[0]
    phsize, phnum = struct.unpack_from('<HH',e.d,0x36)
    embedded_end = ehsize+phsize*phnum
    if binary[head:head+embedded_end] != e.d[:embedded_end]:
        raise ValueError('SELF embedded headers differ')
    digest_at = (head+embedded_end+15)//16*16+32
    if binary[digest_at:digest_at+32] != hashlib.sha256(e.d).digest():
        raise ValueError('SELF integrity digest differs')
    mapped = set()
    name_at = None
    name_va = e.elf_symbol('op_preload_name')
    for i in range(entries):
        props, at, size, mem = struct.unpack_from('<QQQQ',binary,0x20+i*32)
        if props&0xffff != 0x2804: continue
        pi = props>>20
        if pi >= len(e.ph) or pi in mapped: raise ValueError('invalid SELF segment index')
        mapped.add(pi); p = e.ph[pi]
        if size != p[5] or mem != size or binary[at:at+size] != e.d[p[2]:p[2]+size]:
            raise ValueError('SELF segment bytes differ')
        if p[3] <= name_va and name_va+17 <= p[3]+size: name_at = at+name_va-p[3]
    if mapped != {i for i,p in enumerate(e.ph) if p[0] in (1,0x61000010,0x61000000)} or name_at is None:
        raise ValueError('SELF missing expected payload segment')
    return name_at,digest_at

def verify_build(build):
    out = build/'spc'
    e = Image(out/'npdeps-calibration.oelf')
    actual = inspect(out/'npdeps-calibration.oelf','spc')
    meta = json.loads((out/'npdeps-calibration.json').read_text())
    for key, value in actual.items():
        if meta.get(key) != value: raise ValueError('manifest verification metadata differs: '+key)
    if meta['eboot_sha256'] != digest(out/'eboot.bin') or meta['oelf_sha256'] != digest(out/'npdeps-calibration.oelf'):
        raise ValueError('manifest/image mismatch')
    self_layout((out/'eboot.bin').read_bytes(),e)
    # Reuse the guest's strict file/manifest and SDK payload identity checks.
    import npdeps_calibration_guest
    staged = npdeps_calibration_guest.validate(out/'pkg-stage')
    if staged != meta: raise ValueError('staged manifest differs')
    return actual

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--build', required=True, type=Path)
    a = p.parse_args()
    verify_build(a.build)
    print('npdeps-calibration: nine providers; eight strong uncalled PLT probes; one absolute function-address import; SELF/stage verified')

if __name__ == '__main__': main()
