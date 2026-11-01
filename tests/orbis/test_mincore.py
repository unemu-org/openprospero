"""Execute production Orbis 78 with native mincore/user-access doubles; no VM."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

import run

REPO = Path(__file__).resolve().parents[2]
SHIM = r'''
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>
#define PAGE_SIZE 4096UL
#define SCE_PAGE_SIZE 16384UL
#define SCE_PAGE_MASK 16383UL
#define MINCORE_INCORE 1
#define MINCORE_REFERENCED 2
#define MINCORE_MODIFIED 4
#define MINCORE_REFERENCED_OTHER 8
#define MINCORE_MODIFIED_OTHER 16
#define roundup2(x,y) (((x)+((y)-1))&~((y)-1))
#define rounddown2(x,y) ((x)&~((y)-1))
struct vm_map { uintptr_t max; };
typedef struct vm_map *vm_map_t;
typedef void *vm_map_entry_t;
struct vmspace { struct vm_map vm_map; };
struct proc { struct vmspace *p_vmspace; };
struct thread { struct proc *td_proc; long td_retval[2]; };
struct orbis_mincore_args { const void *addr; size_t len; char *vec; };
static uintptr_t vm_map_max(struct vm_map *m) { return m->max; }
static unsigned char vec[64], native[16];
static uintptr_t seen[16], hole;
static size_t seen_len[16];
static int calls, writes, read_fault, fail_write;
static size_t capacity;
static int locked;
static void vm_map_lock_read(vm_map_t m) { (void)m; assert(!locked); locked = 1; }
static void vm_map_unlock_read(vm_map_t m) { (void)m; assert(locked); locked = 0; }
static int vm_map_lookup_entry(vm_map_t m, uintptr_t addr, vm_map_entry_t *entry) {
 (void)m; assert(locked); *entry = NULL;
 return addr >= 0x10000 && addr < 0x20000 && addr != hole;
}
static int valid(const void *p) {
 return (uintptr_t)p >= (uintptr_t)vec && (uintptr_t)p < (uintptr_t)vec + capacity;
}
static int subyte(void *p, int value) {
 writes++;
 if (!valid(p) || writes == fail_write) return -1;
 *(unsigned char *)p = value; return 0;
}
static int fubyte(const void *p) {
 if (!valid(p) || read_fault) return -1;
 return *(const unsigned char *)p;
}
static int kern_mincore(struct thread *td, uintptr_t addr, size_t len, char *out) {
 assert(calls < 16 && (addr & 4095) == 0 && (len == 0 || len == PAGE_SIZE));
 seen[calls] = addr; seen_len[calls++] = len;
 if (addr < 0x10000 || addr >= 0x20000 || addr == hole ||
     addr + len > td->td_proc->p_vmspace->vm_map.max) return ENOMEM;
 if (!len) return 0;
 return subyte(out, native[(addr - 0x10000) / PAGE_SIZE]) ? EFAULT : 0;
}
'''
CHECKS = r'''
static struct vmspace space = {{0x80000}};
static struct proc process = {&space};
static struct thread td = {&process, {99, 0}};
static void reset(size_t n) {
 memset(vec, 0xa5, sizeof(vec)); memset(native, 0, sizeof(native));
 calls = writes = read_fault = fail_write = 0; hole = 0; capacity = n;
 td.td_retval[0] = 99;
}
static int probe(uintptr_t addr, size_t len) {
 struct orbis_mincore_args a = {(const void *)addr, len, (char *)vec};
 return sys_orbis_mincore(&td, &a);
}
static void sentinels(size_t n) {
 for (size_t i = n; i < sizeof(vec); i++) assert(vec[i] == 0xa5);
}
int main(int argc, char **argv) {
 assert(argc == 2);
 if (!strcmp(argv[1], "retail")) {
  const size_t lengths[] = {0x8000, 0x1000, 0x4000};
  for (unsigned i = 0; i < 3; i++) {
   size_t n = i == 0 ? 2 : 1; reset(n); native[0] = 0x1f;
   assert(!probe(0x10000, lengths[i]) && td.td_retval[0] == 0);
   assert(calls == (int)(n * 4) && vec[0] == 0x1f);
   if (n == 2) assert(vec[1] == 0);
   sentinels(n);
  }
 } else if (!strcmp(argv[1], "rounding")) {
  const uintptr_t addresses[] = {0x11001, 0x13fff, 0x10000, 0x13fff};
  const size_t lengths[] = {1, 2, 0x4001, 0};
  const size_t counts[] = {1, 2, 2, 1};
  for (unsigned i = 0; i < 4; i++) {
   reset(counts[i]); native[3] = 0x1f;
   assert(!probe(addresses[i], lengths[i]));
   assert(calls == (int)(counts[i] * 4) && vec[0] == 0x1f);
   for (int j = 0; j < calls; j++) {
    assert(seen[j] == 0x10000 + (uintptr_t)j * PAGE_SIZE);
    assert(seen_len[j] == PAGE_SIZE);
   }
   sentinels(counts[i]);
  }
 } else if (!strcmp(argv[1], "subpages")) {
  /* OR is an adapter assumption: touching only the last native page must
   * work too. This is not an additional retail measurement. */
  for (int i = 0; i < 8; i++) {
   reset(2); native[i] = 0x1f;
   assert(!probe(0x10000, 0x8000));
   assert(vec[i / 4] == 0x1f && vec[1 - i / 4] == 0); sentinels(2);
  }
  reset(2); native[0] = 1; native[1] = 2; native[2] = 4; native[3] = 0x18;
  native[4] = 0x60; /* native superpage encoding is not a retail fact */
  assert(!probe(0x10000, 0x8000) && vec[0] == 0x1f && vec[1] == 0); sentinels(2);
 } else if (!strcmp(argv[1], "bits")) {
  for (int bits = 0; bits <= 0x1f; bits++) {
   reset(1); native[2] = bits;
   assert(!probe(0x10000, 0x4000) && vec[0] == bits); sentinels(1);
  }
 } else if (!strcmp(argv[1], "ranges")) {
  const uintptr_t addresses[] = {0x10000, UINTPTR_MAX, UINTPTR_MAX - 0x3fff,
                                0x10000, 0x80000};
  const size_t lengths[] = {SIZE_MAX, 1, 0x4000, 0x70001, 1};
  for (unsigned i = 0; i < 5; i++) {
   reset(64); assert(probe(addresses[i], lengths[i]) == ENOMEM);
   assert(calls == 0 && td.td_retval[0] == 99); sentinels(0);
  }
  reset(1); assert(probe(0x4000, 1) == ENOMEM && calls == 1); sentinels(0);
  reset(2); hole = 0x17000;
  assert(probe(0x10000, 0x8000) == ENOMEM && calls == 8); sentinels(2);
 } else if (!strcmp(argv[1], "faults")) {
  reset(0); assert(probe(0x10000, 1) == EFAULT && calls == 1); sentinels(0);
  reset(1); read_fault = 1;
  assert(probe(0x10000, 1) == EFAULT && calls == 1); sentinels(1);
  reset(1); fail_write = 5; /* final OR byte, after four native outputs */
  assert(probe(0x10000, 1) == EFAULT && calls == 4); sentinels(1);
 } else if (!strcmp(argv[1], "zero")) {
  reset(0); assert(!probe(0x10000, 0) && td.td_retval[0] == 0);
  assert(!calls && !writes && !locked); sentinels(0);
  reset(0); assert(probe(0x4000, 0) == ENOMEM && !calls && !locked); sentinels(0);
 } else { assert(0); }
 puts("Orbis mincore host PASS"); return 0;
}
'''


class MincoreAdapter(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-mincore-")
        cls.addClassCleanup(cls.tmp.cleanup)
        source = (REPO / "kernel/sys/compat/sce/sce_mincore.c").read_text()
        source = re.sub(r"^#include .*\n", "", source, flags=re.M)
        path = Path(cls.tmp.name)
        (path / "test.c").write_text(SHIM + source + CHECKS)
        cls.exe = path / "test"
        cc = os.environ.get("CC") or shutil.which("clang")
        result = subprocess.run([cc, "-Wall", "-Wextra", "-Werror",
                                 "-fsanitize=address,undefined", str(path / "test.c"),
                                 "-o", str(cls.exe)], capture_output=True, text=True)
        if result.returncode:
            raise RuntimeError(result.stderr)

    def check_case(self, name):
        result = subprocess.run([str(self.exe), name], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_retail_lengths_touched_untouched_and_sentinels(self): self.check_case("retail")
    def test_range_rounding_and_vector_capacity(self): self.check_case("rounding")
    def test_or_aggregation_including_last_subpage(self): self.check_case("subpages")
    def test_native_reference_and_modified_bits_are_retained(self): self.check_case("bits")
    def test_overflow_limits_and_native_hole_errors(self): self.check_case("ranges")
    def test_user_vector_faults(self): self.check_case("faults")
    def test_zero_length_native_mapping_check(self): self.check_case("zero")


class PagePayloadOracle(unittest.TestCase):
    @staticmethod
    def transcript(name):
        lines = (REPO / "tests/experiments" / (name + ".expected")).read_text().splitlines()
        # The mincore raw capture lacks run.begin, but a VM run must have it.
        lines = [line for line in lines if line.startswith("<118>sce.")]
        lines = [f"<118>run.begin {name}", *lines, f"<118>run.end {name}"]
        return "".join(f"[123 payload] {line}\n" for line in lines) + "rc=0\n"

    def test_records_match_with_different_addresses_and_fd(self):
        for name in ("m2_s07_mincore", "m2_s07_file_offset"):
            out = self.transcript(name)
            self.assertTrue(run.s07_pages_ok(out, name))
            # Shift addresses by 16 KiB; preserve exactly the measured low bits.
            out = re.sub(r"0x20000[89]000", lambda m: hex(int(m[0], 16) + 0x40000), out)
            out = out.replace("8589967360", "8590229504").replace("8589971456", "8590233600")
            out = out.replace("rc 13 failed 0", "rc 27 failed 0")
            self.assertTrue(run.s07_pages_ok(out, name))

    def test_each_measured_row_and_run_frame_is_required(self):
        for name in ("m2_s07_mincore", "m2_s07_file_offset"):
            out = self.transcript(name)
            for line in out.splitlines(keepends=True):
                with self.subTest(name=name, missing=line):
                    self.assertFalse(run.s07_pages_ok(out.replace(line, "", 1), name))
            self.assertFalse(run.s07_pages_ok(out.replace("[123 payload]", "root@guest # echo"), name))
            self.assertFalse(run.s07_pages_ok(out.replace("rc=0", "rc=1"), name))
            self.assertFalse(run.s07_pages_ok(out + "rc=0\n", name))

    def test_mincore_wrong_lengths_values_sentinels_and_errors_fail(self):
        name = "m2_s07_mincore"
        out = self.transcript(name)
        for old, new in (("changed-prefix 2", "changed-prefix 8"),
                         ("changed-total 2", "changed-total 8"),
                         ("1f 00 a5", "01 00 a5"), ("1f 00 a5", "1f 1f a5"),
                         ("a5 a5 a5 a5", "00 a5 a5 a5"),
                         ("rc 0 failed 0", "rc 78 failed 1"), ("low14 0x0", "low14 0x1000")):
            self.assertFalse(run.s07_pages_ok(out.replace(old, new), name), (old, new))

    def test_file_offsets_wrong_bytes_alignment_fixed_error_or_cleanup_fail(self):
        name = "m2_s07_file_offset"
        out = self.transcript(name)
        for old, new in (("11 12 13 14", "00 01 02 03"), ("44 45 46 47", "11 12 13 14"),
                         ("low14 0x1000", "low14 0x0"), ("hint 0x200008000", "hint 0x200009000"),
                         ("rc 22 failed 1", "rc 12 failed 1"), ("rc 4096", "rc 4095"),
                         ("close rc 0 failed 0", "close rc 9 failed 1"),
                         ("unlink /data/openprospero-m2-s07-file-offset.tmp rc 0 failed 0",
                          "unlink /data/openprospero-m2-s07-file-offset.tmp rc 13 failed 1")):
            self.assertFalse(run.s07_pages_ok(out.replace(old, new), name), (old, new))

    def test_pages_group_contains_both_payloads_and_the_live_contract(self):
        plan = run.make_plan({"self": {"refused": {}}}, {"pages"})
        commands = "\n".join(command[0] for command in plan.commands)
        for name in ("m2_s07_mincore", "m2_s07_file_offset"):
            self.assertIn("./exp-loader-" + name, commands)
        self.assertIn(("tests/orbis/run.py", "S07 mincore matches retail vector lengths and bytes"),
                      plan.anchors)


if __name__ == "__main__":
    unittest.main()
