"""Synthetic PTC responses; no Orbis syscall or console connection is executed."""
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
HEADER = """
typedef unsigned int ps4abi_u32;
typedef unsigned long ps4abi_u64, ps4abi_size;
typedef void (*ps4abi_fn)(void);
ps4abi_fn ps4abi_resolve(const char *);
void ps4abi_record(const char *, const char *, ...);
"""
HARNESS = r'''
#include <assert.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>
#define M2T_PTC_TEST 1
static long raw6(long, long, long, long, long, long, long, int *);
static unsigned long tsc(void);
#include "m2t_proc_ptc.c"

/* Invented values and MIBs, not console observations. */
#define BASE 0x123456789abcdefUL
#define FREQ 3000000000UL
static const char *mode;
static unsigned tick_count, ptc_reads, lookups;
static int is(const char *s) { return strcmp(mode, s) == 0; }
static long raw6(long nr, long a, long b, long c, long d, long e, long f, int *cf)
{
    *cf = 0;
    if (nr == 232) {
        assert((a == 4 || a == 15) && !c && !d && !e && !f);
        if (is("clock_error")) { *cf = 1; return 5; }
        long *ts = (long *)b;
        ts[0] = a == 15 ? 2 : 999;
        ts[1] = is("clock_bad_nsec") ? 1000000000L : 0;
        return 0;
    }
    assert(nr == 202);
    const int *oid = (const int *)a;
    unsigned long *len = (unsigned long *)d;
    if (e) {
        assert(b == 2 && oid[0] == 0 && oid[1] == 3);
        const char *name = (const char *)e;
        assert(f == (long)strlen(name));
        assert(!strcmp(name, "kern.proc.ptc") || !strcmp(name, "machdep.tsc_freq"));
        int ptc = !strcmp(name, "kern.proc.ptc");
        lookups++;
        if (ptc && is("absent")) { *cf = 1; return 2; }
        assert(*len == MAX_MIB * sizeof(int));
        int *out = (int *)c;
        out[0] = ptc ? 101 : 202; out[1] = 303;
        *len = ptc && is("bad_mib") ? 7 : 2 * sizeof(int);
        if (ptc && is("mib_guard")) ((unsigned char *)out)[MAX_MIB * sizeof(int)] = 0;
        return 0;
    }
    assert(!f && b == 2 && oid[1] == 303);
    assert(oid[0] == 101 || oid[0] == 202);
    if (!c) { *len = 8; return 0; }
    assert(*len == CAP);
    int ptc = oid[0] == 101;
    unsigned long value = ptc ? BASE : (is("zero_freq") ? 0 : FREQ);
    if (ptc) {
        ptc_reads++;
        if (is("read_error")) { *cf = 1; return 12; }
        if (is("changed") && ptc_reads > 1) value += FREQ;
        if (is("future")) value += 100 * FREQ;
    }
    memcpy((void *)c, &value, sizeof value);
    *len = ptc && is("short_read") ? 4 : ptc && is("long_read") ? CAP + 1 : 8;
    if (ptc && is("read_guard")) ((unsigned char *)c)[CAP] = 0;
    return 0;
}
static unsigned long tsc(void)
{
    unsigned n = tick_count++;
    if (is("tsc_backwards")) n ^= 1;
    /* Both edges still increase within each bracket. Reset only at a
     * boundary: round 1 (after frequency + round 0) or the child handoff. */
    if ((is("tsc_between_rounds") && n >= 4) ||
        (is("tsc_across_threads") && n >= 8)) n -= 2;
    return BASE + 2 * FREQ + n * 1000;
}
void ps4abi_record(const char *tag, const char *fmt, ...)
{
    printf("%s ", tag);
    va_list ap;
    va_start(ap, fmt); vprintf(fmt, ap); va_end(ap);
    putchar('\n');
}
static int create(void *id, const void *attr, void *(*fn)(void *), void *arg, const char *name)
{
    assert(!attr && !strcmp(name, "m2t_proc_ptc"));
    if (is("create_error")) return 11;
    *(unsigned long *)id = 123;
    fn(arg);
    return 0;
}
static int join(unsigned long id, void **ret)
{
    assert(id == 123 && !ret);
    return is("join_error") ? 3 : 0;
}
ps4abi_fn ps4abi_resolve(const char *name)
{
    if (!strcmp(name, "scePthreadCreate")) return is("unresolved") ? 0 : (ps4abi_fn)create;
    assert(!strcmp(name, "scePthreadJoin"));
    return (ps4abi_fn)join;
}
int main(int argc, char **argv)
{
    assert(argc == 2); mode = argv[1];
    unsigned long ns;
    assert(elapsed(7500000000UL, FREQ, &ns) && ns == 2500000000UL);
    assert(elapsed(~0UL, FREQ, &ns) && ns == 6148914691236517205UL);
    assert(!elapsed(~0UL, 1, &ns));
    assert(!elapsed(1, 0, &ns));
    assert(!elapsed(1, ~0UL, &ns));
    ps4abi_main();
    assert(lookups == 2);
    assert(ptc_reads == ((is("absent") || is("bad_mib") || is("mib_guard")) ? 0 :
                        (is("create_error") || is("unresolved")) ? 3 : 4));
    return 0;
}
'''


class ProcPtcTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        clang = shutil.which("clang")
        if not clang:
            raise unittest.SkipTest("clang is required")
        cls.tmp = tempfile.TemporaryDirectory(prefix="m2t-ptc-test-")
        cls.addClassCleanup(cls.tmp.cleanup)
        root = Path(cls.tmp.name)
        (root / "ps4abi.h").write_text(HEADER)
        (root / "harness.c").write_text(HARNESS)
        cls.binary = root / "test"
        arch = ["-arch", "x86_64"] if platform.system() == "Darwin" else []
        subprocess.run([clang, *arch, "-std=c11", "-Wall", "-Wextra", "-Werror", "-O2",
                        "-I", str(root), "-I", str(REPO / "tests/experiments"),
                        str(root / "harness.c"), "-o", str(cls.binary)], check=True,
                       capture_output=True, text=True)

    def run_case(self, name):
        return subprocess.run([str(self.binary), name], check=True, capture_output=True,
                              text=True, timeout=10).stdout

    def test_app_hypothesis_and_child_relation_without_raw_values(self):
        out = self.run_case("normal")
        self.assertIn("who child round 3 op constant comparable 1 equal 1", out)
        self.assertEqual(out.count("op constant comparable 1 equal 1"), 3)
        self.assertIn("clock 15 valid 1 overlap 0 age_before_clock 0 within_1ms 1", out)
        self.assertIn("clock 4 valid 1 overlap 0 age_before_clock 1 within_1ms 0", out)
        self.assertIn("op join rc 0", out)
        for private in ("ptc_private", "mib_index", "tsc_before", "81985529216486895", "3000000000"):
            self.assertNotIn(private, out)

    def test_unresolved_and_malformed_mibs_stop_reads(self):
        for mode in ("absent", "bad_mib", "mib_guard"):
            with self.subTest(mode=mode):
                out = self.run_case(mode)
                self.assertNotIn("name kern.proc.ptc who", out)
                self.assertNotIn("op create", out)
        self.assertIn("op name2oid rc 2 cf 1", self.run_case("absent"))
        self.assertIn("outside 1 valid 0", self.run_case("mib_guard"))

    def test_failed_or_malformed_reads_cannot_support_hypothesis(self):
        for mode in ("read_error", "short_read", "long_read", "read_guard",
                     "zero_freq", "future", "tsc_backwards", "clock_error", "clock_bad_nsec"):
            with self.subTest(mode=mode):
                out = self.run_case(mode)
                self.assertNotIn("op compare clock 15 valid 1", out)
                self.assertNotIn("op compare clock 4 valid 1", out)
        self.assertIn("op read rc 12 cf 1", self.run_case("read_error"))
        self.assertIn("outside 1 valid_u64 0", self.run_case("read_guard"))

    def test_nonconstant_ptc_is_reported(self):
        self.assertIn("who main round 1 op constant comparable 1 equal 0", self.run_case("changed"))

    def test_tsc_order_across_rounds_and_thread_handoff(self):
        normal = self.run_case("normal")
        for mode, who, round_no in (("tsc_between_rounds", "main", 1),
                                    ("tsc_across_threads", "child", 3)):
            with self.subTest(mode=mode):
                out = self.run_case(mode)
                prefix = f"ptc name kern.proc.ptc who {who} round {round_no} op read "
                normal_read = next(line for line in normal.splitlines() if line.startswith(prefix))
                backward_read = next(line for line in out.splitlines() if line.startswith(prefix))
                self.assertIn("tsc_ordered 1 tsc_bracket_ordered 1 "
                              "tsc_previous_comparable 1 tsc_previous_ordered 1", normal_read)
                self.assertIn("tsc_ordered 0 tsc_bracket_ordered 1 "
                              "tsc_previous_comparable 1 tsc_previous_ordered 0", backward_read)
                self.assertNotEqual(normal_read, backward_read)
                for clock in (15, 4):
                    relation = f"who {who} round {round_no} op compare clock {clock} valid "
                    self.assertIn(relation + "1", normal)
                    self.assertIn(relation + "0", out)
                self.assertIn("op join rc 0", out)

    def test_thread_errors_are_distinct(self):
        out = self.run_case("create_error")
        self.assertIn("op create rc 11", out)
        self.assertNotIn("op join", out)
        self.assertIn("op join rc 3", self.run_case("join_error"))
        out = self.run_case("unresolved")
        self.assertIn("op thread_symbols create 0 join 1", out)
        self.assertNotIn("op create", out)


if __name__ == "__main__":
    unittest.main()
