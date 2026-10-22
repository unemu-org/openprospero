"""Host execution of the production DT_NEEDED search and graph walk.

The file loader is an in-memory fixture table; path construction, precedence,
ENOENT fallback and dependency discovery come from sce_dynlib_sys.c. No guest
or Sony code is executed. See also the bootdep variants in build_dynlib.
"""
import ctypes as C
import errno
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from dynlib_oracle import Image, nid

SCE = Path(__file__).resolve().parents[2] / "kernel/sys/compat/sce"

SHIM = r"""
#include <sys/types.h>
#include <sys/queue.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#define MAXPATHLEN 1024
#define SCE_DYNLIB_NAME_MAX 256
#define M_TEMP 0
#define M_WAITOK 0
#define nitems(a) (sizeof(a) / sizeof((a)[0]))
#define malloc(n, type, flags) malloc(n)
#define free(p, type) free(p)
struct thread { int unused; };
struct sce_libref { const char *name; };
struct sce_obj {
 TAILQ_ENTRY(sce_obj) link;
 const char *path;
 struct sce_libref module, needed[8];
 int nneeded;
 bool needed_skipped[8];
 const char *needed_files[8];
 int nneeded_files;
 bool unloaded, pending, needed_done;
};
struct sce_aspace { TAILQ_HEAD(, sce_obj) objs; };
struct sce_proc { struct sce_aspace *aspace; };
enum sce_exec_role { SCE_ROLE_MODULE };
static struct sce_aspace aspace;
static struct sce_proc sp = { .aspace=&aspace };
static struct sce_obj root;
static char needed_module[256], refusal_name[MAXPATHLEN];
static struct {
 struct sce_obj obj;
 char path[MAXPATHLEN], name[256], needed[256];
 int error;
} files[16];
static int nfiles, nprobes, nloaded, refused, missing;
static char probes[32][MAXPATHLEN], loaded[16][MAXPATHLEN];
static void sce_dynlib_refused(struct thread *td, const char *path, const char *why) {
 refused++; snprintf(refusal_name, sizeof(refusal_name), "%s", path);
}
static void sce_dynlib_missing(struct thread *td, const char *module, const char *file) { missing++; }
static void sce_unsupported(struct thread *td, const char *area, const char *fmt, ...) {}
static int sce_dynlib_load_path(struct thread *td, struct sce_proc *proc,
 const char *path, enum sce_exec_role role, struct sce_obj **objp) {
 if (nprobes >= 32 || role != SCE_ROLE_MODULE) abort();
 snprintf(probes[nprobes++], MAXPATHLEN, "%s", path);
 for (int i=0; i<nfiles; i++) {
  if (strcmp(files[i].path, path)) continue;
  if (files[i].error) return files[i].error;
  struct sce_obj *obj=&files[i].obj;
  obj->path=files[i].path; obj->module.name=files[i].name;
  obj->needed_files[0]=files[i].needed;
  obj->nneeded_files=files[i].needed[0] != '\0'; obj->pending=true;
  TAILQ_INSERT_TAIL(&proc->aspace->objs, obj, link);
  snprintf(loaded[nloaded++], MAXPATHLEN, "%s", path);
  *objp=obj;
  return 0;
 }
 return ENOENT;
}
"""

API = r"""
void reset(const char *path, const char *need) {
 memset(files, 0, sizeof(files)); memset(&root, 0, sizeof(root));
 nfiles=0; nprobes=0; nloaded=0; refused=0; missing=0;
 /* Python holds these strings until run_graph returns. */
 root.path=path; root.module.name="root"; root.needed_files[0]=need;
 root.nneeded_files=1; root.pending=true;
 strcpy(needed_module,"dep"); root.needed[0].name=needed_module; root.nneeded=1;
 TAILQ_INIT(&sp.aspace->objs); TAILQ_INSERT_TAIL(&sp.aspace->objs, &root, link);
}
void second_need(const char *need) { root.needed_files[1]=need; root.nneeded_files=2; }
void add_file(const char *path, const char *name, const char *need, int error) {
 if (nfiles >= 16) abort();
 snprintf(files[nfiles].path, MAXPATHLEN, "%s", path);
 snprintf(files[nfiles].name, 256, "%s", name);
 snprintf(files[nfiles].needed, 256, "%s", need);
 files[nfiles++].error=error;
}
int run_graph(void) { struct thread td={0}; return sce_load_graph(&td, &sp); }
int probe_count(void) { return nprobes; }
const char *probe_path(int i) { return probes[i]; }
int loaded_count(void) { return nloaded; }
const char *loaded_path(int i) { return loaded[i]; }
void need_module(const char *name) { snprintf(needed_module,sizeof(needed_module),"%s",name); }
int skipped(void) { return root.needed_skipped[0]; }
const char *refused_name(void) { return refusal_name; }
int failed_path_reused(void) {
 struct thread td={0}; struct sce_obj *p=&files[0].obj;
 p->path=files[0].path; p->module.name=files[0].name;
 p->pending=false; TAILQ_INSERT_TAIL(&sp.aspace->objs,p,link);
 return sce_load_graph(&td,&sp);
}
int root_done(void) { return root.needed_done; }
int misses(void) { return missing; }
int refusals(void) { return refused; }
"""


class NeededPaths(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="sce-needed-paths-")
        cls.addClassCleanup(cls.tmp.cleanup)
        cc = os.environ.get("CC") or shutil.which("clang")
        if not cc:
            raise RuntimeError("host clang required (CC)")
        source = (SCE / "sce_dynlib_sys.c").read_text()
        dirs = source[source.index("static const char *const sce_module_dirs[]"):
                      source.index("\nint\nsce_dynlib_load_path")]
        helpers = source[source.index("static struct sce_obj *\nsce_find_path"):
                         source.index("/* 599 dynlib_process_needed_and_relocate")]
        cfile = Path(cls.tmp.name) / "paths.c"
        cfile.write_text(SHIM + dirs + helpers + API)
        library = cfile.with_suffix(".so")
        subprocess.run([cc, "-shared", "-fPIC", "-O2", "-Wall", "-Wextra", "-Werror",
                        "-Wcast-qual", "-Wno-unused-parameter", str(cfile), "-o", str(library)], check=True)
        cls.lib = C.CDLL(str(library))
        cls.lib.reset.argtypes = [C.c_char_p, C.c_char_p]
        cls.lib.need_module.argtypes = [C.c_char_p]
        cls.lib.refused_name.restype = C.c_char_p
        cls.lib.second_need.argtypes = [C.c_char_p]
        cls.lib.add_file.argtypes = [C.c_char_p, C.c_char_p, C.c_char_p, C.c_int]
        for name in ("probe_path", "loaded_path"):
            getattr(cls.lib, name).argtypes = [C.c_int]
            getattr(cls.lib, name).restype = C.c_char_p

    def reset(self, path=b"/app0/eboot.bin", need=b"dep.prx"):
        self.inputs = path, need
        self.lib.reset(*self.inputs)

    def add(self, path, name=b"dep", need=b"", error=0):
        self.lib.add_file(path.encode(), name, need, error)

    def probes(self):
        return [self.lib.probe_path(i).decode() for i in range(self.lib.probe_count())]

    def loaded(self):
        return [self.lib.loaded_path(i).decode() for i in range(self.lib.loaded_count())]

    def test_each_directory_and_shadowing(self):
        paths = ["/app0/dep.prx", "/app0/sce_module/dep.prx",
                 "/system/common/lib/dep.sprx", "/system/priv/lib/dep.sprx"]
        # Leave a different fixture at every later path. The first one must win;
        # this includes common shadowing priv and a dependency present only in priv.
        for first in range(len(paths)):
            with self.subTest(first=paths[first]):
                self.reset()
                for path in paths[first:]:
                    self.add(path)
                self.assertEqual(self.lib.run_graph(), 0)
                self.assertEqual(self.probes(), paths[:first + 1])
                self.assertEqual(self.loaded(), [paths[first]])
                self.assertEqual(self.lib.root_done(), 1)

    def test_common_module_discovers_priv_only_dependency(self):
        self.reset(need=b"parent.prx")
        self.add("/system/common/lib/parent.sprx", b"parent", b"private_only.prx")
        self.add("/system/priv/lib/private_only.sprx", b"private_only")
        self.assertEqual(self.lib.run_graph(), 0)
        self.assertEqual(self.loaded(), ["/system/common/lib/parent.sprx",
                                        "/system/priv/lib/private_only.sprx"])
        self.assertEqual(self.probes()[-4:], [
            "/system/common/lib/private_only.prx",
            "/system/common/lib/sce_module/private_only.prx",
            "/system/common/lib/private_only.sprx",
            "/system/priv/lib/private_only.sprx"])
        # Completed graph discovery must not look up or load the files again.
        count = self.lib.probe_count()
        self.assertEqual(self.lib.run_graph(), 0)
        self.assertEqual(self.lib.probe_count(), count)

    def test_non_enoent_common_error_does_not_fall_through_to_priv(self):
        for error in (errno.EACCES, errno.EIO, errno.ENOEXEC):
            with self.subTest(error=error):
                self.reset()
                self.add("/system/common/lib/dep.sprx", error=error)
                self.add("/system/priv/lib/dep.sprx")
                self.assertEqual(self.lib.run_graph(), error)
                self.assertEqual(self.probes()[-1], "/system/common/lib/dep.sprx")
                self.assertEqual(self.loaded(), [])
                self.assertEqual(self.lib.root_done(), 0)

    def test_missing_dependency_exhausts_search(self):
        self.reset()
        self.assertEqual(self.lib.run_graph(), 0)
        self.assertEqual(self.probes(), ["/app0/dep.prx", "/app0/sce_module/dep.prx",
                                        "/system/common/lib/dep.sprx",
                                        "/system/priv/lib/dep.sprx"])
        self.assertEqual(self.lib.root_done(), 1)
        self.assertEqual(self.lib.skipped(), 1)
        self.assertEqual(self.lib.misses(), 1)
        count = self.lib.probe_count()
        self.assertEqual(self.lib.run_graph(), 0)
        self.assertEqual(self.lib.probe_count(), count)
        self.assertEqual(self.lib.misses(), 1)

    def test_enotdir_falls_through_and_can_be_skipped(self):
        self.reset()
        self.add("/app0/dep.prx", error=errno.ENOTDIR)
        self.add("/system/common/lib/dep.sprx")
        self.assertEqual(self.lib.run_graph(), 0)
        self.assertEqual(self.loaded(), ["/system/common/lib/dep.sprx"])
        self.assertEqual(self.lib.skipped(), 0)
        self.reset()
        for path in ("/app0/dep.prx", "/app0/sce_module/dep.prx",
                     "/system/common/lib/dep.sprx", "/system/priv/lib/dep.sprx"):
            self.add(path, error=errno.ENOTDIR)
        self.assertEqual(self.lib.run_graph(), 0)
        self.assertEqual(self.lib.skipped(), 1)

    def test_unmatched_module_name_is_not_recorded_as_skipped(self):
        self.reset()
        self.lib.need_module(b"different_identity")
        self.assertEqual(self.lib.run_graph(), 0)
        self.assertEqual(self.lib.skipped(), 0)

    def test_unrelocated_provider_reused_by_path_is_not_a_skipped_need(self):
        self.reset()
        self.add("/app0/dep.prx")
        self.assertEqual(self.lib.failed_path_reused(), 0)
        self.assertEqual(self.lib.skipped(), 0)
        self.assertEqual(self.loaded(), [])
        self.assertEqual(self.probes(), [])

    def test_missing_need_does_not_hide_later_file_or_error(self):
        for error in (0, errno.EACCES, errno.EIO, errno.ENOEXEC):
            with self.subTest(error=error):
                self.reset(need=b"absent.prx")
                self.lib.second_need(b"present.prx")
                self.add("/app0/present.prx", b"present", error=error)
                self.assertEqual(self.lib.run_graph(), error)
                self.assertEqual(self.lib.misses(), 1)
                self.assertEqual(self.probes()[-1], "/app0/present.prx")
                self.assertEqual(self.lib.root_done(), error == 0)

    def test_long_filename_and_truncated_path_are_errors(self):
        self.reset(need=b"x" * 256)
        self.assertEqual(self.lib.run_graph(), errno.ENAMETOOLONG)
        self.assertEqual(self.lib.misses(), 0)
        self.assertEqual(self.lib.refusals(), 1)
        self.assertEqual(self.lib.refused_name(), b"x" * 256)
        self.reset(path=b"/" + b"x" * 1018 + b"/exec")
        self.assertEqual(self.lib.run_graph(), errno.ENAMETOOLONG)
        self.assertEqual(self.probes(), [])
        self.assertEqual(self.lib.refusals(), 1)
        self.assertEqual(self.lib.refused_name(), b"dep.prx")

    def test_filename_case_and_version_are_preserved(self):
        for filename, identity in ((b"libSceSsl2", b"libSceSsl"),
                                   (b"libSceJson2", b"libSceJson"),
                                   (b"libSceLibreSsl", b"libSceLibreSSL")):
            with self.subTest(filename=filename):
                self.reset(need=filename + b".prx")
                right = "/system/common/lib/" + filename.decode() + ".sprx"
                self.add(right, identity)
                self.add("/app0/" + identity.decode() + ".prx", identity)
                self.assertEqual(self.lib.run_graph(), 0)
                self.assertEqual(self.loaded(), [right])

    def test_two_files_with_same_module_identity_both_load(self):
        self.reset(need=b"manager.prx")
        self.add("/app0/manager.prx", b"manager", b"sns.prx")
        self.add("/app0/sns.prx", b"manager")
        self.assertEqual(self.lib.run_graph(), 0)
        self.assertEqual(self.loaded(), ["/app0/manager.prx", "/app0/sns.prx"])

    def test_cycle_reuses_path(self):
        self.reset(need=b"dep.prx")
        self.add("/app0/dep.prx", b"dep", b"dep.prx")
        self.assertEqual(self.lib.run_graph(), 0)
        self.assertEqual(self.loaded(), ["/app0/dep.prx"])

    def test_libkernel_variant_reused_by_identity(self):
        self.reset(need=b"runtime.prx")
        self.add("/app0/runtime.prx", b"libkernel", b"libkernel.prx")
        self.assertEqual(self.lib.run_graph(), 0)
        self.assertEqual(self.loaded(), ["/app0/runtime.prx"])

    def test_sprx_suffix_is_not_duplicated(self):
        self.reset(need=b"dep.sprx")
        self.add("/system/priv/lib/dep.sprx")
        self.assertEqual(self.lib.run_graph(), 0)
        self.assertEqual(self.loaded(), ["/system/priv/lib/dep.sprx"])

    def test_path_names_remain_refused(self):
        for name in (b"", b"../dep", b"/system/priv/lib/dep", b"has..dots"):
            with self.subTest(name=name):
                self.reset(need=name)
                self.assertEqual(self.lib.run_graph(), errno.ENOEXEC)
                self.assertEqual(self.lib.refusals(), 1)
                self.assertEqual(self.probes(), [])


@unittest.skipUnless(os.environ.get("M2_FIXTURE_DIR"), "set M2_FIXTURE_DIR after build_dynlib")
class OwnFixtures(unittest.TestCase):
    def test_bootdep_shadow_has_same_identity_and_exports_but_different_code(self):
        directory = Path(os.environ["M2_FIXTURE_DIR"])
        system = directory.parents[2] / "system"
        common = Image(system / "common/lib/bootdep.sprx")
        private = Image(system / "priv/lib/bootdep.sprx")
        kernel = Image(system / "common/lib/libkernel.sprx")
        probe = Image(directory / "priv_needed_test")
        self.assertEqual(common.name, "bootdep")
        self.assertEqual(private.name, common.name)
        self.assertIn("bootdep", [kernel.cstr(v & 0xffffffff)
                                  for t, v in kernel.tags if t == 0x6100000f])
        self.assertEqual([probe.cstr(v & 0xffffffff)
                          for t, v in probe.tags if t == 0x6100000f], ["libkernel"])
        for image in (common, private):
            for name in ("bootdep_cookie", "bootdep_value"):
                self.assertTrue(any(s.startswith(nid(name) + "#") and section
                                    for s, section, _ in image.syms))
        def value_code(image):
            address = image.export("bootdep_value")
            segment = next(p for p in image.loads if p[3] <= address < p[3] + p[5])
            offset = segment[2] + address - segment[3]
            return image.d[offset:offset + 16]
        self.assertNotEqual(value_code(common), value_code(private))
        self.assertFalse((directory / "bootdep.prx").exists())
        self.assertFalse((directory / "sce_module/bootdep.prx").exists())


if __name__ == "__main__":
    unittest.main()
