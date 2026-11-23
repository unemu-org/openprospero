"""A1 build-free C syntax and HVF result checks; never build a kernel or boot."""
from pathlib import Path
import importlib.util
import contextlib
import io
import os
import shutil
import subprocess
import tempfile
import unittest

from test_metadbg import KERNEL_WARNINGS
from test_xi_skeleton import function
from xi_kernel_headers import prepare_headers

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location('a1_hvf', ROOT / 'tools/s32/a1_hvf.py')
a1 = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(a1)


class A1Results(unittest.TestCase):
    def test_min_requires_single_pin_config_and_complete_stats(self):
        trace = f'A1-XI 4 5 {1 << 47} {0x49de8067b1bac56f} 3\nA1-XI 4 7 99 3 0\n'
        self.assertIn('CONFIG/STATS', a1.check_fixture('xlate_min', 0, 0,
                                                      b'xlate_min: write ok\n', trace))
        for bad in (trace.replace(' 7 ', ' 8 '), trace + trace.splitlines()[0] + '\n',
                    trace.replace(' 3 0', ' 2 0'), trace.replace(' 7 ', ' 7 ', 1) + 'A1-TRACE-ERROR\n',
                    trace.replace(str(0x49de8067b1bac56f), '1')):
            with self.subTest(trace=bad), self.assertRaises(ValueError):
                a1.check_fixture('xlate_min', 0, 0, b'xlate_min: write ok\n', bad)
        with self.assertRaises(ValueError):
            a1.check_fixture('xlate_min', 124, 0, b'xlate_min: write ok\n', trace)

    def test_shared_child_requires_self_check_and_no_named_failure(self):
        trace = f'A1-XI 4 5 {1 << 47} {0x49de8067b1bac56f} 3\nA1-XI 4 7 99 8 0\n'
        a1.check_fixture('xlate_rfork_mem', 0, 0, b'xlate_rfork_mem: shared child ok\n', trace)
        for data, extra in ((b'', ''), (b'xlate_rfork_mem: shared child ok\n', 'A1-XI 5 58 4 10 0\n')):
            with self.assertRaises(ValueError):
                a1.check_fixture('xlate_rfork_mem', 0, 0, data, trace + extra)
        self.assertIn('xlate_rfork_mem', a1.DEFAULT)

    def test_standalone_preflight_sets_translator_before_launch(self):
        command = a1.fixture_command(['xlate_rfork_mem'])
        self.assertLess(command.index('debug.sce_xlate.translator=/root/orbis/orbis-xlate'),
                        command.index('debug.sce_xlate.exec_manifest='))
        subprocess.run(['sh', '-n'], input=command, text=True, check=True)

    def test_binary_diagnostics_do_not_hide_fixture_failure_or_corrupt_evidence(self):
        capture = (b'A1-BEGIN xlate_rfork_mem 2 0\nA1-STDOUT\nA1-TRACE\nA1-READY\n'
                   b'A1-DIAGNOSTICS\nexec fallback: \xf7\nA1-END xlate_rfork_mem\n')
        decoded = a1.decode_fixture_capture(capture)
        status, tracer, data, trace = a1.parse_fixture(decoded, 'xlate_rfork_mem')
        self.assertEqual((status, tracer, data), (2, 0, b''))
        self.assertIn('\\xf7', trace)
        with self.assertRaisesRegex(ValueError, 'exit=2, tracer=0'):
            a1.check_fixture('xlate_rfork_mem', status, tracer, data, trace)
        for before, after in [(b'A1-READY', b'A1-REA\xf7DY'),
                              (b'A1-STDOUT\n', b'A1-STDOUT\n\xf7'),
                              (b'A1-END xlate_rfork_mem', b'A1-END xlate_rfork_me\xf7')]:
            with self.subTest(before=before), self.assertRaises(UnicodeDecodeError):
                a1.decode_fixture_capture(capture.replace(before, after))

    def test_raw_threads_require_complete_authored_output(self):
        trace = f'A1-XI 4 5 {1 << 47} {0x49de8067b1bac56f} 3\nA1-XI 4 7 99 8 0\n'
        records = bytearray(1344)
        for i in range(8):
            values = [0] * 20
            values[12:16] = (0xcccc, 0xdddd, 0xeeee, 0xffff)
            values[18] = 0x12340000 + i
            a1.struct.pack_into('<20Q', records, i * 160, *values)
        a1.struct.pack_into('<8Q', records, 1280, *range(10, 18))
        for name, data in (('xlate_thr', records), ('xlate_thr_churn', b'RSS\n' * 3),
                           ('xlate_thr_last', b'')):
            self.assertIn(name, a1.DEFAULT)
            a1.check_fixture(name, 0, 0, data, trace)
            with self.assertRaises(ValueError):
                a1.check_fixture(name, 0, 0, data + b'extra', trace)
            with self.assertRaises(ValueError):
                a1.check_fixture(name, 0, 0, data, trace + 'A1-XI 4 58 1 2 3\n')

    def test_selection_reaches_integer_milestones_first(self):
        self.assertEqual(a1.selection(['xlate_sig_edit', 'xlate_regs', 'xlate_min']),
                         ['xlate_min', 'xlate_regs', 'xlate_sig_edit'])
        for names in ([], ['xlate_min', 'xlate_min'], ['native-oracle'], ['xlate_min_public']):
            with self.subTest(names=names), self.assertRaises(ValueError):
                a1.selection(names)

    def test_missing_fixture_is_a_failure(self):
        with tempfile.TemporaryDirectory() as tmp:
            with contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(a1.verdict('A1-JOB-DONE\n', ['xlate_min'], Path(tmp)), 1)
            self.assertIn('FAIL xlate_min', output.getvalue())


class A1Headers(unittest.TestCase):
    def test_arm64_setregs_keeps_guest_rsp_inside_fixed_stack(self):
        owner = (ROOT / 'kernel/sys/compat/sce/sce_xi.c').read_text()
        source = r'''
#include <assert.h>
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <compat/sce/sce_xi.h>
#define XI_X86_USER 0x202UL
struct vm_map { uint64_t lo, hi; };
typedef struct vm_map *vm_map_t;
#define vm_map_min(m) ((m)->lo)
#define vm_map_max(m) ((m)->hi)
#define RLIMIT_DATA 2
#define round_page(v) (((v) + 4095) & ~4095UL)
typedef uintptr_t vm_offset_t;
struct vmspace { struct vm_map vm_map; uintptr_t vm_daddr; };
struct sce_proc { struct { struct xi_start start; uint64_t host_entry, host_ap; } xi; };
struct proc { struct sce_proc *p_emuldata; struct vmspace *p_vmspace; };
struct trapframe { uint64_t tf_x[30], tf_sp, tf_elr, tf_lr; };
struct thread { struct proc *td_proc; struct trapframe *td_frame; uint32_t td_tid; };
static uint64_t lim_max(struct thread *td, int which) {
    (void)td; assert(which == RLIMIT_DATA); return 1UL << 30;
}
''' + function(owner, 'sce_xi_setregs') + r'''
int main(void) {
    const uint64_t top = XI_GUEST_MAXUSER - 16384, bottom = top - (2UL << 20);
    struct vmspace vm = { .vm_map = {0x10000, 1UL << 48}, .vm_daddr = 0x100000 };
    struct sce_proc sp = { .xi = { .host_entry = XI_HOST_HOLE_LO + 0x1000,
        .host_ap = XI_HOST_STACK_TOP - XI_HOST_FRAME_OFF } };
    struct proc p = { &sp, &vm };
    struct trapframe tf;
    struct thread td = { &p, &tf, 17 };
    /* Native exec_setregs passes the original argument block in x0 and
     * aligns SP down. Exercise every argument alignment and both stack ends. */
    for (unsigned edge = 0; edge < 2; ++edge) {
        for (unsigned align = 0; align < 16; ++align) {
            uint64_t ap = (edge ? top - 256 : bottom + 32) + align;
            tf = (struct trapframe){ .tf_elr = 0x40000,
                .tf_sp = ap & ~15UL, .tf_x = {ap} };
            sce_xi_setregs(&td, 0x9fc0, 0x37f);
            assert(sp.xi.start.xs_rsp >= bottom && sp.xi.start.xs_rsp < top);
            assert((sp.xi.start.xs_rsp & 15) == 8);
            assert(sp.xi.start.xs_rdi == ap && sp.xi.start.xs_rip == 0x40000);
            assert(sp.xi.start.xs_rsp >= sp.xi.start.xs_w_lo);
            assert(sp.xi.start.xs_rsp < XI_GUEST_MAXUSER);
            assert(sp.xi.start.xs_w_hi == (1UL << 48));
            assert(sp.xi.start.xs_hole_lo == XI_HOST_HOLE_LO);
            assert(sp.xi.start.xs_band_lo == XI_HOST_BAND_LO);
            assert(tf.tf_sp == (sp.xi.host_ap & ~15UL));
            assert(tf.tf_sp >= XI_HOST_STACK_TOP - XI_HOST_MAIN_STACK_SIZE);
            assert(tf.tf_sp < XI_HOST_STACK_TOP && tf.tf_elr == sp.xi.host_entry);
            assert(tf.tf_x[0] == sp.xi.host_ap);
        }
    }
    return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='s32-a1-entry-') as tmp:
            src, exe = Path(tmp, 'entry.c'), Path(tmp, 'entry')
            src.write_text(source)
            subprocess.run([shutil.which('clang'), '-Wall', '-Wextra', '-Werror',
                            '-I', str(ROOT / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True)

    def test_native_mmap_hint_fallback_depends_on_host_map_ceiling(self):
        freebsd = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        native = (freebsd / 'sys/vm/vm_map.c').read_text()
        source = r'''
#include <assert.h>
#include <stdint.h>
#include <stdbool.h>
typedef uintptr_t vm_offset_t;
typedef uintptr_t vm_size_t;
typedef uintptr_t vm_ooffset_t;
typedef void *vm_object_t;
typedef int vm_prot_t;
struct vm_map { uintptr_t ceiling; };
typedef struct vm_map *vm_map_t;
#define KERN_SUCCESS 0
#define KERN_NO_SPACE 3
#define MAP_NO_HINT 1
#define CEILING (1UL << 47)
#define GUARD_LO (CEILING - (2UL << 20) - 2 * 16384)
/* First-fit interval double: stack guard, fixed main stack and signal page
 * fill [GUARD_LO, CEILING). All addresses are from our own layout. */
static int vm_map_find(vm_map_t map, vm_object_t obj, vm_ooffset_t off,
    vm_offset_t *addr, vm_size_t len, vm_offset_t max_addr, int find,
    vm_prot_t prot, vm_prot_t max, int cow) {
    (void)obj; (void)off; (void)find; (void)prot; (void)max; (void)cow;
    uintptr_t end = max_addr ? max_addr : map->ceiling;
    if (*addr + len > GUARD_LO && *addr < CEILING) *addr = CEILING;
    return *addr <= end && len <= end - *addr ? KERN_SUCCESS : KERN_NO_SPACE;
}
''' + function(native, 'vm_map_find_min') + r'''
int main(void) {
    struct vm_map amd64 = { CEILING }, arm64 = { 1UL << 48 };
    uintptr_t low = 0x880000000UL, addr = GUARD_LO;
    assert(vm_map_find_min(&amd64, 0, 0, &addr, 16384, low, 0, 1, 0, 7, 0) == 0);
    assert(addr == low);
    addr = GUARD_LO;
    assert(vm_map_find_min(&arm64, 0, 0, &addr, 16384, low, 0, 1, 0, 7, 0) == 0);
    assert(addr == CEILING); /* first pass succeeds, so no default pass */
    /* What the personality now requests after undoing the high result. */
    addr = 0;
    assert(vm_map_find_min(&arm64, 0, 0, &addr, 16384, low, 0, 1, 0, 7, 0) == 0);
    assert(addr == low);
    return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='s32-a1-placement-') as tmp:
            src, exe = Path(tmp, 'placement.c'), Path(tmp, 'placement')
            src.write_text(source)
            subprocess.run([shutil.which('clang'), '-Wall', '-Wextra', '-Werror',
                            str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True)

    def test_arm64_guest_layout_does_not_inherit_native_stack_or_auxv(self):
        owner = (ROOT / 'kernel/sys/compat/orbis/orbis_sysvec.c').read_text()
        stacksize = owner[owner.index('static u_long orbis_exec_stacksize = '):].split(';', 1)[0] + ';\n'
        source = r'''
#include <assert.h>
#include <stdint.h>
#include <stddef.h>
typedef unsigned long u_long;
#define SCE_PAGE_SIZE 16384UL
#define SCE_MAIN_STACK_SIZE (2UL << 20)
#define XI_GUEST_MAXUSER (1UL << 47)
#define XI_X86_SIGCODE_OFFSET 0x2e0UL
#define SV_TIMEKEEP 1
#define SV_RNG_SEED_VER 2
#define SV_DSO_SIG 4
struct ps_strings { void *argv; int argc; void *env; int envc; };
struct sysentvec {
    uintptr_t sv_maxuser, sv_usrstack, sv_psstrings;
    u_long *sv_maxssiz;
    uintptr_t sv_shared_page_base, sv_shared_page_len, sv_sigcode_offset;
    void *sv_shared_page_obj, *sv_sigcode, *sv_szsigcode;
    unsigned sv_flags;
    u_long *sv_hwcap, *sv_hwcap2, *sv_hwcap3, *sv_hwcap4;
};
''' + stacksize + function(owner, 'orbis_arm64_layout') + r'''
int main(void) {
    u_long native_maxssiz = 1UL << 30, hwcap = 123;
    /* Native ARM source layout, deliberately unlike the guest. */
    struct sysentvec sv = {
        .sv_maxuser = 1UL << 48, .sv_usrstack = (1UL << 48) - 4096,
        .sv_psstrings = (1UL << 48) - 4096 - sizeof(struct ps_strings),
        .sv_maxssiz = &native_maxssiz,
        .sv_shared_page_base = (1UL << 48) - 4096,
        .sv_shared_page_len = 4096, .sv_shared_page_obj = &hwcap,
        .sv_sigcode = &hwcap, .sv_szsigcode = &hwcap,
        .sv_sigcode_offset = 128, .sv_flags = 15,
        .sv_hwcap = &hwcap, .sv_hwcap2 = &hwcap,
        .sv_hwcap3 = &hwcap, .sv_hwcap4 = &hwcap
    };
    orbis_arm64_layout(&sv);
    assert(sv.sv_maxuser == (1UL << 48)); /* host band still fits */
    assert(sv.sv_usrstack == 0x7fffffffc000UL);
    assert(sv.sv_psstrings == sv.sv_usrstack - sizeof(struct ps_strings));
    assert(sv.sv_shared_page_base == sv.sv_usrstack);
    assert(sv.sv_shared_page_len == SCE_PAGE_SIZE);
    assert(!sv.sv_shared_page_obj && !sv.sv_sigcode && !sv.sv_szsigcode);
    assert(sv.sv_sigcode_offset == XI_X86_SIGCODE_OFFSET && sv.sv_flags == 8);
    assert(!sv.sv_hwcap && !sv.sv_hwcap2 && !sv.sv_hwcap3 && !sv.sv_hwcap4);
    /* The temporary stack reservation is exactly replaced by fixed stack
     * plus guard: there can be no retained native 1 GiB stack gap. */
    assert(*sv.sv_maxssiz == SCE_MAIN_STACK_SIZE + SCE_PAGE_SIZE);
    assert(sv.sv_usrstack - *sv.sv_maxssiz == 0x7fffffdf8000UL);
    assert(native_maxssiz == (1UL << 30));
    return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='s32-a1-layout-') as tmp:
            src, exe = Path(tmp, 'layout.c'), Path(tmp, 'layout')
            src.write_text(source)
            subprocess.run([shutil.which('clang'), '-Wall', '-Wextra', '-Werror',
                            str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True)

    def test_arm64_runtime_fault_report_always_logs_private_scalars(self):
        owner = (ROOT / 'kernel/sys/compat/sce/sce_xi.c').read_text()
        source = r'''
#include <assert.h>
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>
#include <errno.h>
#include <sys/time.h>
#include <compat/sce/sce_xi.h>
typedef uint64_t syscallarg_t;
struct sce_proc { struct { struct xi_start start; } xi; };
struct proc { int p_pid; const char *p_comm; struct sce_proc *p_emuldata; };
struct thread { struct proc *td_proc; };
static int xi_m3t3_report(struct thread *t, void *a) {(void)t;(void)a;return 99;}
static int xi_m3_report(struct thread *t, void *a) {(void)t;(void)a;return 99;}
static int xi_child_fault_report(struct thread *t, uint64_t rip, uint64_t ptr)
{(void)t;(void)rip;(void)ptr;assert(0);return 99;}
static int ppsratecheck(struct timeval *t, int *p, int n)
{(void)t;(void)p;(void)n;return 0;}
#define SDT_PROBE4(...) ((void)0)
#define LOG_WARNING 4
static char diagnostic[1024];
static void host_log(int level, const char *fmt, ...) {
    assert(level == LOG_WARNING);
    va_list args; va_start(args, fmt);
    vsnprintf(diagnostic, sizeof(diagnostic), fmt, args); va_end(args);
}
#define log host_log
'''
        source += function(owner, 'xi_report')
        source += r'''
int main(void) {
    struct proc p = {17, "authored", NULL}; struct thread td = {&p};
    const char *reasons[] = {"unsupported-signal", "unbound-handle",
        "outside-codemap", "compiled-no-exact-site", "compiled-no-recovery-metadata",
        "engine-rejected-recovery-site"};
    uint64_t pcs[] = {XI_HOST_HOLE_LO, XI_HOST_BAND_LO, 0x1000, UINT64_MAX};
    const char *regions[] = {"runtime-image", "host-band", "guest-window", "other-host"};
    for (unsigned i = 0; i < sizeof(reasons)/sizeof(*reasons); ++i) {
        for (unsigned j = 0; j < sizeof(pcs)/sizeof(*pcs); ++j) {
            uint64_t args[] = {XI_REPORT_A1_HOST_FAULT_BASE + i, pcs[j],
                0x9200000f, 0x12345000};
            diagnostic[0] = 0;
            assert(xi_report(&td, args) == 0);
            assert(strstr(diagnostic, "XI_HOST_NOT_RECOVERABLE stage=runtime"));
            assert(strstr(diagnostic, reasons[i]));
            assert(strstr(diagnostic, regions[j]));
            assert(strstr(diagnostic, "esr=0x9200000f far=0x12345000 pc=0x"));
        }
    }
    struct { uint64_t code; const char *name; } child_reasons[] = {
        {4, "helper"}, {10, "atomic-alignment"}, {11, "atomic-unavailable"}
    };
    for (unsigned i = 0; i < sizeof(child_reasons)/sizeof(*child_reasons); ++i) {
        uint64_t args[] = {XI_REPORT_CHILD_FAILURE, child_reasons[i].code, 0, 0};
        assert(xi_report(&td, args) == 0);
        assert(strstr(diagnostic, child_reasons[i].name));
    }
    return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='s32-a1-report-') as tmp:
            src, exe = Path(tmp, 'report.c'), Path(tmp, 'report')
            src.write_text(source)
            subprocess.run([shutil.which('clang'), '-Wall', '-Wextra', '-Werror',
                            '-I', str(ROOT / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True)

    def test_arm64_admits_native_compat_protection_faults(self):
        """Run native VM signal selection and our actual admission predicate."""
        freebsd = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        native = (freebsd / 'sys/vm/vm_fault.c').read_text()
        signal = (ROOT / 'kernel/sys/compat/sce/sce_xi_signal.c').read_text()
        source = r'''
#include <assert.h>
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define MPASS(c) assert(c)
#define KASSERT(c, msg) assert(c)
#define KERN_SUCCESS 0
#define KERN_FAILURE 1
#define KERN_INVALID_ADDRESS 2
#define KERN_RESOURCE_SHORTAGE 3
#define KERN_PROTECTION_FAILURE 4
#define KERN_OUT_OF_BOUNDS 5
#define SIGSEGV 11
#define SIGBUS 10
#define SEGV_MAPERR 1
#define SEGV_ACCERR 2
#define BUS_ADRALN 1
#define BUS_OBJERR 3
#define BUS_OOMERR 100
#define KSI_TRAP 1
#define UCODE_PAGEFLT 12
#define SV_ABI_FREEBSD 9
#define P_OSREL_SIGSEGV 700004
#define ESR_ELx_EXCEPTION(esr) (((esr) >> 26) & 0x3f)
#define EXCP_DATA_ABORT_L 0x24
#define EXCP_INSN_ABORT_L 0x20
#define ISS_DATA_DFSC_MASK 0x3f
typedef void *vm_map_t;
typedef uintptr_t vm_offset_t;
typedef int vm_prot_t;
static struct { int p_osrel; } process, *curproc = &process;
static int abi = SV_ABI_FREEBSD, prot_fault_translation, vm_result;
#define SV_CURPROC_ABI() abi
#define trunc_page(v) ((v) & ~(uintptr_t)4095)
static int vm_fault(vm_map_t m, vm_offset_t v, vm_prot_t t, int f, void *p)
{ (void)m; (void)v; (void)t; (void)f; (void)p; return vm_result; }
struct trapframe { uint64_t tf_esr; };
struct thread { struct trapframe *td_frame; };
struct ksiginfo { int ksi_flags, ksi_signo, ksi_code, ksi_trapno; };
'''
        source += function(native, 'vm_fault_trap')
        source += function(signal, 'xi_arm64_access_reason')
        source += function(signal, 'xi_host_access')
        source += r'''
int main(void) {
    struct trapframe frame = {0}; struct thread td = {&frame};
    struct ksiginfo ksi = {.ksi_flags = KSI_TRAP};
    for (int ec = EXCP_INSN_ABORT_L; ec <= EXCP_DATA_ABORT_L; ec += 4) {
        for (int mode = 0; mode < 3; ++mode) {
            prot_fault_translation = mode;
            for (int modern = 0; modern < 2; ++modern) {
                process.p_osrel = modern ? P_OSREL_SIGSEGV : 0;
                vm_result = KERN_PROTECTION_FAILURE;
                assert(vm_fault_trap(NULL, 0, 1, 0, &ksi.ksi_signo,
                    &ksi.ksi_code) == KERN_PROTECTION_FAILURE);
                if (mode == 1 || (mode == 0 && !modern))
                    assert(ksi.ksi_signo == SIGBUS && ksi.ksi_code == 12);
                else assert(ksi.ksi_signo == SIGSEGV && ksi.ksi_code == SEGV_ACCERR);
                frame.tf_esr = ((uint64_t)ec << 26) | 0xf;
                ksi.ksi_trapno = ec;
                assert(xi_host_access(&td, &ksi));
                ksi.ksi_trapno = 12; /* signal code is NOT exception class */
                assert(!xi_host_access(&td, &ksi));
                ksi.ksi_trapno = ec;
                ksi.ksi_flags = 0; assert(!xi_host_access(&td, &ksi));
                ksi.ksi_flags = KSI_TRAP;
            }
        }
        for (int result = KERN_FAILURE; result <= KERN_OUT_OF_BOUNDS; ++result) {
            vm_result = result;
            vm_fault_trap(NULL, 0, 1, 0, &ksi.ksi_signo, &ksi.ksi_code);
            assert(xi_host_access(&td, &ksi) ==
                (result != KERN_RESOURCE_SHORTAGE && result != KERN_OUT_OF_BOUNDS));
        }
    }
    frame.tf_esr = ((uint64_t)EXCP_DATA_ABORT_L << 26) | 0x21;
    ksi.ksi_trapno = EXCP_DATA_ABORT_L;
    ksi.ksi_signo = SIGBUS; ksi.ksi_code = BUS_ADRALN;
    assert(xi_host_access(&td, &ksi));
    ksi.ksi_code = 12; assert(!xi_host_access(&td, &ksi));
    for (int dfsc = 0; dfsc < 64; ++dfsc) {
        frame.tf_esr = ((uint64_t)EXCP_DATA_ABORT_L << 26) | dfsc;
        assert(xi_host_access(&td, &ksi) ==
            ((dfsc >= 4 && dfsc <= 7) || (dfsc >= 9 && dfsc <= 15)));
    }
    for (int ec = 0; ec < 64; ++ec) {
        frame.tf_esr = ((uint64_t)ec << 26) | 0xf;
        ksi.ksi_trapno = ec;
        assert(xi_host_access(&td, &ksi) ==
            (ec == EXCP_DATA_ABORT_L || ec == EXCP_INSN_ABORT_L));
    }
    return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='s32-a1-fault-') as tmp:
            src, exe = Path(tmp, 'fault.c'), Path(tmp, 'fault')
            src.write_text(source)
            subprocess.run([shutil.which('clang'), '-Wall', '-Wextra', '-Werror',
                            '-fsanitize=address,undefined', str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True)

    def test_arm_signal_sysinit_does_not_require_a_published_sysvec(self):
        source = r"""
#define SCE_HOST_ARM64 1
#define __unused __attribute__((unused))
#include <assert.h>
static int registrations, sce_xi_coredumper;
static void coredumper_register(int *p) {assert(p==&sce_xi_coredumper);registrations++;}
"""
        source += function((ROOT / 'kernel/sys/compat/sce/sce_xi_signal.c').read_text(),
                           'xi_signal_init').replace('#define SCE_HOST_AMD64 1', '')
        source += 'int main(void) {xi_signal_init(0);assert(registrations==1);return 0;}\n'
        with tempfile.TemporaryDirectory(prefix='s32-a1-init-') as tmp:
            src, exe = Path(tmp, 'init.c'), Path(tmp, 'init')
            src.write_text(source)
            subprocess.run([shutil.which('clang'), '-Wall', '-Wextra', '-Werror',
                            str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True)

    def test_kernel_adapters_on_both_architectures(self):
        freebsd = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        if not (freebsd / 'sys/arm64/include/frame.h').exists() or not shutil.which('clang'):
            self.skipTest('read-only FreeBSD headers/clang unavailable')
        common = ['orbis/orbis_sysvec.c', 'orbis/orbis_signal.c'] + [
            'sce/' + name for name in ('sce_xi.c', 'sce_xi_decode.c', 'sce_xi_signal.c',
                                      'sce_xi_trap.c', 'sce_xi_exec.c', 'sce_thread.c',
                                      'sce_thread_suspend.c', 'sce_fork.c', 'sce_priv.c',
                                      'sce_dynlib_bind.c', 'sce_vm.c')]
        for arch, target, host in [('arm64', 'aarch64', 'sce_xi_host_signal_arm64.c'),
                                   ('amd64', 'x86_64', 'sce_xi_host_signal.c')]:
            with tempfile.TemporaryDirectory(prefix='s32-a1-headers-') as tmp:
                includes = prepare_headers(tmp, freebsd, arch)
                for source in [*common, 'sce/' + host]:
                    with self.subTest(arch=arch, source=source):
                        result = subprocess.run([
                            shutil.which('clang'), '-target', target + '-unknown-freebsd15',
                            '-fsyntax-only', '-ffreestanding', '-nostdinc', '-std=gnu17',
                            *KERNEL_WARNINGS, *includes, '-I', str(ROOT / 'kernel/sys'),
                            '-I', str(freebsd / 'sys'), '-I', str(freebsd / 'include'),
                            '-D_KERNEL', '-DKLD_MODULE', '-DVFP', '-DSMP', '-DKDTRACE_HOOKS',
                            '-D__printf__=__freebsd_kprintf__',
                            str(ROOT / 'kernel/sys/compat' / source)],
                            capture_output=True, text=True)
                        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == '__main__':
    unittest.main()
