"""Parse independent DT_NEEDED and module-id tables with production code."""
import ctypes as C
import os
from pathlib import Path
import struct
import shutil
import subprocess
import tempfile
import unittest

import test_sce_unresolved as R

SHIM = r"""
typedef struct { int64_t d_tag; union { uint64_t d_val, d_ptr; } d_un; } Elf64_Dyn;
#define DT_NULL 0
#define DT_NEEDED 1
#define DT_INIT 12
#define DT_FINI 13
"""
API = r"""
static struct sce_obj obj;
const char *parse(char *strings, size_t size, const Elf64_Dyn *dyn, size_t count) {
 memset(&obj, 0, sizeof(obj)); obj.dynlib=strings; obj.dynlib_size=size;
 return sce_parse_dynamic(&obj, dyn, count);
}
int file_count(void) { return obj.nneeded_files; }
int module_count(void) { return obj.nneeded; }
int export_count(void) { return obj.nexports; }
int import_count(void) { return obj.nimports; }
int table_limit(void) { return SCE_DYNLIB_MAX_LIBS; }
const char *file_name(int i) { return obj.needed_files[i]; }
const char *module_name(int i) { return obj.needed[i].name; }
int module_id(int i) { return obj.needed[i].id; }
"""


class NeededTables(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="sce-needed-tables-")
        cls.addClassCleanup(cls.tmp.cleanup)
        header = (R.SCE / "sce_dynlib.h").read_text()
        source = (R.SCE / "sce_dynlib.c").read_text()
        structures = header[header.index("struct sce_module_segment {"):
                            header.index("/* The layout asserts")]
        structures += header[header.index("struct sce_libref {"):
                             header.index("struct sce_proc\t*sce_proc_get")]
        defines = "\n".join(l for l in header.splitlines()
                            if l.startswith(("#define\tSCE_", "#define\tDT_SCE_")))
        helpers = source[source.index("static const char *\nsce_str"):
                         source.index("static vm_prot_t\nsce_prot")]
        cfile = Path(cls.tmp.name) / "needed.c"
        cfile.write_text(R.SHIM.split("static int writes")[0] + SHIM + defines + "\n" + structures + helpers + API)
        lib = cfile.with_suffix(".so")
        subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-shared", "-fPIC",
                        "-O2", "-Wall", "-Werror", "-Wcast-qual", "-Wno-unused-function",
                        "-Wno-unused-variable", "-I", str(R.ROOT / "kernel/sys"),
                        str(cfile), "-o", str(lib)], check=True)
        cls.lib = C.CDLL(str(lib))
        cls.lib.parse.argtypes = [C.c_void_p, C.c_size_t, C.c_void_p, C.c_size_t]
        cls.lib.parse.restype = C.c_char_p
        for name in ("file_name", "module_name"):
            getattr(cls.lib, name).restype = C.c_char_p

    def parse(self, files, modules, reverse=False, exports=(), imports=()):
        strings = bytearray(b"root\0")
        def string(s):
            off = len(strings)
            strings.extend(s.encode() + b"\0")
            return off
        tags = [(1, string(f)) for f in files]
        refs = [(0x6100000f, (i << 48) | (0x201 << 32) | string(n)) for i, n in modules]
        tags = refs + tags if reverse else tags + refs
        tags += [(0x61000013, (i << 48) | string(n)) for i, n in enumerate(exports)]
        tags += [(0x61000015, (i << 48) | string(n)) for i, n in enumerate(imports)]
        self.strings = C.create_string_buffer(bytes(strings))
        tags += [(0x6100000d, 0), (0x61000035, 0), (0x61000037, len(strings)), (0, 0)]
        self.tags = (C.c_uint64 * (2 * len(tags)))(*(v for tag in tags for v in tag))
        return self.lib.parse(self.strings, len(strings), self.tags, len(tags))

    def test_filename_and_identity_lists_keep_their_own_order(self):
        files = ["libSceSsl2.prx", "libSceJson2.prx", "libSceLibreSsl.prx", "libSceNpSns.prx"]
        modules = [(17, "libSceLibreSSL"), (3, "libSceSsl"), (41, "libSceJson")]
        for reverse in (False, True):
            with self.subTest(reverse=reverse):
                self.assertIsNone(self.parse(files, modules, reverse))
                self.assertEqual(self.lib.file_count(), 4)
                self.assertEqual(self.lib.module_count(), 3)
                self.assertEqual([self.lib.file_name(i).decode() for i in range(4)], files)
                self.assertEqual([(self.lib.module_id(i), self.lib.module_name(i).decode())
                                  for i in range(3)], modules)

    def test_filename_offset_uses_all_64_bits_and_requires_terminator(self):
        self.assertIsNone(self.parse(["dep.prx"], []))
        for value in (self.lib.file_count() + len(self.strings), 1 << 32):
            self.tags[1] = value
            self.assertIsNotNone(self.lib.parse(self.strings, len(self.strings), self.tags,
                                               len(self.tags) // 2))
        self.tags[1] = 5
        C.memset(C.addressof(self.strings) + 5, ord('x'), len(self.strings) - 5)
        self.assertIsNotNone(self.lib.parse(self.strings, len(self.strings), self.tags,
                                           len(self.tags) // 2))

    def test_limits_fail_instead_of_dropping_names(self):
        limit = self.lib.table_limit()
        self.assertIsNone(self.parse(["dep.prx"] * limit, [(i, "module") for i in range(limit)]))
        self.assertIsNotNone(self.parse(["dep.prx"] * (limit + 1), []))
        self.assertIsNotNone(self.parse([], [(i, "module") for i in range(limit + 1)]))

    def test_census_sized_independent_tables_and_import_export_bounds(self):
        # Numeric census dimensions, all names/content from our own fixture.
        self.assertIsNone(self.parse([f"own-{i}.prx" for i in range(89)],
                                     [(i, f"own-module-{i}") for i in range(88)],
                                     exports=["own-export"] * 33, imports=["own-import"] * 103))
        self.assertEqual(self.lib.file_count(), 89)
        self.assertEqual(self.lib.module_count(), 88)
        self.assertEqual(self.lib.export_count(), 33)
        self.assertEqual(self.lib.import_count(), 103)
        limit = self.lib.table_limit()
        for table in ("exports", "imports"):
            with self.subTest(table=table):
                self.assertIsNone(self.parse([], [], **{table: ["own"] * limit}))
                self.assertIsNotNone(self.parse([], [], **{table: ["own"] * (limit + 1)}))


@unittest.skipUnless(os.environ.get("M2_FIXTURE_DIR"), "set M2_FIXTURE_DIR after build_dynlib")
class OwnNeededFixtures(unittest.TestCase):
    def test_sibling_fixtures_share_module_but_have_independent_libraries(self):
        from dynlib_oracle import Image
        root = Path(os.environ["M2_FIXTURE_DIR"])
        a, b, importer, missing = [Image(root / name) for name in
            ("sibling-a.prx", "sibling-b.prx", "sibling-import.prx", "sibling-missing.prx")]
        def names(image, tag):
            return [image.cstr(v if tag == 1 else v & 0xffffffff)
                    for t, v in image.tags if t == tag]
        self.assertEqual(a.name, b.name)
        self.assertEqual(names(a, 0x61000013), ["sibling-a"])
        self.assertEqual(names(b, 0x61000013), ["sibling-b"])
        self.assertEqual(names(importer, 1), ["sibling-b.prx", "sibling-a.prx"])
        self.assertEqual(names(importer, 0x6100000f), [a.name])
        self.assertEqual(names(missing, 0x61000015), ["sibling-a", "sibling-absent"])
        tags = dict(importer.tags)
        for tag, size, kind in ((0x6100002f, 0x61000031, 1), (0x61000029, 0x6100002d, 7)):
            referenced = set()
            for off in range(tags[tag], tags[tag] + tags[size], 24):
                _, info, _ = struct.unpack_from("<QQq", importer.dynlib, off)
                if info & 0xffffffff == kind:
                    referenced.add(importer.syms[info >> 32][0])
            self.assertEqual({name.split("#")[1] for name in referenced}, {"B", "C"})

    def test_finished_images_separate_filenames_from_module_ids(self):
        from dynlib_oracle import Image
        root = Path(os.environ["M2_FIXTURE_DIR"])
        def names(image, tag):
            return [image.cstr(v if tag == 1 else v & 0xffffffff)
                    for t, v in image.tags if t == tag]
        missing = Image(root / "missing-parent.prx")
        alias = Image(root / "alias-parent.prx")
        executable = Image(root / "needed_test")
        provider = Image(root / "testmod2.prx")
        self.assertEqual(names(missing, 1), ["op-absent.prx"])
        self.assertEqual(names(missing, 0x6100000f), ["op-absent"])
        self.assertEqual(names(alias, 1), ["testmod2.prx"])
        self.assertEqual(names(alias, 0x6100000f), [provider.name])
        self.assertEqual(provider.name, "testmod")
        self.assertIn("missing-parent.prx", names(executable, 1))
        self.assertFalse((root / "op-absent.prx").exists())
        many = Image(root / "many-needed.prx")
        self.assertEqual(names(many, 1), [f"op-lazy-{i:03}.prx" for i in range(89)])
        tags = dict(missing.tags)
        for o in range(tags[0x61000029], tags[0x61000029] + tags[0x6100002d], 24):
            _, info, _ = struct.unpack_from("<QQq", missing.dynlib, o)
            sym = tags[0x61000039] + (info >> 32) * 24
            self.assertEqual(info & 0xffffffff, 7)
            self.assertEqual(missing.dynlib[sym + 4], 0x12)


if __name__ == "__main__":
    unittest.main()
