"""Production 649/660 and bounded unwind decoding against title retail rows."""
import ctypes as C
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile
import unittest

import test_sce_module_info as M


class TitleMembers(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix='dynlib-members-')
        cls.addClassCleanup(cls.tmp.cleanup)
        out = Path(cls.tmp.name)
        sys = (M.SCE/'sce_dynlib_sys.c').read_text()
        src = (M.SCE/'sce_dynlib.c').read_text()
        lookup = src[src.index('struct sce_obj *\nsce_dynlib_find_handle('):src.index('/* --- NID')]
        decoder = src[src.index('static vm_offset_t\nsce_dynlib_eh_frame('):
                      src.index('int\nsce_dynlib_load(')]
        handlers = sys[sys.index('/* 649 dynlib_get_obj_member'):sys.index('/* 598 dynlib_get_proc_param')]
        shim = M.SHIM.replace('bool unloaded;', 'bool unloaded, is_exec; uint64_t base, procparam;')
        shim += r'''
typedef uint64_t vm_offset_t;
#define ENOSYS 78
struct dynlib_get_obj_member_args { int handle,index; void *out; };
struct dynlib_get_info2_args { int handle; void *info; };
static void sce_unsupported(struct thread *td,const char *area,const char *fmt,...) {
 (void)td;(void)area;(void)fmt;
}
'''
        # The metadata and legacy handlers supply the existing harness reset.
        legacy = sys[sys.index('static const char *\nsce_module_filename('):sys.index('/* 649 dynlib_get_obj_member')]
        module = sys[sys.index('static struct sce_obj *\nsce_find_module('):sys.index('/* DATA cannot hold')]
        api = r'''
void members_reset(void) {
 reset();
 for(int i=0;i<3;i++) {
  struct sce_obj *o=&objects[i];o->base=o->segs[0].addr;o->is_exec=i==0;
  /* libkernel's DT_INIT tag is 0: its init is the load bias itself. */
  o->init=i==1?o->base:o->base+0x10;o->fini=o->base+0x20;
  o->eh_frame_hdr=o->base+0x100;o->eh_frame_hdr_size=8;o->eh_frame=o->base+0x80;
  o->tls_init=i==1?o->base:o->base+0x30;o->procparam=o->base+0x40;
 }
}
void members_untagged(void) {
 for(int i=0;i<3;i++) objects[i].init=objects[i].fini=0;
}
int member(int h,int index,void *out) {
 struct thread td={0};struct dynlib_get_obj_member_args a={h,index,out};
 return sys_dynlib_get_obj_member(&td,&a);
}
int info2(int h,void *out) {
 struct thread td={0};struct dynlib_get_info2_args a={h,out};
 return sys_dynlib_get_info2(&td,&a);
}
uint64_t decode(uint64_t address,uint32_t size,uint32_t prefix,int32_t displacement) {
 uint8_t header[8];memcpy(header,&prefix,4);memcpy(header+4,&displacement,4);
 objects[0].eh_frame_hdr=address;objects[0].eh_frame_hdr_size=size;
 return sce_dynlib_eh_frame(&objects[0],header);
}
'''
        cfile = out/'members.c'
        cfile.write_text(shim + lookup + module + legacy + handlers + decoder + M.API + api)
        cls.cc = os.environ.get('CC') or shutil.which('clang')
        subprocess.run([cls.cc, '-shared', '-fPIC', '-O2', '-Wall', '-Wextra', '-Werror',
                        '-I', str(M.REPO/'kernel/sys'), str(cfile), '-o', str(out/'members.so')], check=True)
        cls.lib = C.CDLL(str(out/'members.so'))
        cls.lib.member.argtypes = [C.c_int, C.c_int, C.c_void_p]
        cls.lib.info2.argtypes = [C.c_int, C.c_void_p]
        cls.lib.decode.argtypes = [C.c_uint64, C.c_uint32, C.c_uint32, C.c_int32]
        cls.lib.decode.restype = C.c_uint64

    def setUp(self):
        self.lib.members_reset()

    def tearDown(self):
        self.assertTrue(self.lib.clean())

    def test_all_title_selector_rows_kinds_relations_and_output_extent(self):
        record = (M.REPO/'tests/experiments/t3_dynlib_649_660.expected').read_text()
        rows = re.findall(r'649 h (\d+) index (\d+) rc (-?\d+) errno (\d+)', record)
        self.assertEqual(len(rows), 30)
        for h, index, rc, err in rows:
            h, index, err = int(h), int(index), int(err)
            own_handle = 17 if h == 2 else h
            m = (0, 8193, 17).index(own_handle)
            base = 0x800000000 + m*0x100000
            values = {1: base if m == 1 else base+0x10, 2: base+0x20,
                      3: base+0x100, 4: base+0x80,
                      7: base if m == 1 else base+0x30, 8: 0 if m == 0 else base+0x40}
            with self.subTest(module=h, index=index):
                b = C.create_string_buffer(b'\xa5'*24, 24)
                self.assertEqual(self.lib.member(own_handle, index, C.addressof(b)+8), err)
                expected = b'\xa5'*8 if err else struct.pack('<Q', values[index])
                self.assertEqual(b.raw, b'\xa5'*8 + expected + b'\xa5'*8)
        self.assertEqual(self.lib.member(999, 1, None), 3)
        self.assertEqual(self.lib.member(0, 1, None), 14)

    def test_init_fini_without_tags_are_null_as_in_608(self):
        # No record has an object without DT_INIT/DT_FINI. libkernel calls a
        # non-NULL 649 init/fini, so the module base must not stand in for it.
        self.lib.members_untagged()
        for h in (0, 8193, 17):
            for index in (1, 2):
                with self.subTest(handle=h, index=index):
                    b = C.create_string_buffer(b'\xa5'*8, 8)
                    self.assertEqual(self.lib.member(h, index, C.addressof(b)), 0)
                    self.assertEqual(b.raw, bytes(8))

    def test_unwind_signed_pcrel_decode_and_bounds(self):
        base = 0x800000000
        self.assertEqual(self.lib.decode(base+0x100, 8, 0x1b01, -0x84), base+0x80)
        self.assertEqual(self.lib.decode(base+0x100, 8, 0x1b01, 0x100), base+0x204)
        for size, prefix, disp in ((7, 0x1b01, 0), (8, 0x1b02, 0),
                                    (8, 0x0301, 0), (8, 0x1b01, -0x105),
                                    (8, 0x1b01, 0x1130), (8, 0x1b01, 0x7fffffff)):
            with self.subTest(size=size, encoding=prefix, displacement=disp):
                self.assertEqual(self.lib.decode(base+0x100, size, prefix, disp), 0)

    def test_660_both_measured_passes_preserve_every_byte_and_unknown_fallback(self):
        record = (M.REPO/'tests/experiments/t3_dynlib_649_660.expected').read_text()
        rows = re.findall(r'660 h (\d+) pass ([01]) seed .* bytes 0x400 rc -1 errno (\d+)', record)
        self.assertEqual(len(rows), 6)
        for h, p, err in rows:
            data = (struct.pack('<Q', 0x1a8) if p == '1' else b'\xa5'*8) + b'\xa5'*(0x400-8)
            b = C.create_string_buffer(b'\xa5'*8 + data + b'\xa5'*8, 0x410)
            self.assertEqual(self.lib.info2(17 if h == '2' else int(h), C.addressof(b)+8), int(err))
            self.assertEqual(b.raw, b'\xa5'*8 + data + b'\xa5'*8)
        b = C.create_string_buffer(bytes(0x400), 0x400)
        self.assertEqual(self.lib.info2(0, C.addressof(b)), 78)
        self.assertEqual(b.raw, bytes(0x400))
        self.assertEqual(self.lib.info2(0, None), 14)

    def test_dynlib_guest_translation_unit(self):
        subprocess.run([self.cc, '-target', 'x86_64-unknown-freebsd11', '-ffreestanding',
                        '-fsyntax-only', '-Wall', '-Werror', str(M.REPO/'tests/orbis/dynlib/main.c')], check=True)


if __name__ == '__main__':
    unittest.main()
