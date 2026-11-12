"""Deterministic ptrace fixture regressions; no VM or retail input."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_metadbg import KERNEL_WARNINGS

REPO = Path(__file__).resolve().parents[2]
IMAGES = REPO / "tests/orbis/images"
HOST = REPO / "tests/orbis/host"


class ThreadSuspendDebugger(unittest.TestCase):
    def test_freebsd_kernel_headers_both_architectures(self):
        fb = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()
        native = (IMAGES / "thread_suspend_debug_native.c").read_text()
        prefix = next(line for line in native.splitlines()
                      if line.startswith("struct lwpinfo_prefix"))
        checks = r'''
#include <sys/param.h>
struct trapframe;
#include <sys/ptrace.h>
#include <sys/poll.h>
#include <sys/wait.h>
#include <sys/time.h>
'''
        checks += prefix + r'''
_Static_assert(sizeof(struct lwpinfo_prefix)==12, "prefix size");
_Static_assert(__offsetof(struct ptrace_lwpinfo,pl_sigmask)==12, "prefix end");
_Static_assert(__offsetof(struct ptrace_lwpinfo,pl_lwpid)==0, "tid");
_Static_assert(__offsetof(struct ptrace_lwpinfo,pl_event)==4, "event");
_Static_assert(__offsetof(struct ptrace_lwpinfo,pl_flags)==8, "flags");
_Static_assert(PT_LWPINFO==13 && PT_CONTINUE==7 && PT_ATTACH==10 &&
    PT_SUSPEND==18 && PT_KILL==8 && PL_FLAG_EXEC==0x10, "ptrace constants");
_Static_assert(SIGSTOP==17 && SIGTRAP==5 && SIGKILL==9 && EINTR==4, "signals");
_Static_assert(CLOCK_MONOTONIC==4 && WNOHANG==1 && POLLIN==1, "wait constants");
'''
        with tempfile.TemporaryDirectory(prefix="suspend-kernel-headers-") as tmp:
            src = Path(tmp, "ptrace_prefix.c")
            src.write_text(checks)
            for arch, target, machine_flags in (
                    ("amd64", "x86_64", ["-mno-red-zone", "-mno-mmx", "-mno-sse",
                                         "-msoft-float", "-mcmodel=kernel"]),
                    ("arm64", "aarch64", ["-mgeneral-regs-only"])):
                with self.subTest(arch=arch):
                    inc = Path(tmp, arch)
                    inc.mkdir()
                    (inc / "machine").symlink_to(fb / "sys" / arch / "include")
                    if arch == "amd64":
                        (inc / "x86").symlink_to(fb / "sys/x86/include")
                    flags = [os.environ.get("CC") or shutil.which("clang"),
                             "-target", target + "-unknown-freebsd15", "-fsyntax-only",
                             "-ffreestanding", "-fno-common", "-fno-pic",
                             "-fno-stack-protector", "-std=gnu17", "-nostdinc",
                             *machine_flags, *KERNEL_WARNINGS, "-D_KERNEL", "-DKLD_MODULE",
                             "-DINVARIANTS", "-DINVARIANT_SUPPORT", "-DWITNESS", "-DSMP",
                             "-D__printf__=__freebsd_kprintf__", "-I", str(inc),
                             "-I", str(fb / "sys"), "-I", str(fb / "include"),
                             "-I", str(REPO / "kernel/sys")]
                    for unit in (REPO / "kernel/sys/compat/sce/sce_thread_suspend.c", src):
                        result = subprocess.run([*flags, str(unit)], capture_output=True, text=True)
                        self.assertEqual(result.returncode, 0, result.stderr)

    def compile_run(self, source):
        with tempfile.TemporaryDirectory(prefix="suspend-debugger-") as tmp:
            src, exe = Path(tmp, "test.c"), Path(tmp, "test")
            src.write_text(source)
            subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-std=gnu17",
                            "-Wall", "-Wextra", "-Werror", "-fsanitize=address,undefined",
                            str(src), "-o", str(exe)], check=True)
            return subprocess.run([str(exe)], capture_output=True, text=True,
                                  timeout=10, check=True).stdout

    def test_actual_debugger_event_and_pipe_helpers(self):
        native = (IMAGES / "thread_suspend_debug_native.c").read_text()
        helpers = native[native.index("static void decimal("):native.index("int main(")]
        output = self.compile_run((HOST / "thread_suspend_debugger.c").read_text()
                                  + helpers
                                  + (HOST / "thread_suspend_debugger_cases.c").read_text())
        self.assertIn("syscall=3 rc=-4", output)
        self.assertIn("deadlines PASS", output)

    def test_actual_pending_child_interrupted_read_reaches_632_once(self):
        guest = (IMAGES / "thread_suspend.c").read_text()
        helpers = guest[guest.index("static int pending_io("):
                        guest.index("static void pending_lifecycle_tests(")]
        shim = r'''
#include <assert.h>
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef long i64;
static int pending_fd,pending_write;
static char pending_action;
static volatile i64 tid=42,pending_gate,owner_tid;
static char owner_stack[65536];
struct thr_param {
 void (*entry)(void *);void *stack;i64 stack_size;volatile i64 *ctid,*ptid;
};
static int scenario,reads,writes,suspends;
static jmp_buf jump;
static i64 load(volatile i64 *p) {return *p;}
static void store(volatile i64 *p,i64 n) {*p=n;}
static int number(const char *p) {return atoi(p);}
static int spawn(void) {return 1;}
static void tick(void) {assert(0);}
static void sys_exit(int n) {longjmp(jump,n);}
static char **envp;
static i64 call(i64 nr,i64 fd,i64 ptr,i64 size)
{
 if(nr==455) {assert(ptr==sizeof(struct thr_param) && !size);return 0;}
 if(nr==3) {
  assert(fd==8 && size==1);reads++;
  if(reads==1)return scenario==2 ? -9 : scenario==3 ? 0 : -4;
  *(char *)ptr='G';return 1;
 }
 if(nr==4) {
  assert(fd==9);writes++;
  if(writes==1)return -4;
  if(writes==2) {assert(size==8);return 3;}
  if(writes==3) {assert(size==5);return 5;}
  if(writes==4) {assert(size==1 && *(char *)ptr=='S');return -4;}
  assert(writes==5 && size==1 && *(char *)ptr=='S');return 1;
 }
 assert(nr==632 && fd==42 && !ptr && !size);suspends++;longjmp(jump,100);
}
'''
        cases = r'''
int main(void)
{
 char *argv[]={"test","pending","8","9","exit",0};
 for(scenario=0;scenario<4;scenario++) {
  reads=writes=suspends=0;pending_gate=0;
  int result=setjmp(jump);
  if(!result) {
   int rc=pending_child(argv);
#ifdef REJECT_READ_EINTR
   assert(rc==95 && !suspends && reads==1 && writes==3);
   puts("old handshake returns 95 before 632 on EINTR");return 0;
#else
   assert((scenario==2 || scenario==3) && rc==95 && !suspends);
#endif
  } else assert(result==100 && scenario<2 && suspends==1 && reads==2 && writes==5);
 }
 puts("pending child EINTR/partial I/O reaches 632 once; EOF/errors fail PASS");
 return 0;
}
'''
        self.assertIn("632 once", self.compile_run(shim + helpers + cases))
        # Negative control: rejecting EINTR reproduces return 95 before 632.
        control = "#define REJECT_READ_EINTR\n" + shim + helpers.replace(
            "if(n==-4)continue;", "if(n==-4) {if(nr==3)return 0;continue;}") + cases
        self.assertIn("returns 95 before 632", self.compile_run(control))


if __name__ == "__main__":
    unittest.main()
