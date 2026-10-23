#!/usr/bin/env python3
"""Final own-image import/ProcParam and matched-pair verification. No firmware reads."""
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

IMPORTS = (("sceRandomGetRandomNumber", "libSceRandom"),
           ("sceRtcGetTickResolution", "libSceRtc"),
           ("sceNpCheckNpAvailability", "libSceNpManager"),
           ("sceNpArchInit", "libSceNpCommon"),
           ("sceKernelGetCompiledSdkVersion", "libkernel"),
           ("malloc", "libSceLibcInternal"),
           ("sceSysmoduleLoadModule", "libSceSysmodule"))
NAMES = {"control": b"OpPreloadControl\0", "spc": b"SceSpcPlayerCore\0"}
TITLES = {"control": "TMPS10057", "spc": "TMPS10058"}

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
    modules = {provider for _, provider in IMPORTS}
    needed = [e.cstr(v) for t,v in e.tags if t == 1]
    if len(needed) != 7 or set(needed) != {n+".prx" for n in modules}:
        raise ValueError("exactly seven system dependencies required")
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
    allowed = {nid(n) for n,_ in IMPORTS} | {nid("sceKernelDebugOutText")}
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
    return dict(needed=needed,imports=rows,name_offset=name_off,procparam_va=pp[0][3])

def uncalled(elf, rows, objdump):
    listing = subprocess.check_output([str(objdump), '-d', '--no-show-raw-insn', str(elf)], text=True)
    targets = {r['plt'] for r in rows}
    # Linked ELF's PLT VAs are the same as the converted OELF's. Reject any
    # direct call/jump to a tested stub; all imports are otherwise allowlisted.
    for line in listing.splitlines():
        m = re.search(r'\b(?:callq?|jmpq?)\s+0x([0-9a-f]+)',line)
        if m and int(m[1],16) in targets:
            raise ValueError("tested import is called or jumped to")

def pair(a, b, name_offset):
    if len(a) != len(b) or a[name_offset:name_offset+17] != NAMES['control'] or b[name_offset:name_offset+17] != NAMES['spc']:
        raise ValueError("invalid matched names/layout")
    if a[:name_offset] != b[:name_offset] or a[name_offset+17:] != b[name_offset+17:]:
        raise ValueError("pair differs outside process-name buffer")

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

def verify_pair(build):
    images = [Image(build/v/'preload-param.oelf') for v in NAMES]
    metadata = [inspect(build/v/'preload-param.oelf',v) for v in NAMES]
    pair(images[0].d,images[1].d,metadata[0]['name_offset'])
    binaries = []
    layouts = []
    for v,e in zip(NAMES,images):
        out = build/v; meta = json.loads((out/'preload-param.json').read_text())
        if meta['eboot_sha256'] != digest(out/'eboot.bin') or meta['oelf_sha256'] != digest(out/'preload-param.oelf'):
            raise ValueError('manifest/image mismatch')
        for rel,h in {'eboot.bin':meta['eboot_sha256'],**{'sce_module/'+n:h for n,h in meta['modules_sha256'].items()}}.items():
            if digest(out/'pkg-stage'/rel) != h: raise ValueError('staged payload changed')
        binary = (out/'eboot.bin').read_bytes()
        layouts.append(self_layout(binary,e)); binaries.append(binary)
    if layouts[0] != layouts[1]: raise ValueError('SELF layouts differ')
    name_at, sha_at = layouts[0]
    normalized = bytearray(binaries[1])
    normalized[name_at:name_at+17] = NAMES['control']
    normalized[sha_at:sha_at+32] = binaries[0][sha_at:sha_at+32]
    if normalized != binaries[0]: raise ValueError('SELF differs beyond name and derived integrity digest')
    return metadata

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--build', required=True, type=Path)
    a = p.parse_args()
    verify_pair(a.build)
    print('preload-param: matched OELFs/SELF payloads and staged hashes verified; only name and SELF digest differ')

if __name__ == '__main__': main()
