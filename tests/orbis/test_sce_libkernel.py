"""Execute production authinfo and imgact's dynamic exec block with VFS doubles.

No Sony code: the real policy walk feeds the real exec path selection. The
guest kernel_profile_test also checks mapping, startup and import binding.
"""
import ctypes as C
import errno
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

import test_sce_authinfo as A

SCE = Path(__file__).resolve().parents[2] / "kernel/sys/compat/sce"

LOADER = r"""
struct sce_obj { void *dynlib; unsigned long entry, text_start, text_end; };
enum sce_exec_role { SCE_ROLE_LIBKERNEL = 2 };
static struct sce_obj image, kernel;
static char path[128];
static int calls, load_error, load_role;
static struct thread *const exec_thread=&td;
#define uprintf(...) ((void)0)
static int sce_dynlib_load_path(struct thread *t, struct sce_proc *s,
 const char *p, bool title, enum sce_exec_role role, struct sce_obj **out) {
 if (!s->lock.locked || title != s->title) abort();
 calls++; strcpy(path, p); load_role=role;
 if (!load_error) *out=&kernel;
 return load_error;
}
SYSTEM_LOADER
int load(int dynamic, int error, int fail, int bad_entry) {
 struct sce_proc *sp=&self_state;
 struct thread *td=exec_thread;
 struct sce_obj *obj=&image, *libkernel=NULL;
 image.dynlib=dynamic ? &image : NULL;
 kernel=(struct sce_obj){NULL, bad_entry ? 20 : 10, 10, 20};
 calls=0; path[0]=0; load_error=fail; load_role=-1;
 sp->lock.locked=1;
 EXEC_BLOCK
 sp->lock.locked=0;
 return error;
}
void launch_word(const char *w) { strcpy(self_state.sandbox_word,w); }
const char *chosen(void) { return path; }
int attempts(void) { return calls; }
int role(void) { return load_role; }
"""


class LibkernelHarness:
    policy_text = A.POLICY

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-libkernel-")
        cls.addClassCleanup(cls.tmp.cleanup)
        directory = Path(cls.tmp.name)
        (directory / "policy.h").write_text(A.A.gen(A.A.load(cls.policy_text)))
        auth = re.sub(r"^#include .*$", "", (SCE / "sce_authinfo.c").read_text(), flags=re.M)
        imgact = (SCE / "imgact_sce.c").read_text()
        start = imgact.index("\t/* Dynamic format,")
        end = imgact.index("\n\tif (error == 0)\n\t\tentry =", start)
        block = imgact[start:end]
        constants = "\n".join(re.findall(r"^#define\s+SCE_LIBKERNEL(?:_SYS)?_PATH\s+.*$",
                                         (SCE / "sce_dynlib.h").read_text(), flags=re.M))
        source = "#include <stdio.h>\n" + A.SHIM.replace(
            "struct sce_proc {", "struct sce_proc { char sandbox_word[11];") + A.ARGS + auth + A.API
        loader = (SCE / "sce_dynlib_sys.c").read_text()
        loader = loader[loader.index("int\nsce_dynlib_load_system("):
                        loader.index("static struct sce_obj *\nsce_find_path")]

        (directory / "test.c").write_text(source + constants + "\n#define MAXPATHLEN 1024\n" +
                                          LOADER.replace("EXEC_BLOCK", block).replace("SYSTEM_LOADER", loader))
        cc = os.environ.get("CC") or shutil.which("clang")
        subprocess.run([cc, "-shared", "-fPIC", "-Wall", "-Wextra", "-Werror",
                        "-Wno-unused-parameter", "-I", str(SCE.parents[1]), "-I", str(directory),
                        str(directory / "test.c"), "-o", str(directory / "test.so")],
                       check=True, capture_output=True)
        cls.lib = C.CDLL(str(directory / "test.so"))
        cls.lib.reset.argtypes = [C.c_char_p]
        cls.lib.exec_path.argtypes = [C.c_char_p]
        cls.lib.node.argtypes = [C.c_char_p]
        cls.lib.mount_over.argtypes = [C.c_char_p]
        cls.lib.child.argtypes = [C.c_int, C.c_char_p, C.c_int]
        cls.lib.chosen.restype = C.c_char_p

    def profile(self, path):
        self.lib.reset(b"/")
        self.lib.exec_path(path)


class ExecLibkernel(LibkernelHarness, unittest.TestCase):
    def test_profile_selects_exec_root_independent_of_needed_and_budget_type(self):
        # The test policy deliberately gives ShellCore type 3, not 2.
        for path, name in ((b"/app0/eboot.bin", "libkernel"),
                           (b"/system/sys/SceSysCore.elf", "libkernel_sys"),
                           (b"/system/vsh/SceShellCore.elf", "libkernel_sys"),
                           (b"/system/sys/SceSysCore.elf2", "libkernel"),
                           (b"/tmp/SceSysCore.elf", "libkernel")):
            with self.subTest(path=path):
                self.profile(path)
                self.assertEqual(self.lib.load(1, 0, 0, 0), 0)
                self.assertEqual(self.lib.chosen().decode(), f"/system/common/lib/{name}.sprx")
                self.assertEqual(self.lib.attempts(), 1)
                self.assertEqual(self.lib.role(), 2)

    def test_firmware_word_selects_the_runtime_inside_the_sandbox_view(self):
        for path, runtime in ((b"/app0/eboot.bin", b"libkernel"),
                              (b"/system/sys/SceSysCore.elf", b"libkernel_sys")):
            self.profile(path)
            self.lib.launch_word(b"yqDfRmVrtg")
            self.assertEqual(self.lib.load(1, 0, 0, 0), 0)
            self.assertEqual(self.lib.chosen(), b"/yqDfRmVrtg/common/lib/" + runtime + b".sprx")

    def test_system_load_errors_do_not_fall_back_to_title(self):
        self.profile(b"/system/sys/SceSysCore.elf")
        for error in (errno.ENOENT, errno.EACCES, errno.ENOEXEC):
            self.assertEqual(self.lib.load(1, 0, error, 0), error)
            self.assertEqual(self.lib.attempts(), 1)
            self.assertEqual(self.lib.chosen(), b"/system/common/lib/libkernel_sys.sprx")
        self.assertEqual(self.lib.load(1, 0, 0, 1), errno.ENOEXEC)

    def test_static_exec_and_prior_failure_do_not_load_a_runtime(self):
        for path in (b"/app0/eboot.bin", b"/system/sys/SceSysCore.elf"):
            self.profile(path)
            for dynamic, error in ((0, 0), (1, errno.ENOEXEC)):
                self.assertEqual(self.lib.load(dynamic, error, 0, 0), error)
                self.assertEqual(self.lib.attempts(), 0)


class SystemServiceLibkernel(LibkernelHarness, unittest.TestCase):
    policy_text = (SCE.parents[3] / 'runtime/policies/authinfo.toml').read_text()

    def test_runtime_selection_after_mount_crosses_nullfs_view(self):
        for name, filename, runtime in ((b'system', b'SceSysCore.elf', b'libkernel_sys'),
                                        (b'system', b'unknown.elf', b'libkernel')):
            with self.subTest(filename=filename):
                self.lib.reset(b'/')
                jail = self.lib.mount_over(b'/jails/sony')
                self.lib.lower(jail, self.lib.node(b'/'))
                self.lib.set_root(jail)
                covered = self.lib.child(jail, name, 2)
                self.lib.lower(covered, self.lib.node(b'/' + name))
                filesystem = self.lib.mount_vnode(covered)
                exe = self.lib.child(self.lib.child(filesystem, b'sys', 2), filename, 1)
                self.lib.exec_vnode(exe)
                self.assertEqual(self.lib.load(1, 0, 0, 0), 0)
                self.assertEqual(self.lib.chosen(), b'/system/common/lib/' + runtime + b'.sprx')
                self.assertEqual(self.lib.held(), 0)

    def test_service_then_unknown_child_uses_its_own_exec_profile(self):
        self.profile(b'/system/sys/SceSysCore.elf')
        for path, runtime in ((b'/system/sys/fs_cleaner.elf', b'libkernel_sys'),
                              (b'/system_ex/app/NPXS20001/eboot.bin', b'libkernel_sys'),
                              (b'/system_ex/app/NPXS20002/eboot.bin', b'libkernel'),
                              (b'/system/sys/unknown-child.elf', b'libkernel'),
                              (b'/system/sys/fs_cleaner.elf.unknown', b'libkernel'),
                              (b'/app0/fs_cleaner.elf', b'libkernel')):
            with self.subTest(path=path):
                self.lib.exec_path(path)
                self.assertEqual(self.lib.load(1, 0, 0, 0), 0)
                self.assertEqual(self.lib.chosen(), b'/system/common/lib/' + runtime + b'.sprx')
                self.assertEqual(self.lib.attempts(), 1)


if __name__ == "__main__":
    unittest.main()
