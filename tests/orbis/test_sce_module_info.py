"""Host execution of the production 593/608 handlers and handle lookup.

Only kernel allocation, user copies and locks are adapted. Uses own fixtures,
the production ABI types and generated layout asserts; no guest or Sony image.
"""
import ctypes
import os
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import unittest


REPO = Path(__file__).resolve().parents[2]
SCE = REPO / "kernel/sys/compat/sce"

SHIM = r"""
#include <assert.h>
#include <stdint.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>
#include <sys/queue.h>
#ifndef __offsetof
#define __offsetof(t,m) __builtin_offsetof(t,m)
#endif
#include <compat/sce/sce_dynlib.h>
/* FreeBSD errno values, independent of the host OS. */
#define ESRCH 3
#define EFAULT 14
#define EINVAL 22
struct sce_obj {
 TAILQ_ENTRY(sce_obj) link;
 int handle, refs, tls_index, nsegs;
 bool unloaded;
 char path[1024];
 struct { const char *name; } module;
 struct sce_module_segment segs[4];
 uint8_t fingerprint[20];
 uint64_t tls_init, tls_init_size, tls_size, tls_offset, tls_align;
 uint64_t init, fini, eh_frame_hdr, eh_frame_hdr_size;
};
struct sce_aspace { int lock; TAILQ_HEAD(,sce_obj) objs; };
struct sce_proc { struct sce_aspace *aspace; };
struct proc { int unused; };
struct thread { struct proc *td_proc; };
struct dynlib_get_info_args { int handle; void *info; };
struct dynlib_get_info_ex_args { int handle, flags; void *info; };
static struct sce_aspace aspace;
static struct sce_proc state = { .aspace=&aspace };
static struct sce_obj objects[3];
static int allocations, fail_in, fail_out, outputs;
static struct sce_proc *sce_proc_get(struct proc *p) { (void)p; return &state; }
static void sx_slock(int *lock) { assert(!*lock); *lock=1; }
static void sx_sunlock(int *lock) { assert(*lock); *lock=0; }
static void *host_alloc(size_t n) {
 assert(!state.aspace->lock); allocations++; return calloc(1,n);
}
static void host_free(void *p) { assert(!state.aspace->lock); allocations--; free(p); }
#define M_TEMP 0
#define M_WAITOK 0
#define M_ZERO 0
#define malloc(n,t,f) host_alloc(n)
#define free(p,t) host_free(p)
static int copyin(const void *src, void *dst, size_t n) {
 assert(!state.aspace->lock);
 if(fail_in || !src || src==(void *)(uintptr_t)-1) return EFAULT;
 memcpy(dst,src,n); return 0;
}
static int copyout(const void *src, void *dst, size_t n) {
 assert(!state.aspace->lock); outputs++;
 if(fail_out || !dst) {
  if(fail_out==2 && dst) memcpy(dst,src,8);
  return EFAULT;
 }
 memcpy(dst,src,n); return 0;
}
"""

API = r"""
void reset(void) {
 assert(!allocations && !state.aspace->lock);
 fail_in=fail_out=outputs=0; TAILQ_INIT(&state.aspace->objs);
 memset(objects,0,sizeof(objects));
 static const char *names[] = {"own-exec", "own-libkernel", "own-testmod"};
 static const char *paths[] = {"/app0/eboot.bin",
  "/system/common/lib/libkernel_sys.sprx", "/app0/sce_module/own-testmod.prx"};
 for(int i=0;i<3;i++) {
  struct sce_obj *o=&objects[i];
  o->handle=i==0?0:i==1?8193:17; o->module.name=names[i];
  strlcpy(o->path,paths[i],sizeof(o->path));
  o->nsegs=i+1; o->refs=i+1;
  for(int j=0;j<o->nsegs;j++)
   o->segs[j]=(struct sce_module_segment){0x800000000ULL+i*0x100000+j*0x4000,
                                       0x1234+j,(j+1)&7};
  for(int j=0;j<20;j++) o->fingerprint[j]=i*32+j;
  TAILQ_INSERT_TAIL(&state.aspace->objs,o,link);
 }
}
int query(int h, void *out, int extended) {
 struct thread td={0};
 struct dynlib_get_info_args a={h,out};
 struct dynlib_get_info_ex_args b={h,extended,out};
 return extended?sys_dynlib_get_info_ex(&td,&b):sys_dynlib_get_info(&td,&a);
}
void faults(int in, int out) { fail_in=in; fail_out=out; }
void retire(void) { objects[2].unloaded=true; }
void path(const char *s) { strlcpy(objects[2].path,s,sizeof(objects[2].path)); }
int identity_handle(const char *s) {
 struct sce_obj *o=sce_find_module(&state,s); return o?o->handle:-1;
}
int clean(void) { return !allocations && !state.aspace->lock; }
int copied(void) { return outputs; }
"""


class ModuleInfo(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="sce-module-info-")
        cls.addClassCleanup(cls.tmp.cleanup)
        out = Path(cls.tmp.name)
        cc = os.environ.get("CC") or shutil.which("clang")
        if not cc:
            raise RuntimeError("host clang required (CC)")
        source = (SCE / "sce_dynlib_sys.c").read_text()
        handlers = source[source.index("static const char *\nsce_module_filename("):
                          source.index("/* 649 dynlib_get_obj_member")]
        module_lookup = source[source.index("static struct sce_obj *\nsce_find_module("):
                               source.index("/* Discover one object's direct dependencies")]
        source = (SCE / "sce_dynlib.c").read_text()
        lookup = source[source.index("struct sce_obj *\nsce_dynlib_find_handle("):
                        source.index("/* --- NID")]
        cfile = out / "module.c"
        cfile.write_text(SHIM + lookup + module_lookup + handlers + API)
        library = out / "module.so"
        subprocess.run([cc, "-shared", "-fPIC", "-O2", "-Wall", "-Wextra", "-Werror",
                        "-I", str(REPO / "kernel/sys"), str(cfile), "-o", str(library)],
                       check=True)
        cls.lib = ctypes.CDLL(str(library))
        cls.lib.query.argtypes = [ctypes.c_int, ctypes.c_void_p, ctypes.c_int]
        cls.lib.path.argtypes = [ctypes.c_char_p]
        cls.lib.identity_handle.argtypes = [ctypes.c_char_p]

    def setUp(self):
        self.lib.reset()

    def tearDown(self):
        self.assertTrue(self.lib.clean(), "allocation or lock leaked")

    @staticmethod
    def buffer(size=0x160):
        b = ctypes.create_string_buffer(b"\xa5" * 0x200, 0x200)
        struct.pack_into("<Q", b, 0, size)
        return b

    def test_full_bytes_match_extended_and_own_fingerprints(self):
        for i, h in enumerate((0, 8193, 17)):
            with self.subTest(handle=h):
                b, ex = self.buffer(), self.buffer(0x1a8)
                self.assertEqual(self.lib.query(h, b, 0), 0)
                self.assertEqual(self.lib.query(h, ex, 1), 0)
                want = (bytes(8) + ex.raw[8:0x108] + ex.raw[0x160:0x1a0]
                        + ex.raw[0x1a0:0x1a4] + bytes(i * 32 + j for j in range(20)))
                self.assertEqual(b.raw[:0x160], want)
                self.assertEqual(b.raw[0x160:], b"\xa5" * (0x200 - 0x160))

    def test_bad_size_and_handle_leave_entire_buffer_unchanged(self):
        for size in (0, 8, 0x158, 0x168, 0x1a8, 2**64 - 1):
            b = self.buffer(size)
            before = b.raw
            self.assertEqual(self.lib.query(0, b, 0), 22)
            self.assertEqual(b.raw, before)
        for handle in (-1, 0x7fffffff):
            b = self.buffer()
            before = b.raw
            self.assertEqual(self.lib.query(handle, b, 0), 3)
            self.assertEqual(b.raw, before)
        self.assertEqual(self.lib.copied(), 0)

    def test_filenames_are_independent_of_module_identity(self):
        for h, filename in ((0, b"eboot.bin"), (8193, b"libkernel_sys.sprx"),
                            (17, b"own-testmod.prx")):
            for flags in (0, 1, 2):
                with self.subTest(handle=h, flags=flags):
                    b = self.buffer(0x1a8 if flags else 0x160)
                    self.assertEqual(self.lib.query(h, b, flags), 0)
                    self.assertEqual(b.raw[8:0x108], filename.ljust(256, b"\0"))
        # A different filename must never replace the ELF identity used by DT_NEEDED.
        for path, filename in ((b"renamed.prx", b"renamed.prx"),
                               (b"/system/priv/lib/libSceRtc.sprx", b"libSceRtc.sprx"),
                               (b"./sce_module/alias.self.prx", b"alias.self.prx"),
                               (b"/app0/libc.prx", b"libc.prx")):
            self.lib.path(path)
            for flags in (0, 1, 2):
                b = self.buffer(0x1a8 if flags else 0x160)
                self.assertEqual(self.lib.query(17, b, flags), 0)
                self.assertEqual(b.raw[8:0x108], filename.ljust(256, b"\0"))
            self.assertEqual(self.lib.identity_handle(b"own-testmod"), 17)
            self.assertEqual(self.lib.identity_handle(filename), -1)
        self.lib.retire()
        self.assertEqual(self.lib.identity_handle(b"own-testmod"), -1)

    def test_retired_handle(self):
        self.lib.retire()
        b = self.buffer()
        before = b.raw
        self.assertEqual(self.lib.query(17, b, 0), 3)
        self.assertEqual(b.raw, before)

    def test_faults_and_validation_precedence(self):
        for h in (0, -1):
            for p in (None, ctypes.c_void_p(-1)):
                self.assertEqual(self.lib.query(h, p, 0), 14)
        self.assertEqual(self.lib.query(-1, self.buffer(0), 0), 22)
        b = self.buffer()
        before = b.raw
        self.lib.faults(1, 0)
        self.assertEqual(self.lib.query(0, b, 0), 14)
        self.assertEqual(b.raw, before)
        self.lib.faults(0, 1)
        self.assertEqual(self.lib.query(0, b, 0), 14)
        self.assertEqual(b.raw, before)
        # A real copyout may fault after writing a prefix; error is propagated.
        self.lib.faults(0, 2)
        self.assertEqual(self.lib.query(0, b, 0), 14)
        self.assertEqual(b.raw, bytes(8) + before[8:])

    def test_long_name_is_terminated_and_unused_segments_are_zero(self):
        self.lib.path(b"/app0/" + b"x" * 300)
        for flags in (0, 1, 2):
            b = self.buffer(0x1a8 if flags else 0x160)
            self.assertEqual(self.lib.query(17, b, flags), 0)
            self.assertEqual(b.raw[8:0x108], b"x" * 255 + b"\0")
            if not flags:
                self.assertEqual(b.raw[0x138:0x148], bytes(16))


if __name__ == "__main__":
    unittest.main()
