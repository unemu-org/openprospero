"""Production preparation/state on host; native confinement is tested in the VM."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib
import unittest

import build
import run
from test_metadbg import KERNEL_WARNINGS

REPO = Path(__file__).resolve().parents[2]
FREEBSD = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()

SHIM = r'''
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <sys/types.h>
#define MAXPATHLEN 1024
#define M_TEMP 0
#define M_WAITOK 0
#define M_ZERO 0
#define malloc(n, ...) calloc(1,n)
#define free(p, ...) (free)(p)
#define FOLLOW 1
#define LOCKLEAF 2
#define LOCKSHARED 4
#define LOOKUP 0
#define UIO_SYSSPACE 0
#define UIO_READ 0
#define IO_NODELOCKED 0
#define NOCRED NULL
#define VREAD 1
#define VEXEC 2
#define VREG 1
#define VDIR 2
struct sx { int held; };
static void sx_slock(struct sx *s) { assert(!s->held); s->held=1; }
static void sx_sunlock(struct sx *s) { assert(s->held); s->held=0; }
#define sx_xlock sx_slock
#define sx_xunlock sx_sunlock
struct sce_proc { struct sx lock; bool title; char sandbox_path[MAXPATHLEN]; };
struct proc { struct sce_proc sp; };
struct ucred { int cr_uid; bool jailed; };
struct thread { struct proc *td_proc; struct ucred *td_ucred; long td_retval[2]; };
static struct sce_proc *sce_proc_get(struct proc *p) { return &p->sp; }
static bool jailed(struct ucred *c) { return c->jailed; }
static void sce_unsupported(struct thread *td, const char *op, const char *fmt, ...)
{ (void)td; (void)op; (void)fmt; }
struct orbis_sandbox_path_args { const char *path; };
struct orbis_chroot_args { char *path; };
struct chroot_args { char *path; };
static int copycalls, lookups, accesses, reads, releases, native_calls;
static int copyinstr(const char *p, char *out, size_t n, void *len)
{
    (void)len; copycalls++;
    if ((uintptr_t)p<=1) return EFAULT;
    if (strlen(p)>=n) return ENAMETOOLONG;
    strcpy(out,p); return 0;
}
static char *host_strchrnul(const char *s, int c)
{ while (*s && *s!=c) s++; return (char *)s; }
#define strchrnul host_strchrnul
struct vnode { int v_type; };
static struct vnode vnode;
struct nameidata { const char *path; struct vnode *ni_vp; };
#define NDINIT(nd,op,flags,space,p) ((nd)->path=(p))
#define NDFREE_PNBUF(nd) ((void)(nd))
static int lookup_error, access_error, read_error, short_read, native_error;
static uint32_t file_magic=0x464c457f;
static int namei(struct nameidata *nd)
{ lookups++; nd->ni_vp=&vnode; return lookup_error; }
static int VOP_ACCESS(struct vnode *vp, int mode, struct ucred *cred, struct thread *td)
{ assert(vp==&vnode && mode==(VREAD|VEXEC) && cred==td->td_ucred); accesses++; return access_error; }
static int vn_rdwr(int op, struct vnode *vp, void *buf, size_t size, int offset,
    int space, int flags, struct ucred *cred, void *nocred, ssize_t *resid, struct thread *td)
{
    (void)op; (void)space; (void)flags; (void)nocred;
    assert(vp==&vnode && size==4 && !offset && cred==td->td_ucred);
    reads++; memcpy(buf,&file_magic,4); *resid=short_read; return read_error;
}
static void vput(struct vnode *vp) { assert(vp==&vnode); releases++; }
static char *seen_native;
static int sys_chroot(struct thread *td, struct chroot_args *ap)
{ assert(!td->td_proc->sp.lock.held); native_calls++; seen_native=ap->path; return native_error; }
'''

EXERCISE = r'''
int main(void)
{
    struct proc p={0}; struct ucred cred={0,true}; struct thread td={&p,&cred,{99,0}};
    struct orbis_sandbox_path_args a={"/system_ex/app/NPXS20001/eboot.bin"};
    struct orbis_chroot_args root={"/mnt/sandbox/NPXS20001_000"};
    vnode.v_type=VREG;
    assert(sys_orbis_chroot(&td,&root)==EPERM && !native_calls);
    p.sp.title=true; a.path=(void *)1;
    assert(sys_orbis_sandbox_path(&td,&a)==EPERM && !copycalls);
    p.sp.title=false; cred.jailed=false;
    assert(sys_orbis_sandbox_path(&td,&a)==EPERM && !copycalls);
    cred.jailed=true; cred.cr_uid=1;
    assert(sys_orbis_sandbox_path(&td,&a)==EPERM && !copycalls);
    cred.cr_uid=0;
    assert(sys_orbis_sandbox_path(&td,&a)==EFAULT && !lookups);
    const char *bad[]={"", "/", "relative", "/a/./b", "/a/../b", "/a//b",
        "/a/", "/jails/sony/a", "/a\\b", "/a\nb", "/a b"};
    for (unsigned i=0;i<sizeof(bad)/sizeof(*bad);i++) {
        a.path=bad[i]; assert(sys_orbis_sandbox_path(&td,&a)==EINVAL);
    }
    assert(!lookups && !p.sp.sandbox_path[0]);
    a.path="/system_ex/app/NPXS20001/eboot.bin";
    lookup_error=ENOENT; assert(sys_orbis_sandbox_path(&td,&a)==ENOENT && !releases);
    lookup_error=0; vnode.v_type=VDIR;
    assert(sys_orbis_sandbox_path(&td,&a)==EINVAL && !accesses && releases==1);
    vnode.v_type=VREG; access_error=EACCES;
    assert(sys_orbis_sandbox_path(&td,&a)==EACCES && !reads && releases==2);
    access_error=0; read_error=EIO;
    assert(sys_orbis_sandbox_path(&td,&a)==EIO);
    read_error=0; short_read=1; assert(sys_orbis_sandbox_path(&td,&a)==ENOEXEC);
    short_read=0; file_magic=0; assert(sys_orbis_sandbox_path(&td,&a)==ENOEXEC);
    assert(!p.sp.sandbox_path[0] && !native_calls);
    file_magic=0x464c457f;
    assert(!sys_orbis_sandbox_path(&td,&a) && !td.td_retval[0]);
    assert(!strcmp(p.sp.sandbox_path,a.path) && !native_calls);
    a.path=(void *)1; assert(sys_orbis_sandbox_path(&td,&a)==EFAULT);
    assert(!strcmp(p.sp.sandbox_path,"/system_ex/app/NPXS20001/eboot.bin"));
    native_error=ENOTDIR;
    assert(sys_orbis_chroot(&td,&root)==ENOTDIR && seen_native==root.path);
    native_error=0; assert(!sys_orbis_chroot(&td,&root) && native_calls==2);
    assert(cred.jailed && cred.cr_uid==0 && !p.sp.lock.held);
    p.sp.title=true; assert(sys_orbis_chroot(&td,&root)==EPERM && native_calls==2);
    return 0;
}
'''


class AppSandbox(unittest.TestCase):
    def test_guest_refuses_existing_mounts_and_cleans_only_journaled_mounts(self):
        script = (REPO / "tests/orbis/app_sandbox_guest.sh").read_text()
        # Run the real shell fixture with a mount table and Sony probe double.
        cases = [(dest, 0, 0) for dest in ("app0", "yqDfRmVrtg/common/lib", "dev")]
        cases += [(None, count, status) for count, status in
                  ((0, 1), (1, 1), (2, 1), (3, 1), (2, 0))]
        for occupied, created, status in cases:
            with self.subTest(occupied=occupied, created=created, status=status), \
                    tempfile.TemporaryDirectory() as tmp:
                base = Path(tmp)
                adjusted = re.sub(r'(?<![\w$/])/(?:system_ex|system|tmp|mnt/sandbox|jails/sony|root/orbis|var/log)(?=[/" $])',
                                  lambda m: str(base) + m[0], script)
                hook = base / "fixture.sh"
                hook.write_text(adjusted)
                probe = base / "root/orbis/app_sandbox"
                probe.parent.mkdir(parents=True)
                probe.write_bytes(b"own probe")
                probe.with_name("app_sandbox_exec").write_bytes(b"own dynamic probe")
                libs = probe.parent / "dynlib/sandbox-lib"
                libs.mkdir(parents=True)
                (libs / "libkernel.sprx").write_bytes(b"own runtime")
                bindir = base / "bin"
                bindir.mkdir()
                (base / "tmp").mkdir()
                (base / "var/log").mkdir(parents=True)
                for kind in ("console", "deci"):
                    (base / f"var/log/orbis-sony-{kind}.log").touch()
                root = str(base / "mnt/sandbox/NPXS20001_000")
                destinations = [root + "/app0", root + "/yqDfRmVrtg/common/lib", root + "/dev"]
                table = base / "table"
                sentinel = (f"foreign /jails/sony{root}/{occupied} nullfs rw 0 0\n"
                            if occupied else "")
                # The adjusted script uses a private prefix for the host jail too.
                sentinel = sentinel.replace("/jails/sony", str(base / "jails/sony"))
                table.write_text(sentinel)
                (bindir / "mount").write_text('#!/bin/sh\ncat "$TABLE"\n')
                (bindir / "umount").write_text('#!/bin/sh\nprintf "%s\\n" "$*" >> "$UNMOUNTS"\n')
                (bindir / "timeout").write_text('''#!/bin/sh
for arg do :; done
[ "$arg" = system ] || exit 0
if [ "$CREATED" -ge 1 ]; then echo "sandbox-owned-mount: $APP0"; fi
if [ "$CREATED" -ge 2 ]; then echo "sandbox-owned-mount: $LIB"; fi
if [ "$CREATED" -ge 3 ]; then echo "sandbox-owned-mount: $DEV"; fi
exit "$STATUS"
''')
                for cmd in bindir.iterdir():
                    cmd.chmod(0o755)
                unmounts = base / "unmounts"
                result = subprocess.run(["sh", str(hook)], env=dict(
                    os.environ, PATH=f"{bindir}:{os.environ['PATH']}", TABLE=str(table),
                    UNMOUNTS=str(unmounts), CREATED=str(created), STATUS=str(status),
                    APP0=destinations[0], LIB=destinations[1], DEV=destinations[2]),
                    capture_output=True, text=True)
                self.assertEqual(table.read_text(), sentinel)
                seen = unmounts.read_text().splitlines() if unmounts.exists() else []
                expected = [str(base / "jails/sony") + d
                            for d in reversed(destinations[:created])]
                self.assertEqual(seen, expected, result.stdout + result.stderr)
                # A successful probe double without a devfs journal must fail
                # the integration check, while still cleaning its own mounts.
                self.assertEqual(result.returncode, 1,
                                 result.stdout + result.stderr)
                if occupied:
                    self.assertIn("refuses existing mount:", result.stdout)
                    self.assertFalse((base / "system/sys").exists())
                self.assertFalse((base / "system/sys/SceSysCore.elf").exists())
                self.assertFalse(list((base / "tmp").glob("orbis-app-sandbox.*")))

    def test_runner_requires_sandbox_terminal_and_identity_evidence(self):
        from unittest.mock import Mock
        lines = ["app-sandbox-rc=0",
                 "sandbox: source preparation, native chroot and synthetic exec PASS",
                 "sandbox: terminal identities, modes and hidden host console PASS",
                 "sandbox: Sony console and deci markers reached jail drains PASS",
                 "sandbox: ShellUI backing identity and libkernel_sys PASS",
                 "sandbox: other eboot backing identity and libkernel PASS"]
        for missing in (None, *range(len(lines))):
            r = Mock()
            r.selected = None
            r.group.side_effect = lambda name: name == "app_sandbox"
            r.sh.return_value = "\n".join(s for i, s in enumerate(lines) if i != missing)
            run.guest_checks(r, {"self": {"refused": {}}})
            checks = {c.args[0]: c.args[1] for c in r.check.call_args_list}
            self.assertEqual(checks["Orbis sandbox console and deci share jail terminals and drained output"],
                             missing is None or missing in (1, 4, 5))
            self.assertEqual(checks["Orbis ShellUI backing identity and runtime through nullfs and chroot"],
                             missing is None or missing in (1, 2, 3))

    def test_production_state_admission_errors_and_native_delegation(self):
        production = (REPO / "kernel/sys/compat/sce/sce_sandbox.c").read_text()
        production = re.sub(r"^#include[^\n]*\n", "", production, flags=re.M)
        with tempfile.TemporaryDirectory(prefix="orbis-app-sandbox-") as tmp:
            src, exe = Path(tmp, "test.c"), Path(tmp, "test")
            src.write_text(SHIM + production + EXERCISE)
            subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-O1", "-g",
                            "-Wall", "-Wextra", "-Werror", "-fsanitize=address,undefined",
                            str(src), "-o", str(exe)], check=True)
            subprocess.run([str(exe)], check=True)

    def test_real_kernel_headers(self):
        with tempfile.TemporaryDirectory(prefix="orbis-app-sandbox-headers-") as tmp:
            Path(tmp, "machine").symlink_to(FREEBSD / "sys/amd64/include")
            Path(tmp, "x86").symlink_to(FREEBSD / "sys/x86/include")
            subprocess.run(["awk", "-f", str(FREEBSD / "sys/tools/vnode_if.awk"),
                            str(FREEBSD / "sys/kern/vnode_if.src"), "-h", "-p", "-q"],
                           cwd=tmp, check=True, capture_output=True)
            subprocess.run([os.environ.get("CC") or shutil.which("clang"),
                            "-target", "x86_64-unknown-freebsd15", "-ffreestanding", "-fsyntax-only",
                            "-std=gnu17", "-nostdinc", *KERNEL_WARNINGS, "-I", tmp,
                            "-I", str(FREEBSD / "sys"), "-I", str(FREEBSD / "include"),
                            "-I", str(REPO / "kernel/sys"), "-D_KERNEL", "-DKLD_MODULE",
                            "-DWITNESS", "-DINVARIANTS", "-D__printf__=__freebsd_kprintf__",
                            str(REPO / "kernel/sys/compat/sce/sce_sandbox.c")], check=True)

    def test_guest_and_contract_group(self):
        with tempfile.TemporaryDirectory(prefix="orbis-app-sandbox-image-") as tmp:
            build.build_image(os.environ.get("CC") or shutil.which("clang"),
                              shutil.which("ld.lld") or "/opt/homebrew/opt/lld/bin/ld.lld",
                              "app_sandbox", [str(Path(build.IMAGES, n)) for n in
                                              ("sce_crt.S", "app_sandbox.c")], tmp)
        records = tomllib.loads((REPO / "contracts/orbis/syscalls.toml").read_text())["syscall"]
        plan = run.make_plan({"self": {"refused": {}}})
        for nr in (61, 600):
            record = next(r for r in records if r["nr"] == nr)
            self.assertIn(tuple(record["test"].split("#")), plan.anchors)
            self.assertEqual(run.select_groups([str(nr)], plan, records), {"setup", "app_sandbox"})
        subprocess.run(["sh", "-n", str(REPO / "tests/orbis/app_sandbox_guest.sh")], check=True)


if __name__ == "__main__":
    unittest.main()
