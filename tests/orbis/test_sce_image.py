"""Host-only tests of production C, with an ordinary-file VFS adapter.

Run: python3 -m unittest discover -s tests/orbis -p 'test_sce_image.py' -v
CC/LLD select host clang and the ELF linker. All artifacts stay in a temporary
directory. No owner binary, SDK module, guest or network is needed.
"""
import ctypes
import errno
from itertools import permutations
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


def compile_reader(out, cc, image_source=None, dynlib_source=None):
    """Compile the real image parser and dynamic read/validation/decision blocks.

    Only OS includes are replaced. The extracted dynlib block still makes its
    original static/dynamic decision; this is not a Python parser oracle.
    """
    dynlib = dynlib_source or (SCE / "sce_dynlib.c").read_text()
    tables = dynlib[dynlib.index("static const char *\nsce_str("):
                    dynlib.index("static vm_prot_t\nsce_prot(")]
    decision = dynlib[dynlib.index("\tif (dyn == NULL && obj->dynlib == NULL && is_exec)"):
                      dynlib.index("\tif (obj->is_libkernel && strcmp")]
    mapped = dynlib[dynlib.index("static bool\nsce_is_mapped("):
                    dynlib.index("/* Whether [vaddr, vaddr + len)")]
    if "static int\nsce_read_dynamic(" in dynlib:
        read_tables = "error=sce_read_dynamic(td,image,obj,&dyn,&ndyn,&why);"
    else:
        # Differential mode: run the pre-Prospero C, including its original
        # table-read switch. The ignored bool only adapts the host API.
        cases = dynlib[dynlib.index("\t\tcase PT_DYNAMIC:"):
                       dynlib.index("\t\tcase PT_TLS:")]
        read_tables = ("Elf64_Phdr *phdr=im.phdr;"
                       "for(int i=0;i<ehdr.e_phnum;i++) { switch(phdr[i].p_type) {"
                       + cases + "default: break; } if(error) goto out_unmap; }")
        mapped = mapped.replace("sce_is_mapped(const Elf64_Phdr *ph)",
                                "sce_is_mapped(bool ignored, const Elf64_Phdr *ph)")
    publication = dynlib[dynlib.index("\tobj->pending = !obj->relocated;"):
                         dynlib.index("\tsce_dbg_mapped(td->td_proc, obj);")]
    types = r"""
struct sce_libref { const char *name; uint16_t id, version; };
struct sce_obj {
 TAILQ_ENTRY(sce_obj) link;
 bool prospero; uint64_t dynlib_vaddr;
 uint64_t base, init, fini, pltgot;
 char *dynlib; size_t dynlib_size;
 const char *strtab; size_t strsz;
 const Elf64_Sym *symtab; size_t nsyms;
 const Elf64_Rela *rela, *jmprel; size_t nrela, njmprel;
 struct sce_libref module, needed[SCE_DYNLIB_MAX_LIBS], exports[SCE_DYNLIB_MAX_LIBS], imports[SCE_DYNLIB_MAX_LIBS];
 const char *needed_files[SCE_DYNLIB_MAX_LIBS];
 int nneeded_files;
 int nneeded, nexports, nimports; bool relocated, pending;
 uint8_t fingerprint[20];
};
TAILQ_HEAD(sce_obj_list, sce_obj);
struct sce_aspace { struct sce_obj *static_exec; struct sce_obj_list objs; };
struct sce_proc { struct sce_aspace *aspace; };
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
int exec_marker(const char *path, int sony_jail) {
 struct vnode vp={.v_type=VREG,.fp=fopen(path,"rb")}; struct thread td={0}; Elf64_Ehdr eh;
 if(!vp.fp) return errno;
 if(fread(&eh,1,sizeof(eh),vp.fp)!=sizeof(eh)) { fclose(vp.fp); return -1; }
 int e=sce_image_probe_exec(&td,&vp,&eh,sony_jail); fclose(vp.fp); return e;
}
int compiled_sdk(const char *path, uint32_t *sdk) {
 struct vnode vp={.v_type=VREG,.fp=fopen(path,"rb")}; struct thread td={0}; struct sce_image im;
 if(!vp.fp) return errno;
 int e=sce_image_open(&td,&vp,&im); fclose(vp.fp);
 if(!e) *sdk=im.compiled_sdk_version;
 return e;
}
int layout(const char *path, uint32_t *types, int *nranges) {
 struct vnode vp={.v_type=VREG,.fp=fopen(path,"rb")}; struct thread td={0}; struct sce_image im;
 reset_logs(); if(!vp.fp) return errno;
 int e=sce_image_open(&td,&vp,&im);
 if(!e) {
  for(int i=0;i<im.ehdr.e_phnum;i++) types[i]=im.phdr[i].p_type;
  *nranges=im.nranges;
 }
 fclose(vp.fp); return e;
}
int mapped_layout(const char *path, Elf64_Phdr *segments, int *count) {
 struct vnode vp={.v_type=VREG,.fp=fopen(path,"rb")}; struct thread td={0}; struct sce_image im;
 reset_logs(); if(!vp.fp) return errno;
 int e=sce_image_open(&td,&vp,&im);
 if(!e) {
  *count=0;
  for(int i=0;i<im.ehdr.e_phnum;i++)
   if(sce_is_mapped(im.prospero, &im.phdr[i])) segments[(*count)++]=im.phdr[i];
 }
 fclose(vp.fp); return e;
}
int text_index(const char *path) {
 struct vnode vp={.v_type=VREG,.fp=fopen(path,"rb")}; struct thread td={0}; struct sce_image im;
 reset_logs(); if(!vp.fp) return -1;
 int e=sce_image_open(&td,&vp,&im);
 const Elf64_Phdr *text=e ? NULL : sce_image_text(&im);
 int index=text ? (int)(text-im.phdr) : -1;
 fclose(vp.fp); return index;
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
/* Stable summary of parser outputs, never a copy of firmware bytes. */
static uint64_t last_digest;
static uint64_t digest_bytes(uint64_t h, const void *data, size_t size) {
 const unsigned char *p=data;
 for(size_t i=0;i<size;i++) { h^=p[i]; h*=UINT64_C(1099511628211); }
 return h;
}
static uint64_t parsed_digest(const struct sce_obj *obj) {
 uint64_t h=UINT64_C(14695981039346656037);
 const uint64_t counts[]={obj->strsz,obj->nsyms,obj->nrela,obj->njmprel,
  obj->nneeded_files,obj->nneeded,obj->nexports,obj->nimports,obj->init,obj->fini,obj->pltgot};
 h=digest_bytes(h,counts,sizeof(counts));
 h=digest_bytes(h,obj->strtab,obj->strsz);
 h=digest_bytes(h,obj->symtab,obj->nsyms*sizeof(Elf64_Sym));
 h=digest_bytes(h,obj->rela,obj->nrela*sizeof(Elf64_Rela));
 h=digest_bytes(h,obj->jmprel,obj->njmprel*sizeof(Elf64_Rela));
 const struct sce_libref *tables[]={&obj->module,obj->needed,obj->exports,obj->imports};
 const size_t sizes[]={obj->module.name ? 1:0,obj->nneeded,obj->nexports,obj->nimports};
 for(size_t i=0;i<4;i++) for(size_t j=0;j<sizes[i];j++) {
  const struct sce_libref *r=&tables[i][j];
  h=digest_bytes(h,&r->id,sizeof(r->id));
  h=digest_bytes(h,&r->version,sizeof(r->version));
  h=digest_bytes(h,r->name,strlen(r->name)+1);
 }
 for(int i=0;i<obj->nneeded_files;i++)
  h=digest_bytes(h,obj->needed_files[i],strlen(obj->needed_files[i])+1);
 return h;
}
uint64_t table_digest(void) { return last_digest; }
int image_format(const char *path) {
 struct vnode vp={.v_type=VREG,.fp=fopen(path,"rb")}; struct thread td={0}; struct sce_image im;
 if(!vp.fp) return -1;
 int e=sce_image_open(&td,&vp,&im); fclose(vp.fp);
 return e ? -1 : im.prospero;
}
static int last_static, last_separate, last_listed;
static uint8_t last_fingerprint[20];
void fingerprint(void *out) { memcpy(out,last_fingerprint,sizeof(last_fingerprint)); }
int is_static(void) { return last_static; }
int separate_exec(void) { return last_separate; }
int listed_exec(void) { return last_listed; }
int classify(const char *path) {
 struct vnode vp={.v_type=VREG,.fp=fopen(path,"rb")}; struct thread thread={0}, *td=&thread;
 struct sce_image im; struct sce_obj storage={0}, *obj=&storage;
 struct sce_aspace sa={0}; struct sce_proc proc={.aspace=&sa}, *sp=&proc;
 TAILQ_INIT(&sa.objs); last_separate=-1;
 struct sce_image *image=&im; Elf64_Ehdr ehdr;
 Elf64_Dyn *dyn=NULL; size_t ndyn=0; const char *why=NULL;
 bool is_exec=true; reset_logs(); last_static=-1; if(!vp.fp) return errno;
 int error=sce_image_open(td,&vp,&im); if(error) goto out_unmap;
 ehdr=im.ehdr;
 @READ_TABLES@
 if(error) goto out_unmap;
@DECISION@
@PUBLICATION@
 last_separate=sa.static_exec != NULL;
 last_listed=TAILQ_FIRST(&sa.objs) == obj;
 last_static=obj->relocated;
 last_digest=parsed_digest(obj);
 memcpy(last_fingerprint,obj->fingerprint,sizeof(last_fingerprint));
out_unmap:
 if(error==ENOEXEC && why) sce_dynlib_refused(td,"dynamic",why);
 free(dyn,M_TEMP); free(obj->dynlib,M_TEMP); fclose(vp.fp); return error;
}
""".replace("@DECISION@", decision).replace("@PUBLICATION@", publication).replace("@READ_TABLES@", read_tables)
    text = ((HERE / "host/sce_image_shim.h").read_text()
            + (SCE / "sce.h").read_text()
            + no_includes((SCE / "sce_dynlib.h").read_text().split("#ifdef _KERNEL")[0])
            + "\n#endif\n"  # header guard of sce_dynlib.h
            + (no_includes((SCE / "sce_format.h").read_text())
               if "sce_read_dynamic(" in dynlib else "")
            + no_includes((SCE / "sce_image.h").read_text())
            + no_includes(image_source or (SCE / "sce_image.c").read_text())
            + types + tables + mapped + api)
    source = out / "reader.c"
    source.write_text(text)
    library = out / "reader.so"
    subprocess.run([cc, "-shared", "-fPIC", "-O2", "-Wall", "-Werror",
                    "-Wno-macro-redefined", str(source), "-o", str(library)], check=True)
    lib = ctypes.CDLL(str(library))
    lib.probe.argtypes = [ctypes.c_char_p, ctypes.c_int]
    lib.exec_marker.argtypes = [ctypes.c_char_p, ctypes.c_int]
    lib.layout.argtypes = [ctypes.c_char_p, ctypes.POINTER(ctypes.c_uint32),
                           ctypes.POINTER(ctypes.c_int)]
    lib.mapped_layout.argtypes = [ctypes.c_char_p, ctypes.c_void_p,
                                  ctypes.POINTER(ctypes.c_int)]
    lib.text_index.argtypes = [ctypes.c_char_p]
    lib.classify.argtypes = [ctypes.c_char_p]
    lib.image_format.argtypes = [ctypes.c_char_p]
    lib.table_digest.restype = ctypes.c_uint64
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


def duplicate_load_fixture(size=0x28, copies=2):
    """Synthetic module: duplicate RW LOADs, BSS and a MODULEPARAM subview.

    The default has the measured eight-PHDR/five-provider shape. Every byte is
    generated here; no SDK or title file is read. Larger sizes exercise the
    comparison loop beyond its first 16 KiB chunk.
    """
    fileoff = (0x10000 + size + 15) & ~15
    elf = bytearray(fileoff)
    elf[0x4000:] = bytes((i * 17 + 3) % 256 for i in range(fileoff - 0x4000))
    strings = b"fixture\0libkernel\0"
    blob = bytearray(strings + bytes(24))
    dynoff = (len(blob) + 15) & ~15
    blob.extend(bytes(dynoff - len(blob)))
    tags = [(0x61000035, 0), (0x61000037, len(strings)),
            (0x61000039, len(strings)), (0x6100003F, 24),
            (0x6100003B, 24), (0x6100000D, 0x101 << 32),
            (0x6100000F, (1 << 48) | (0x101 << 32) | 8), (0, 0)]
    blob.extend(b"".join(struct.pack("<QQ", *tag) for tag in tags))
    elf.extend(blob)
    load = (build.PT_LOAD, 6, 0x10000, 0xC000, 0xC000, size, size + 0x10, 0x4000)
    headers = [(build.PT_LOAD, 5, 0x4000, 0, 0, 0x4000, 0x4000, 0x4000),
               (build.PT_SCE_RELRO, 4, 0x8000, 0x4000, 0x4000, 0x8000, 0x8000, 0x4000),
               *([load] * copies),
               (0x61000002, 4, 0x10000, 0xC000, 0xC000, 0x18, 0x18, 8),
               (2, 6, fileoff + dynoff, fileoff + dynoff, fileoff + dynoff,
                len(tags) * 16, len(tags) * 16, 8),
               (0x6474E550, 4, 0x41CC, 0x1CC, 0x1CC, 0x34, 0x34, 4),
               (build.PT_SCE_DYNLIBDATA, 4, fileoff, 0, 0, len(blob), 0, 0x10)]
    struct.pack_into("<16sHHIQQQIHHHHHH", elf, 0, b"\x7fELF\x02\x01\x01" + bytes(9),
                     0xFE18, 62, 1, 0, 64, 0, 0, 64, 56, len(headers), 0, 0, 0)
    for i, ph in enumerate(headers):
        struct.pack_into("<II6Q", elf, 64 + 56 * i, *ph)
    return elf


def self_entries(data):
    count, = struct.unpack_from("<H", data, 0x18)
    return [(32 + i * 32, struct.unpack_from("<4Q", data, 32 + i * 32))
            for i in range(count)]


def comment_fixture(plain):
    """Append an authored, unmapped COMMENT PHDR and payload to our ELF."""
    elf = bytearray(plain)
    index = len(build.phdrs(elf))
    offset = (len(elf) + 15) & ~15
    elf.extend(bytes(offset - len(elf)))
    payload = bytes((i * 13 + 5) % 256 for i in range(0x5C))
    elf.extend(payload)
    struct.pack_into("<II6Q", elf, 64 + 56 * index,
                     build.PT_SCE_COMMENT, 4, offset, 0, 0, len(payload), 0, 1)
    struct.pack_into("<H", elf, 0x38, index + 1)
    return elf, index


def executable_duplicate_fixture(duplicate=True):
    """Two distinct executable LOADs A and B, optionally followed by A again."""
    elf = duplicate_load_fixture(copies=1)
    headers = [ph for _, _, ph in build.phdrs(elf)]
    a = headers[0]
    b = (build.PT_LOAD, 5, *headers[2][2:])
    headers = [a, b, *([a] if duplicate else []), headers[1], *headers[3:]]
    struct.pack_into("<H", elf, 0x38, len(headers))
    for i, ph in enumerate(headers):
        struct.pack_into("<II6Q", elf, 64 + 56 * i, *ph)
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
        cls.exec_twins = [Path(p).read_bytes() for p in build.build_static_exec(cc, lld, str(cls.out))]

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

    def test_only_plain_static_exec_is_removed_from_the_dynamic_module_list(self):
        # Sony-typed no-dynlib executables have always supported runtime 594
        # (fork_orbis uses it), so their handle-0 descriptor must stay listed.
        for typ in (2, 0xFE00, 0xFE10):
            plain = bytearray(self.static)
            struct.pack_into("<H", plain, 16, typ)
            for image in (plain, build.fake_self(plain)):
                with self.subTest(type=typ, wrapped=image is not plain):
                    self.assertEqual(self.lib.classify(self.save(image)), 0)
                    self.assertEqual(self.lib.is_static(), 1)
                    self.assertEqual(self.lib.separate_exec(), int(typ == 2))
                    self.assertEqual(self.lib.listed_exec(), int(typ != 2))
        self.assertEqual(self.lib.classify(self.save(self.dynamic)), 0)
        self.assertEqual(self.lib.separate_exec(), 0)
        self.assertEqual(self.lib.listed_exec(), 1)

    def test_plain_static_exec_and_native_twin(self):
        for data, marker in zip(self.exec_twins, (0, -1)):
            path = self.save(data)
            self.assertEqual(self.lib.exec_marker(path, 1), marker)
            self.assertEqual(self.lib.classify(path), 0)
            self.assertEqual(self.lib.is_static(), 1)
            self.assertEqual(struct.unpack_from("<H", data, 16)[0], 2)
            self.assertIn(7, [h[0] for _, _, h in build.phdrs(data)])

    def test_compiled_sdk_snapshot_and_absent_fallback(self):
        data = bytearray(self.static)  # Sony-typed executable
        index, _, param = next(row for row in build.phdrs(data)
                               if row[2][0] == build.PT_SCE_PROCPARAM)
        for sdk in (0, 0x01000051, 0x11008001, 0xffffffff):
            struct.pack_into('<I', data, param[2] + 0x10, sdk)
            observed = ctypes.c_uint32()
            self.assertEqual(self.lib.compiled_sdk(self.save(data), ctypes.byref(observed)), 0)
            self.assertEqual(observed.value, sdk)
        build.set_ph(data, index, 'type', 0)
        self.assertEqual(self.lib.compiled_sdk(self.save(data), ctypes.byref(observed)), 0)
        self.assertEqual(observed.value, 0)  # ASSUMED unknown SDK without ProcParam

    def test_claim_requires_context_and_process_parameter_contents(self):
        plain = self.exec_twins[0]
        param = next(ph for _, _, ph in build.phdrs(plain)
                     if ph[0] == build.PT_SCE_PROCPARAM)
        for context in (0, 1):
            self.assertEqual(self.lib.exec_marker(self.save(plain), context),
                             0 if context else -1)
        for osabi in (0, 3, 9, 255):
            data = bytearray(plain)
            data[7] = osabi
            self.assertEqual(self.lib.exec_marker(self.save(data), 1), 0)
        for offset, fmt, value, valid in (
                (0, "<Q", 0x13, False), (0, "<Q", 0x14, True),
                (0, "<Q", param[5] + 1, False),
                (8, "<I", 0, False), (12, "<I", 0, False),
                (12, "<I", 5, True), (12, "<I", 0xffffffff, True)):
            data = bytearray(plain)
            struct.pack_into(fmt, data, param[2] + offset, value)
            with self.subTest(offset=offset, value=value):
                path = self.save(data)
                self.assertEqual(self.lib.exec_marker(path, 0), -1)
                self.assertEqual(self.lib.exec_marker(path, 1), 0 if valid else -1)
                self.assertEqual(self.lib.probe(path, 1), 0 if valid else errno.ENOEXEC)

    def test_native_static_and_rtld_collisions_are_not_claimed(self):
        cc = os.environ.get("CC") or shutil.which("clang")
        lld = os.environ.get("LLD") or shutil.which("ld.lld")
        for path, dynamic in zip(build.build_native_collisions(cc, lld, str(self.out)),
                                 (False, True)):
            data = Path(path).read_bytes()
            headers = [ph[0] for _, _, ph in build.phdrs(data)]
            self.assertIn(build.PT_SCE_PROCPARAM, headers)
            self.assertEqual(3 in headers, dynamic)
            self.assertEqual(2 in headers, dynamic)
            for context in (0, 1):
                self.assertEqual(self.lib.exec_marker(os.fsencode(path), context), -1)

    def test_tls_is_rejected_by_preflight_for_plain_and_wrapped_images(self):
        for plain in (self.exec_twins[0], self.dynamic):
            tls = next(i for i, _, ph in build.phdrs(plain) if ph[0] == 7)
            for index, field, value in ((tls, "align", 3), (tls, "align", 32768),
                                         (tls, "memsz", 0), (8 if plain is self.dynamic else 2, "type", 7),
                                         (tls, "vaddr", 0xffffffffffffffff)):
                data = bytearray(plain)
                build.set_ph(data, index, field, value)
                if field == "memsz":
                    build.set_ph(data, tls, "filesz", 1)
                for image in (data, build.fake_self(data)):
                    with self.subTest(index=index, field=field, wrapped=image is not data):
                        # Production sce_image_open returns to this same host caller.
                        self.refused(image, "a second or malformed PT_TLS")

    def test_static_exec_rejects_invalid_marked_images_before_mapping(self):
        original = self.exec_twins[0]
        headers = build.phdrs(original)
        param = next(i for i, _, h in headers if h[0] == build.PT_SCE_PROCPARAM)
        for field, value, reason in (
                ("filesz", 0, "duplicate, empty or malformed process parameters"),
                ("vaddr", 0x600000, "process parameters outside a file-backed LOAD")):
            data = bytearray(original)
            build.set_ph(data, param, field, value)
            self.refused(data, reason)
        data = bytearray(original)
        build.set_ph(data, 0, "type", 3)
        self.refused(data, "static ET_EXEC has an interpreter or dynamic tables")
        data = bytearray(original)
        struct.pack_into("<Q", data, 24, 0)
        self.refused(data, "entry is outside the text segment")

    def test_marker_probe_leaves_native_alignment_to_native_elf(self):
        data = bytearray(self.exec_twins[1])
        build.set_ph(data, 0, "vaddr", 0x401000)
        path = self.save(data)
        self.assertEqual(self.lib.exec_marker(path, 1), -1)
        self.refused(data, "a segment not on a 16 KiB page")

    def test_marker_in_oversized_table_is_not_native_fallback(self):
        data = bytearray(self.exec_twins[1])
        struct.pack_into("<H", data, 0x38, 65)
        data[64 + 56 * 64:64 + 56 * 65] = self.exec_twins[0][64 + 56 * 2:64 + 56 * 3]
        self.assertEqual(self.lib.exec_marker(self.save(data), 1), 0)
        self.refused(data, "invalid ELF header")

    def test_marker_probe_reads_phdrs_beyond_initial_header_page(self):
        data = bytearray(self.exec_twins[0])
        table = bytes(data[64:64 + 56 * len(build.phdrs(data))])
        struct.pack_into("<Q", data, 32, len(data))
        data.extend(table)
        self.assertEqual(self.lib.exec_marker(self.save(data), 1), 0)
        self.assertEqual(self.lib.classify(self.save(data)), 0)

    def test_every_phdr_read_equals_our_elf(self):
        path = self.save(self.wrapped)
        for i, _, ph in build.phdrs(self.dynamic):
            if ph[5] == 0:
                continue
            buf = ctypes.create_string_buffer(ph[5])
            self.assertEqual(self.lib.read_image(path, ph[2], buf, ph[5], 0), 0, i)
            self.assertEqual(buf.raw, self.dynamic[ph[2]:ph[2] + ph[5]], i)

    def test_self_trailing_bytes_preserve_segment_layout_and_contents(self):
        for plain, static in ((self.static, 1), (self.dynamic, 0)):
            wrapped = build.fake_self(plain)
            headers = [ph for _, _, ph in build.phdrs(plain)]
            for size in (0, 1, 10, 17, 188, 4096):
                with self.subTest(static=static, trailer_size=size):
                    trailer = bytes((i * 29 + 7) % 256 for i in range(size))
                    path = self.save(wrapped + trailer)
                    self.assertEqual(self.lib.classify(path), 0)
                    self.assertEqual(self.lib.is_static(), static)
                    types = (ctypes.c_uint32 * 64)()
                    nranges = ctypes.c_int()
                    self.assertEqual(self.lib.layout(path, types, ctypes.byref(nranges)), 0)
                    self.assertEqual(list(types[:len(headers)]), [ph[0] for ph in headers])
                    self.assertEqual(nranges.value, len(self_entries(wrapped)) // 2)
                    buf = ctypes.create_string_buffer(64 + 56 * len(headers))
                    self.assertEqual(self.lib.read_image(path, 0, buf, len(buf), 0), 0)
                    self.assertEqual(buf.raw, plain[:len(buf)])
                    for i, ph in enumerate(headers):
                        if not ph[5]:
                            continue
                        buf = ctypes.create_string_buffer(ph[5])
                        self.assertEqual(self.lib.read_image(path, ph[2], buf, len(buf), 0), 0, i)
                        self.assertEqual(buf.raw, plain[ph[2]:ph[2] + ph[5]], i)
                    self.assertEqual(self.lib.logs(), 0)

    def test_self_declared_size_larger_than_file_is_refused(self):
        data = bytearray(self.wrapped)
        struct.pack_into("<Q", data, 0x10, len(data) + 1)
        self.refused(data, "SELF file size exceeds file")

    def test_self_segment_cannot_extend_into_trailing_bytes(self):
        data = bytearray(self.wrapped)
        _, (_, offset, size, _) = self_entries(data)[-1]
        # Leave the last payload byte outside the declared SELF but in the file.
        struct.pack_into("<Q", data, 0x10, offset + size - 1)
        data.extend(b"authored trailer")
        self.refused(data, "SELF payload outside file")

    def test_optional_comment_preserves_mapped_segments_and_contents(self):
        for plain in (self.static, self.dynamic):
            baseline = build.fake_self(plain)
            segments = ctypes.create_string_buffer(64 * 56)
            count = ctypes.c_int()
            self.assertEqual(self.lib.mapped_layout(self.save(baseline), segments,
                                                    ctypes.byref(count)), 0)
            expected = segments.raw[:count.value * 56]
            elf, index = comment_fixture(plain)
            comment = build.phdrs(elf)[index][2]
            for present in (False, True):
                with self.subTest(dynamic=plain is self.dynamic, provider=present):
                    wrapped = build.fake_self(elf, omit=() if present else (index,))
                    path = self.save(wrapped)
                    if present:
                        # Opening/classifying must not read the COMMENT payload.
                        physical = self_entries(wrapped)[-1][1][1]
                        self.lib.fault(physical, errno.EIO, 0)
                    self.assertEqual(self.lib.classify(path), 0)
                    self.assertEqual(self.lib.mapped_layout(path, segments,
                                                            ctypes.byref(count)), 0)
                    self.assertEqual(segments.raw[:count.value * 56], expected)
                    types = (ctypes.c_uint32 * 64)()
                    nranges = ctypes.c_int()
                    self.assertEqual(self.lib.layout(path, types, ctypes.byref(nranges)), 0)
                    self.assertEqual(types[index], build.PT_SCE_COMMENT)
                    self.assertEqual(nranges.value, len(self_entries(baseline)) // 2)
                    for _, _, ph in build.phdrs(plain):
                        if ph[0] not in (build.PT_LOAD, build.PT_SCE_RELRO,
                                         build.PT_SCE_DYNLIBDATA) or not ph[5]:
                            continue
                        buf = ctypes.create_string_buffer(ph[5])
                        self.assertEqual(self.lib.read_image(path, ph[2], buf, ph[5], 0), 0)
                        # The first LOAD includes the updated ELF/PHDR headers.
                        self.assertEqual(buf.raw, elf[ph[2]:ph[2] + ph[5]])
                    buf = ctypes.create_string_buffer(b"guard", 5)
                    self.assertEqual(self.lib.read_image(path, comment[2], buf, 5, 0),
                                     errno.ENOEXEC)
                    self.assertEqual(self.lib.reason(), b"uncovered SELF logical read")
                    self.assertEqual(buf.raw, b"guard")

    def test_libversion_without_provider_is_an_unread_trailer(self):
        elf = bytearray(self.dynamic)
        index = len(build.phdrs(elf))
        trailer = b"authored SDK list"
        struct.pack_into("<II6Q", elf, 64 + 56 * index,
                         build.PT_SCE_LIBVERSION, 4, 0, 0, 0, len(trailer), 0, 1)
        struct.pack_into("<H", elf, 0x38, index + 1)
        wrapped = build.fake_self(elf)
        elf_at = 32 + 32 * len(self_entries(wrapped))
        struct.pack_into("<Q", wrapped, elf_at + 64 + 56 * index + 8, len(wrapped))
        self.lib.fault(len(wrapped), errno.EIO, 0)
        for data in (wrapped, wrapped + trailer):
            self.assertEqual(self.lib.classify(self.save(data)), 0)
            self.assertEqual(self.lib.logs(), 0)

    def test_libversion_provider_is_refused(self):
        elf, index = comment_fixture(self.dynamic)
        wrapped = build.fake_self(elf)
        elf_at = 32 + 32 * len(self_entries(wrapped))
        struct.pack_into("<I", wrapped, elf_at + 64 + 56 * index, build.PT_SCE_LIBVERSION)
        self.refused(wrapped, "SELF provider does not match PHDR size/type")

    def test_comment_provider_size_mismatch_is_refused(self):
        elf, _ = comment_fixture(self.dynamic)
        wrapped = build.fake_self(elf)
        entry, (_, _, size, _) = self_entries(wrapped)[-1]
        struct.pack_into("<QQ", wrapped, entry + 16, size - 1, size - 1)
        self.refused(wrapped, "SELF provider does not match PHDR size/type")

    def test_comment_provider_keeps_container_checks(self):
        elf, index = comment_fixture(self.dynamic)
        valid = build.fake_self(elf)
        entries = self_entries(valid)
        meta = entries[-2][0]
        entry, (_, _, size, _) = entries[-1]
        elf_at = 32 + 32 * len(entries)
        for fmt, offset, values, reason in (
            ("<Q", entry + 8, (len(valid),), "SELF payload outside file"),
            ("<Q", elf_at + 64 + 56 * index + 8, (1 << 30,),
             "SELF logical range outside limit"),
            ("<QQ", meta + 16, (0, 0), "invalid SELF metadata size"),
            ("<Q", entries[-3][0], (0x2804 | (index << 20),),
             "duplicate SELF provider"),
        ):
            with self.subTest(reason=reason):
                data = bytearray(valid)
                if reason == "duplicate SELF provider":
                    # A second, separately stored payload names the same COMMENT.
                    struct.pack_into("<QQ", data, entries[-3][0] + 16, size, size)
                struct.pack_into(fmt, data, offset, *values)
                self.refused(data, reason)

    def test_comment_logical_overlap_is_refused_in_either_provider_order(self):
        elf, index = comment_fixture(self.dynamic)
        load = build.phdrs(elf)[0][2]
        struct.pack_into("<Q", elf, 64 + 56 * index + 8, load[2])
        valid = build.fake_self(elf)
        entries = self_entries(valid)
        pairs = [valid[entries[i][0]:entries[i][0] + 64]
                 for i in range(0, len(entries), 2)]
        for order in (pairs, pairs[::-1]):
            with self.subTest(comment_first=order is not pairs):
                data = bytearray(valid)
                for i, pair in enumerate(order):
                    offset = 32 + i * 64
                    data[offset:offset + 64] = pair
                    struct.pack_into("<Q", data, offset, 0x10004 | ((2 * i + 1) << 20))
                self.refused(data, "overlapping SELF logical ranges")

    def test_duplicate_loads_are_one_provider_and_one_mapping(self):
        for size, copies in ((0x28, 2), (0x4001, 2), (0x28, 3)):
            plain = duplicate_load_fixture(size, copies)
            wrapped = build.fake_self(plain)
            with self.subTest(size=size, copies=copies):
                path = self.save(wrapped)
                self.assertEqual(self.lib.classify(path), 0)
                self.assertEqual(self.lib.is_static(), 0)
                types = (ctypes.c_uint32 * 64)()
                nranges = ctypes.c_int()
                self.assertEqual(self.lib.layout(path, types, ctypes.byref(nranges)), 0)
                self.assertEqual(list(types[2:2 + copies]), [1] + [0] * (copies - 1))
                self.assertEqual(nranges.value, 4)
                for i, _, ph in build.phdrs(plain):
                    if not ph[5]:
                        continue
                    buf = ctypes.create_string_buffer(ph[5])
                    self.assertEqual(self.lib.read_image(path, ph[2], buf, ph[5], 0), 0, i)
                    self.assertEqual(buf.raw, plain[ph[2]:ph[2] + ph[5]], i)
                # Normalization affects only the loader's PHDR view.
                buf = ctypes.create_string_buffer(64 + 56 * len(build.phdrs(plain)))
                self.assertEqual(self.lib.read_image(path, 0, buf, len(buf), 0), 0)
                self.assertEqual(buf.raw, plain[:len(buf)])
                self.assertEqual(self.lib.logs(), 0)

    def test_duplicate_load_provider_order(self):
        for copies in (2, 3):
            valid = build.fake_self(duplicate_load_fixture(copies=copies))
            entries = self_entries(valid)
            offsets = [entries[5 + i * 2][0] for i in range(copies)]
            for order in permutations(offsets):
                wrapped = bytearray(valid)
                for dest, source in zip(offsets, order):
                    wrapped[dest:dest + 32] = valid[source:source + 32]
                with self.subTest(copies=copies, order=order):
                    path = self.save(wrapped)
                    types = (ctypes.c_uint32 * 64)()
                    nranges = ctypes.c_int()
                    self.assertEqual(self.lib.layout(path, types, ctypes.byref(nranges)), 0)
                    self.assertEqual(list(types[2:2 + copies]), [1] + [0] * (copies - 1))
                    self.assertEqual(nranges.value, 4)

    def test_separated_executable_duplicates_preserve_text_and_layout(self):
        baseline = executable_duplicate_fixture(duplicate=False)
        expected_types = [ph[0] for _, _, ph in build.phdrs(baseline)]
        for duplicate, reverse in ((False, False), (True, False), (True, True)):
            plain = executable_duplicate_fixture(duplicate)
            wrapped = build.fake_self(plain)
            if reverse:
                entries = self_entries(wrapped)
                a, b = entries[1][0], entries[5][0]
                wrapped[a:a + 32], wrapped[b:b + 32] = wrapped[b:b + 32], wrapped[a:a + 32]
            with self.subTest(duplicate=duplicate, reverse=reverse):
                path = self.save(wrapped)
                self.assertEqual(self.lib.text_index(path), 0)
                types = (ctypes.c_uint32 * 64)()
                nranges = ctypes.c_int()
                self.assertEqual(self.lib.layout(path, types, ctypes.byref(nranges)), 0)
                actual = list(types[:len(build.phdrs(plain))])
                if duplicate:
                    self.assertEqual(actual[2], 0)
                    del actual[2]
                self.assertEqual(actual, expected_types)
                self.assertEqual(nranges.value, 4)
                self.assertEqual(self.lib.logs(), 0)

    def test_separated_executable_duplicates_preserve_entry_validation(self):
        for typ in (0xFE00, 0xFE10):
            for entry, accepted in ((0, True), (0x100, True), (0x3FFF, True),
                                    (0x4000, False), (0xC000, False), (0xC010, False)):
                for duplicate, reverse in ((False, False), (True, False), (True, True)):
                    plain = executable_duplicate_fixture(duplicate)
                    struct.pack_into("<H", plain, 16, typ)
                    struct.pack_into("<Q", plain, 24, entry)
                    wrapped = build.fake_self(plain)
                    if reverse:
                        entries = self_entries(wrapped)
                        a, b = entries[1][0], entries[5][0]
                        wrapped[a:a + 32], wrapped[b:b + 32] = wrapped[b:b + 32], wrapped[a:a + 32]
                    with self.subTest(type=typ, entry=entry, duplicate=duplicate, reverse=reverse):
                        if accepted:
                            path = self.save(wrapped)
                            self.assertEqual(self.lib.probe(path, 1), 0)
                            self.assertEqual(self.lib.text_index(path), 0)
                            self.assertEqual(self.lib.logs(), 0)
                        else:
                            self.refused(wrapped, "entry is outside the text segment")

    def test_duplicate_load_requires_every_phdr_field_to_match(self):
        # Even byte-identical aliases cannot change mapping, BSS or protection.
        for field, value in ((0, build.PT_SCE_RELRO), (1, 4), (2, 0x10010),
                             (3, 0x10000), (4, 0x10000), (5, 0x27),
                             (6, 0x39), (7, 0x8000)):
            plain = duplicate_load_fixture()
            ph = list(build.phdrs(plain)[3][2])
            ph[field] = value
            struct.pack_into("<II6Q", plain, 64 + 3 * 56, *ph)
            with self.subTest(field=field):
                self.refused(build.fake_self(plain), "overlapping SELF logical ranges")

    def test_duplicate_load_requires_all_payload_bytes_to_match(self):
        valid = build.fake_self(duplicate_load_fixture(0x4001))
        entries = self_entries(valid)
        for entry in (5, 7):
            for at in (0, 0x3FFF, 0x4000):
                wrapped = bytearray(valid)
                wrapped[entries[entry][1][1] + at] ^= 0x80
                with self.subTest(entry=entry, offset=at):
                    self.refused(wrapped, "inconsistent SELF duplicate LOAD")

    def test_duplicate_load_compare_preserves_io_errors_and_short_reads(self):
        wrapped = build.fake_self(duplicate_load_fixture(0x4001))
        entries = self_entries(wrapped)
        for entry in (5, 7):
            for chunk in (0, 0x4000):
                off = entries[entry][1][1] + chunk
                with self.subTest(entry=entry, chunk=chunk):
                    for code, short_read in ((0, 1), (errno.ENOEXEC, 0)):
                        self.lib.fault(off, code, short_read)
                        self.refused(wrapped, "inconsistent SELF duplicate LOAD")
                    self.lib.fault(off, errno.EIO, 0)
                    self.assertEqual(self.lib.probe(self.save(wrapped), 1), errno.EIO)
                    self.assertEqual(self.lib.logs(), 0)
                    self.lib.fault(-1, 0, 0)

    def test_duplicate_load_does_not_bypass_container_checks(self):
        plain = duplicate_load_fixture()
        valid = build.fake_self(plain)
        entries = self_entries(valid)
        at, (props, off, size, _) = entries[7]
        for pos, value, reason in (
            (at, props | 2, "encrypted SELF is unsupported"),
            (at, props | 8, "unsupported SELF data properties"),
            (at, props | 0x20000, "unsupported SELF data properties"),
            (at, entries[5][1][0], "duplicate SELF provider"),
            (at + 8, len(valid) + 16, "SELF payload outside file"),
            (at + 8, (1 << 64) - 16, "SELF payload outside file"),
            (at + 8, entries[5][1][1], "overlapping SELF physical ranges"),
            (entries[6][0], 0x110004, "invalid SELF metadata link"),
        ):
            wrapped = bytearray(valid)
            struct.pack_into("<Q", wrapped, pos, value)
            with self.subTest(position=pos, value=value):
                self.refused(wrapped, reason)
        self.refused(build.fake_self(plain, omit=(3,)), "missing SELF provider")

    def test_virtual_overlap_and_plain_elf_duplicates_stay_rejected(self):
        plain = duplicate_load_fixture()
        self.refused(plain, "overlapping segments")
        # A disjoint logical provider must not alias the same virtual pages.
        ph = build.phdrs(plain)[3][2]
        off = (len(plain) + 0x3FFF) & ~0x3FFF
        plain.extend(bytes(off - len(plain)) + plain[ph[2]:ph[2] + ph[5]])
        struct.pack_into("<Q", plain, 64 + 3 * 56 + 8, off)
        self.refused(build.fake_self(plain), "overlapping segments")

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
            (4, 16 * 1024, 16, "a second PT_DYNAMIC, or one above 16 KiB"),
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
