"""Production AV handlers, real waits and kernel/guest compilation; no console."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest

import build
import run
from test_metadbg import KERNEL_WARNINGS

REPO = Path(__file__).resolve().parents[2]
SOURCE = REPO / "kernel/sys/compat/sce/sce_av.c"


class AV(unittest.TestCase):
    def test_production_queries_events_signals_lifetime_and_failures(self):
        text = SOURCE.read_text()
        handlers = text[text.index("/* Start of the handlers"):text.index("/* End of the handlers")]
        with tempfile.TemporaryDirectory(prefix="orbis-av-") as tmp:
            source, exe = Path(tmp, "test.c"), Path(tmp, "test")
            source.write_text((REPO / "tests/orbis/host/av_shim.h").read_text()
                              + '\n#ifndef __offsetof\n#define __offsetof __builtin_offsetof\n#endif\n'
                              + '#include <compat/sce/sce_av.h>\n'
                              + handlers + (REPO / "tests/orbis/host/av.c").read_text())
            subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-pthread", "-O1", "-g",
                            *KERNEL_WARNINGS, "-fsanitize=address,undefined",
                            "-I", str(REPO / "kernel/sys"), str(source), "-o", str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=15)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("av host: pointers events waits isolation rollback PASS", result.stdout)

    def test_driver_against_freebsd_headers_with_module_warnings(self):
        cc = os.environ.get("CC") or shutil.which("clang")
        freebsd = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()
        with tempfile.TemporaryDirectory(prefix="orbis-av-headers-") as tmp:
            Path(tmp, "machine").symlink_to(freebsd / "sys/amd64/include")
            Path(tmp, "x86").symlink_to(freebsd / "sys/x86/include")
            flags = [cc, "-target", "x86_64-unknown-freebsd15", "-ffreestanding", "-fsyntax-only",
                     "-std=gnu17", "-nostdinc", *KERNEL_WARNINGS,
                     "-I", tmp, "-I", str(freebsd / "sys"), "-I", str(freebsd / "include"),
                     "-I", str(REPO / "kernel/sys"), "-D_KERNEL", "-DKLD_MODULE",
                     "-DWITNESS", "-DINVARIANTS", "-D__printf__=__freebsd_kprintf__"]
            result = subprocess.run([*flags, str(SOURCE)], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_guest_images_and_harness_compile(self):
        cc = os.environ.get("CC") or shutil.which("clang")
        lld = shutil.which("ld.lld") or "/opt/homebrew/opt/lld/bin/ld.lld"
        with tempfile.TemporaryDirectory(prefix="orbis-av-images-") as tmp:
            build.build_image(cc, lld, "av_devices", [str(Path(build.IMAGES, name)) for name in
                              ("sce_crt.S", "av_devices.c")], tmp)
            build.build_native(cc, lld, "av_devices_native", [str(Path(build.IMAGES, name)) for name in
                               ("native_crt.S", "av_devices_native.c")], tmp)
        subprocess.run(["sh", "-n", str(REPO / "tests/orbis/av_devices_guest.sh")], check=True)

    def test_read_harness_distinguishes_preflight_exit_and_requires_a_real_wait(self):
        # Exercise real child lifetimes/signals; only ps's kernel wait channel
        # is doubled, since the host has no sce_av device.
        with tempfile.TemporaryDirectory(prefix="av-read-harness-") as tmp:
            child, ps = Path(tmp, "av_devices"), Path(tmp, "ps")
            child.write_text(f"#!{sys.executable}\n" + r'''import os, signal, sys, time
with open('pids', 'a') as f: f.write(str(os.getpid()) + '\n')
if os.environ['AV_TEST_MODE'] == 'preflight':
    print('FAIL AV preflight fixture', flush=True)
    sys.exit(1)
def caught(sig, frame):
    print('ok   AV interrupted fixture', flush=True)
    sys.exit(0)
signal.signal(signal.SIGUSR1, caught)
if os.environ['AV_TEST_MODE'] != 'no-ready':
    print('av_devices READY', flush=True)
while True: time.sleep(10)
''')
            ps.write_text('#!/bin/sh\nprintf "%s\\n" "$AV_TEST_STATE"\n')
            child.chmod(0o755)
            ps.chmod(0o755)
            env = dict(os.environ, PATH=tmp + os.pathsep + os.environ['PATH'])
            for mode, state, message in (
                    ('normal', 'S sce_av', 'killed sleeping reader exits and is reaped'),
                    ('preflight', 'S sce_av', 'exited before read readiness (status 1)'),
                    ('normal', 'T sce_av', 'read did not enter an interruptible sleep'),
                    ('normal', 'S other', 'read did not enter an interruptible sleep'),
                    ('no-ready', 'S sce_av', 'read did not enter an interruptible sleep')):
                with self.subTest(mode=mode, state=state):
                    result = subprocess.run(['sh', str(REPO / 'tests/orbis/av_devices_guest.sh')],
                                            cwd=tmp, env=dict(env, AV_TEST_MODE=mode, AV_TEST_STATE=state),
                                            capture_output=True, text=True, timeout=12)
                    self.assertEqual(result.returncode, int(mode != 'normal' or state != 'S sce_av'),
                                     result.stdout + result.stderr)
                    self.assertIn(message, result.stdout)
                    if mode == 'preflight':
                        self.assertIn('FAIL AV preflight fixture', result.stdout)
                        self.assertNotIn('read did not enter an interruptible sleep', result.stdout)
                    for pid in Path(tmp, 'pids').read_text().splitlines():
                        with self.assertRaises(ProcessLookupError):
                            os.kill(int(pid), 0)

    def test_signed_sony_error_through_native_ioctl_and_amd64_retval(self):
        freebsd = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()
        ioctl = (freebsd / "sys/kern/sys_generic.c").read_text()
        ioctl = ioctl[ioctl.index("int\nsys_ioctl("):ioctl.index("int\nkern_ioctl(")]
        retval = (freebsd / "sys/amd64/amd64/vm_machdep.c").read_text()
        retval = retval[retval.index("void\ncpu_set_syscall_retval("):retval.index("/*\n * Initialize machine state")]
        prefix = r'''#include <assert.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#define SYS_IOCTL_SMALL_SIZE 128
#define SYS_IOCTL_SMALL_ALIGN 16
#define __aligned(n) __attribute__((aligned(n)))
#define __predict_true(x) (x)
#define ERESTART (-1)
#define EJUSTRETURN (-2)
#define PSL_C 1
#define PCB_FULL_IRET 1
#define IOC_VOID 0x20000000U
#define IOC_OUT 0x40000000U
#define IOC_IN 0x80000000U
#define IOCPARM_MAX 8192
#define IOCPARM_LEN(c) (((c)>>16)&0x1fff)
#define M_IOCTLOPS 0
#define M_WAITOK 0
typedef unsigned char u_char;
typedef unsigned int u_int;
typedef unsigned long u_long;
typedef char *caddr_t;
struct trapframe { uint64_t tf_rax,tf_rdx,tf_rflags,tf_rip,tf_err,tf_r10,tf_rcx; };
struct thread { struct trapframe *td_frame; long td_retval[2]; void *td_pcb; };
struct ioctl_args { int fd; unsigned long com; char *data; };
static int outputs;
static int copyin(const void *a,void *b,size_t n) { memcpy(b,a,n);return 0; }
static int copyout(const void *a,void *b,size_t n) { outputs++;memcpy(b,a,n);return 0; }
static int kern_ioctl(struct thread *t,int fd,unsigned long c,char *p) {
 (void)t;(void)fd;assert(c==0xc0108d1b);memset(p,0,16);return (int32_t)0x80370009U;
}
static void set_pcb_flags(void *p,int f) { (void)p;(void)f; }
static void *allocate(size_t n) { return malloc(n); }
static void release(void *p) { free(p); }
#define malloc(n,t,f) allocate(n)
#define free(p,t) release(p)
'''
        main = r'''int main(void) {
 struct trapframe frame={.tf_rax=123,.tf_rflags=0x200};
 struct thread td={.td_frame=&frame};
 uint64_t outer[2]={0x1234,0x5678}, saved[2];memcpy(saved,outer,16);
 struct ioctl_args arg={7,0xc0108d1b,(char *)outer};
 int error=sys_ioctl(&td,&arg);
 assert(error==(int32_t)0x80370009U && outputs==0 && !memcmp(outer,saved,16));
 cpu_set_syscall_retval(&td,error);
 assert(frame.tf_rax==UINT64_C(0xffffffff80370009) && (frame.tf_rflags&1));
 cpu_set_syscall_retval(&td,EFAULT);assert(frame.tf_rax==EFAULT && (frame.tf_rflags&1));
 td.td_retval[0]=9;cpu_set_syscall_retval(&td,0);assert(frame.tf_rax==9 && !(frame.tf_rflags&1));
 return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix="orbis-av-error-") as tmp:
            src, exe = Path(tmp, "test.c"), Path(tmp, "test")
            src.write_text(prefix + ioctl + retval + main)
            subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-Wall", "-Wextra", "-Werror", "-Wno-pointer-sign",
                            str(src), "-o", str(exe)], check=True)
            subprocess.run([str(exe)], check=True)

    def test_plan_contracts_and_no_retail_edid_content(self):
        records = tomllib.loads((REPO / "contracts/orbis/devices.toml").read_text())["device"]
        plan = run.make_plan({"self": {"refused": {}}})
        for name in ("hdmi", "av_control", "mbus_av"):
            record = next(r for r in records if r["name"] == name)
            self.assertEqual(record["status"], "partial")
            self.assertIn(tuple(record["test"].split("#")), plan.anchors)
        self.assertEqual(run.select_groups(["av_devices.c"], plan, []), {"setup", "av_devices"})
        # Redacted fixture deliberately excludes block bytes and device identity.
        text = (REPO / "tests/experiments/t2_hdmi_get_edid.expected").read_text()
        self.assertEqual([line for line in text.splitlines() if not line.startswith("#")],
                         ["block_count 2", "block 0 checksum_valid 1", "block 1 checksum_valid 1"])


if __name__ == "__main__":
    unittest.main()
