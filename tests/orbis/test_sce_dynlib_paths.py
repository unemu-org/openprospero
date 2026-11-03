"""Host execution of the production DT_NEEDED search and graph walk.

The file loader is an in-memory fixture table; path construction, precedence,
ENOENT fallback and dependency discovery come from sce_dynlib_sys.c. No guest
or Sony code is executed. See also the bootdep variants in build_dynlib.
"""
import ctypes as C
import errno
import os
import re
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
#define LOG_WARNING 1
#define log(...) ((void)0)
struct proc { int p_pid; };
#define M_WAITOK 0
#define nitems(a) (sizeof(a) / sizeof((a)[0]))
#define malloc(n, type, flags) malloc(n)
#define free(p, type) free(p)
struct thread { struct proc *td_proc; };
struct sce_libref { const char *name; };
struct sce_obj {
 TAILQ_ENTRY(sce_obj) link;
 const char *path;
 struct sce_libref module, needed[8];
 int nneeded, refs;
 bool needed_skipped[8];
 const char *needed_files[8];
 int nneeded_files;
 bool unloaded, pending, needed_done, is_exec;
};
struct sce_aspace { TAILQ_HEAD(, sce_obj) objs; };
struct sce_proc { struct sce_aspace *aspace; };
enum sce_exec_role { SCE_ROLE_MODULE };
static struct sce_aspace aspace;
static struct sce_proc sp = { .aspace=&aspace };
static struct sce_obj root;
static char word[11];
static char needed_module[256], refusal_name[MAXPATHLEN];
static struct {
 struct sce_obj obj;
 char path[MAXPATHLEN], name[256], needed[256];
 int error;
} files[16];
static int nfiles, nprobes, nloaded, refused, missing;
static bool require_data;
static bool reuse_runtime;
static char probes[32][MAXPATHLEN], loaded[16][MAXPATHLEN];
static void sce_dynlib_refused(struct thread *td, const char *path, const char *why) {
 refused++; snprintf(refusal_name, sizeof(refusal_name), "%s", path);
}
static void sce_dynlib_missing(struct thread *td, const char *module, const char *file) { missing++; }
static void sce_unsupported(struct thread *td, const char *area, const char *fmt, ...) {}
static void sce_dynlib_escape(char *d,size_t n,const char *s,size_t l) { snprintf(d,n,"%s",s); }
static int sce_dynlib_data_need(struct sce_proc *s,struct sce_obj *o,const char **n) {
 if(!require_data)return ENOENT;struct sce_obj *p;
 TAILQ_FOREACH(p,&s->aspace->objs,link) if(!strcmp(p->module.name,needed_module))return ENOENT;
 *n=needed_module;return 0;
}
static int sce_dynlib_load_path(struct thread *td, struct sce_proc *proc,
 const char *path, bool title, enum sce_exec_role role, struct sce_obj **objp) {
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
static int sce_load_candidate(struct thread *t,struct sce_proc *s,const char *p,bool title,enum sce_exec_role r,const char *n,struct sce_obj **o) {
 for(int i=0;i<nfiles;i++) if(!strcmp(files[i].path,p)) {
  if(files[i].error)return files[i].error;
  if(strcmp(files[i].name,n))return ENOENT;
  if(reuse_runtime) { root.refs++;*o=&root;return 0; }
  return sce_dynlib_load_path(t,s,p,title,r,o);
 }
 return ENOENT;
}
"""

API = r"""
void reset(const char *path, const char *need) {
 memset(files, 0, sizeof(files)); memset(&root, 0, sizeof(root));
 word[0]=0;
 nfiles=0; nprobes=0; nloaded=0; refused=0; missing=0; require_data=false; reuse_runtime=false;
 /* Python holds these strings until run_graph returns. */
 root.path=path; root.module.name="root"; root.needed_files[0]=need;
 root.nneeded_files=1; root.pending=true; root.is_exec=true;
 strcpy(needed_module,"dep"); root.needed[0].name=needed_module; root.nneeded=1;
 TAILQ_INIT(&sp.aspace->objs); TAILQ_INSERT_TAIL(&sp.aspace->objs, &root, link);
}
void root_is_module(void) { root.is_exec=false; }
void data_need(void) { require_data=true; }
void runtime_alias(void) { reuse_runtime=true; }
int root_refs(void) { return root.refs; }
void second_need(const char *need) { root.needed_files[1]=need; root.nneeded_files=2; }
void third_need(const char *need) { root.needed_files[2]=need; root.nneeded_files=3; }
void add_file(const char *path, const char *name, const char *need, int error) {
 if (nfiles >= 16) abort();
 snprintf(files[nfiles].path, MAXPATHLEN, "%s", path);
 snprintf(files[nfiles].name, 256, "%s", name);
 snprintf(files[nfiles].needed, 256, "%s", need);
 files[nfiles++].error=error;
}
int run_bootstrap(void) { struct thread td={0}; return sce_load_bootstrap(&td,&sp,word,true); }
int run_graph(void) { struct thread td={0}; return sce_load_graph(&td, &sp,word,true); }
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
 return sce_load_graph(&td,&sp,word,true);
}
void set_word(const char *w) { snprintf(word,sizeof(word),"%s",w); }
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
        dirs = source[source.index("enum sce_eager_stage"):source.index("/* Policy is compiled")]
        policy = (SCE.parents[3] / "runtime/policies/dynlib-eager.def").read_text()
        dirs = dirs.replace('#include "../../../../runtime/policies/dynlib-eager.def"', policy)
        helpers = source[source.index("/* Kernel-selected library roots"):
                         source.index("/* 599 dynlib_process_needed_and_relocate")]
        cfile = Path(cls.tmp.name) / "paths.c"
        cfile.write_text(SHIM + dirs + helpers + API)
        library = cfile.with_suffix(".so")
        subprocess.run([cc, "-shared", "-fPIC", "-O2", "-Wall", "-Wextra", "-Werror",
                        "-Wcast-qual", "-Wno-unused-parameter", "-Wno-unused-function", str(cfile), "-o", str(library)], check=True)
        cls.lib = C.CDLL(str(library))
        cls.lib.reset.argtypes = [C.c_char_p, C.c_char_p]
        cls.lib.need_module.argtypes = [C.c_char_p]
        cls.lib.refused_name.restype = C.c_char_p
        cls.lib.second_need.argtypes = [C.c_char_p]
        cls.lib.third_need.argtypes = [C.c_char_p]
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

    def test_dt_needed_never_discovers_even_existing_or_unreadable_files(self):
        for error in (0, errno.EACCES, errno.EIO, errno.ENOEXEC):
            self.reset()
            self.add("/app0/dep.prx", error=error)
            self.assertEqual(self.lib.run_graph(), 0)
            self.assertEqual(self.probes(), [])
            self.assertEqual(self.loaded(), [])
            self.assertEqual(self.lib.root_done(), 1)

    def test_reused_runtime_alias_does_not_loop_or_retain_extra_reference(self):
        self.reset()
        self.lib.data_need()
        self.lib.runtime_alias()
        self.add("/app0/dep.prx")
        self.assertEqual(self.lib.run_graph(), 0)  # relocation will diagnose the missing DATA
        self.assertEqual(self.loaded(), [])
        self.assertEqual(self.lib.root_refs(), 0)
        self.assertEqual(self.lib.root_done(), 1)

    def test_bootstrap_matches_the_single_policy_table_and_does_not_walk_dependencies(self):
        self.reset()
        self.add("/system/common/lib/libSceLibcInternal.sprx", b"libSceLibcInternal", b"lazy-child.prx")
        self.add("/system/common/lib/libSceSysmodule.sprx", b"libSceSysmodule")
        self.add("/system/common/lib/lazy-child.sprx", b"lazy-child")
        self.assertEqual(self.lib.run_bootstrap(), 0)
        self.assertEqual(self.loaded(), ["/system/common/lib/libSceLibcInternal.sprx",
                                        "/system/common/lib/libSceSysmodule.sprx"])
        self.assertEqual(self.lib.run_bootstrap(), 0)
        self.assertEqual(self.lib.loaded_count(), 2)

    def test_data_alias_preview_does_not_map_unrelated_lazy_provider(self):
        self.reset(need=b"unrelated.prx")
        self.lib.second_need(b"alias.prx")
        self.add("/app0/unrelated.prx", b"different-provider")
        self.add("/app0/alias.prx", b"dep")
        self.lib.data_need()
        self.assertEqual(self.lib.run_graph(), 0)
        self.assertEqual(self.loaded(), ["/app0/alias.prx"])

    def test_data_candidate_access_error_is_not_hidden(self):
        self.reset()
        self.add("/app0/dep.prx", b"dep", error=errno.EACCES)
        self.lib.data_need()
        self.assertEqual(self.lib.run_graph(), errno.EACCES)
        self.assertEqual(self.loaded(), [])

    def test_alias_search_keeps_errors_but_accepts_later_provider(self):
        for valid in (False, True):
            self.reset(need=b"unreadable.prx")
            self.lib.second_need(b"malformed.prx")
            self.lib.third_need(b"alias.prx")
            self.add("/app0/unreadable.prx", error=errno.EACCES)
            self.add("/app0/malformed.prx", error=errno.ENOEXEC)
            if valid:
                self.add("/app0/alias.prx", b"dep")
            self.lib.data_need()
            self.assertEqual(self.lib.run_graph(), 0 if valid else errno.EACCES)
            self.assertEqual(self.loaded(), ["/app0/alias.prx"] if valid else [])

    def test_promoted_policy_is_generic_and_requires_declared_dependency(self):
        policy = (SCE.parents[3] / "runtime/policies/dynlib-eager.def").read_text()
        rows = re.findall(r'SCE_EAGER\(EXEC_NEEDED, "([^"]+)", "([^"]+)", "([^"]+)"\)', policy)
        self.assertLessEqual(len(rows), 8)
        for name, path, evidence in rows:
            self.assertIn("promoted: lazy-miss", evidence)
            self.reset(need=(name+".prx").encode())
            self.add(path, name.encode())
            self.assertEqual(self.lib.run_graph(), 0)
            self.assertEqual(self.loaded(), [path])
            self.reset(need=(name+".prx").encode())
            self.lib.root_is_module()
            self.add(path, name.encode())
            self.assertEqual(self.lib.run_graph(), 0)
            self.assertEqual(self.loaded(), [])
            self.reset(need=b"unrelated.prx")
            self.add(path, name.encode())
            self.assertEqual(self.lib.run_graph(), 0)
            self.assertEqual(self.loaded(), [])

    def test_firmware_word_bootstrap_and_data_roots(self):
        self.reset()
        self.lib.set_word(b"yqDfRmVrtg")
        for name in ("libSceLibcInternal", "libSceSysmodule"):
            self.add("/yqDfRmVrtg/common/lib/" + name + ".sprx", name.encode())
        self.assertEqual(self.lib.run_bootstrap(), 0)
        self.assertTrue(all(p.startswith("/yqDfRmVrtg/common/lib/") for p in self.loaded()))
        for directory in ("common", "priv"):
            self.reset()
            self.lib.set_word(b"yqDfRmVrtg")
            self.lib.data_need()
            self.add("/yqDfRmVrtg/" + directory + "/lib/dep.sprx")
            self.assertEqual(self.lib.run_graph(), 0)
            self.assertEqual(self.loaded(), ["/yqDfRmVrtg/" + directory + "/lib/dep.sprx"])

    def test_firmware_word_promoted_library_uses_same_policy(self):
        policy = (SCE.parents[3] / "runtime/policies/dynlib-eager.def").read_text()
        for name, path in re.findall(r'SCE_EAGER\(EXEC_NEEDED, "([^"]+)", "([^"]+)"', policy):
            self.reset(need=(name + ".prx").encode())
            self.lib.set_word(b"yqDfRmVrtg")
            expected = path.replace("/system/", "/yqDfRmVrtg/", 1)
            self.add(expected, name.encode())
            self.assertEqual(self.lib.run_graph(), 0)
            self.assertEqual(self.loaded(), [expected])

    def test_bootstrap_error_is_not_silently_skipped(self):
        self.reset()
        self.add("/system/common/lib/libSceLibcInternal.sprx", b"libSceLibcInternal", error=errno.EACCES)
        self.assertEqual(self.lib.run_bootstrap(), errno.EACCES)
        self.assertEqual(self.loaded(), [])

    def test_filename_validation_even_when_not_discovered(self):
        for name in (b"", b"../dep", b"/system/priv/lib/dep", b"has..dots", b"x"*256):
            self.reset(need=name)
            self.assertEqual(self.lib.run_graph(), errno.ENOEXEC)
            self.assertEqual(self.lib.refusals(), 1)
            self.assertEqual(self.probes(), [])

    def test_repeated_validation_does_not_change_membership(self):
        self.reset(need=b"libkernel.prx")
        self.assertEqual(self.lib.run_graph(), 0)
        self.assertEqual(self.lib.run_graph(), 0)
        self.assertEqual(self.loaded(), [])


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
