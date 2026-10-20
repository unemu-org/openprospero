"""Host-only tests of production C, with an ordinary-file VFS adapter.

Run: python3 -m unittest discover -s tests/orbis -p 'test_sce_image.py' -v
CC/LLD select host clang and the ELF linker. All artifacts stay in a temporary
directory. No owner binary, SDK module, guest or network is needed.
"""
import ctypes
import errno
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile
import unittest

import build


HERE = Path(__file__).resolve().parent
SCE = HERE.parents[1] / "kernel/sys/compat/sce"


def no_includes(text):
    return re.sub(r"^#include[^\n]*\n", "", text, flags=re.M)


def compile_reader(out, cc, image_source=None):
    """Compile the real image parser and dynamic read/validation/decision blocks.

    Only OS includes are replaced. The extracted dynlib block still makes its
    original static/dynamic decision; this is not a Python parser oracle.
    """
    dynlib = (SCE / "sce_dynlib.c").read_text()
    tables = dynlib[dynlib.index("static const char *\nsce_str("):
                    dynlib.index("static vm_prot_t\nsce_prot(")]
    decision = dynlib[dynlib.index("\tif (dyn == NULL && obj->dynlib == NULL && is_exec)"):
                      dynlib.index("\tif (obj->is_libkernel && strcmp")]
    reads = dynlib[dynlib.index("\t\tcase PT_DYNAMIC:"):
                   dynlib.index("\t\tcase PT_TLS:")]
    types = r"""
struct sce_libref { const char *name; uint16_t id, version; };
struct sce_obj {
 uint64_t base, init, fini;
 char *dynlib; size_t dynlib_size;
 const char *strtab; size_t strsz;
 const Elf64_Sym *symtab; size_t nsyms;
 const Elf64_Rela *rela, *jmprel; size_t nrela, njmprel;
 struct sce_libref module, needed[64], exports[64], imports[64];
 int nneeded, nexports, nimports; bool relocated;
 uint8_t fingerprint[20];
};
"""
    api = r"""
const char *reason(void) { return last_reason; }
const char *kind(void) { return last_kind; }
int logs(void) { return refused_count; }
void fault(int64_t off, int code, int short_read) {
 fault_off=off; fault_errno=code; fault_short=short_read;
}
static void reset_logs(void) { last_reason=NULL; last_kind=NULL; refused_count=0; }
int probe(const char *path, int type) {
 struct vnode vp={.v_type=type,.fp=fopen(path,"rb")}; struct thread td={0}; struct sce_image im;
 reset_logs(); if(!vp.fp) return errno;
 int e=sce_image_open(&td,&vp,&im); fclose(vp.fp); return e;
}
int read_image(const char *path, uint64_t off, void *buf, size_t len, int short_read) {
 struct vnode vp={.v_type=VREG,.fp=fopen(path,"rb")}; struct thread td={0}; struct sce_image im;
 reset_logs(); if(!vp.fp) return errno;
 int e=sce_image_open(&td,&vp,&im);
 if(!e) {
  if(short_read) fault(im.ranges[0].physical + off - im.ranges[0].off,0,1);
  e=sce_image_read(&td,&im,off,buf,len,UIO_SYSSPACE);
 }
 fault(-1,0,0); fclose(vp.fp); return e;
}
static int last_static;
static uint8_t last_fingerprint[20];
void fingerprint(void *out) { memcpy(out,last_fingerprint,sizeof(last_fingerprint)); }
int is_static(void) { return last_static; }
int classify(const char *path) {
 struct vnode vp={.v_type=VREG,.fp=fopen(path,"rb")}; struct thread thread={0}, *td=&thread;
 struct sce_image im; struct sce_obj storage={0}, *obj=&storage;
 struct sce_image *image=&im; Elf64_Ehdr ehdr; Elf64_Phdr *phdr;
 Elf64_Dyn *dyn=NULL; size_t ndyn=0; const char *why=NULL;
 bool is_exec=true; reset_logs(); last_static=-1; if(!vp.fp) return errno;
 int error=sce_image_open(td,&vp,&im); if(error) goto out_unmap;
 ehdr=im.ehdr; phdr=im.phdr;
 for(int i=0;i<ehdr.e_phnum;i++) {
  switch(phdr[i].p_type) {
@READS@
  default: break;
  }
  if(error) goto out_unmap;
 }
@DECISION@
 last_static=obj->relocated;
 memcpy(last_fingerprint,obj->fingerprint,sizeof(last_fingerprint));
out_unmap:
 if(error==ENOEXEC && why) sce_dynlib_refused(td,"dynamic",why);
 free(dyn,M_TEMP); free(obj->dynlib,M_TEMP); fclose(vp.fp); return error;
}
""".replace("@DECISION@", decision).replace("@READS@", reads)
    text = ((HERE / "host/sce_image_shim.h").read_text()
            + (SCE / "sce.h").read_text()
            + no_includes((SCE / "sce_dynlib.h").read_text().split("#ifdef _KERNEL")[0])
            + "\n#endif\n"  # header guard of sce_dynlib.h
            + no_includes((SCE / "sce_image.h").read_text())
            + no_includes(image_source or (SCE / "sce_image.c").read_text())
            + types + tables + api)
    source = out / "reader.c"
    source.write_text(text)
    library = out / "reader.so"
    subprocess.run([cc, "-shared", "-fPIC", "-O2", "-Wall", "-Werror",
                    "-Wno-macro-redefined", str(source), "-o", str(library)], check=True)
    lib = ctypes.CDLL(str(library))
    lib.probe.argtypes = [ctypes.c_char_p, ctypes.c_int]
    lib.classify.argtypes = [ctypes.c_char_p]
    lib.fingerprint.argtypes = [ctypes.c_void_p]
    lib.reason.restype = lib.kind.restype = ctypes.c_char_p
    lib.fault.argtypes = [ctypes.c_int64, ctypes.c_int, ctypes.c_int]
    lib.read_image.argtypes = [ctypes.c_char_p, ctypes.c_uint64, ctypes.c_void_p,
                              ctypes.c_size_t, ctypes.c_int]
    return lib


def dynamic_fixture(static):
    """Our linked text, OpenOrbis-shaped PHDRs and file-only SCE tables.

    Four providers, two INTERPs, RELRO, zero-filesz TLS, unmapped DYNLIBDATA
    (memsz=0, unaligned ELF offset), with DYNAMIC inside it. No section lookup.
    """
    elf = bytearray(static)
    phdrs = [h for _, _, h in build.phdrs(elf)]
    text, data, procparam = phdrs
    data = (*data[:5], 0x31, *data[6:])
    relro = (build.PT_SCE_RELRO, 4, 0x8000, data[3] + 0x4000,
             data[3] + 0x4000, 0x4000, 0x4000, 0x4000)
    elf.extend(bytes(max(0, 0xC008 - len(elf))))
    strings = b"fixture\0libkernel\0"
    blob = bytearray(strings + bytes(24))  # null symbol
    dynoff = (len(blob) + 15) & ~15
    blob.extend(bytes(dynoff - len(blob)))
    tags = [(0x61000035, 0), (0x61000037, len(strings)),
            (0x61000039, len(strings)), (0x6100003F, 24),
            (0x6100003B, 24), (0x6100000D, 0x101 << 32),
            (0x6100000F, (1 << 48) | (0x101 << 32) | 8), (0, 0)]
    blob.extend(b"".join(struct.pack("<QQ", *tag) for tag in tags))
    fileoff = len(elf)
    elf.extend(blob)
    dynamic = (2, 6, fileoff + dynoff, fileoff + dynoff, fileoff + dynoff,
               len(tags) * 16, len(tags) * 16, 8)
    headers = [text, relro, data, procparam, dynamic,
               (3, 4, procparam[2], procparam[3], procparam[4], 0x15, 0x15, 1),
               (3, 4, 0, text[3], text[4], 0x15, 0x15, 1),
               (7, 4, data[2], data[3], data[4], 0, 8, 0x20),
               (0x6474E550, 4, procparam[2], procparam[3], procparam[4], 8, 8, 4),
               (build.PT_SCE_DYNLIBDATA, 4, fileoff, 0, 0, len(blob), 0, 0x10)]
    for i, ph in enumerate(headers):
        struct.pack_into("<II6Q", elf, 64 + 56 * i, *ph)
    struct.pack_into("<H", elf, 0x38, len(headers))
    return elf


class ImageReader(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="sce-image-")
        cls.out = Path(cls.tmp.name)
        cc = os.environ.get("CC") or shutil.which("clang")
        lld = os.environ.get("LLD") or shutil.which("ld.lld")
        if not cc or not lld:
            raise RuntimeError("host clang and ld.lld required (CC/LLD)")
        cls.lib = compile_reader(cls.out, cc)
        exe = build.build_image(cc, lld, "own", [str(HERE / "images/sce_crt.S"),
                                                str(HERE / "images/syscalls.c")], str(cls.out))
        cls.static = Path(exe).read_bytes()
        cls.dynamic = dynamic_fixture(cls.static)
        cls.wrapped = build.fake_self(cls.dynamic)

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def setUp(self):
        self.lib.fault(-1, 0, 0)

    def save(self, data):
        path = self.out / "input"
        path.write_bytes(data)
        return os.fsencode(path)

    def refused(self, data, reason):
        self.assertEqual(self.lib.probe(self.save(data), 1), errno.ENOEXEC)
        self.assertEqual(self.lib.reason(), reason.encode())
        self.assertEqual(self.lib.logs(), 1)

    def test_static_and_dynamic_in_both_containers(self):
        for elf, expected in ((self.static, 1), (self.dynamic, 0)):
            for typ in (0xFE00, 0xFE10):
                plain = bytearray(elf)
                struct.pack_into("<H", plain, 16, typ)
                for data in (plain, build.fake_self(plain)):
                    with self.subTest(type=typ, static=expected, wrapped=data is not plain):
                        self.assertEqual(self.lib.classify(self.save(data)), 0)
                        self.assertEqual(self.lib.is_static(), expected)
                        self.assertEqual(self.lib.logs(), 0)

    def test_every_phdr_read_equals_our_elf(self):
        path = self.save(self.wrapped)
        for i, _, ph in build.phdrs(self.dynamic):
            if ph[5] == 0:
                continue
            buf = ctypes.create_string_buffer(ph[5])
            self.assertEqual(self.lib.read_image(path, ph[2], buf, ph[5], 0), 0, i)
            self.assertEqual(buf.raw, self.dynamic[ph[2]:ph[2] + ph[5]], i)

    def test_fingerprint_extent_and_absent_tag(self):
        self.assertEqual(self.lib.classify(self.save(self.dynamic)), 0)
        buf = ctypes.create_string_buffer(20)
        self.lib.fingerprint(buf)
        self.assertEqual(buf.raw, bytes(20))
        # Replace the unused NEEDED_MODULE tag, preserving module/string tables.
        dyn = next(h for _, _, h in build.phdrs(self.dynamic) if h[0] == 2)
        dl = next(h for _, _, h in build.phdrs(self.dynamic)
                  if h[0] == build.PT_SCE_DYNLIBDATA)
        for offset in (0, dl[5] - 20, dl[5] - 19, dl[5], 2**64 - 1):
            plain = bytearray(self.dynamic)
            struct.pack_into("<QQ", plain, dyn[2] + 6 * 16, 0x61000007, offset)
            for wrapped in (False, True):
                with self.subTest(offset=offset, wrapped=wrapped):
                    path = self.save(build.fake_self(plain) if wrapped else plain)
                    if offset <= dl[5] - 20:
                        self.assertEqual(self.lib.classify(path), 0)
                        self.lib.fingerprint(buf)
                        self.assertEqual(buf.raw, plain[dl[2] + offset:dl[2] + offset + 20])
                    else:
                        self.assertEqual(self.lib.classify(path), errno.ENOEXEC)
                        self.assertEqual(self.lib.reason(), b"fingerprint outside PT_SCE_DYNLIBDATA")

    def test_production_dynamic_read_limits(self):
        for index, limit, step, reason in (
            (4, 64 * 1024, 16, "a second PT_DYNAMIC, or one above 64 KiB"),
            (9, 16 * 1024 * 1024, 1,
             "a second PT_SCE_DYNLIBDATA, or one above 16 MiB"),
        ):
            # DYNAMIC must consist of whole Elf64_Dyn entries, hence +/-16.
            for size in (limit - step, limit, limit + step):
                plain = bytearray(self.dynamic)
                headers = build.phdrs(plain)
                phoff = headers[index][1]
                fileoff = headers[index][2][2]
                plain.extend(bytes(fileoff + size - len(plain)))
                struct.pack_into("<Q", plain, phoff + 32, size)
                if index == 4:
                    struct.pack_into("<Q", plain, phoff + 40, size)
                    struct.pack_into("<Q", plain, headers[9][1] + 32,
                                     len(plain) - headers[9][2][2])
                for wrapped in (False, True):
                    with self.subTest(segment=index, size=size, wrapped=wrapped):
                        path = self.save(build.fake_self(plain) if wrapped else plain)
                        # Even above-limit fixtures pass the image preflight:
                        # the refusal must come from the production loader cases.
                        self.assertEqual(self.lib.probe(path, 1), 0)
                        expected = errno.ENOEXEC if size > limit else 0
                        self.assertEqual(self.lib.classify(path), expected)
                        if expected:
                            self.assertEqual(self.lib.reason(), reason.encode())
                            self.assertEqual(self.lib.logs(), 1)
                        else:
                            self.assertEqual(self.lib.is_static(), 0)
                            self.assertEqual(self.lib.logs(), 0)

    def test_incomplete_or_malformed_dynamic_headers(self):
        for index, field, value, reason in (
            (4, "type", 0, "PT_DYNAMIC or PT_SCE_DYNLIBDATA missing"),
            (9, "type", 0, "PT_DYNAMIC or PT_SCE_DYNLIBDATA missing"),
            (4, "filesz", 0, "duplicate, empty or partial PT_DYNAMIC"),
            (4, "filesz", 1, "duplicate, empty or partial PT_DYNAMIC"),
            (9, "filesz", 0, "duplicate or empty PT_SCE_DYNLIBDATA"),
            (5, "type", 2, "duplicate, empty or partial PT_DYNAMIC"),
            (5, "type", build.PT_SCE_DYNLIBDATA, "duplicate or empty PT_SCE_DYNLIBDATA"),
        ):
            data = bytearray(self.dynamic)
            if field == "filesz":
                struct.pack_into("<Q", data, build.phdrs(data)[index][1] + 32, value)
            else:
                build.set_ph(data, index, field, value)
            self.refused(data, reason)

    def test_short_reads_at_each_self_parser_io_exit(self):
        elf_at = 0x120
        exinfo = (elf_at + 64 + 10 * 56 + 15) & ~15
        for off, reason in ((0, "truncated image header"),
                            (32, "truncated SELF entry table"),
                            (elf_at, "invalid ELF header"),
                            (elf_at + 64, "invalid program header table"),
                            (exinfo + 8, "invalid SELF extended header")):
            with self.subTest(offset=off):
                for code, short_read in ((0, 1), (errno.ENOEXEC, 0)):
                    self.lib.fault(off, code, short_read)
                    self.refused(self.wrapped, reason)
                    self.assertEqual(self.lib.kind(), b"image" if off == 0 else b"SELF")
                self.lib.fault(off, errno.EIO, 0)
                self.assertEqual(self.lib.probe(self.save(self.wrapped), 1), errno.EIO)
                self.assertEqual(self.lib.logs(), 0)

    def test_read_refusals_and_nonregular_image_log_once(self):
        path = self.save(self.wrapped)
        buf = ctypes.create_string_buffer(16)
        self.assertEqual(self.lib.read_image(path, 1 << 32, buf, 16, 0), errno.ENOEXEC)
        self.assertEqual(self.lib.reason(), b"uncovered SELF logical read")
        self.assertEqual(self.lib.logs(), 1)

        self.assertEqual(self.lib.read_image(path, 0, buf, 16, 1), errno.ENOEXEC)
        self.assertEqual(self.lib.reason(), b"short or invalid image read")
        self.assertEqual(self.lib.logs(), 1)
        self.assertEqual(self.lib.probe(path, 0), errno.ENOEXEC)
        self.assertEqual(self.lib.reason(), b"not a regular image file")
        self.assertEqual(self.lib.logs(), 1)

    def test_plain_elf_outside_file_has_its_own_reason(self):
        data = bytearray(self.static)
        build.set_ph(data, 0, "offset", len(data) + 0x4000)
        self.refused(data, "ELF segment outside file")

    def test_encryption_compression_and_metadata_link_stay_rejected(self):
        for off, value, reason in (
            (0x40, 0x2806, "encrypted SELF is unsupported"),
            (0x40, 0x280C, "unsupported SELF data properties"),
            (0x20, 0x310004, "invalid SELF metadata link"),
        ):
            data = bytearray(self.wrapped)
            struct.pack_into("<Q", data, off, value)
            self.refused(data, reason)


if __name__ == "__main__":
    unittest.main()
