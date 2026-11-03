"""Run the production policy, prison0 cache and candidate loader with VFS doubles."""
import ctypes
import errno
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib
import unittest
from unittest.mock import Mock

import build
from dynlib_oracle import Image
import run

REPO = Path(__file__).resolve().parents[2]

SHIM = r'''
#include <assert.h>
#include <stdbool.h>
#include <stdio.h>
#include <string.h>
#include <errno.h>
typedef unsigned int u_int;
#define nitems(a) (sizeof(a)/sizeof((a)[0]))
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define KASSERT(c, msg) assert(c)
#define LOG_ERR 1
#define LOG_WARNING 2
struct prison { int unused; };
static struct prison prison0, jail;
struct ucred { struct prison *cr_prison; };
struct proc { int p_pid; char p_comm[20]; };
struct thread { struct proc *td_proc; struct ucred *td_ucred; };
static struct proc proc = {42, "probe"};
static struct ucred cred = {&prison0};
static struct thread thread = {&proc, &cred}, *curthread=&thread;
struct sce_proc { int unused; };
struct sce_obj { bool vmlib; };
static struct sce_obj obj;
enum sce_exec_role { SCE_ROLE_MODULE };
#define VREG 1
#define MNT_NOEXEC 1
#define FREAD 1
#define LK_SHARED 1
#define LK_RETRY 2
#define LOOKUP 0
#define FOLLOW 0
#define LOCKLEAF 0
#define LOCKSHARED 0
#define UIO_SYSSPACE 0
struct mount { int mnt_flag; };
struct vnode { int v_type, refs, locked, opened, text, identity; struct mount *v_mount; };
static struct mount mount;
static struct vnode original, replacement, reroot_replacement;
static bool reroot;
struct sx { int held; };
static void sx_init(struct sx *lock,const char *name) { (void)name;lock->held=0; }
static void sx_destroy(struct sx *lock) { assert(!lock->held); }
static void sx_xlock(struct sx *lock) { assert(!lock->held && !original.locked);lock->held=1; }
static void sx_xunlock(struct sx *lock) { assert(lock->held);lock->held=0; }
#define sx_slock sx_xlock
#define sx_sunlock sx_xunlock
static int missing, loads, seen_replacement, lookups, successes, refusals;
struct nameidata { struct vnode *ni_vp; const char *path; };
#define NDINIT(nd, a,b,c,p) ((nd)->path=(p))
#define NDFREE_PNBUF(nd) ((void)(nd))
static void vref(struct vnode *vp) { assert(vp->refs>0); vp->refs++; }
static void vrele(struct vnode *vp) { assert(vp->refs>0); vp->refs--; }
static int vn_lock(struct vnode *vp, int flags) {
 (void)flags; assert(!vp->locked);
 if(vp==&replacement) assert(!original.refs && !original.locked && !original.text);
 vp->locked=1; return 0;
}
static void VOP_UNLOCK(struct vnode *vp) { assert(vp->locked); vp->locked=0; }
static void vput(struct vnode *vp) { VOP_UNLOCK(vp); vrele(vp); }
static int namei(struct nameidata *nd) {
 lookups++;
 if(!strcmp(nd->path,"/usr/lib/orbis/libSceNpTrophy.prx")) {
  assert(cred.cr_prison==&prison0); if(missing) return ENOENT;
  nd->ni_vp=reroot ? &reroot_replacement : &replacement;
 } else nd->ni_vp=&original;
 assert(!nd->ni_vp->locked); nd->ni_vp->locked=1; nd->ni_vp->refs++; return 0;
}
static int vn_open_vnode(struct vnode *vp,int flags,struct ucred *c,struct thread *td,void *x) {
 (void)flags;(void)c;(void)td;(void)x;assert(vp->locked);vp->opened++;return 0;
}
static void vn_close(struct vnode *vp,int flags,struct ucred *c,struct thread *td) {
 (void)flags;(void)c;(void)td;assert(!vp->locked && vp->opened>0);vp->opened--;vrele(vp);
}
static int VOP_SET_TEXT(struct vnode *vp) { assert(vp->locked && !vp->text);vp->text=1;return 0; }
static void VOP_UNSET_TEXT_CHECKED(struct vnode *vp) { assert(vp->locked && vp->text);vp->text=0; }
static int sce_dynlib_vnode_matches(struct thread *td,struct vnode *vp,const char *name) {
 (void)td;assert(vp->locked && vp->text && vp->opened);
 return !strcmp(name,"libSceNpTrophy") ? vp->identity : ENOENT;
}
static int sce_dynlib_load(struct thread *td,struct sce_proc *sp,struct vnode *vp,
 const char *path,enum sce_exec_role role,struct sce_obj **out) {
 (void)td;(void)sp;(void)role;assert(vp->locked && vp->text);
 assert(strstr(path,"libSceNpTrophy.sprx"));
 loads++;seen_replacement=vp==&replacement;*out=&obj;return 0;
}
static void host_log(int level,const char *fmt,...) {
 if(level==LOG_WARNING) { assert(!strcmp(fmt,"dynlib vmlib %s pid %d comm %s\n"));successes++; }
 else refusals++;
}
#define log host_log
typedef void *eventhandler_tag;
#define EVENTHANDLER_PRI_ANY 0
#define EVENTHANDLER_REGISTER(event,fn,arg,pri) ((void *)1)
#define EVENTHANDLER_DEREGISTER(event,tag) ((void)0)
'''

API = r'''
int decide(int title,const char *path,int identity,int available) {
 return sce_substitute_decide(title,path,identity,available);
}
int load_provider_case(int title,const char *path,int identity,int absent,int bad_replacement,int mutate,const char *provider) {
 struct sce_proc sp={0};struct sce_obj *out=NULL;
 original=(struct vnode){VREG,0,0,0,0,identity,&mount};
 replacement=(struct vnode){VREG,0,0,0,0,bad_replacement ? ENOENT : 0,&mount};
 reroot=false;obj.vmlib=false;missing=absent;loads=seen_replacement=lookups=successes=refusals=0;
 cred.cr_prison=&prison0;
 assert(sce_dynlib_substitute_load()==0);
 sce_substitute_mountroot(NULL);
 sce_substitute_mountroot(NULL); /* reroot retries even an absent/invalid replacement */
 /* Once the reference is cached, jailed loads must never resolve its path.
  * A mutated file is checked again under the loading text reference. */
 if(mutate) replacement.identity=ENOENT;
 cred.cr_prison=&jail;
 refusals=0;
 int result=sce_load_candidate(&thread,&sp,path,title,SCE_ROLE_MODULE,provider,&out);
 assert(lookups==3 && !original.refs && !original.locked && !original.opened && !original.text);
 assert(!replacement.locked && !replacement.opened && !replacement.text);
 assert(!seen_replacement || (obj.vmlib && successes==1));
 assert(!result || (!loads && !successes));
 sce_dynlib_substitute_unload();assert(!replacement.refs);
 return result;
}
int load_case(int title,const char *path,int identity,int absent,int bad_replacement,int mutate) {
 return load_provider_case(title,path,identity,absent,bad_replacement,mutate,NULL);
}
int refusal_count(void) { return refusals; }
void reroot_case(int absent,int wrong) {
 original=(struct vnode){VREG,0,0,0,0,0,&mount};
 replacement=(struct vnode){VREG,0,0,0,0,0,&mount};
 reroot_replacement=(struct vnode){VREG,0,0,0,0,wrong ? ENOENT : 0,&mount};
 cred.cr_prison=&prison0;reroot=false;missing=0;lookups=0;
 assert(sce_dynlib_substitute_load()==0);
 sce_substitute_mountroot(NULL);
 assert(sce_substitute_vnodes[0]==&replacement && replacement.refs==1);
 /* An active load's own reference survives cache replacement. */
 vref(&replacement);
 reroot=true;missing=absent;
 sce_substitute_mountroot(NULL);
 assert(lookups==2 && replacement.refs==1);
 assert(sce_substitute_vnodes[0]==(absent || wrong ? NULL : &reroot_replacement));
 assert(reroot_replacement.refs==(absent || wrong ? 0 : 1));
 /* A later root may supply a valid module again. */
 missing=0;reroot_replacement.identity=0;
 sce_substitute_mountroot(NULL);
 assert(lookups==3 && replacement.refs==1 && reroot_replacement.refs==1);
 vrele(&replacement);
 sce_dynlib_substitute_unload();assert(!replacement.refs && !reroot_replacement.refs);
}
int mapped_replacement(void) { return seen_replacement; }
int mapped_count(void) { return loads; }
'''


class Substitute(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="dynlib-substitute-")
        cls.addClassCleanup(cls.tmp.cleanup)
        source = (REPO / "kernel/sys/compat/sce/sce_dynlib_sys.c").read_text()
        source = source[source.index("/* Policy is compiled"):source.index("\nint\nsce_dynlib_load_path")]
        source = source.replace('#include "../../../../runtime/policies/dynlib-substitute.def"',
                                (REPO / "runtime/policies/dynlib-substitute.def").read_text())
        cfile = Path(cls.tmp.name, "test.c")
        cfile.write_text(SHIM + source + API)
        library = cfile.with_suffix(".so")
        subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-shared", "-fPIC",
                        "-Wall", "-Wextra", "-Werror", str(cfile), "-o", str(library)], check=True)
        cls.lib = ctypes.CDLL(str(library))
        cls.lib.decide.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_int]
        cls.lib.load_case.argtypes = [ctypes.c_int, ctypes.c_char_p, *([ctypes.c_int] * 4)]
        cls.lib.load_provider_case.argtypes = [*cls.lib.load_case.argtypes, ctypes.c_char_p]

    def test_decision(self):
        for title, path, identity, available, expected in (
                (1, b"/word/common/lib/libSceNpTrophy.sprx", 1, 1, 1),
                (0, b"/word/common/lib/libSceNpTrophy.sprx", 1, 0, 0),
                (1, b"/word/common/lib/libSceNpTrophy.prx", 1, 1, 0),
                (1, b"/word/libSceNpTrophy.sprx.extra", 1, 1, 0),
                (1, b"libSceNpTrophy.sprx", 0, 0, 0),
                (1, b"libSceNpTrophy.sprx", 1, 0, 2)):
            self.assertEqual(self.lib.decide(title, path, identity, available), expected)

    def test_original_provider_mismatch_does_not_attempt_substitution(self):
        for absent, wrong in ((0, 0), (1, 0), (0, 1)):
            self.assertEqual(self.lib.load_provider_case(1, b"libSceNpTrophy.sprx",
                0, absent, wrong, 0, b"otherProvider"), errno.ENOENT)
            self.assertEqual(self.lib.refusal_count(), 0)
            self.assertEqual(self.lib.mapped_count(), 0)
        self.assertEqual(self.lib.load_provider_case(1, b"libSceNpTrophy.sprx",
            0, 1, 0, 0, b"libSceNpTrophy"), errno.ENOEXEC)
        self.assertEqual(self.lib.refusal_count(), 1)

    def test_reroot_replaces_cache_and_releases_old_root_on_failure(self):
        for absent, wrong in ((0, 0), (1, 0), (0, 1)):
            self.lib.reroot_case(absent, wrong)

    def test_candidate_title_and_every_listed_system_profile(self):
        policy = tomllib.loads((REPO / "runtime/policies/authinfo.toml").read_text())
        for profile in ["title", *[row["path"] for row in policy["binary"]]]:
            with self.subTest(profile=profile):
                title = profile == "title"
                self.assertEqual(self.lib.load_case(title, b"/word/common/lib/libSceNpTrophy.sprx",
                                                   0, 0, 0, 0), 0)
                self.assertEqual(self.lib.mapped_replacement(), title)

    def test_missing_wrong_and_mutated_replacement_fail_closed(self):
        for absent, wrong, mutate in ((1, 0, 0), (0, 1, 0), (0, 0, 1)):
            self.assertEqual(self.lib.load_case(1, b"libSceNpTrophy.sprx", 0,
                                               absent, wrong, mutate), errno.ENOEXEC)
            self.assertEqual(self.lib.mapped_count(), 0)

    def test_identity_and_basename_mismatch_keep_original_even_without_replacement(self):
        for path, identity in ((b"libSceNpTrophy.sprx", errno.ENOENT),
                               (b"/other/libSceNpTrophy.sprx.other", 0)):
            self.assertEqual(self.lib.load_case(1, path, identity, 1, 0, 0), 0)
            self.assertEqual(self.lib.mapped_replacement(), 0)
            self.assertEqual(self.lib.mapped_count(), 1)


class GuestGate(unittest.TestCase):
    def test_complete_logs_refuse_firmware_and_unknown_vmlib_processes(self):
        fixture = "trophy-substitute: title pid 123 comm eboot.bin\n"
        for line, allowed, expected in (
                ("", set(), True),
                ("dynlib vmlib libSceNpTrophy pid 123 comm eboot.bin", {(123, "eboot.bin")}, True),
                ("Nov 3 12:00:00 vm kernel: dynlib vmlib libSceNpTrophy pid 123 comm eboot.bin",
                 {(123, "eboot.bin")}, True),
                ("dynlib vmlib libSceNpTrophy pid 456 comm eboot.bin", {(123, "eboot.bin")}, False),
                ("dynlib vmlib libSceNpTrophy pid 123 comm SceShellCore", {(123, "eboot.bin")}, False),
                ("dynlib vmlib libSceNpTrophy pid 123 comm eboot.bin", set(), False),
                ("dynlib vmlib libSceNpTrophy unavailable error 2", set(), False)):
            with self.subTest(line=line):
                runner = run.Run(None)
                runner.vmlib_fixture_processes = allowed
                run.check_vmlib_scope(runner, fixture + line)
                self.assertEqual(runner.results[-1][1], expected)

    def test_gate_requires_both_profiles_and_complete_guest_result(self):
        good = ("trophy-substitute: title pid 123 comm eboot.bin\n"
                "trophy-substitute: title replacement PASS\n"
                "trophy-substitute: system original PASS\n"
                "trophy-substitute: word sandbox load reuse unload reload and identity PASS\n"
                "trophy-substitute-rc=0\n")
        for output, expected in ((good, True), ("", False),
                                 (good.replace("system original PASS", "missing"), False),
                                 (good.replace("rc=0", "rc=1"), False),
                                 (good + "FAIL child\n", False)):
            runner = Mock()
            runner.selected = None
            runner.group.side_effect = lambda name: name == "dynlib_substitute"
            runner.sh.return_value = output
            run.guest_checks(runner, {})
            self.assertEqual(runner.check.call_args.args[1], expected)
            self.assertEqual(runner.sh.call_count, 1)
            self.assertTrue(runner.sh.call_args.kwargs["kernel"])
            self.assertEqual(runner.vmlib_fixture_processes, {(123, "eboot.bin")} if output else set())
        subprocess.run(["sh", "-n", str(REPO / "tests/orbis/trophy_substitute_guest.sh")], check=True)

    def test_selectable_group_and_probe(self):
        plan = run.make_plan({"self": {"refused": {}}})
        for selector in ("dynlib_substitute", "tests/orbis/dynlib/trophy_substitute.c"):
            self.assertEqual(run.select_groups([selector], plan, []), {"setup", "dynlib_substitute"})


class LauncherDiagnostics(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="trophy-launcher-")
        cls.addClassCleanup(cls.tmp.cleanup)
        mount = (REPO / "kernel/sys/compat/sce/sce_mount.c").read_text()
        policy = mount[mount.index("static bool\nsce_mount_sandbox("):
                       mount.index("/* Firmware content")]
        source = r'''
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <stdbool.h>
#include <string.h>
#define ORBIS_FREEBSD_TEST_H
typedef unsigned long u64;
typedef long i64;
static int failed, failures, ordinal, fault, forks;
static const char *mode;
static bool prepared;
struct fb_iovec { void *base; u64 len; };
static void out(const char *s) { fputs(s,stdout); }
static int success(i64 rc) { return !failed && rc>=0; }
static int error(i64 rc,int err) { return failed && rc==err; }
static int same(const void *a,const void *b,u64 n) { return !memcmp(a,b,n); }
static void check(int ok,const char *s) { assert(ok);printf("ok   %s\n",s); }
POLICY
static i64 syscall_double(int nr,i64 a,i64 b,i64 c) {
 (void)c;failed=0;ordinal++;printf("call %d nr %d\n",ordinal,nr);
 if(ordinal==fault) { failed=1;return 5; }
 switch(nr) {
 case 602:
  if(!a) strcpy((char *)b,!strcmp(mode,"word") ? "unexpected" : "");
  return 0;
 case 61:
  if(!prepared) { failed=1;return 1; }
  return 0;
 case 378: {
  const struct fb_iovec *iov=(const void *)a;
  assert(b==6 && !strcmp(iov[0].base,"fstype") && !strcmp(iov[1].base,"nullfs"));
  if(!sce_mount_sandbox(iov[3].base)) { failed=1;return 1; }
  return 0;
 }
 case 2:
  forks++;
  return !strcmp(mode,"child") || !strcmp(mode,"exec-return") ||
      (!strcmp(mode,"title-child") && forks==2) ? 0 : 123;
 case 600: prepared=true;return 0;
 case 12: return 0;
 case 59:
  if(!strcmp(mode,"exec-return")) return 0;
  failed=1;return 2;
 case 7:
  *(int *)b=!strcmp(mode,"wait-status") ? 9 : 0;
  return !strcmp(mode,"wait-pid") ? a+1 : a;
 case 22: return 0;
 default: abort();
 }
}
#define S(n,a,b,c) syscall_double(n,(i64)(a),(i64)(b),(i64)(c))
#define main launcher_main
#include "LAUNCHER"
#undef main
int main(int argc,char **argv) {
 assert(argc==3);mode=argv[1];fault=atoi(argv[2]);
 assert(!sce_mount_sandbox("/mnt/sandbox/trophy-subst/yqDfRmVrtg/common/lib"));
 return launcher_main();
}
'''.replace("POLICY", policy).replace("LAUNCHER", str(REPO / "tests/orbis/images/trophy_substitute.c"))
        cfile = Path(cls.tmp.name, "launcher.c")
        cfile.write_text(source)
        cls.exe = cfile.with_suffix("")
        subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-Wall", "-Wextra", "-Werror",
                        str(cfile), "-o", str(cls.exe)], check=True)

    def launch(self, mode="parent", fault=0):
        return subprocess.run([str(self.exe), mode, str(fault)], text=True, capture_output=True)

    def test_actual_mount_targets_pass_production_sandbox_policy(self):
        result = self.launch()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(result.stdout.count("trophy-owned-mount:"), 3)
        source = (REPO / "tests/orbis/images/trophy_substitute.c").read_text()
        root = re.search(r'const char \*root="([^"]+)"', source)[1]
        script = (REPO / "tests/orbis/trophy_substitute_guest.sh").read_text()
        self.assertIn("root=" + root + "\n", script)

    def test_every_launcher_syscall_failure_prints_step_call_rc_and_errno(self):
        for mode in ("parent", "child", "title-child"):
            normal = self.launch(mode)
            count = len(re.findall(r"^call \d+ nr \d+$", normal.stdout, re.M))
            self.assertGreater(count, 8)
            for fault in range(1, count+1):
                with self.subTest(mode=mode, fault=fault):
                    result = self.launch(mode, fault)
                    self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                    self.assertRegex(result.stdout, r"FAIL [^\n]+: [^\n]+ rc=5 errno=5\n")

    def test_unexpected_results_and_returned_exec_are_explained(self):
        for mode, expected in (("word", "initial word empty"),
                               ("wait-pid", "wait4(7) child pid"),
                               ("wait-status", "wait4(7) child status"),
                               ("exec-return", "execve(59) returned")):
            with self.subTest(mode=mode):
                result = self.launch(mode)
                self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                self.assertIn(expected, result.stdout)
                self.assertRegex(result.stdout, r"FAIL [^\n]+ rc=\d+ errno=0\n")


SDK = Path(os.environ.get("ORBSDK", "~/src/orbis-ports/orbsdk")).expanduser()


@unittest.skipUnless((SDK / "build/bin/llvm/bin/clang").is_file(), "orbsdk build required")
class GuestImages(unittest.TestCase):
    def test_independent_fixtures_and_mapped_metadata(self):
        recipe = (REPO / "tests/orbis/build.py").read_text()
        self.assertLess(recipe.index('manifest["dynlib"] = build_dynlib('),
                        recipe.index('build_sandbox_dynamic(a.orbsdk, dest, objdir)'))
        with tempfile.TemporaryDirectory(prefix="trophy-substitute-images-") as tmp:
            extra = Path(tmp, "extra")
            dest = extra / "root/orbis"
            dest.mkdir(parents=True)
            # Mirror build.py main: the gate's final staging must override the
            # real module, which the --vmlib-only dev-image path still supplies.
            build.build_dynlib(str(SDK), tmp, str(dest), str(Path(tmp, "obj")))
            replacement = extra / "usr/lib/orbis/libSceNpTrophy.prx"
            real = replacement.read_bytes()
            self.assertIsNotNone(Image(replacement).export("sceNpTrophyCreateContext"))
            build.build_sandbox_dynamic(str(SDK), dest, Path(tmp, "obj"))
            self.assertNotEqual(replacement.read_bytes(), real)
            images = [Image(extra / "system/common/lib/libSceNpTrophy.sprx"),
                      Image(extra / "usr/lib/orbis/libSceNpTrophy.prx"),
                      Image(dest / "dynlib/trophy-negative.sprx")]
            self.assertEqual([im.name for im in images], ["libSceNpTrophy", "libSceNpTrophy", "trophyOther"])
            code = []
            for image in images:
                tags = dict(image.tags)
                self.assertEqual(tags[12], image.export("_init"))
                self.assertEqual(tags[13], image.export("_fini"))
                self.assertFalse(any(t == 1 for t, _ in image.tags))  # no DT_NEEDED
                param = next(p for p in image.ph if p[0] == 0x61000002)
                self.assertTrue(any(p[3] <= param[3] and param[3]+param[6] <= p[3]+p[6]
                                    for p in image.loads))
                value = image.export("trophy_marker")
                segment = next(p for p in image.loads if p[3] <= value < p[3]+p[5])
                offset = segment[2]+value-segment[3]
                code.append(image.d[offset:offset+32])
            self.assertEqual(len(set(code)), 3)
            probe = Image(dest / "dynlib/trophy_substitute")
            self.assertEqual([probe.cstr(v) for t, v in probe.tags if t == 1], ["libkernel.prx"])
            driver = build.build_image(os.environ.get("CC") or shutil.which("clang"),
                                       shutil.which("ld.lld"), "trophy_substitute",
                                       [str(REPO / "tests/orbis/images" / name) for name in
                                        ("sce_crt.S", "trophy_substitute.c")], str(Path(tmp, "obj")))
            self.assertTrue(Path(driver).is_file())


if __name__ == "__main__":
    unittest.main()
