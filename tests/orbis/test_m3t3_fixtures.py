"""Packet F host checks; no guest link/build, firmware, kernel or VM run."""
import ast
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import build
import m3t3_fixtures as fixtures
from test_m3t2_fixtures import host_program

IMAGES = Path(build.IMAGES)


def elf(*, native=False):
    """Authored synthetic metadata only, never a captured executable."""
    data = bytearray(0x8000)
    data[:8] = b"\x7fELF\x02\x01\x01" + bytes([9 if native else 0])
    struct.pack_into("<H", data, 16, 2 if native else build.ET_SCE_EXEC_ASLR)
    struct.pack_into("<Q", data, 24, 0x400100)
    struct.pack_into("<Q", data, 32, 64)
    struct.pack_into("<HH", data, 54, 56, 2)
    struct.pack_into("<II6Q", data, 64, 1, 5, 0, 0x400000, 0, 0x400, 0x400, 0x4000)
    struct.pack_into("<II6Q", data, 120, 1, 6, 0x4000, 0x404000, 0, 0x400, 0x4000, 0x4000)
    return data


class Fixtures(unittest.TestCase):
    def test_secondary_await_covers_child_wait_and_compile_hold_and_names_setup_failure(self):
        support = (IMAGES/'xlate_fork_support.c').read_text()
        await_code = support[support.index('int ff_await_ticks('):support.index('void *ff_map(')]
        join_code = support[support.index('void ff_join('):support.index('\n#endif', support.index('void ff_join('))]
        peers = (IMAGES/'xlate_fork_peers.c').read_text()
        run_code = peers[peers.index('static int run('):peers.index('FF_MAIN(run)')]
        host_program(r'''
#include <assert.h>
#include <setjmp.h>
#include <string.h>
typedef unsigned long u64; typedef long i64;
static volatile u64 secondary_done,errors;
static i64 initial_tid;
static struct { i64 done,tid; } ff_slots[3];
static int ticks,mode,exit_code; static const char *diagnostic;
static jmp_buf stopped;
static void sys_exit(int code) { exit_code=code; longjmp(stopped,1); }
static void out(const char *s) { diagnostic=s; }
static void ff_require(int ok) { assert(ok); }
static u64 ff_load(volatile u64 *p) { return *p; }
static void ff_tick(void) {
    ticks++;
    /* 5000 inner wait ticks plus ten cold-unit compile holds of 100 ms. */
    if(mode!=1 && ticks==6000)secondary_done=1;
    if(!mode && ticks==6020)ff_slots[2].done=1;
}
static i64 ff_call(i64 nr,i64 tid,i64 b,i64 c) {
    assert(nr==433 && tid==42 && b==0 && c==0); return -3;
}
static i64 ff_tid(void) { return 1; }
static int peers(int held) { (void)held; return 0; }
static void secondary(void *arg) { (void)arg; }
static int ff_spawn(unsigned i,void (*entry)(void *),void *arg) {
    assert(i==2 && entry==secondary && !arg); ff_slots[2].tid=42; return 1;
}
static void ff_event(const char *cell,const char *phase) { (void)cell; (void)phase; }
static int ff_nochild(void) { return 1; }
static int ff_result(const char *cell,int ok) { assert(!strcmp(cell,"secondary")); return !ok; }
''' + await_code + join_code + run_code + r'''
int main(void) {
    assert(run(1,0)==0 && ticks==6020 && initial_tid==1);
    for(mode=1;mode<=2;mode++) {
        ticks=exit_code=0; secondary_done=0; ff_slots[2].done=0;
        if(!setjmp(stopped)) { run(1,0); assert(0); }
        if(mode==1) {
            assert(exit_code==95 && ticks==30000);
            assert(!strcmp(diagnostic,"M3T3-SETUP secondary await failed\n"));
        } else {
            assert(exit_code==96 && ticks==9000);
            assert(!strcmp(diagnostic,"M3T3-SETUP join failed\n"));
        }
    }
    return 0;
}
''')

    def test_refusal_leg_only_calls_deferred_vfork_after_m3t4(self):
        text = (IMAGES / 'xlate_fork_resources.c').read_text()
        predicate = text[text.index('static int refused(void)'):text.index('static int busy_calls(void)')]
        host_program('''
#include <assert.h>
typedef long i64;
#define ENOSYS 78
static int calls, reaped;
static i64 ff_refuse(i64 nr,int flags) {
 assert(nr==66 && flags==0); calls++; return -ENOSYS;
}
static void ff_event(const char *cell,const char *phase) { (void)cell; (void)phase; }
static int ff_nochild(void) { reaped++; return 1; }
static int ff_result(const char *cell,int ok) { (void)cell; return !ok; }
''' + predicate + '''
int main(void) { assert(!refused()); assert(calls==1 && reaped==1); return 0; }
''')

    def test_marker_contract_rejects_old_unknown_and_partial_rows(self):
        for cell in fixtures.CELLS:
            for phase in ("begin", "pass", "fail"):
                self.assertEqual(fixtures.parse_marker(f"M3T3 1 fixture {cell.name} {phase}\n"), (cell.name, phase))
        for bad in ("M3T2 1 fixture exact pass", "M3T3 2 fixture exact pass",
                    "M3T3 1 fixture unknown pass", "M3T3 1 fixture setup pass",
                    "M3T3 1 fixture features pass", "M3T3 1 fixture exact entry",
                    "M3T3 1 fixture resources latent-retained", "M3T3 1 fixture exact avx",
                    "M3T3 1 fixture exact pass\nextra", " M3T3 1 fixture exact pass"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                fixtures.parse_marker(bad)
        self.assertEqual(fixtures.XI_VERSION, 5)

    def test_authored_c_typechecks_and_assembly_parses_without_building(self):
        if not shutil.which("clang") or not shutil.which("llvm-mc"):
            self.skipTest("clang/llvm-mc required")
        units = [(src, defs) for src, _, defs in fixtures.RAW_IMAGES.values()]
        units += [(src, ()) for src in (*fixtures.SUPPORT, "xlate_fork_public.c", "xlate_fork_native.c", "thread_suspend.c")]
        units += [(src, ("-DIPMI_PUBLIC_ENTRY",)) for src in (*fixtures.SUPPORT, "xlate_fork_public.c")]
        for src, defines in units:
            with self.subTest(src=src, defines=defines):
                result = subprocess.run(["clang", "--target=x86_64-unknown-freebsd", "-ffreestanding",
                    "-fno-builtin", "-fsyntax-only", "-std=c11", "-Wall", "-Wextra", "-Werror",
                    "-I", str(Path(build.REPO) / "kernel/sys"), *defines, str(IMAGES / src)], capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)
        for src in fixtures.ASSEMBLY_UNITS:
            subprocess.run(["llvm-mc", "-triple=x86_64-unknown-freebsd", "-filetype=null", str(IMAGES / src)], check=True, capture_output=True)
        for src in ("xlate_fork_resources.c", "xlate_fork_peers.c"):
            for block in re.findall(r"__asm__\((.*?)\);", (IMAGES / src).read_text(), re.S):
                assembly = "".join(ast.literal_eval(s) for s in re.findall(r'"(?:[^"\\]|\\.)*"', block))
                subprocess.run(["llvm-mc", "-triple=x86_64-unknown-freebsd", "-filetype=null"],
                               input=assembly, text=True, check=True, capture_output=True)

    def test_image_guard_rejects_personality_extents_wx_alignment_and_bss_holes(self):
        build.check_m3t3_image(elf())
        build.check_m3t3_image(elf(native=True), native=True)
        bads = [b"", elf()[:80], elf(native=True)]
        for offset, fmt, value in ((64+4, "I", 7), (64+32, "Q", 0x500),
                                   (64+48, "Q", 3), (24, "Q", 0x404100),
                                   (120+8, "Q", 0x7f00), (120+16, "Q", (1 << 64)-0x4000),
                                   (120+16, "Q", 0x400000), (54, "H", 55)):
            data = elf(); struct.pack_into("<"+fmt, data, offset, value); bads.append(data)
        for data in bads:
            with self.subTest(size=len(data)), self.assertRaises(ValueError):
                build.check_m3t3_image(data)
        linked, converted = elf(), elf()
        struct.pack_into("<Q", linked, 120+40, 0x8000)
        struct.pack_into("<Q", converted, 120+40, 0x1000)
        with self.assertRaisesRegex(ValueError, "BSS coverage"):
            build.check_public_load_coverage(linked, converted)

    def test_fixture_assembly_not_standalone_and_existing_lints_stay_strict(self):
        standalone = {p.name for p in build.xlate_static_sources()}
        self.assertFalse(standalone & fixtures.ASSEMBLY_UNITS)
        for name in fixtures.BUILD_NAMES:
            build.lint_xlate(name, " 0: callq 12\n 5: fxsave64 (%rsp)\n")
            with self.assertRaisesRegex(ValueError, "fence-free"):
                build.lint_xlate(name, " 0: mfence\n")
        with self.assertRaisesRegex(ValueError, "stackless"):
            build.lint_xlate("xlate_min", " 0: callq 12\n")

    def test_build_registration_and_hashed_explicit_destinations_without_building(self):
        with tempfile.TemporaryDirectory(prefix="m3t3-build-contract-") as tmp:
            out, dest = Path(tmp, "out"), Path(tmp, "dest")
            out.mkdir(); dest.mkdir()
            def raw(cc, lld, name, sources, directory, defines=()):
                self.assertTrue(all(Path(p).is_file() for p in sources))
                path = Path(directory, name); path.write_bytes(elf()); return str(path)
            def native(cc, lld, name, sources, directory):
                self.assertTrue(all(Path(p).is_file() for p in sources))
                path = Path(directory, name); path.write_bytes(elf(native=True)); return str(path)
            def public(cc, lld, sdk, directory, source, name, defines=(), extra_sources=()):
                self.assertEqual(source, "xlate_fork_public.c")
                self.assertEqual(defines, ("-DIPMI_PUBLIC_ENTRY",))
                self.assertEqual(extra_sources, fixtures.PUBLIC_SUPPORT)
                path = Path(directory, name); path.write_bytes(elf()); return str(path)
            with patch.object(build, "build_image", side_effect=raw) as raw_mock, \
                 patch.object(build, "build_native", side_effect=native), \
                 patch.object(build, "build_orbsdk_image", side_effect=public), \
                 patch.object(build, "m3t3_public_prerequisite", return_value=None), \
                 patch.object(build, "run", return_value=" 0: retq\n"):
                public_rung = build.build_m3t3_fork_fixtures("cc", "lld", "sdk", str(out), str(dest))
            self.assertEqual(raw_mock.call_count, len(fixtures.RAW_IMAGES))
            for name in fixtures.DESTINATIONS:
                if not (dest / name).exists():
                    (dest / name).write_bytes(elf(native=fixtures.DESTINATIONS[name] == "NATIVE_FREEBSD"))
            manifest = build.m3t3_fixture_manifest(dest, public_rung)
            self.assertEqual(manifest["artifact_state"], "BUILT_NOT_RUN")
            self.assertEqual(manifest["required_tiers"], fixtures.CORE_TIERS)
            self.assertEqual(manifest["cell_requirements"]["exact"]["chain"], fixtures.DEFERRED)
            self.assertIn("products", manifest["cell_requirements"]["held632"]["block"])
            self.assertNotIn("products", manifest["cell_requirements"]["exact"]["block"])
            self.assertEqual(manifest["destination_state"], "REQUIRES_EXPLICIT_KERNEL_CONFIGURATION")
            for name, row in manifest["destinations"].items():
                self.assertEqual(row["sha256"], build.sha256(dest / name))
                self.assertEqual(row["mode"], fixtures.DESTINATIONS[name])
            self.assertEqual(manifest["destinations"]["thread_suspend"]["mode"], "TRANSLATED")
            self.assertEqual(manifest["destinations"]["xlate_fork_unselected"]["mode"], "UNSELECTED_DENY")
            with patch.object(build, "build_image", side_effect=raw), \
                 patch.object(build, "build_native", side_effect=native), \
                 patch.object(build, "build_orbsdk_image") as public_mock:
                public_rung = build.build_m3t3_fork_fixtures("cc", "lld", str(out), str(out), str(dest))
            public_mock.assert_not_called()
            self.assertFalse((dest / fixtures.PUBLIC_IMAGE).exists())
            manifest = build.m3t3_fixture_manifest(dest, public_rung)
            self.assertEqual(manifest["public_rung"]["state"], "BLOCKED")
            self.assertIsNone(manifest["destinations"][fixtures.PUBLIC_IMAGE]["sha256"])

    def test_public_metadata_requires_only_real_title_exports(self):
        with tempfile.TemporaryDirectory(prefix="m3t3-import-metadata-") as tmp:
            nids = Path(tmp, "nids"); nids.mkdir()
            (nids / "libSceLibcInternal.yaml").write_text('{"name":"malloc"}\n{"name":"free"}\n')
            kernel = nids / "libkernel.yaml"
            kernel.write_text('{"name":"pthread_atfork"}\n{"name":"scePthreadCreate"}\n{"name":"scePthreadJoin"}\n')
            self.assertEqual(build.m3t3_public_prerequisite(tmp), "SDK public imports unavailable: sceKernelDlsym, sceKernelGetModuleList")
            kernel.write_text(kernel.read_text() + '{"name":"sceKernelDlsym"}\n{"name":"sceKernelGetModuleList"}\n')
            self.assertIsNone(build.m3t3_public_prerequisite(tmp))

    def test_register_fp_predicates_reject_each_corruption(self):
        text = (IMAGES / "xlate_fork_exact.c").read_text()
        globals_ = text[text.index("u64 ff_gprs"):text.index("static u64 fs_word")]
        predicates = text[text.index("int ff_fp_equal"):text.index("static void bases")]
        host_program(r'''
#include <assert.h>
#include <string.h>
#define SCE_TEST_H
typedef unsigned long u64;
typedef long i64;
#include "xlate_fork_common.h"
int ff_equal(const void *a,const void *b,u64 n) { return !memcmp(a,b,n); }
char ff_probe_after[1];
''' + globals_ + predicates + r'''
int main(void) {
    ff_probe_sp=0x10000;
    u64 good[]={123,(u64)ff_probe_after,0,0x102,ff_probe_sp,ff_probe_sp,0x105,0x106,
        0x108,0x109,(u64)ff_probe_after,0xed7,0x112,0x113,0x114,0x115};
    memcpy(ff_gprs,good,sizeof good); ff_probe_flags=0xed6;
    assert(ff_registers(123));
    for(unsigned i=0;i<16;i++) { ff_gprs[i]^=1; assert(!ff_registers(123)); ff_gprs[i]^=1; }
    ff_gprs[0]=0; ff_gprs[2]=1; assert(ff_registers(0)); assert(!ff_registers(-1));
    for(unsigned i=0;i<12;i++)if((1UL<<i)&0xed7) {
        ff_probe_flags^=1UL<<i; assert(!ff_registers(0)); ff_probe_flags^=1UL<<i;
    }
    for(unsigned i=0;i<6;i++) { ff_sel_after[i]^=1; assert(!ff_registers(0)); ff_sel_after[i]^=1; }
    for(unsigned i=0;i<512;i++) {
        int defined=i<5 || (i>=24 && i<28) || (i>=32 && i<160 && (i-32)%16<10) || (i>=160 && i<416);
        ff_fp_after[i]^=1;
        assert(ff_fp_equal(ff_fp_before,ff_fp_after)==!defined);
        ff_fp_after[i]^=1;
    }
    return 0;
}
''')

    def test_wait_predicate_retains_real_status_eintr_and_timeouts(self):
        text = (IMAGES / "xlate_fork_support.c").read_text()
        start = text.index("int ff_wait(")
        predicates = text[start:text.index("\n#ifndef IPMI_PUBLIC_ENTRY", start)]
        host_program(r'''
#include <assert.h>
typedef long i64;
static int mode,at,ticks;
static void ff_tick(void) { ticks++; }
static i64 ff_call(i64 nr,i64 pid,i64 status,i64 options) {
    assert(nr==7 && options==1); at++;
    if(pid==-1)return -10;
    assert(pid==123);
    if(mode==1)return 0;
    if(mode==2)return -10;
    if(at==1)return -4;
    if(at==2)return 0;
    *(int *)status=mode==3 ? 9 : 70<<8; return 123;
}
''' + predicates + r'''
int main(void) {
    assert(!ff_wait(0,0) && !at);
    assert(ff_wait(123,70<<8) && at==3 && ticks==2);
    mode=3; at=0; assert(ff_wait(123,9)); at=0; assert(!ff_wait(123,70<<8));
    mode=1; at=ticks=0; assert(!ff_wait(123,0) && at==5000 && ticks==5000);
    mode=2; at=0; assert(!ff_wait(123,0) && at==1 && ff_nochild());
    return 0;
}
''')

    def test_invalid_rfork_cases_bind_each_flag_errno_and_nochild(self):
        text=(IMAGES/'xlate_fork_resources.c').read_text()
        invalid=text[text.index('static int invalid(void)'):text.index('static int refused(void)')]
        host_program(r'''
#include <assert.h>
#include <string.h>
#include <setjmp.h>
#define SCE_TEST_H
typedef unsigned long u64; typedef long i64;
static void sys_exit(int);
#include "xlate_fork_common.h"
static int at,mode,failed,marked;
static jmp_buf unexpected_child;
static const int flags[]={0,0x10,0x20,0x1014,0x4010};
static const char *cells[]={"rfork-invalid-0","rfork-invalid-10","rfork-invalid-20",
                          "rfork-invalid-1014","rfork-invalid-4010"};
i64 ff_call(i64 nr,i64 a,i64 b,i64 c) {
    assert(nr==251 && !b && !c && at<5 && a==flags[at++]);
    return mode==2 ? 0 : mode==1 && at==3 ? -78 : -22;
}
int ff_nochild(void) { return mode!=3; }
void ff_event(const char *cell,const char *phase) {
    assert(!strcmp(phase,"begin"));
    assert(!strcmp(cell,at ? cells[at] : marked ? cells[0] : "rfork-invalid")); marked++;
}
int ff_result(const char *cell,int ok) {
    assert(!strcmp(cell,"rfork-invalid") || !strcmp(cell,cells[at-1]));
    failed+=!ok; return !ok;
}
static void sys_exit(int code) { longjmp(unexpected_child,code); }
''' + invalid + r'''
int main(void) {
    assert(!invalid() && at==5 && !failed);
    at=failed=marked=0; mode=1; assert(invalid() && failed==2);
    at=failed=marked=0; mode=3; assert(invalid() && failed==6);
    at=failed=marked=0; mode=2;
    int code=setjmp(unexpected_child);
    if(!code) { invalid(); assert(0); }
    assert(code==83 && at==1);
    return 0;
}
''')

    def test_public_rung_checks_callback_order_tls_allocator_and_fork_failure(self):
        text = (IMAGES / "xlate_fork_public.c").read_text()
        text = text.replace('#include "xlate_fork_common.h"', '')
        host_program(r'''
#include <assert.h>
#include <string.h>
#include <setjmp.h>
#define SCE_TEST_H
typedef unsigned long u64;
typedef long i64;
static void sys_exit(int);
#include "xlate_fork_common.h"
#define malloc guest_malloc
#define free guest_free
#define ff_public_stub guest_fork
#define pthread_atfork guest_atfork
#define main fixture_main
''' + text + r'''
#undef main
static void (*pre[2])(void),(*par[2])(void),(*chi[2])(void);
static unsigned registered,allocs,frees,renewals,waits,fail_marker;
static int mode,bad_order;
static jmp_buf child_exit;
static u64 heap[128][1024];
void *guest_malloc(u64 n) { assert(n<=8192 && allocs<128); return heap[allocs++]; }
void guest_free(void *p) { assert(p); frees++; }
int guest_atfork(void (*a)(void),void (*b)(void),void (*c)(void)) {
    assert(registered<2); pre[registered]=a; par[registered]=b; chi[registered++]=c; return 0;
}
i64 guest_fork(void *stub) {
    assert(stub==(void *)0x1000);
    if(bad_order) { pre[0](); pre[1](); }
    if(mode==1)return 0;
    return mode==2 ? -1 : 123;
}
int sceKernelGetModuleList(int *modules,u64 size,u64 *n) { assert(size==256); modules[0]=1; *n=1; return 0; }
int sceKernelDlsym(int module,const char *name,void **addr) { assert(module==1 && !strcmp(name,"pthread_atfork")); *addr=(void *)0x1000; return 0; }
int scePthreadCreate(Pthread *t,const void *attr,void *(*fn)(void *),void *arg,const char *name) {
    (void)attr; (void)name; u64 saved=tls; tls=0x1234;
    *t=fn(arg); tls=saved; renewals++; return 0;
}
int scePthreadJoin(Pthread t,void **v) { *v=t; return 0; }
int ff_equal(const void *a,const void *b,u64 n) { return !memcmp(a,b,n); }
void ff_require(int n) { assert(n); }
void ff_event(const char *cell,const char *phase) {
    if(!strcmp(cell,"public-entry")) { assert(!strcmp(phase,"begin") && !registered); return; }
    if(!strcmp(cell,"public-fork-error") || !strcmp(cell,"public-resource-busy")) {
        assert(!strcmp(phase,"fail") && mode==2); return;
    }
    assert(!strcmp(cell,"guest-atfork")); (void)phase;
}
int ff_result(const char *cell,int ok) { (void)cell; fail_marker+=!ok; return !ok; }
int ff_wait(i64 pid,int expected) { assert(pid==123 && expected==(23<<8)); waits++; return 1; }
int ff_nochild(void) { return 1; }
static void sys_exit(int code) { longjmp(child_exit,code+1); }
static void reset(void) {
    registered=allocs=frees=renewals=waits=fail_marker=0; tls=0x1234;
    count=callback_errors=0;
}
int main(void) {
    char *args[]={"fixture","0",0};
    reset(); assert(!fixture_main(2,args));
    assert(waits==12 && renewals==13 && allocs==frees && !fail_marker);
    reset(); mode=1;
    int code=setjmp(child_exit);
    if(!code) { fixture_main(2,args); assert(0); }
    assert(code==24 && renewals==2 && allocs==frees && !fail_marker);
    reset(); mode=2;
    assert(fixture_main(2,args)==1 && fail_marker==1 && waits==0 && allocs==frees);
    reset(); mode=0; bad_order=1;
    assert(fixture_main(2,args)==1 && fail_marker==1);
    return 0;
}
''')


if __name__ == "__main__":
    unittest.main()
