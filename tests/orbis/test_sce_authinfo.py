"""Host execution of the production sce_authinfo.c (op-gf6.5) with kernel doubles, against a
policy table generated from a test TOML by tools/contracts/authinfo.py; and a syntax check of the
kernel and guest sources against FreeBSD's headers at the pin.

  python3 -m unittest tests/orbis/test_sce_authinfo.py
"""
import ctypes as C
import errno
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / 'tools/contracts'))
sys.dont_write_bytecode = True
import authinfo as A  # noqa: E402

POLICY = '''[default]
authid = "0x0"
caps = ["0x2000000000000000", "0x0", "0x0", "0x0"]
attrs = ["0x0", "0x0", "0x0", "0x0"]
ptype = 0
source = "assumed: test"

[[binary]]
path = "/system/sys/SceSysCore.elf"
authid = "0x3800000000000007"
caps = ["0x4000000000000000", "0x1", "0x2", "0x3"]
attrs = ["0x4", "0x5", "0x6", "0x7"]
ptype = 2
proc_type_flags = "0x90"
source = "assumed: test values"

[[binary]]
path = "/system/vsh/SceShellCore.elf"
authid = "0x3800000000000010"
caps = ["0x0", "0x0", "0x0", "0x0"]
attrs = ["0x0", "0x0", "0x0", "0x0"]
ptype = 3
source = "assumed: test values"
'''

SHIM = r"""
#include <errno.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <stdbool.h>
#include <stdarg.h>
#include <stdio.h>
#ifndef __offsetof
#define __offsetof offsetof
#endif
#include "compat/sce/sce_authinfo.h"
#include "policy.h"
#define M_TEMP 0
#define SA_XLOCKED 1
#define P_WEXIT 1
#define VREG 1
#define VDIR 2
#define LOOKUP 0
#define FOLLOW 0
#define UIO_USERSPACE 0
#define UIO_SYSSPACE 1
#define UIO_READ 0
#define LOCKLEAF 1
#define LOCKSHARED 2
#define VREAD 4
#define IO_NODELOCKED 1
#define NOCRED NULL
struct sx { int locked; };
struct sce_budget { int ptype; };
static int sce_budget_ptype(const struct sce_budget *b) { return b->ptype; }
struct sce_proc {
 struct sx lock; struct sce_authinfo authinfo; int ptype; uint32_t proc_type_flags; bool title;
 int refs; struct sce_budget *budget;
};
struct mount;
struct vnode {
 int v_type; int v_vflag; char name[64]; struct vnode *parent; int refs; int fail; int doomed;
 struct mount *v_mount; struct mount *v_mountedhere;
 struct vnode *lower; int lower_error;
};
struct mount { struct vnode *mnt_vnodecovered; };
struct prison { struct vnode *pr_root; };
struct ucred { struct prison *cr_prison; };
struct proc { int p_pid; void *p_sysent; int p_flag; struct sce_proc *p_emuldata; };
struct thread { struct proc *td_proc; struct ucred *td_ucred; long td_retval[2]; };
static int sysvec;
static void *sce_exec_sysvec = &sysvec;
static struct prison prison;
static struct ucred cred = { &prison };
static struct sce_proc self_state, other_state;
static struct proc self_proc, other_proc, native_proc;
static struct thread td;
#define NV 64
#define VV_ROOT 1
#define LK_SHARED 1
#define LK_RETRY 2
#define ENAMETOOLONG 63
#define MAXPATHLEN 1024
#define VN_IS_DOOMED(vp) ((vp)->doomed)
static struct vnode vnodes[NV];
static struct mount mounts[4];
static int nv, nmounts, steps, rename_step = -1;
static struct vnode *rename_vp;
static char rename_to[64];
static struct vnode *rootvnode = &vnodes[0];
static void vref(struct vnode *vp) { vp->refs++; }
/* Native GETLOWVNODE returns a referenced, unlocked backing vnode. */
#define FREAD 1
static int VOP_GETLOWVNODE(struct vnode *vp, struct vnode **out, int flags) {
 (void)flags;
 if (vp->lower_error == -1) { *out=NULL; return 0; }
 if (vp->lower_error) return vp->lower_error;
 while (vp->lower) vp=vp->lower;
 vref(vp); *out=vp; return 0;
}
static void vrele(struct vnode *vp) { vp->refs--; }
static void vput(struct vnode *vp) { vp->refs--; }
static int vn_lock(struct vnode *vp, int flags) { (void)vp; (void)flags; return 0; }
/* As FreeBSD's: on success *vpp is the parent, held, and the name is prepended;
 * on failure the reference on *vpp is gone. A rename can land between steps. */
static int vn_vptocnp(struct vnode **vpp, char *buf, size_t *buflen) {
 struct vnode *vp = *vpp; size_t n = strlen(vp->name);
 if (steps++ == rename_step) strcpy(rename_vp->name, rename_to);
 if (vp->fail || vp->parent == NULL) { vrele(vp); return ENOENT; }
 if (*buflen < n) { vrele(vp); return ENOMEM; }
 *buflen -= n; memcpy(buf + *buflen, vp->name, n);
 *vpp = vp->parent; vref(vp->parent); vrele(vp); return 0;
}
static int proc_locked, sce_locked, visibility, logs, frees;
static int census_lines;
static char census_text[2048];
static int census_printf(const char *fmt, ...) {
 va_list ap; va_start(ap,fmt);
 int n=vsnprintf(census_text,sizeof(census_text),fmt,ap); va_end(ap);
 census_lines++; return n;
}
#define printf census_printf
static int copyout(const void *src, void *dst, size_t n) {
 if (proc_locked || sce_locked) return 900;
 if ((uintptr_t)dst < 4096) return EFAULT;
 memcpy(dst, src, n); return 0;
}
static struct proc *pfind(int pid) {
 struct proc *p = pid == 20 ? &other_proc : pid == 30 ? &native_proc : NULL;
 if (p) proc_locked++;
 return p;
}
#define PROC_LOCK(p) ((void)(p), proc_locked++)
#define PROC_UNLOCK(p) ((void)(p), proc_locked--)
static int p_cansee(struct thread *t, struct proc *p) { (void)t; (void)p; return visibility; }
static struct sce_proc *sce_proc_hold(struct proc *p) {
 if (p->p_emuldata) p->p_emuldata->refs++;
 return p->p_emuldata;
}
static void sce_proc_release(struct sce_proc *sp) { sp->refs--; }
static void sx_slock(struct sx *sx) { sx->locked++; sce_locked++; }
static void sx_sunlock(struct sx *sx) { sx->locked--; sce_locked--; }
static void VOP_UNLOCK(struct vnode *vp) { (void)vp; }
static int access_error, read_error, short_read;
static uint32_t file_magic=0x464c457f;
static int VOP_ACCESS(struct vnode *vp,int mode,struct ucred *c,struct thread *t) {
 (void)vp;(void)mode;(void)c;(void)t;return access_error;
}
static int vn_rdwr(int rw,struct vnode *vp,void *buf,size_t n,long off,int seg,int flags,
 struct ucred *c,void *unused,long *resid,struct thread *t) {
 (void)rw;(void)vp;(void)off;(void)seg;(void)flags;(void)c;(void)unused;(void)t;
 if(n!=4) return 902;
 memcpy(buf,&file_magic,4);*resid=short_read;return read_error;
}
static int copyinstr(const char *src,char *dst,size_t n,void *done) {
 (void)done;
 if((uintptr_t)src<4096) return EFAULT;
 if(strlen(src)>=n) return ENAMETOOLONG;
 strcpy(dst,src);return 0;
}
static struct vnode *walk(const char *,int);
struct nameidata { struct vnode *ni_vp; const char *path; };
#define NDINIT(nd,op,flags,seg,p) ((nd)->path=(p))
#define NDFREE_PNBUF(nd) ((void)(nd))
static int namei(struct nameidata *nd) {
 nd->ni_vp=walk(nd->path,0);
 if(!nd->ni_vp) return ENOENT;
 vref(nd->ni_vp);return 0;
}
static void sx_assert(struct sx *sx, int what) { (void)sx; (void)what; }
static void sce_unsupported(struct thread *t, const char *what, const char *fmt, ...) {
 (void)t; (void)what; (void)fmt; logs++;
}
#define M_WAITOK 0
static void *malloc_shim(size_t n, int type, int flags) { (void)type; (void)flags; return malloc(n); }
#define malloc(n, t, f) malloc_shim(n, t, f)
static void free_shim(void *p, int type) { (void)type; frees++; free(p); }
#define free(p, t) free_shim(p, t)
"""

API = r"""
#undef free
#undef malloc
/* The vnode for a global path, created (with its parents) if new. */
static struct vnode *walk(const char *path, int create) {
 struct vnode *vp = &vnodes[0], *c; char comp[64]; const char *p = path;
 while (*p == '/') p++;
 while (*p) {
  size_t n = strcspn(p, "/"); memcpy(comp, p, n); comp[n] = 0; p += n; while (*p == '/') p++;
  c = NULL;
  for (int i = 1; i < nv; i++) {
   if (vnodes[i].parent == vp && strcmp(vnodes[i].name, comp) == 0) { c = &vnodes[i]; break; }
  }
  if (!c) {
   if (!create) return NULL;
   c = &vnodes[nv++]; memset(c, 0, sizeof(*c)); strcpy(c->name, comp); c->parent = vp;
   c->v_type = VDIR;
  }
  vp = c;
 }
 return vp;
}
void reset(const char *root) {
 memset(&self_state, 0, sizeof(self_state)); memset(&other_state, 0, sizeof(other_state));
 memset(vnodes, 0, sizeof(vnodes)); nv = 1; nmounts = 0; vnodes[0].v_type = VDIR;
 steps = 0; rename_step = -1;
 prison.pr_root = walk(root, 1);
 self_proc = (struct proc){10, sce_exec_sysvec, 0, &self_state};
 other_proc = (struct proc){20, sce_exec_sysvec, 0, &other_state};
 native_proc = (struct proc){30, NULL, 0, NULL};
 td = (struct thread){&self_proc, &cred, {0, 0}};
 proc_locked = sce_locked = visibility = logs = frees = 0;
 census_lines=0; census_text[0]=0;
 access_error=read_error=short_read=0;file_magic=0x464c457f;
}
/* Mount a new file system root over the directory at path: the root (VV_ROOT, no parent)
 * covers it; its own children are created with mounted_child(). */
int mount_vnode(int idx) {
 struct vnode *covered = &vnodes[idx], *r = &vnodes[nv++];
 struct mount *m = &mounts[nmounts++];
 memset(r, 0, sizeof(*r)); r->v_type = VDIR; r->v_vflag = VV_ROOT; r->v_mount = m;
 m->mnt_vnodecovered = covered; covered->v_mountedhere = m;
 return (int)(r - vnodes);
}
int mount_over(const char *path) {
 return mount_vnode((int)(walk(path, 1) - vnodes));
}
int child(int dir, const char *name, int type) {
 struct vnode *c = &vnodes[nv++];
 memset(c, 0, sizeof(*c)); strcpy(c->name, name); c->parent = &vnodes[dir]; c->v_type = type;
 c->v_mount = vnodes[dir].v_mount;
 return (int)(c - vnodes);
}
int node(const char *path) { struct vnode *v = walk(path, 1); return (int)(v - vnodes); }
void set_root(int idx) { prison.pr_root = &vnodes[idx]; }
void make_file(int idx) { vnodes[idx].v_type = VREG; }
void make_device(int idx) { vnodes[idx].v_type = 3; }
void lower(int idx, int backing) { vnodes[idx].lower = &vnodes[backing]; }
void lower_fail(int idx) { vnodes[idx].lower_error = EBADF; }
void lower_missing(int idx) { vnodes[idx].lower_error = -1; }
void fail_at(int idx) { vnodes[idx].fail = 1; }
void doom(int idx) { vnodes[idx].doomed = 1; }
void unmounted(int mnt_root) { vnodes[mnt_root].v_mount->mnt_vnodecovered->v_mountedhere = NULL; }
void rename_at_step(int step, int idx, const char *to) {
 rename_step = step; rename_vp = &vnodes[idx]; strcpy(rename_to, to);
}
int held(void) { int n = 0; for (int i = 0; i < nv; i++) n += vnodes[i].refs; return n; }
void exec_vnode(int idx) {
 self_state.lock.locked = 1;
 sce_authinfo_exec(&td, &self_state, &vnodes[idx]);
 self_state.lock.locked = 0;
}
void exec_path(const char *global) {
 struct vnode *v = walk(global, 1); v->v_type = VREG; exec_vnode((int)(v - vnodes));
}
void other_profile(int ptype, uint64_t authid) { other_state.ptype = ptype; other_state.authinfo.authid = authid; }
void policy(int err, int dying, int absent) {
 visibility = err; other_proc.p_flag = dying; if (absent) other_proc.p_emuldata = NULL;
}
static int settle(int r) {
 if (proc_locked || sce_locked || self_state.refs || other_state.refs || held())
  return 901;
 return r;
}
int get(int pid, void *buf) {
 struct orbis_get_authinfo_args a = { pid, buf };
 td.td_retval[0] = -7; return settle(sys_orbis_get_authinfo(&td, &a));
}
int file_info(const char *path,void *buf) {
 struct orbis_get_self_auth_info_args a={path,buf};td.td_retval[0]=-7;
 return settle(sys_orbis_get_self_auth_info(&td,&a));
}
void file_errors(int access,int read,int short_,uint32_t magic) {
 access_error=access;read_error=read;short_read=short_;file_magic=magic;
}
int title(void) { return self_state.title; }
void assigned_budget(int ptype) {
 static struct sce_budget b;
 b.ptype=ptype; self_state.budget=ptype<0?NULL:&b;
}
int ptype(int pid, long *out) {
 struct orbis_budget_get_ptype_args a = { pid };
 int r = settle(sys_orbis_budget_get_ptype(&td, &a)); *out = td.td_retval[0]; return r;
}
int ptflags(uint32_t *out) { *out = 0xa5a5a5a5; return settle(sce_authinfo_proc_type_flags(&td, out)); }
void native_caller(void) { td.td_proc = &native_proc; }
long retval(void) { return td.td_retval[0]; }
int logged(void) { return logs; }
int census_count(void) { return census_lines; }
const char *census_last(void) { return census_text; }
int freed(void) { return frees; }
"""

ARGS = r"""
struct orbis_get_authinfo_args { int pid; void *info; };
struct orbis_get_self_auth_info_args { const char *path; void *info; };
struct orbis_budget_get_ptype_args { int pid; };
"""

SYSCORE = (0x3800000000000007, [1 << 62, 1, 2, 3], [4, 5, 6, 7], 2, 0x90)
SHELLCORE = (0x3800000000000010, [0] * 4, [0] * 4, 3, 0)
DEFAULT = (0, [1 << 61, 0, 0, 0], [0] * 4, 0, 0)


def words(t):
    authid, caps, attrs, _, _ = t
    return b''.join(w.to_bytes(8, 'little') for w in [authid, *caps, *attrs]) + bytes(0x40)


class AuthinfoHarness:
    policy_text = POLICY

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix='orbis-authinfo-')
        cls.addClassCleanup(cls.tmp.cleanup)
        path = Path(cls.tmp.name)
        (path / 'policy.h').write_text(A.gen(A.load(cls.policy_text)))
        src = (REPO / 'kernel/sys/compat/sce/sce_authinfo.c').read_text()
        src = re.sub(r'^#include .*$', '', src, flags=re.M)
        (path / 'test.c').write_text(SHIM + ARGS + src + API)
        cc = os.environ.get('CC') or shutil.which('clang')
        subprocess.run([cc, '-shared', '-fPIC', '-Wall', '-Wextra', '-Werror',
                        '-Wno-unused-parameter', '-I', str(REPO / 'kernel/sys'), '-I', str(path),
                        str(path / 'test.c'), '-o', str(path / 'test.so')],
                       check=True, capture_output=True)
        cls.lib = C.CDLL(str(path / 'test.so'))
        cls.lib.reset.argtypes = [C.c_char_p]
        cls.lib.exec_path.argtypes = [C.c_char_p]
        cls.lib.node.argtypes = [C.c_char_p]
        cls.lib.mount_over.argtypes = [C.c_char_p]
        cls.lib.child.argtypes = [C.c_int, C.c_char_p, C.c_int]
        cls.lib.rename_at_step.argtypes = [C.c_int, C.c_int, C.c_char_p]
        cls.lib.other_profile.argtypes = [C.c_int, C.c_uint64]
        cls.lib.get.argtypes = [C.c_int, C.c_void_p]
        cls.lib.file_info.argtypes = [C.c_char_p,C.c_void_p]
        cls.lib.file_errors.argtypes = [C.c_int,C.c_int,C.c_int,C.c_uint32]
        cls.lib.ptype.argtypes = [C.c_int, C.POINTER(C.c_long)]
        cls.lib.ptflags.argtypes = [C.POINTER(C.c_uint32)]
        cls.lib.retval.restype = C.c_long
        cls.lib.census_last.restype = C.c_char_p

    def setUp(self):
        self.lib.reset(b'/')

    def read(self, pid):
        buf = C.create_string_buffer(b'\xa5' * 0x90)
        rc = self.lib.get(pid, C.addressof(buf))
        return rc, buf.raw

    def assert_profile(self, profile, pid=10):
        rc, raw = self.read(pid)
        self.assertEqual(rc, 0)
        self.assertEqual(raw[:0x88], words(profile))
        self.assertEqual(raw[0x88:0x90], b'\xa5' * 8)
        out = C.c_long()
        # 610's self is -1, its 0 is ENOSYS (MEASURED); 587's self is 0.
        self.assertEqual(self.lib.ptype(-1 if pid == 0 else pid, C.byref(out)), 0)
        self.assertEqual(out.value, profile[3])
        if pid in (0, 10):
            # 612's flag word: the profile's proc_type_flags; titles have none (op-mol.8).
            flags = C.c_uint32()
            self.assertEqual(self.lib.ptflags(C.byref(flags)), 0)
            self.assertEqual(flags.value, profile[4])


class Authinfo(AuthinfoHarness, unittest.TestCase):
    def test_exec_census_uses_resolved_firmware_path_and_no_call_budget(self):
        for path, count in ((b'/system/sys/Unlisted.elf', 1),
                            (b'/system_ex/app/NPXS99999/eboot.bin', 1),
                            (b'/system/sys/SceSysCore.elf', 0),
                            (b'/system/vsh/SceShellCore.elf', 0),
                            (b'/system_extra/eboot.bin', 0),
                            (b'/systematic/eboot.bin', 0),
                            (b'/app0/eboot.bin', 0)):
            with self.subTest(path=path):
                self.lib.reset(b'/jails/sony')
                self.lib.exec_path(b'/jails/sony' + path)
                self.assertEqual(self.lib.census_count(), count)
                self.assertEqual((self.lib.logged(), self.lib.held()), (0, 0))
                if count:
                    self.assertEqual(self.lib.census_last(),
                        b'sce.authinfo census pid=10 default title profile: ' + path + b'\n')
                    # Auth-info queries must not repeat the exec census.
                    self.lib.exec_path(b'/jails/sony/system/sys/SceSysCore.elf')
                    self.assertEqual(self.lib.file_info(b'/jails/sony' + path,
                        C.create_string_buffer(0x88)), 0)
                    self.assertEqual(self.lib.census_count(), 1)

        self.lib.reset(b'/tree')
        backing = self.lib.node(b'/tree/system_ex/app/NPXS99999/eboot.bin')
        self.lib.make_file(backing)
        view = self.lib.node(b'/tree/mnt/sandbox/app0/eboot.bin')
        self.lib.lower(view, backing)
        self.lib.exec_vnode(view)
        self.assertEqual(self.lib.census_count(), 1)
        self.assertIn(b'/system_ex/app/NPXS99999/eboot.bin', self.lib.census_last())

    def test_exec_matches_listed_paths_exactly(self):
        for path, profile in ((b'/system/sys/SceSysCore.elf', SYSCORE),
                              (b'/system/vsh/SceShellCore.elf', SHELLCORE),
                              (b'/system/sys/SceSysCore.elf2', DEFAULT),
                              (b'/system/sys/SceSysCore', DEFAULT),
                              (b'/root/orbis/authinfo', DEFAULT),
                              (b'/tmp/x/system/sys/SceSysCore.elf', DEFAULT)):
            with self.subTest(path=path):
                self.lib.reset(b'/')
                self.lib.exec_path(path)
                self.assert_profile(profile)
                self.assertEqual(self.lib.title(), profile is DEFAULT)
                self.assertEqual(self.lib.held(), 0)
        self.assertEqual(self.lib.logged(), 0)

    def test_assigned_membership_changes_ptype_without_changing_image_profile(self):
        self.lib.assigned_budget(2)
        self.lib.exec_path(b'/app0/eboot.bin')
        expected = (*DEFAULT[:3], 2, DEFAULT[4])
        self.assert_profile(expected)
        self.assertTrue(self.lib.title())
        self.lib.assigned_budget(-1)
        self.lib.exec_path(b'/app0/eboot.bin')
        self.assert_profile(DEFAULT)

    def test_walk_stops_at_the_jail_root_vnode(self):
        for root, path, profile in (
                (b'/jails/orbis', b'/jails/orbis/system/sys/SceSysCore.elf', SYSCORE),
                (b'/jails/orbis', b'/jails/orbisx/system/sys/SceSysCore.elf', DEFAULT),
                (b'/jails/orbis', b'/system/sys/SceSysCore.elf', DEFAULT),
                (b'/j', b'/j/system/vsh/SceShellCore.elf', SHELLCORE)):
            with self.subTest(root=root, path=path):
                self.lib.reset(root)
                self.lib.exec_path(path)
                self.assert_profile(profile)
                self.assertEqual(self.lib.held(), 0)

    def test_rename_of_the_jail_root_during_the_walk(self):
        # Every step of the walk: rename the jail root (and its parent) on the host while it
        # runs. The walk ends at the root vnode, so no name above it is ever read.
        for step in range(6):
            for renamed in (b'/jails/orbis', b'/jails'):
                with self.subTest(step=step, renamed=renamed):
                    self.lib.reset(b'/jails/orbis')
                    self.lib.rename_at_step(step, self.lib.node(renamed), b'renamed')
                    self.lib.exec_path(b'/jails/orbis/system/sys/SceSysCore.elf')
                    self.assert_profile(SYSCORE)
                    self.assertEqual((self.lib.logged(), self.lib.held()), (0, 0))

    def test_mount_points_are_crossed(self):
        # /jails/orbis/system is a nullfs-like mount: its root covers the directory.
        self.lib.reset(b'/jails/orbis')
        mroot = self.lib.mount_over(b'/jails/orbis/system')
        exe = self.lib.child(self.lib.child(mroot, b'sys', 2), b'SceSysCore.elf', 1)
        self.lib.exec_vnode(exe)
        self.assert_profile(SYSCORE)
        self.assertEqual(self.lib.held(), 0)
        # The jail root itself is a mount root.
        self.lib.reset(b'/')
        jroot = self.lib.mount_over(b'/jails/orbis')
        self.lib.set_root(jroot)
        sys_dir = self.lib.child(self.lib.child(jroot, b'system', 2), b'sys', 2)
        self.lib.exec_vnode(self.lib.child(sys_dir, b'SceSysCore.elf', 1))
        self.assert_profile(SYSCORE)
        self.assertEqual((self.lib.logged(), self.lib.held()), (0, 0))

    def test_failures_give_the_title_profile_and_log(self):
        cases = ('name', 'doomed', 'unmounted', 'outside')
        for case in cases:
            with self.subTest(case=case):
                self.lib.reset(b'/jails/orbis')
                mroot = self.lib.mount_over(b'/jails/orbis/system')
                sys_dir = self.lib.child(mroot, b'sys', 2)
                exe = self.lib.child(sys_dir, b'SceSysCore.elf', 1)
                if case == 'name':
                    self.lib.fail_at(sys_dir)
                elif case == 'doomed':
                    self.lib.doom(mroot)
                elif case == 'unmounted':
                    self.lib.unmounted(mroot)
                else:
                    exe = self.lib.node(b'/elsewhere/system/sys/SceSysCore.elf')
                    self.lib.make_file(exe)
                self.lib.exec_vnode(exe)
                self.assert_profile(DEFAULT)
                self.assertTrue(self.lib.title())
                self.assertEqual((self.lib.logged(), self.lib.held(), self.lib.freed()),
                                 (1, 0, 1))

    def test_a_directory_is_not_an_executable(self):
        self.lib.reset(b'/')
        self.lib.exec_vnode(self.lib.node(b'/system/sys'))
        self.assert_profile(DEFAULT)
        self.assertEqual((self.lib.logged(), self.lib.held()), (1, 0))

    def read_untouched(self, pid, err):
        rc, raw = self.read(pid)
        self.assertEqual(rc, err)
        self.assertEqual(raw[:0x90], b'\xa5' * 0x90)

    def test_targets_and_errors(self):
        self.lib.exec_path(b'/system/sys/SceSysCore.elf')
        self.lib.other_profile(5, 0x1234)
        out = C.c_long()
        for pid in (0, 10):
            self.assert_profile(SYSCORE, pid)            # 587: 0 and getpid (MEASURED)
        self.read_untouched(-1, errno.ESRCH)             # 587(-1) ESRCH (MEASURED)
        for pid in (-1, 10):
            self.assertEqual((self.lib.ptype(pid, C.byref(out)), out.value), (0, 2))
        self.assertEqual(self.lib.ptype(0, C.byref(out)), errno.ENOSYS)   # MEASURED
        rc, raw = self.read(20)
        self.assertEqual((rc, raw[:8]), (0, (0x1234).to_bytes(8, 'little')))
        self.assertEqual((self.lib.ptype(20, C.byref(out)), out.value), (0, 5))
        for pid in (30, 99, -2, -2147483648):
            with self.subTest(pid=pid):
                self.read_untouched(pid, errno.ESRCH)
                self.assertEqual(self.lib.ptype(pid, C.byref(out)), errno.ESRCH)
        self.lib.policy(errno.EPERM, 0, 0)
        self.read_untouched(20, errno.EPERM)
        self.assert_profile(SYSCORE)            # self needs no visibility check
        self.lib.policy(0, 1, 0)
        self.read_untouched(20, errno.ESRCH)
        self.lib.policy(0, 0, 1)
        self.read_untouched(20, errno.ESRCH)
        self.assertEqual(self.lib.get(10, 1), errno.EFAULT)
        self.assertEqual(self.lib.get(10, None), errno.EFAULT)

    def test_proc_type_flags_need_a_sony_caller(self):
        self.lib.exec_path(b'/system/sys/SceSysCore.elf')
        self.lib.native_caller()
        flags = C.c_uint32()
        self.assertEqual(self.lib.ptflags(C.byref(flags)), errno.ESRCH)
        self.assertEqual(flags.value, 0xa5a5a5a5)


class SystemServiceIdentity(AuthinfoHarness, unittest.TestCase):
    """Production policy, including exec after a system parent: no prefix/inheritance rule."""
    policy_text = (REPO / 'runtime/policies/authinfo.toml').read_text()

    def test_development_requester_is_exact_and_does_not_survive_target_exec(self):
        development = (0, [1 << 62, 0, 0, 0], [0] * 4, 2, 0)
        self.lib.reset(b'/jails/sony')
        self.lib.lower(self.lib.node(b'/jails/sony'), self.lib.node(b'/tree'))
        exe = self.lib.node(b'/jails/sony/lnc_kick/eboot.bin')
        backing = self.lib.node(b'/tree/lnc_kick/eboot.bin')
        self.lib.make_file(exe)
        self.lib.make_file(backing)
        self.lib.lower(exe, backing)
        self.lib.exec_vnode(exe)
        self.assert_profile(development)
        self.assertFalse(self.lib.title())
        self.assertEqual(self.lib.held(), 0)
        # Authinfo belongs to this exact image, not a parent or executable basename.
        for path in (b'/jails/sony/system_ex/app/TMPS10070/eboot.bin',
                     b'/jails/sony/lnc_kick/eboot.bin.other',
                     b'/jails/sony/tmp/lnc_kick/eboot.bin'):
            self.lib.exec_path(path)
            self.assert_profile(DEFAULT)
            self.assertTrue(self.lib.title())
            self.assertEqual(self.lib.held(), 0)

    def test_shellui_backing_identity_through_nested_nullfs_and_inner_chroot(self):
        measured = (0x380000000000000f,
                    [0x40001c0000000000, 0x850000000000ff00, 0, 0],
                    [0x4000400080000000, 0x8000000000000000,
                     0x0400000000000001, 0xf0000000ffff4000], 2, 0)
        for source, profile in (
                (b'/tree/system_ex/app/NPXS20001/eboot.bin', measured),
                (b'/tree/system_ex/app/NPXS20002/eboot.bin', DEFAULT),
                # Only exact measured images get a profile, never an NPXS prefix.
                (b'/tree/system/vsh/app/NPXS21021/eboot.bin', DEFAULT),
                (b'/tree/system/vsh/app/NPXS21003/unmeasured.self', DEFAULT),
                (b'/tree/tmp/eboot.bin', DEFAULT),
                (b'/outside/system_ex/app/NPXS20001/eboot.bin', DEFAULT)):
            with self.subTest(source=source):
                self.lib.reset(b'/jails/sony')
                self.lib.lower(self.lib.node(b'/jails/sony'), self.lib.node(b'/tree'))
                exe = self.lib.node(b'/jails/sony/mnt/sandbox/NPXS20001_999/app0/eboot.bin')
                middle = self.lib.node(b'/views/eboot.bin')
                backing = self.lib.node(source)
                for idx in (exe, middle, backing):
                    self.lib.make_file(idx)
                self.lib.lower(exe, middle)
                self.lib.lower(middle, backing)
                # Process chroot is deliberately not a policy input: pr_root stays /jails/sony.
                self.lib.exec_vnode(exe)
                self.assert_profile(profile)
                self.assertEqual(bool(self.lib.title()), profile is DEFAULT)
                self.assertEqual(self.lib.held(), 0)

    def test_s27_daemon_exec_profiles_match_complete_console_records(self):
        # Independently read raw console words, then exercise production exec
        # and 587/610/612. The contract checker separately verifies title IDs.
        lines = (REPO / 'tests/experiments/s27_authinfo_daemons.expected').read_text().splitlines()
        rows = A.load(self.policy_text)['binaries']
        rows = [(path, e) for path, e in rows if 's27_authinfo_daemons.expected#' in e[4]]
        self.assertEqual(len(rows), 11)
        for path, entry in rows:
            with self.subTest(path=path):
                record = entry[4].split('#', 1)[1].split('+', 1)[0]
                comm, _, pid, _ = record.split()
                self.assertIn(f'{record} rc 0 failed 0', lines)
                self.assertIn(f'{comm} pid {pid} 610 rc 2 failed 0', lines)
                measured = {}
                for line in lines:
                    fields = line.split()
                    if len(fields) == 3 and fields[0] == comm and fields[1].startswith('+0x'):
                        measured[int(fields[1][1:], 16)] = int(fields[2], 16)
                self.assertEqual(set(measured), set(range(0, 0x88, 8)))
                expected = (measured[0], [measured[o] for o in range(8, 40, 8)],
                            [measured[o] for o in range(40, 72, 8)], 2, 0)
                self.lib.exec_path(path.encode())
                self.assert_profile(expected)
                self.assertFalse(self.lib.title())
                self.lib.exec_path((path + '.unknown').encode())
                self.assert_profile(DEFAULT)
                self.assertTrue(self.lib.title())
                self.assertEqual(self.lib.held(), 0)

    def test_native_filesystem_above_nullfs_jail_keeps_backing_identity(self):
        # ADR-015: UFS /system covers a nullfs vnode. Its view parents lead
        # to /jails/sony, whereas its backing parent is the policy's /system.
        for backing_root in (b'/', b'/tree'):
            for filename, expected in ((b'SceSysCore.elf', 0x3800000000000007),
                                       (b'unknown.elf', 0)):
                with self.subTest(root=backing_root, filename=filename):
                    self.lib.reset(b'/')
                    jail = self.lib.mount_over(b'/jails/sony')
                    self.lib.lower(jail, self.lib.node(backing_root))
                    self.lib.set_root(jail)
                    covered = self.lib.child(jail, b'system', 2)
                    source = backing_root.rstrip(b'/') + b'/system'
                    self.lib.lower(covered, self.lib.node(source))
                    filesystem = self.lib.mount_vnode(covered)
                    exe = self.lib.child(self.lib.child(filesystem, b'sys', 2), filename, 1)
                    self.lib.exec_vnode(exe)
                    rc, raw = self.read(0)
                    self.assertEqual(rc, 0)
                    self.assertEqual(int.from_bytes(raw[:8], 'little'), expected)
                    self.assertEqual(bool(self.lib.title()), expected == 0)
                    flags = C.c_uint32()
                    self.assertEqual(self.lib.ptflags(C.byref(flags)), 0)
                    self.assertEqual(flags.value, 0x20 if expected else 0)
                    self.assertEqual((self.lib.held(), self.lib.logged()), (0, 0))

    def test_mount_crossing_backing_failures_do_not_grant_system_identity(self):
        for failure in ('error', 'missing', 'outside'):
            with self.subTest(failure=failure):
                self.lib.reset(b'/')
                jail = self.lib.mount_over(b'/jails/sony')
                self.lib.lower(jail, self.lib.node(b'/tree'))
                self.lib.set_root(jail)
                covered = self.lib.child(jail, b'system', 2)
                self.lib.lower(covered, self.lib.node(b'/tree/system'))
                if failure == 'error':
                    self.lib.lower_fail(covered)
                elif failure == 'missing':
                    self.lib.lower_missing(covered)
                else:
                    self.lib.lower(covered, self.lib.node(b'/outside/system'))
                filesystem = self.lib.mount_vnode(covered)
                exe = self.lib.child(self.lib.child(filesystem, b'sys', 2), b'SceSysCore.elf', 1)
                self.lib.exec_vnode(exe)
                self.assert_profile(DEFAULT)
                self.assertEqual((self.lib.held(), self.lib.logged()), (0, 1))

    def test_backing_resolution_failures_default_and_release_references(self):
        for failing, missing in (('file', False), ('root', False),
                                 ('file', True), ('root', True)):
            with self.subTest(failing=failing, missing=missing):
                self.lib.reset(b'/jails/sony')
                root = self.lib.node(b'/jails/sony')
                exe = self.lib.node(b'/jails/sony/system_ex/app/NPXS20001/eboot.bin')
                self.lib.make_file(exe)
                fail = self.lib.lower_missing if missing else self.lib.lower_fail
                fail(exe if failing == 'file' else root)
                self.lib.exec_vnode(exe)
                self.assert_profile(DEFAULT)
                self.assertEqual((self.lib.held(), self.lib.logged()), (0, 1))

    def test_service_exec_then_unknown_child_resets_identity(self):
        # Independent expectations from t2_authinfo_services.expected (+0x00..+0x40),
        # including ShellCore's caps[1] and the two root services' distinct attrs[2].
        def measured(authid, shell=False, root=False):
            return (0x3800000000000000 | authid,
                    [0x40001c0000000000, 0x900000000000ff00 if shell else 0x800000000000ff00,
                     0, 0],
                    [0x4000400080000000, 0x8000000000000000,
                     0x0010000000000000 if root else 0x0800000000000000, 0xf0000000ffff4000],
                    2, 0x20)

        self.lib.exec_path(b'/system/sys/SceSysCore.elf')
        self.assert_profile(measured(7))
        for path, profile in (
                (b'/system/sys/SceSysCore.elf', measured(7)),
                (b'/system/vsh/SceShellCore.elf', measured(0x10, shell=True)),
                (b'/system/sys/fs_cleaner.elf', measured(0x1d)),
                (b'/system/sys/orbis_audiod.elf', measured(5)),
                (b'/system/sys/GnmCompositor.elf', measured(9)),
                (b'/system/sys/SceVdecProxy.elf', measured(3)),
                (b'/system/sys/SceVencProxy.elf', measured(4)),
                (b'/SceSysAvControl.elf', measured(0x1f, root=True)),
                (b'/mini-syscore.elf', measured(0x22, root=True))):
            with self.subTest(path=path):
                self.lib.exec_path(path)
                self.assert_profile(profile)
                self.assertFalse(self.lib.title())
                # Same process executes an unknown child: even a system directory or basename
                # cannot preserve the service's caps/flags/title boundary.
                for unknown in (path + b'.unknown', b'/system/sys/unknown-child.elf',
                                b'/app0/fs_cleaner.elf'):
                    self.lib.exec_path(unknown)
                    self.assert_profile(DEFAULT)
                    self.assertTrue(self.lib.title())
                self.assertEqual(self.lib.held(), 0)


class FileAuthinfo(AuthinfoHarness, unittest.TestCase):
    def read_file(self, path):
        buf = C.create_string_buffer(b'\xa5' * 0x98, 0x98)
        rc = self.lib.file_info(path, C.addressof(buf))
        self.assertEqual(self.lib.held(), 0)
        return rc, buf.raw

    def test_target_policy_not_caller_and_default(self):
        self.lib.exec_path(b'/system/sys/SceSysCore.elf')
        self.lib.exec_path(b'/system/vsh/SceShellCore.elf')
        rc, raw = self.read_file(b'/system/sys/SceSysCore.elf')
        self.assertEqual((rc, raw), (0, words(SYSCORE) + b'\xa5' * 16))
        self.assertEqual(raw[0x38], 6)  # Not hardcoded zero or caller's attrs.
        idx = self.lib.node(b'/system_ex/app/NPXS20001/eboot.bin')
        self.lib.make_file(idx)
        rc, raw = self.read_file(b'/system_ex/app/NPXS20001/eboot.bin')
        self.assertEqual((rc, raw), (0, words(DEFAULT) + b'\xa5' * 16))
        self.assertEqual(self.lib.retval(), 0)

    def test_title_namespace_then_type_then_permission_without_read_or_copyout(self):
        self.lib.exec_path(b'/unknown')
        for path in (b'/app0/eboot.bin', b'/app0/sce_sys/param.sfo', b'/dev/null'):
            node = self.lib.node(path)
            self.lib.make_file(node)
        # Fail access, header read and output copy if they are attempted.
        self.lib.file_errors(errno.EACCES, errno.EIO, 1, 0)
        for path, expected in (
                (b'/app0/eboot.bin', errno.EPERM),
                (b'/app0/sce_sys/param.sfo', errno.EPERM),  # visible VM content
                (b'/app0', errno.EINVAL),
                (b'/system/common/lib/libkernel.sprx', errno.ENOENT),
                (b'/nonexistent', errno.ENOENT),
                (None, errno.EFAULT), (b'x'*1024, 63)):
            with self.subTest(path=path):
                self.assertEqual(self.read_file(path), (expected, b'\xa5'*0x98))
                self.assertEqual(self.lib.file_info(path, 1), expected)
                self.assertEqual(self.lib.held(), 0)
        # The double's non-VREG node also represents /dev/null's type check.
        self.lib.make_device(self.lib.node(b'/dev/null'))
        self.assertEqual(self.read_file(b'/dev/null'), (errno.EINVAL, b'\xa5'*0x98))
        self.assertEqual(self.read_file(b'/app0/sce_sys/missing.sfo'),
                         (errno.ENOENT, b'\xa5'*0x98))

    def test_refusals_preserve_output_log_and_release(self):
        self.lib.exec_path(b'/unknown')
        self.assertEqual(self.read_file(b'/unknown'), (errno.EPERM, b'\xa5' * 0x98))
        self.lib.exec_path(b'/system/sys/SceSysCore.elf')
        for path, error in ((b'/missing', errno.ENOENT), (b'/system', errno.EINVAL),
                            (None, errno.EFAULT), (b'x'*1024, 63)):
            with self.subTest(path=path):
                before = self.lib.logged()
                self.assertEqual(self.read_file(path), (error, b'\xa5' * 0x98))
                self.assertGreater(self.lib.logged(), before)
        for access, read, short, magic, error in (
                (errno.EACCES,0,0,0x464c457f,errno.EACCES),
                (0,errno.EIO,0,0x464c457f,errno.EIO),
                (0,0,1,0x464c457f,errno.ENOEXEC), (0,0,0,0,errno.ENOEXEC)):
            self.lib.file_errors(access,read,short,magic)
            self.assertEqual(self.read_file(b'/system/sys/SceSysCore.elf'),
                             (error,b'\xa5'*0x98))
        self.lib.file_errors(0,0,0,0x1d3d154f)
        self.assertEqual(self.read_file(b'/system/sys/SceSysCore.elf')[0],0)
        self.assertEqual(self.lib.file_info(b'/system/sys/SceSysCore.elf',1),errno.EFAULT)
        self.assertEqual(self.lib.held(),0)
        self.lib.native_caller()
        self.assertEqual(self.read_file(b'/system/sys/SceSysCore.elf'),
                         (errno.ESRCH,b'\xa5'*0x98))


class FreeBSDCompilation(unittest.TestCase):
    """Compile production and guest C against FreeBSD's headers at the pin, not just doubles."""
    def test_kernel_and_guest_translation_units(self):
        cc = os.environ.get('CC') or shutil.which('clang')
        freebsd = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        if not (freebsd / 'sys/sys/param.h').exists():
            self.skipTest('no FreeBSD source tree')
        with tempfile.TemporaryDirectory(prefix='orbis-authinfo-headers-') as tmp:
            Path(tmp, 'machine').symlink_to(freebsd / 'sys/amd64/include')
            Path(tmp, 'x86').symlink_to(freebsd / 'sys/x86/include')
            common = [cc, '-target', 'x86_64-unknown-freebsd15', '-ffreestanding',
                      '-fsyntax-only', '-std=gnu11', '-nostdinc', '-Wall', '-Wextra',
                      '-Werror', '-I', tmp, '-I', str(freebsd / 'sys'),
                      '-I', str(freebsd / 'include'), '-I', str(REPO / 'kernel/sys')]
            kernel = ['-D_KERNEL', '-DKLD_MODULE', '-Wno-unused-parameter']
            # vnode_if.h is generated by the kernel build: use the obj tree's if there is one.
            obj = Path(os.environ.get('MAKEOBJDIRPREFIX', '~/src/orbkit-dev/obj')).expanduser()
            kobj = Path(f'{obj}{freebsd.resolve()}/amd64.amd64/sys/OPENPROSPERO')
            if not (kobj / 'vnode_if.h').exists():
                self.skipTest(f'no kernel build at {kobj} (vnode_if.h)')
            kernel += ['-I', str(kobj)]
            for source, flags in (
                    ('kernel/sys/compat/sce/sce_authinfo.c', kernel),
                    ('kernel/sys/compat/sce/imgact_sce.c', kernel),
                    ('kernel/sys/compat/sce/sce_sysctl.c', kernel),
                    ('tests/orbis/images/authinfo.c', ['-I', str(REPO / 'tests/orbis/images')]),
                    ('tests/orbis/images/authinfo_native.c',
                     ['-I', str(REPO / 'tests/orbis/images')]),
                    ('tests/orbis/images/authinfo_idps.c',
                     ['-I', str(REPO / 'tests/orbis/images')])):
                with self.subTest(source=source):
                    result = subprocess.run([*common, *flags, str(REPO / source)],
                                            capture_output=True, text=True)
                    self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == '__main__':
    unittest.main()
