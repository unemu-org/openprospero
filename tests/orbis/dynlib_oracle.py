#!/usr/bin/env python3
"""S04 oracle: what the kernel's dynamic linker must report for tests/orbis/dynlib, computed on the
host from the same image files by an independent reader (stdlib only, no kernel code shared).

expected(dir) returns the `<118>sce.dynlib ...` lines dynlib_test prints when the kernel binds the
imports, lays out static TLS and reports DT_INIT the way the image says it must:
  - object lines: loaded file basename (console: dynlib_list.expected and
    m2_unresolved.app.expected), tls_index (1 for the executable's PT_TLS, 0 for
    a module without TLS), tls_offset = round_up(PT_TLS memsz, align) for the executable only,
    DT_INIT relative to the first segment, the number of PT_LOAD segments;
  - bind line: each import resolves to the exporting module's base + st_value of the symbol whose
    name starts with the import's NID;
  - tls line: tp - &var = tls_offset - st_value(var) (TLS variant II, local-exec offsets the
    linker fixed at link time).
"""
import hashlib
import os
import struct
import sys

PT_LOAD, PT_DYNAMIC, PT_TLS = 1, 2, 7
PT_SCE_DYNLIBDATA = 0x61000000
DT_INIT = 12
DT_SCE_MODULE_INFO, DT_SCE_STRTAB, DT_SCE_SYMTAB, DT_SCE_SYMTABSZ = (
    0x6100000D, 0x61000035, 0x61000039, 0x6100003F)
NID_ALPHA = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+-"


def nid(name):
    v = struct.unpack("<Q", hashlib.sha1(
        name.encode() + bytes.fromhex("518D64A635DED8C1E6B039B1C3E55230")).digest()[:8])[0]
    return "".join(NID_ALPHA[(v >> (58 - 6 * i)) & 63] for i in range(10)) + NID_ALPHA[(v & 15) << 2]


class Image:
    def __init__(self, path):
        self.filename = os.path.basename(path)
        d = self.d = open(path, "rb").read()
        phoff, = struct.unpack_from("<Q", d, 0x20)
        phnum, = struct.unpack_from("<H", d, 0x38)
        self.ph = [struct.unpack_from("<IIQQQQQQ", d, phoff + i * 56) for i in range(phnum)]
        dyn = next(p for p in self.ph if p[0] == PT_DYNAMIC)
        dl = next(p for p in self.ph if p[0] == PT_SCE_DYNLIBDATA)
        self.dynlib = d[dl[2]:dl[2] + dl[5]]
        self.tags = []
        for o in range(dyn[2], dyn[2] + dyn[5], 16):
            t, v = struct.unpack_from("<qQ", d, o)
            if t == 0:
                break
            self.tags.append((t, v))
        tag = dict(self.tags)
        self.strtab = tag[DT_SCE_STRTAB]
        self.name = self.cstr(tag[DT_SCE_MODULE_INFO] & 0xFFFFFFFF)
        self.init = tag.get(DT_INIT)
        self.syms = []
        for o in range(tag[DT_SCE_SYMTAB], tag[DT_SCE_SYMTAB] + tag[DT_SCE_SYMTABSZ], 24):
            st_name, info, other, shndx, value, size = struct.unpack_from("<IBBHQQ", self.dynlib, o)
            self.syms.append((self.cstr(st_name), shndx, value))
        self.loads = [p for p in self.ph if p[0] == PT_LOAD and p[6]]
        self.tls = next((p for p in self.ph if p[0] == PT_TLS), None)

    def cstr(self, off):
        b = self.dynlib[self.strtab + off:]
        return b[:b.index(b"\0")].decode()

    def export(self, name):
        n = nid(name)
        return next(v for s, sh, v in self.syms if sh and s.startswith(n + "#"))

    def elf_symbol(self, name):
        """st_value from the ELF .symtab (the TLS offset of a thread-local)."""
        d = self.d
        shoff, = struct.unpack_from("<Q", d, 0x28)
        shentsize, shnum, shstrndx = struct.unpack_from("<HHH", d, 0x3A)
        secs = [struct.unpack_from("<IIQQQQIIQQ", d, shoff + i * shentsize) for i in range(shnum)]
        symtab = next(s for s in secs if s[1] == 2)
        strtab = secs[symtab[6]]
        for o in range(symtab[4], symtab[4] + symtab[5], 24):
            st_name, = struct.unpack_from("<I", d, o)
            value, = struct.unpack_from("<Q", d, o + 8)
            nm = d[strtab[4] + st_name:].split(b"\0", 1)[0].decode()
            if nm == name:
                return value
        raise KeyError(name)


def expected(directory):
    exe = Image(os.path.join(directory, "dynlib_test"))
    mod = Image(os.path.join(directory, "testmod.prx"))
    system_lib = os.path.abspath(os.path.join(directory, "..", "..", "..", "system", "common", "lib"))
    libkernel = Image(os.path.join(system_lib, "libkernel.sprx"))
    bootdep = Image(os.path.join(system_lib, "bootdep.sprx"))
    memsz, align = exe.tls[6], exe.tls[7]
    off = (memsz + align - 1) & ~(align - 1)

    def obj(handle, im, tls_index, tls_off):
        init = (im.init - im.loads[0][3]) if im.init is not None else 0
        return (f"<118>sce.dynlib object handle {hex(handle)} name {im.filename} tls_index "
                f"{hex(tls_index)} tls_offset {hex(tls_off)} init {hex(init)} segments "
                f"{hex(len(im.loads))}")
    return [
        obj(0, exe, 1, off),
        obj(8193, libkernel, 0, 0),
        obj(1, Image(os.path.join(system_lib, "libSceLibcInternal.sprx")), 0, 0),
        obj(2, Image(os.path.join(system_lib, "libSceSysmodule.sprx")), 0, 0),
        obj(3, bootdep, 0, 0),
        obj(4, mod, 0, 0),
        f"<118>sce.dynlib bind testmod_add testmod+{hex(mod.export('testmod_add'))} "
        f"testmod_name_ok testmod+{hex(mod.export('testmod_name_ok'))}",
        f"<118>sce.dynlib tls tls_value tp-{hex(off - exe.elf_symbol('tls_value'))} "
        f"tls_zero tp-{hex(off - exe.elf_symbol('tls_zero'))}",
    ]


if __name__ == "__main__":
    for line in expected(sys.argv[1]):
        print(line)
