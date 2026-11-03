"""Host checks of the production Sony-only thread adapters; no guest or console."""
import ctypes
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
SHIM = r"""
#include <errno.h>
#include <stdbool.h>
struct thread { long td_retval[2]; };
struct thr_kill_args { long id; int sig; };
struct orbis_thr_kill_args { long id; int sig; };
struct thr_set_name_args { long id; const char *name; };
struct orbis_thr_set_name_args { long id; const char *name; };
struct sched_get_priority_max_args { int policy; };
struct sched_get_priority_min_args { int policy; };
struct orbis_sched_get_priority_max_args { int policy; };
struct orbis_sched_get_priority_min_args { int policy; };
static int result, calls, seen_sig;
static int sched_calls, seen_policy;
static long seen_id;
static const char *seen_name;
static int sys_thr_kill(struct thread *td, struct thr_kill_args *ap) {
 (void)td; calls++; seen_id=ap->id; seen_sig=ap->sig; return result;
}
static int sys_thr_set_name(struct thread *td, struct thr_set_name_args *ap) {
 (void)td; calls++; seen_id=ap->id; seen_name=ap->name; return result;
}
int sys_sched_get_priority_max(struct thread *td, struct sched_get_priority_max_args *ap) {
 sched_calls++; seen_policy=ap->policy;
 if (!result) td->td_retval[0]=9876;
 return result;
}
int sys_sched_get_priority_min(struct thread *td, struct sched_get_priority_min_args *ap) {
 sched_calls++; seen_policy=ap->policy;
 if (!result) td->td_retval[0]=9876;
 return result;
}
"""
API = r"""
int kill_probe(long id, int sig, int error) {
 struct thread td={0}; struct orbis_thr_kill_args ap={id,sig};
 calls=0; result=error;
 int r=sys_orbis_thr_kill(&td,&ap);
 return calls==1 && seen_id==id && seen_sig==sig ? r : -1;
}
int name_probe(long id, const char *name, int error) {
 struct thread td={0}; struct orbis_thr_set_name_args ap={id,name};
 calls=0; result=error;
 int r=sys_orbis_thr_set_name(&td,&ap);
 return calls==1 && seen_id==id && seen_name==name ? r : -1;
}
int priority_probe(int upper, int policy, int error, long *value, int *native_calls) {
 struct thread td={{1234,5678}};
 struct orbis_sched_get_priority_max_args max_ap={policy};
 struct orbis_sched_get_priority_min_args min_ap={policy};
 sched_calls=0; seen_policy=0; result=error;
 int r=upper ? sys_orbis_sched_get_priority_max(&td,&max_ap) :
               sys_orbis_sched_get_priority_min(&td,&min_ap);
 *value=td.td_retval[0]; *native_calls=sched_calls;
 return td.td_retval[1]==5678 && (!sched_calls || seen_policy==policy) ? r : -1;
}
"""


class ThreadAdapters(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-start-")
        cls.addClassCleanup(cls.tmp.cleanup)
        cc = os.environ.get("CC") or shutil.which("clang")
        if not cc:
            raise RuntimeError("host clang required (CC)")
        src = (REPO / "kernel/sys/compat/orbis/orbis_misc.c").read_text()
        # Compile the complete production adapters, with only native calls replaced.
        src = src[src.index("/*\n * S06 E1"):]
        cfile = Path(cls.tmp.name) / "threads.c"
        lib = Path(cls.tmp.name) / "threads.so"
        cfile.write_text(SHIM + src + API)
        subprocess.run([cc, "-shared", "-fPIC", "-Wall", "-Wextra", "-Werror",
                        str(cfile), "-o", str(lib)], check=True, capture_output=True)
        cls.lib = ctypes.CDLL(str(lib))
        cls.lib.kill_probe.argtypes = [ctypes.c_long, ctypes.c_int, ctypes.c_int]
        cls.lib.name_probe.argtypes = [ctypes.c_long, ctypes.c_char_p, ctypes.c_int]
        cls.lib.priority_probe.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_int,
                                          ctypes.POINTER(ctypes.c_long), ctypes.POINTER(ctypes.c_int)]

    def test_sony_priority_bounds_do_not_call_native_handlers(self):
        for policy, lower, upper in ((1, 256, 767), (3, 256, 767)):
            for maximum, expected in ((0, lower), (1, upper)):
                with self.subTest(policy=policy, maximum=maximum):
                    value, calls = ctypes.c_long(), ctypes.c_int()
                    self.assertEqual(self.lib.priority_probe(maximum, policy, errno.EINVAL,
                                                            ctypes.byref(value), ctypes.byref(calls)), 0)
                    self.assertEqual(value.value, expected)
                    self.assertEqual(calls.value, 0)

    def test_invalid_priority_policies_return_einval_without_native_calls(self):
        for policy in (0, 2, 4, 999, -1, -(1 << 31), (1 << 31) - 1):
            for maximum in (0, 1):
                for error in (0, errno.EINVAL, errno.EPERM, errno.EFAULT):
                    with self.subTest(policy=policy, maximum=maximum, error=error):
                        value, calls = ctypes.c_long(), ctypes.c_int()
                        self.assertEqual(self.lib.priority_probe(maximum, policy, error,
                                                                ctypes.byref(value), ctypes.byref(calls)), errno.EINVAL)
                        self.assertEqual(value.value, 1234)
                        self.assertEqual(calls.value, 0)

    def test_priority_matrix_matches_measured_console_record(self):
        record = (REPO / 'tests/experiments/t6_sched_priority.expected').read_text()
        rows = re.findall(r'query phase matrix nr (332|333) policy (-?\d+) '
                          r'raw (-?\d+) hex [0-9a-f]+ cf ([01])', record)
        self.assertEqual(len(rows), 12)
        self.assertEqual({(int(nr), int(policy)) for nr, policy, _, _ in rows},
                         {(nr, policy) for nr in (332, 333) for policy in (0, 1, 2, 3, 4, 999)})
        for nr, policy, raw, cf in rows:
            with self.subTest(nr=nr, policy=policy):
                value, calls = ctypes.c_long(), ctypes.c_int()
                rc = self.lib.priority_probe(nr == '332', int(policy), 0,
                                             ctypes.byref(value), ctypes.byref(calls))
                self.assertEqual(rc, int(raw) if cf == '1' else 0)
                self.assertEqual(value.value, 1234 if cf == '1' else int(raw))
                self.assertEqual(calls.value, 0)

    def test_measured_minus_one_results(self):
        self.assertEqual(self.lib.kill_probe(-1, 0, errno.ESRCH), 0)
        self.assertEqual(self.lib.name_probe(-1, b"x", errno.ESRCH), 0)

    def test_kill_keeps_unmeasured_ids_and_signals(self):
        for tid, sig in ((1, 0), (0, 0), (-2, 0), (-1, 1), (-1, 200)):
            with self.subTest(tid=tid, sig=sig):
                self.assertEqual(self.lib.kill_probe(tid, sig, errno.ESRCH), errno.ESRCH)

    def test_name_keeps_unmeasured_ids(self):
        for tid in (0, 1, -2, 12345):
            with self.subTest(tid=tid):
                self.assertEqual(self.lib.name_probe(tid, b"x", errno.ESRCH), errno.ESRCH)

    def test_other_errors_and_success_are_delegated(self):
        for error in (0, errno.EFAULT, errno.EINVAL, errno.EPERM):
            with self.subTest(error=error):
                self.assertEqual(self.lib.kill_probe(-1, 0, error), error)
                self.assertEqual(self.lib.name_probe(-1, b"x", error), error)
                self.assertEqual(self.lib.name_probe(-1, None, error), error)


class GuestOracles(unittest.TestCase):
    """Exercise the guest's actual oracles with bad syscall results, on the host."""

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-start-oracles-")
        cls.addClassCleanup(cls.tmp.cleanup)
        src = (REPO / "tests/orbis/images/start_syscalls.c").read_text()
        shim = r"""
typedef unsigned long u64;
typedef long i64;
#define EINVAL 22
#define ENOSYS 78
static int kill_errno, kill_calls, disappear_after;
static i64 sc6(i64 nr, i64 a, i64 b, i64 c, i64 d, i64 e, i64 g, int *f) {
 (void)a; (void)b; (void)c; (void)d; (void)e; (void)g;
 if (nr == 433) {
  int error = kill_calls++ >= disappear_after ? kill_errno : 0;
  *f = error != 0; return error;
 }
 *f = nr != 240; return *f ? ENOSYS : 0;
}
static void out(const char *s) { (void)s; }
#define main guest_main
"""
        api = r"""
int exit_probe(int error, int after, long completion, int returned) {
 kill_errno=error; kill_calls=0; disappear_after=after;
 done=completion; exit_returned=returned;
 return wait_for_exit(123);
}
int fd_probe(const int *data, unsigned long len, long fd) {
 return fd_type(data, len, fd);
}
"""
        cfile = Path(cls.tmp.name) / "oracles.c"
        lib = Path(cls.tmp.name) / "oracles.so"
        cfile.write_text(shim + src.replace('#include "sce_test.h"', '') + api)
        cc = os.environ.get("CC") or shutil.which("clang")
        subprocess.run([cc, "-shared", "-fPIC", "-Wall", "-Wextra", "-Werror",
                        str(cfile), "-o", str(lib)], check=True, capture_output=True)
        cls.lib = ctypes.CDLL(str(lib))
        cls.lib.exit_probe.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_long, ctypes.c_int]
        cls.lib.fd_probe.argtypes = [ctypes.POINTER(ctypes.c_int), ctypes.c_ulong, ctypes.c_long]

    def test_exit_requires_termination_and_completion(self):
        self.assertEqual(self.lib.exit_probe(errno.ESRCH, 2, 1, 0), 1)
        for error, after, completion, returned in (
                (0, 0, 1, 1),  # writes done then returns, remains alive
                (0, 0, 1, 0),  # writes done but never terminates
                (errno.ENOSYS, 0, 1, 0),
                (errno.EINVAL, 0, 1, 0),
                (errno.ESRCH, 0, 0, 0),  # termination without state write
                (errno.ESRCH, 0, 1, 1)):
            with self.subTest(error=error, completion=completion, returned=returned):
                self.assertEqual(self.lib.exit_probe(error, after, completion, returned), 0)

    def test_filedesc_oracle_rejects_wrong_and_malformed_descriptors(self):
        def probe(words, size=None):
            data = (ctypes.c_int * len(words))(*words)
            return self.lib.fd_probe(data, ctypes.sizeof(data) if size is None else size, 3)
        self.assertEqual(probe([12, 8, 3]), 8)
        self.assertEqual(probe([16, 1, 0, 0, 12, 8, 3]), 8)  # variable strides
        self.assertEqual(probe([12, 1, 3]), 1)  # a regular file cannot pass as SHM
        self.assertEqual(probe([12, 8, 4]), -1)
        for words, size in (([0, 8, 3], None), ([16, 8, 3], None),
                            ([13, 8, 3, 0], None), ([12, 8, 3], 8),
                            ([12, 8, 3, 12, 8, 3], None)):
            self.assertEqual(probe(words, size), -2)

    def test_writev_oracle_requires_all_bytes_in_order(self):
        sys.path.insert(0, str(REPO / "tests/orbis"))
        import run as runner
        self.assertTrue(runner.start_writev_bytes_ok("writev-bytes=73746172743a207772697465760a\n"))
        for data in (b"", b"start: ", b"writev\nstart: ", b"start: writev",
                     b"start: writev\nextra", b"start: writeX\n"):
            self.assertFalse(runner.start_writev_bytes_ok(f"writev-bytes={data.hex()}\n"))
        self.assertFalse(runner.start_writev_bytes_ok("rc=0\n"))


class KernelLayouts(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.cc = os.environ.get("CC") or shutil.which("clang")
        cls.freebsd = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-start-layout-")
        cls.addClassCleanup(cls.tmp.cleanup)
        root = Path(cls.tmp.name)
        (root / "machine").symlink_to(cls.freebsd / "sys/amd64/include")
        (root / "x86").symlink_to(cls.freebsd / "sys/x86/include")

    def compile(self, source):
        return subprocess.run([self.cc, "-target", "x86_64-unknown-freebsd15", "-ffreestanding",
                               "-fsyntax-only", "-std=gnu11", "-nostdinc",
                               "-I", self.tmp.name, "-I", str(self.freebsd / "sys"),
                               "-I", str(self.freebsd / "include"),
                               "-I", str(REPO / "kernel/sys"), "-x", "c", "-"],
                              input=source, capture_output=True, text=True)

    def test_actual_kernel_types_and_layout_drift(self):
        header = (REPO / "kernel/sys/compat/orbis/orbis_start_layout.h").read_text()
        result = self.compile(header)
        self.assertEqual(result.returncode, 0, result.stderr)
        for original, changed in (
                ("struct thr_param, 104, 8", "struct thr_param, 96, 8"),
                ("struct thr_param, rtp, 72, 8", "struct thr_param, rtp, 64, 8"),
                ("struct sigaction, sa_mask, 12, 16", "struct sigaction, sa_mask, 16, 16"),
                ("sigset_t, 16, 4", "sigset_t, 8, 4"),
                ("struct iovec, iov_len, 8, 8", "struct iovec, iov_len, 4, 8"),
                ("struct rtprio, prio, 2, 2", "struct rtprio, prio, 0, 2"),
                ("struct umtx, u_owner, 0, 8", "struct umtx, u_owner, 0, 4")):
            with self.subTest(original=original):
                result = self.compile(header.replace(original, changed))
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("static assertion failed", result.stderr)

    def test_native_filedesc_oracle_prefix(self):
        result = self.compile("""
#include <sys/param.h>
#include <sys/user.h>
#include <sys/sysctl.h>
_Static_assert(CTL_KERN == 1 && KERN_PROC == 14 && KERN_PROC_FILEDESC == 33, "MIB");
_Static_assert(KF_TYPE_SHM == 8, "SHM type");
_Static_assert(__offsetof(struct kinfo_file, kf_structsize) == 0, "record size");
_Static_assert(__offsetof(struct kinfo_file, kf_type) == 4, "type");
_Static_assert(__offsetof(struct kinfo_file, kf_fd) == 8, "fd");
_Static_assert(sizeof(((struct kinfo_file *)0)->kf_fd) == 4, "int width");
""")
        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
