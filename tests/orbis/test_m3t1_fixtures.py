"""Portable packet F checks. No compiler, linker, firmware, kernel or VM runs."""
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import build
import m3t1_fixtures as fixtures


class Contract(unittest.TestCase):
    def test_public_dispatch_clobbers_only_live_vectors_not_saved_state(self):
        # Run the production C handler with authored frames. Public dispatch
        # may use volatile vectors; corrupting the saved frame still fails.
        if not shutil.which('clang'):
            self.skipTest('clang unavailable')
        repo = Path(__file__).resolve().parents[2]
        source = (Path(build.IMAGES) / 'xlate_exact_fault.c').read_text()
        handler = source[source.index('u64 m3_expected'):source.index('static int run_exact')]
        source = r'''
#include <assert.h>
#include <stdint.h>
#include <string.h>
#include <compat/sce/sce_signal_context.h>
typedef unsigned long u64;
typedef long i64;
#define M3_FLAGS_MASK 0xcd5UL
#define M3_PAGE 16384UL
static int m3_equal(const void *a,const void *b,u64 n) { return !memcmp(a,b,n); }
static void m3_diagnostic(const char *a,const char *b,const char *c) { (void)a;(void)b;(void)c; }
static void m3_event(const char *a,const char *b,const char *c) { (void)a;(void)b;(void)c; }
static i64 m3_call(i64 a,i64 b,i64 c,i64 d) { (void)a;(void)b;(void)c;(void)d; return 0; }
''' + handler + r'''
void m3_skip(void) {}
int main(void) {
    u64 redzone[16]; for(unsigned i=0;i<16;i++)redzone[i]=0x77335511;
    struct sce_signal_context u={0};
    u.rsp=(u64)(redzone+16); m3_expected[4]=u.rsp;
    u.rip=fault_pc=0x100000123UL; fault_addr=u.addr=0x200000000UL;
    m3_has_avx=1;
    *(unsigned short *)m3_handler_fp=0x37f;
    *(unsigned *)(m3_handler_fp+24)=0x9fc0;
    m3_handler_fp[160]=0x55; m3_handler_vectors[0]=0x77;
    int sig=11;
    m3_exact_handler(sig,&sig,&u);
#ifdef IPMI_PUBLIC_ENTRY
    assert(errors==0);
#else
    assert(errors==2);
#endif
    errors=0; u.rip=fault_pc; u.fpstate[160]^=1;
    m3_exact_handler(sig,&sig,&u); assert(errors>0);
    errors=0; u.rip=fault_pc; u.fpstate[160]^=1; u.ymm_hi128[0]^=1;
    m3_exact_handler(sig,&sig,&u); assert(errors>0);
    errors=0; u.rip=fault_pc; u.ymm_hi128[0]^=1; m3_handler_flags=0x400;
    m3_exact_handler(sig,&sig,&u); assert(errors>0);
    return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='m3-exact-entry-') as tmp:
            src, exe = Path(tmp, 'entry.c'), Path(tmp, 'entry')
            src.write_text(source)
            for defines in ([], ['-DIPMI_PUBLIC_ENTRY']):
                subprocess.run(['clang', '-std=c11', '-Wall', '-Wextra', '-Werror',
                                *defines, '-I', str(repo / 'kernel/sys'), str(src),
                                '-o', str(exe)], check=True)
                subprocess.run([str(exe)], check=True)

    def test_s28_initial_mc_flags_match_native_exec(self):
        # Compile the actual handler predicate. No host vector instructions run;
        # only its final live-vector clobber is removed for host portability.
        repo = Path(__file__).resolve().parents[2]
        original = (Path(build.IMAGES) / 'signal_frame.c').read_text()
        handler = original[original.index('static int fails;'):original.index('static int install')]
        start = handler.index('    if(signal_avx)__asm__')
        handler = handler[:start] + '}\n'
        begin = handler.index('static unsigned avx_available')
        end = handler.index('static void reject', begin)
        handler = handler[:begin] + handler[end:]
        source = r'''
#include <assert.h>
#include <stdint.h>
#include <compat/sce/sce_signal_context.h>
#define SCE_TEST_H
#include <string.h>
#undef memcpy
typedef unsigned long u64;
typedef long i64;
static void out(const char *s) { (void)s; }
static i64 sc6(i64 n,i64 a,i64 b,i64 c,i64 d,i64 e,i64 f,int *err) {
 (void)b;(void)d;(void)e;(void)f;
 if(n==340) { *err=0; if(c) *(unsigned *)c=(1U<<30)|(1U<<10); return 0; }
 assert(n==417); *err=1; return a ? 22 : 14;
}
''' + handler + r'''
void signal_fault(void) {}
char signal_fault_pc[1], signal_recovery_pc[1];
int main(void) {
 unsigned char frame[0x580] __attribute__((aligned(64)));
 struct sce_signal_context *u=(void *)(frame+0x10);
 for(unsigned flags=1; flags<=3; flags+=2) {
  memset(frame,0,sizeof(frame)); handler_errors=0;
  u->rip=(u64)signal_fault_pc;u->rsp=signal_expected_rsp;
  u->len=0x480;u->flags=flags;u->uc_stack.flags=4;
  u->fpformat=0x10002;u->ownedfp=0x20002;
  memcpy(u->fpstate+0x190,pattern,16);
  int *info=(void *)((char *)u+0x500);info[0]=11;info[2]=1;
  handler(11,info,u);
  assert(handler_errors==(flags==1 ? 0 : 1));
  assert(u->rip==(u64)signal_recovery_pc);
 }
 return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='m3-s28-flags-') as tmp:
            src, exe = Path(tmp, 's28.c'), Path(tmp, 's28')
            src.write_text(source)
            subprocess.run(['clang', '-std=c11', '-Wno-incompatible-library-redeclaration',
                            '-I', str(repo / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True)

    def test_cells_are_unique_and_explicit(self):
        keys = [(c.fixture, c.name) for c in fixtures.CELLS]
        self.assertEqual(len(keys), len(set(keys)))
        self.assertEqual(set(fixtures.IMAGE_CELLS), set(fixtures.IMAGES))
        self.assertEqual(set(keys), {key for cells in fixtures.IMAGE_CELLS.values() for key in cells})
        for cell in fixtures.CELLS:
            self.assertTrue(cell.boundary)
            self.assertTrue(cell.tiers)
            self.assertEqual(cell.phases.count("handler"), cell.handlers)
            self.assertEqual(cell.phases.count("return417"), cell.handlers)
            self.assertEqual(cell.phases[-1] == "pass", not bool(cell.fatal_signal))
            for phase in cell.phases:
                self.assertEqual(fixtures.parse_marker(
                    f"M3T1 1 {cell.fixture} {cell.name} {phase}\n"),
                    (cell.fixture, cell.name, phase))

    def test_exact_initialization_and_flags_are_architectural(self):
        self.assertEqual(fixtures.DEFINED_FLAGS, sum(1 << n for n in (0, 2, 4, 6, 7, 10, 11)))
        for cell in fixtures.CELLS:
            if cell.fixture == "exact":
                self.assertEqual(cell.initialized, fixtures.GPRS)
                self.assertEqual(cell.flags_mask, fixtures.DEFINED_FLAGS)
                self.assertIn("region", cell.tiers)
        helper = next(c for c in fixtures.CELLS if c.name == "x87-helper")
        fetch = next(c for c in fixtures.CELLS if c.name == "fetch-straddle")
        self.assertIn("compiled-helper", helper.tiers)
        self.assertIn("lifter-fetch", fetch.tiers)

    def test_marker_rejects_ambiguous_or_unrecognized_input(self):
        for line in ("M3T1 2 exact load pass", "M3T1 1 exact unknown pass",
                     "M3T1 1 exact load pass extra", "M3T1 1 exact load pass\n\n",
                     "M3T1 1 exact  load pass", "M3T1 1 exact load 0x12345",
                     "M3T1 1 async features avx", "M3T1 1 exact load pass\r\n"):
            with self.subTest(line=line), self.assertRaises(ValueError):
                fixtures.parse_marker(line)

    def test_marker_never_substitutes_for_external_proof(self):
        self.assertGreaterEqual(len(fixtures.REQUIRED_EXTERNAL), 10)
        for name in ("host-recursion", "token-cross-thread", "admission-overflow-33"):
            self.assertIn(name, fixtures.HOST_CASES)
        self.assertEqual(fixtures.XI_VERSION, build.m3t2_fixtures.XI_VERSION)


class BuildRecipes(unittest.TestCase):
    def test_helpers_are_excluded_from_standalone_discovery(self):
        self.assertTrue(fixtures.ASSEMBLY_UNITS)
        self.assertFalse(fixtures.ASSEMBLY_UNITS & {p.name for p in build.xlate_static_sources()})
        for _, (source, extras, _) in fixtures.IMAGES.items():
            for unit in (source + ".c", *extras, "xlate_signal_support.c"):
                self.assertTrue((Path(build.IMAGES) / unit).is_file(), unit)

    def test_every_raw_image_has_a_public_recipe_with_matching_sources(self):
        with patch.object(build, "build_image", return_value="raw") as raw, \
                patch.object(build, "build_orbsdk_image", return_value="public") as public, \
                patch.object(build, "run", return_value="") as command, \
                patch.object(build.os, "replace") as install:
            build.build_m3t1_signal_fixtures("/llvm/clang", "lld", "sdk", "obj", "dest")
        self.assertEqual(raw.call_count, len(fixtures.IMAGES))
        self.assertEqual(public.call_count, raw.call_count)
        self.assertEqual(install.call_count, 2 * raw.call_count)
        self.assertEqual(command.call_count, raw.call_count)  # objdump only, mocked
        for (name, (source, extras, defines)), raw_call, pub_call in zip(
                fixtures.IMAGES.items(), raw.call_args_list, public.call_args_list):
            self.assertEqual(raw_call.args[2], name)
            self.assertEqual(raw_call.args[5], defines)
            self.assertEqual(pub_call.args[4:6], (source + ".c", name + "_public"))
            self.assertEqual(pub_call.args[6], (*defines, "-DIPMI_PUBLIC_ENTRY"))
            self.assertEqual(pub_call.kwargs["extra_sources"], ("xlate_signal_support.c", *extras))

    def test_lint_exemptions_are_named_and_fences_still_fail(self):
        for name in fixtures.BUILD_NAMES:
            build.lint_xlate(name, "400123: pushq %rax\n400124: vmovdqu %ymm1, %ymm0")
            with self.assertRaisesRegex(ValueError, "fence-free"):
                build.lint_xlate(name, "400123: mfence")
        for name in ("xlate_sig_unlisted", "xlate_exact_fault_fake", "xlate_regs"):
            with self.assertRaisesRegex(ValueError, "stackless"):
                build.lint_xlate(name, "400123: pushq %rax")
            with self.assertRaisesRegex(ValueError, "integer-only"):
                build.lint_xlate(name, "400123: vmovdqu %ymm1, %ymm0")


if __name__ == "__main__":
    unittest.main()
