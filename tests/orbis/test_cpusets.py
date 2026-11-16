"""Execute the production cpuset adapter against native-call doubles.

Only clipping, error delegation and exec boundary decisions are modeled here;
the cpusets guest group verifies FreeBSD scheduler and cpuset lifetimes.
"""
import ctypes
import errno
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
SHIM = r"""
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include <errno.h>
#include <string.h>
typedef int cpusetid_t;
typedef struct { unsigned long bits[2]; } cpuset_t;
struct cpuset { cpuset_t cs_mask; };
struct prison { struct cpuset *pr_cpuset; };
struct ucred { struct prison *cr_prison; };
struct proc { int unused; };
struct thread { struct ucred *td_ucred; };
struct cpuset_args { cpusetid_t *setid; };
struct orbis_cpuset_setaffinity_args {
 int level, which; long id; size_t cpusetsize; const cpuset_t *mask;
};
struct cpuset_copy_cb {
 int (*cpuset_copyin)(const void *, void *, size_t);
 int (*cpuset_copyout)(const void *, void *, size_t);
};
#define CPU_WHICH_CPUSET 3
#define CPU_WHICH_TID 1
#define CPU_WHICH_PID 2
#define CPU_WHICH_JAIL 5
#define CPU_WHICH_TIDPID 9
#define CPU_LEVEL_ROOT 1
#define CPU_LEVEL_WHICH 3
#define MIN(a,b) ((a)<(b)?(a):(b))
#define CPU_ZERO(d) memset((d),0,sizeof(*(d)))
#define CPU_EMPTY(d) (!((d)->bits[0]|(d)->bits[1]))
#define CPU_AND(d,a,b) do { for (int i=0;i<2;i++) (d)->bits[i]=(a)->bits[i]&(b)->bits[i]; } while (0)
static struct cpuset root, child;
static struct prison prison = {&root};
static struct ucred cred = {&prison};
static struct thread td = {&cred};
static cpuset_t all_cpus, installed;
static int jailed_result, lookup_error, create_error, copy_error, native_error;
static int query_error, queries;
static int base_child, lookups, releases, creates, mutations, seen_level, seen_which;
static long seen_id;
static int jailed(struct ucred *cr) { (void)cr; return jailed_result; }
static int cpuset_which(int which, long id, struct proc **p,
 struct thread **t, struct cpuset **set) {
 if (which!=3 || id!=-1) return EINVAL;
 lookups++; *p=NULL; *t=NULL; *set=base_child?&child:&root; return lookup_error;
}
static void cpuset_rel(struct cpuset *set) { (void)set; releases++; }
static int sys_cpuset(struct thread *t, struct cpuset_args *args) {
 (void)t; creates++;
 if (!create_error) { *args->setid=77; base_child=1; }
 return create_error;
}
static int copyin(const void *u, void *k, size_t n) {
 if (copy_error) return copy_error;
 memcpy(k,u,n); return 0;
}
static int fubyte(const void *p) { return *(const unsigned char *)p; }
static int kern_cpuset_getaffinity(struct thread *t, int level, int which,
 long id, size_t size, cpuset_t *mask) {
 (void)t; (void)level; (void)which; (void)id; (void)size;
 queries++; *mask=root.cs_mask; return query_error;
}
static int kern_cpuset_setaffinity(struct thread *t, int level, int which,
 long id, cpuset_t *mask) {
 (void)t; installed=*mask;
 seen_level=level; seen_which=which; seen_id=id;
 mutations++;
 return native_error;
}
"""
API = r"""
int clip_probe(unsigned long requested0, unsigned long requested1,
 unsigned long allowed0, unsigned long allowed1, unsigned long online0,
 unsigned long online1, int copyerr, int nativeerr, int level, int which, long id) {
 cpuset_t mask={{requested0,requested1}};
 struct orbis_cpuset_setaffinity_args args={level,which,id,sizeof(mask),&mask};
 root.cs_mask.bits[0]=allowed0; root.cs_mask.bits[1]=allowed1;
 all_cpus.bits[0]=online0; all_cpus.bits[1]=online1;
 copy_error=copyerr; native_error=nativeerr; mutations=queries=query_error=0;
 return sys_orbis_cpuset_setaffinity(&td,&args);
}
unsigned long seen_word(int i) { return installed.bits[i]; }
int mutation_count(void) { return mutations; }
int selector_ok(int level, int which, long id) {
 return seen_level==level && seen_which==which && seen_id==id;
}
int unknown_empty_probe(void) {
 cpuset_t mask={{0xc0,0}};
 struct orbis_cpuset_setaffinity_args args={2,3,2147483647,sizeof(mask),&mask};
 root.cs_mask.bits[0]=all_cpus.bits[0]=3;
 root.cs_mask.bits[1]=all_cpus.bits[1]=0;
 copy_error=0; native_error=EDEADLK; query_error=ESRCH;
 mutations=queries=0;
 return sys_orbis_cpuset_setaffinity(&td,&args);
}
int excess_probe(int byte) {
 unsigned char bytes[sizeof(cpuset_t)+1]; memset(bytes,0,sizeof bytes);
 bytes[0]=1; bytes[sizeof(cpuset_t)]=(unsigned char)byte;
 struct orbis_cpuset_setaffinity_args args={2,3,77,sizeof(bytes),(const cpuset_t *)bytes};
 root.cs_mask.bits[0]=all_cpus.bits[0]=3;
 root.cs_mask.bits[1]=all_cpus.bits[1]=0;
 copy_error=native_error=query_error=0; mutations=0;
 return sys_orbis_cpuset_setaffinity(&td,&args);
}
int exec_probe(int is_child, int jailed_value, int lookuperr, int createerr) {
 cpusetid_t scratch=-1;
 lookups=releases=creates=0; base_child=is_child; jailed_result=jailed_value;
 lookup_error=lookuperr; create_error=createerr;
 return sce_cpuset_exec(&td,(uintptr_t)&scratch);
}
int lookup_count(void) { return lookups; }
int release_count(void) { return releases; }
int create_count(void) { return creates; }
"""


class Adapter(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-cpusets-")
        cls.addClassCleanup(cls.tmp.cleanup)
        source = (REPO / "kernel/sys/compat/sce/sce_cpuset.c").read_text()
        source = "\n".join(x for x in source.splitlines() if not x.startswith("#include"))
        path = Path(cls.tmp.name)
        (path / "adapter.c").write_text(SHIM + source + API)
        cc = os.environ.get("CC") or shutil.which("clang")
        subprocess.run([cc, "-shared", "-fPIC", "-std=c11", "-Wall", "-Wextra", "-Werror",
                        str(path / "adapter.c"), "-o", str(path / "adapter.so")],
                       capture_output=True, check=True)
        cls.lib = ctypes.CDLL(str(path / "adapter.so"))
        cls.lib.clip_probe.argtypes = [ctypes.c_ulong] * 6 + [ctypes.c_int] * 4 + [ctypes.c_long]
        cls.lib.seen_word.argtypes = [ctypes.c_int]
        cls.lib.seen_word.restype = ctypes.c_ulong
        cls.lib.exec_probe.argtypes = [ctypes.c_int] * 4
        cls.lib.selector_ok.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_long]

    def test_retail_and_expansion_masks_are_intersected_with_jail_and_online_cpus(self):
        for request, allowed, online, expected in (
                (0xc0, 0xff, 0xff, 0xc0), (0xe0, 0xff, 0xff, 0xe0),
                (0xff, 0x85, 0x81, 0x81), (0xc0, 0x3, 0xff, 0),
                (0x1ff, 0xff, 0xff, 0xff)):
            with self.subTest(request=request, allowed=allowed):
                self.assertEqual(self.lib.clip_probe(request, 0xff, allowed, 0x81,
                                                     online, 0x80, 0, 0, 2, 3, 77), 0)
                self.assertEqual(self.lib.seen_word(0), expected)
                self.assertEqual(self.lib.seen_word(1), 0x80)
                self.assertEqual(self.lib.mutation_count(), 1)

    def test_copy_fault_does_not_reach_native_mutation(self):
        self.assertEqual(self.lib.clip_probe(0xff, 0, 3, 0, 3, 0,
                                             errno.EFAULT, 0, 2, 3, 77), errno.EFAULT)
        self.assertEqual(self.lib.mutation_count(), 0)

    def test_native_errors_and_all_selector_values_pass_through(self):
        for level, which, ident in ((2, 3, 77), (3, 1, -1), (1, 2, -1),
                                     (2, 3, 2147483647), (99, 99, -2)):
            for error in (errno.EPERM, errno.ESRCH, errno.EINVAL, errno.EDEADLK, 0):
                with self.subTest(level=level, which=which, error=error):
                    self.assertEqual(self.lib.clip_probe(0xff, 0, 3, 0, 3, 0,
                                                         0, error, level, which, ident), error)
                    self.assertTrue(self.lib.selector_ok(level, which, ident))

    def test_unknown_id_is_still_esrch_when_clipping_would_empty_the_mask(self):
        self.assertEqual(self.lib.unknown_empty_probe(), errno.ESRCH)
        self.assertEqual(self.lib.mutation_count(), 0)

    def test_tidpid_selector_is_clipped_and_unknown_selector_is_delegated(self):
        for which, expected in ((9, 3), (10, 0xff)):
            with self.subTest(which=which):
                self.assertEqual(self.lib.clip_probe(0xff, 0, 3, 0, 3, 0,
                                                     0, 0, 3, which, 200100), 0)
                self.assertTrue(self.lib.selector_ok(3, which, 200100))
                self.assertEqual(self.lib.seen_word(0), expected)
                self.assertEqual(self.lib.mutation_count(), 1)

    def test_native_excess_size_rules_are_kept(self):
        self.assertEqual(self.lib.excess_probe(0), 0)
        self.assertEqual(self.lib.excess_probe(1), errno.EINVAL)
        self.assertEqual(self.lib.mutation_count(), 0)

    def test_native_exec_preserves_an_administrator_assigned_child(self):
        self.assertEqual(self.lib.exec_probe(1, 1, 0, 0), 0)
        self.assertEqual(self.lib.create_count(), 0)
        self.assertEqual(self.lib.lookup_count(), 1)
        self.assertEqual(self.lib.release_count(), 1)

    def test_exec_detaches_only_the_dedicated_jail_root(self):
        for child in (0, 1):
            self.assertEqual(self.lib.exec_probe(child, 1, 0, 0), 0)
            self.assertEqual(self.lib.create_count(), 1 - child)
            self.assertEqual(self.lib.release_count(), 1)

    def test_creation_lookup_and_unjailed_errors_are_not_hidden(self):
        self.assertEqual(self.lib.exec_probe(0, 1, errno.ESRCH, 0), errno.ESRCH)
        self.assertEqual(self.lib.release_count(), 0)
        self.assertEqual(self.lib.create_count(), 0)
        self.assertEqual(self.lib.exec_probe(0, 1, 0, errno.ENOMEM), errno.ENOMEM)
        self.assertEqual(self.lib.exec_probe(0, 0, 0, 0), errno.EPERM)
        self.assertEqual(self.lib.create_count(), 0)


class NativeFixture(unittest.TestCase):
    """Run the actual native driver with worker outcomes and parent state doubled."""

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-cpusets-driver-")
        cls.addClassCleanup(cls.tmp.cleanup)
        path = Path(cls.tmp.name)
        shim = r'''
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef unsigned long u64;
typedef long i64;
static int scenario, waited, base = 7;
static u64 mask = 0xff;
static void out(const char *s) { fputs(s, stdout); }
static void sys_exit(int code) { exit(code); }
static i64 sc6(i64 nr, i64 a, i64 b, i64 c, i64 d, i64 e, i64 g, int *f)
{
    (void)b; (void)d; (void)g;
    *f = 0;
    switch (nr) {
    case 20: return 99;
    case 2: return 100;
    case 7:
        waited++;
        *(int *)b = scenario == 1 || scenario == 2 ? 256 : 0;
        if (scenario == 2 || scenario == 3) mask = 0xc0;
        return a;
    case 486: *(int *)d = base; return 0;
    case 487:
        memset((void *)e, 0, 128);
        *(u64 *)e = mask;
        if (waited) out("observed parent mask after worker\n");
        return 0;
    case 488:
        if (a == 2 && c == -1) {
            if (scenario == 4 && waited) return 0;
            *f = 1; return 1;
        }
        mask = *(u64 *)e; return 0;
    case 484: *(int *)a = base = 15; return 0;
    default: abort();
    }
}
'''
        header = (REPO / "tests/orbis/images/cpusets_test.h").read_text()
        header = header.replace('#include "sce_test.h"', '')
        driver = (REPO / "tests/orbis/images/cpusets_native.c").read_text()
        driver = driver.replace('#include "cpusets_test.h"', '')
        driver = driver.replace('int main(long *ap)', 'static int fixture_main(long *ap)')
        entry = r'''
int main(int argc, char **argv)
{
    if (argc != 2) return 2;
    scenario = (int)number(argv[1]);
    long ap[] = {2, (long)"cpusets_native", (long)"cpusets", 0, 0};
    return fixture_main(ap);
}
'''
        (path / "driver.c").write_text(shim + header + driver + entry)
        cc = os.environ.get("CC") or shutil.which("clang")
        cls.exe = path / "driver"
        subprocess.run([cc, "-std=c11", "-Wall", "-Wextra", "-Werror",
                        str(path / "driver.c"), "-o", str(cls.exe)],
                       capture_output=True, check=True)

    def test_worker_failure_still_checks_parent_without_reporting_a_false_mutation(self):
        result = subprocess.run([self.exe, "1"], capture_output=True, text=True)
        self.assertEqual(result.returncode, 1)
        self.assertIn("observed parent mask after worker", result.stdout)
        self.assertIn("ok   native jailed base and root denial are unchanged", result.stdout)
        self.assertIn("FAIL Orbis cpuset worker failed", result.stdout)
        self.assertNotIn("FAIL native jailed cpuset changed", result.stdout)

    def test_parent_mutation_and_loss_of_root_denial_still_fail(self):
        for scenario in (2, 3, 4):
            with self.subTest(scenario=scenario):
                result = subprocess.run([self.exe, str(scenario)], capture_output=True, text=True)
                self.assertEqual(result.returncode, 1)
                self.assertIn("FAIL native jailed cpuset changed", result.stdout)

    def test_success_requires_workers_and_both_native_isolation_checks(self):
        result = subprocess.run([self.exe, "0"], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0)
        self.assertIn("ok   native jailed base and root denial are unchanged", result.stdout)
        self.assertIn("ok   native admin assigned child survives Sony exec", result.stdout)
        self.assertNotIn("FAIL ", result.stdout)


if __name__ == "__main__":
    unittest.main()
