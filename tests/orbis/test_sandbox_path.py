"""Host execution of the production 585/602 handlers and our runtime path fixture.

Only copyin/copyout and the fixture's syscall boundary are replaced. No VM,
Sony image, console or network is needed.
"""
import ctypes as C
import errno
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
KERNEL_SHIM = r"""
#include <errno.h>
#include <stdint.h>
#include <stdbool.h>
#include <assert.h>
#include <string.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define SCE_SANDBOX_WORD_LEN 10
struct sx { int held; };
static void sx_slock(struct sx *s) { assert(!s->held); s->held=1; }
static void sx_sunlock(struct sx *s) { assert(s->held); s->held=0; }
#define sx_xlock sx_slock
#define sx_xunlock sx_sunlock
struct sce_proc { struct sx lock; bool title; char sandbox_word[11]; };
struct proc { struct sce_proc sp; };
struct ucred { int cr_uid; bool jailed; };
struct thread { long td_retval[2]; struct proc *td_proc; struct ucred *td_ucred; };
static struct proc process;
static struct ucred cred;
static struct sce_proc *sce_proc_get(struct proc *p) { return &p->sp; }
static bool jailed(struct ucred *c) { return c->jailed; }
struct orbis_is_in_sandbox_args { long dummy; };
struct orbis_randomized_path_args { const char *word; char *buf; size_t *len; };
static struct thread td;
static struct { uintptr_t p; size_t n; int write; } regions[8];
static int count, writes;
void clear_regions(void) { count=0; }
void reset(void) {
 count=0; writes=0; td.td_retval[0]=0xdead;
 memset(&process,0,sizeof(process)); process.sp.title=true;
 cred=(struct ucred){0,true}; td.td_proc=&process; td.td_ucred=&cred;
}
void profile(int title, int uid, int jail) {
 process.sp.title=title; cred.cr_uid=uid; cred.jailed=jail;
}
void allow(void *p, size_t n, int write) {
 regions[count].p=(uintptr_t)p; regions[count].n=n;
 regions[count++].write=write;
}
static int accessible(const void *ptr, size_t n, int write) {
 uintptr_t p=(uintptr_t)ptr;
 for (int i=0; i<count; i++) {
  if (p>=regions[i].p && p-regions[i].p<=regions[i].n &&
      n<=regions[i].n-(p-regions[i].p) && (!write || regions[i].write)) return 1;
 }
 return 0;
}
static int copyin(const void *p, void *d, size_t n) {
 if (!accessible(p,n,0)) return EFAULT;
 memcpy(d,p,n); return 0;
}
static int copyout(const void *p, void *d, size_t n) {
 if (!accessible(d,n,1)) return EFAULT;
 writes++; memcpy(d,p,n); return 0;
}
"""
KERNEL_SHIM += r"""
static int copyinstr(const char *p, char *d, size_t n, size_t *done) {
 for (size_t i=0; i<n; i++) {
  if (!accessible(p+i,1,0)) return EFAULT;
  d[i]=p[i];
  if (!d[i]) { *done=i+1; return 0; }
 }
 return ENAMETOOLONG;
}
"""
KERNEL_API = r"""
int sandbox_probe(void) { return sys_orbis_is_in_sandbox(&td, (void *)1); }
int word_probe(const char *word, char *buf, size_t *len) {
 struct orbis_randomized_path_args ap={word,buf,len};
 return sys_orbis_randomized_path(&td,&ap);
}
long retval(void) { return td.td_retval[0]; }
int copyouts(void) { return writes; }
"""
PATH_SHIM = r"""
#include <string.h>
static int flag, err585, err602, err594, calls602, calls594, abi;
static const char *random_word;
static char path[300];
static long path_call(long nr, long a, long b, long c, int *failed) {
 *failed=0;
 if (nr==585) { *failed=err585!=0; return err585 ? err585 : flag; }
 if (nr==602) {
  calls602++; abi=a==0 && *(unsigned long *)c==255;
  if (err602) { *failed=1; return err602; }
  strcpy((char *)b,random_word); return 0;
 }
 if (nr==594) {
  calls594++; strcpy(path,(const char *)a);
  if (err594) { *failed=1; return err594; }
  *(int *)c=2; return 0;
 }
 *failed=1; return 78;
}
"""
PATH_API = r"""
int load_probe(int sandboxed, int e585, int e602, int e594, const char *word) {
 flag=sandboxed; err585=e585; err602=e602; err594=e594; random_word=word;
 calls602=0; calls594=0; path[0]=0; abi=1;
 return testkernel_load_system_module();
}
const char *seen_path(void) { return path; }
int word_calls(void) { return calls602; }
int load_calls(void) { return calls594; }
int correct_abi(void) { return abi; }
"""


class SandboxPath(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-sandbox-")
        cls.addClassCleanup(cls.tmp.cleanup)
        cc = os.environ.get("CC") or shutil.which("clang")
        if not cc:
            raise RuntimeError("host clang required (CC)")
        handlers = (REPO / "kernel/sys/compat/orbis/orbis_misc.c").read_text()
        handlers = handlers[handlers.index("/*\n * Firmware launch word"):handlers.index("/*\n * S06 E1")]
        fixture = (REPO / "tests/orbis/dynlib/sandbox_path.c").read_text()
        fixture = fixture[fixture.index("int testkernel_load_system_module"):]
        for name, source in (("kernel", KERNEL_SHIM + handlers + KERNEL_API),
                             ("path", PATH_SHIM + fixture + PATH_API)):
            src, lib = (Path(cls.tmp.name) / (name + ext) for ext in (".c", ".so"))
            src.write_text(source)
            result = subprocess.run([cc, "-shared", "-fPIC", "-Wall", "-Wextra", "-Werror",
                                     str(src), "-o", str(lib)], capture_output=True, text=True)
            if result.returncode:
                raise RuntimeError(result.stderr)
            setattr(cls, name, C.CDLL(str(lib)))
        cls.kernel.allow.argtypes = [C.c_void_p, C.c_size_t, C.c_int]
        cls.kernel.word_probe.argtypes = [C.c_void_p, C.c_void_p, C.c_void_p]
        cls.kernel.retval.restype = C.c_long
        cls.path.load_probe.argtypes = [C.c_int, C.c_int, C.c_int, C.c_int, C.c_char_p]
        cls.path.seen_path.restype = C.c_char_p

    def setUp(self):
        self.kernel.reset()
        self.buf = (C.c_ubyte * 272)(*([0xa5] * 272))
        self.lengths = (C.c_size_t * 3)(0xfeedface, 64, 0xabcdef)
        self.lenptr = C.byref(self.lengths, C.sizeof(C.c_size_t))
        self.kernel.allow(self.buf, 272, 1)
        self.kernel.allow(self.lenptr, C.sizeof(C.c_size_t), 1)

    def test_flag_is_return_value_and_does_not_access_arguments(self):
        self.assertEqual(self.kernel.sandbox_probe(), 0)
        self.assertEqual(self.kernel.retval(), 0)
        self.assertEqual(self.kernel.copyouts(), 0)

    def test_empty_word_capacity_nul_and_untouched_tail(self):
        for capacity in (1, 64, 255, C.c_size_t(-1).value):
            with self.subTest(capacity=capacity):
                self.lengths[1] = capacity
                self.assertEqual(self.kernel.word_probe(0, self.buf, self.lenptr), 0)
                self.assertEqual(bytes(self.buf), b"\0" + b"\xa5" * 271)
                self.assertEqual(list(self.lengths), [0xfeedface, capacity, 0xabcdef])
                self.assertEqual(self.kernel.retval(), 0)

    def test_zero_capacity_and_mixed_arguments_do_not_write(self):
        for selector, capacity in ((0, 0), (1, 64), (-1, 64)):
            self.lengths[1] = capacity
            self.assertEqual(self.kernel.word_probe(selector, self.buf, self.lenptr), errno.EINVAL)
            self.assertEqual(bytes(self.buf), b"\xa5" * 272)
            self.assertEqual(self.lengths[1], capacity)
        self.assertEqual(self.kernel.copyouts(), 0)

    def test_faults_from_either_pointer(self):
        for pointer in (None, 1, C.c_void_p(-1)):
            self.assertEqual(self.kernel.word_probe(0, pointer, self.lenptr), errno.EFAULT)
            self.assertEqual(self.kernel.word_probe(0, self.buf, pointer), errno.EFAULT)
        self.assertEqual(self.kernel.copyouts(), 0)

    def test_length_requires_eight_readable_and_writable_bytes(self):
        for size, writable in ((0, 1), (4, 1), (7, 1), (8, 0)):
            with self.subTest(size=size, writable=writable):
                self.kernel.reset()
                self.kernel.allow(self.buf, 272, 1)
                self.kernel.allow(self.lenptr, size, writable)
                self.assertEqual(self.kernel.word_probe(0, self.buf, self.lenptr), errno.EFAULT)
                self.assertEqual(list(self.lengths), [0xfeedface, 64, 0xabcdef])

    def test_only_one_writable_buffer_byte_is_required(self):
        for size, writable, error in ((0, 1, errno.EFAULT), (1, 0, errno.EFAULT), (1, 1, 0)):
            self.kernel.reset()
            self.kernel.allow(self.buf, size, writable)
            self.kernel.allow(self.lenptr, 8, 1)
            self.assertEqual(self.kernel.word_probe(0, self.buf, self.lenptr), error)

    def set_word(self, word):
        data = C.create_string_buffer(word)
        self.kernel.allow(data, len(data), 0)
        return self.kernel.word_probe(data, None, None)

    def test_system_setter_and_getter_use_full_pointer(self):
        self.kernel.profile(0, 0, 1)
        self.assertEqual(self.set_word(b"yqDfRmVrtg"), 0)
        self.assertEqual(self.kernel.sandbox_probe(), 0)
        self.assertEqual(self.kernel.retval(), 1)
        for title in (0, 1):
            self.kernel.profile(title, 0, 1)
            self.assertEqual(self.kernel.word_probe(0, self.buf, self.lenptr), 0)
            self.assertEqual(bytes(self.buf), b"yqDfRmVrtg\0" + b"\xa5" * 261)
            self.assertEqual(self.lengths[1], 64)

    def test_setter_admission_before_pointer_access(self):
        for title, uid, jail in ((1, 0, 1), (0, 1, 1), (0, 0, 0)):
            self.kernel.profile(title, uid, jail)
            self.assertEqual(self.kernel.word_probe(1, None, None), errno.EPERM)
            self.kernel.sandbox_probe()
            self.assertEqual(self.kernel.retval(), 0)

    def test_invalid_setters_preserve_word(self):
        self.kernel.profile(0, 0, 1)
        self.assertEqual(self.set_word(b"012345azAZ"), 0)
        for word in (b"", b"a" * 9, b"a" * 11, b"a" * 255, b"../abcdefg",
                     b"/123456789", b"12345/7890", b"123456789_", b"123456789-",
                     b"123456789.", b"123456789 ", b"123456789\n", b"123456789\xff"):
            # Reuse a region slot for this call; state stays populated.
            data = C.create_string_buffer(word)
            self.kernel.allow(data, len(data), 0)
            self.assertEqual(self.kernel.word_probe(data, None, None), errno.EINVAL, word)
            self.kernel.clear_regions()
            self.kernel.allow(self.buf, 272, 1)
            self.kernel.allow(self.lenptr, 8, 1)
        self.assertEqual(self.kernel.word_probe(1, None, None), errno.EFAULT)
        self.assertEqual(self.kernel.word_probe(0, self.buf, self.lenptr), 0)
        self.assertEqual(bytes(self.buf)[:11], b"012345azAZ\0")
        self.kernel.sandbox_probe()
        self.assertEqual(self.kernel.retval(), 1)

    def test_nonempty_getter_capacity_is_bounded(self):
        self.kernel.profile(0, 0, 1)
        self.assertEqual(self.set_word(b"012345azAZ"), 0)
        for capacity in (0, 1, 10):
            self.lengths[1] = capacity
            self.assertEqual(self.kernel.word_probe(0, self.buf, self.lenptr), errno.EINVAL)
            self.assertEqual(bytes(self.buf), b"\xa5" * 272)
        self.lengths[1] = 11
        self.assertEqual(self.kernel.word_probe(0, self.buf, self.lenptr), 0)
        self.assertEqual(bytes(self.buf)[:11], b"012345azAZ\0")

    def test_unsandboxed_path_skips_602_and_loads_system_module(self):
        self.assertEqual(self.path.load_probe(0, 0, errno.ENOSYS, 0, b"unused"), 2)
        self.assertEqual(self.path.seen_path(), b"/system/common/lib/bootdep.sprx")
        self.assertEqual(self.path.word_calls(), 0)
        self.assertEqual(self.path.load_calls(), 1)

    def test_fixture_sandbox_branch_uses_three_argument_abi(self):
        self.assertEqual(self.path.load_probe(1, 0, 0, 0, b"random"), 2)
        self.assertEqual(self.path.seen_path(), b"/random/common/lib/bootdep.sprx")
        self.assertEqual(self.path.correct_abi(), 1)
        self.assertEqual(self.path.word_calls(), 1)

    def test_fixture_propagates_syscall_errors(self):
        for flag, e585, e602, e594, expected, loads in (
                (0, errno.ENOSYS, 0, 0, -errno.ENOSYS, 0),
                (1, 0, errno.EFAULT, 0, -errno.EFAULT, 0),
                (0, 0, 0, errno.ENOENT, -errno.ENOENT, 1)):
            self.assertEqual(self.path.load_probe(flag, e585, e602, e594, b"word"), expected)
            self.assertEqual(self.path.load_calls(), loads)


class FreeBSDCompilation(unittest.TestCase):
    def test_actual_handlers_and_generated_argument_layout(self):
        cc = os.environ.get("CC") or shutil.which("clang")
        freebsd = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()
        with tempfile.TemporaryDirectory(prefix="orbis-sandbox-headers-") as tmp:
            Path(tmp, "machine").symlink_to(freebsd / "sys/amd64/include")
            Path(tmp, "x86").symlink_to(freebsd / "sys/x86/include")
            subprocess.run(["awk", "-f", str(freebsd / "sys/tools/vnode_if.awk"),
                            str(freebsd / "sys/kern/vnode_if.src"), "-h", "-p", "-q"],
                           cwd=tmp, check=True, capture_output=True)
            command = [cc, "-target", "x86_64-unknown-freebsd15", "-ffreestanding",
                       "-fsyntax-only", "-std=gnu11", "-nostdinc", "-Wall", "-Wextra",
                       "-Werror", "-Wno-unused-parameter", "-D_KERNEL", "-DKLD_MODULE", "-I", tmp,
                       "-I", str(freebsd / "sys"), "-I", str(freebsd / "include"),
                       "-I", str(REPO / "kernel/sys")]
            result = subprocess.run([*command, str(REPO / "kernel/sys/compat/orbis/orbis_misc.c")],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            source = """
#include <sys/param.h>
#include <compat/orbis/orbis_proto.h>
_Static_assert(sizeof(size_t) == 8, "602 length word");
_Static_assert(sizeof(struct orbis_randomized_path_args) == 24, "602 three register slots");
_Static_assert(__offsetof(struct orbis_randomized_path_args, word) == 0, "602 rdi pointer");
_Static_assert(__offsetof(struct orbis_randomized_path_args, buf) == 8, "602 rsi");
_Static_assert(__offsetof(struct orbis_randomized_path_args, len) == 16, "602 rdx");
"""
            result = subprocess.run([*command, "-x", "c", "-"], input=source,
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
