"""Execute production sysvec routing against checked XI boundary doubles.

The real XI context, gate, placement and return hooks are exercised separately by
test_xi_decode; signal/trap implementation belongs to the W4 tests.
"""
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
SCE = REPO / 'kernel/sys/compat/sce'


def amd64_md():
    """Explicit native oracle ABI for C doubles, independent of the test host."""
    header = (SCE / 'sce_xi_md.h').read_text()
    return '#define SCE_HOST_AMD64 1\n' + re.sub(r'^#include[^\n]*\n', '', header, flags=re.M)


def function(source, name):
    """Extract a production function without its kernel-only includes."""
    start = source.index('\n' + name + '(')
    start = source.rfind('\n', 0, start) + 1
    end = source.index('\n}', start) + 2
    return source[start:end] + '\n'


def no_includes(source):
    return re.sub(r'^#include[^\n]*\n', '', source, flags=re.M)


class XiSkeleton(unittest.TestCase):
    def test_native_and_translated_routing(self):
        source = r'''
#include <sys/types.h>
#include <sys/time.h>
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#include <signal.h>
#include <assert.h>
#include <stdio.h>
#define _KERNEL
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define EINVAL 22
#define ENOSYS 78
#define EBUSY 16
#define EFAULT 14
#define EPROTO 92
struct trapframe {
    uint64_t tf_rip, tf_r10, tf_rcx, tf_r11, tf_rflags, tf_trapno, tf_addr;
};
struct sysent { int marker; };
struct syscall_args { int original_code; struct sysent *callp; };
struct proc { int p_pid; char *p_comm; void *p_emuldata; };
struct thread { struct proc *td_proc; struct trapframe *td_frame; struct syscall_args td_sa; };
struct ksiginfo { int unused; };
typedef struct ksiginfo ksiginfo_t;
static struct thread *curthread;
#define curproc (curthread->td_proc)
static struct sysent nosys_sysent, orbis_nosys_sysent, orbis_sysent[10];
#define ORBIS_SYS_MAXSYSCALL 10
static bool translated, contained;
static int entered, left, fetched, xi_fetched, retval_calls, retval_error;
static int xi_retval_calls, guest_rip_calls;
static bool replaced;
static bool sce_xi_exec_replaced(struct thread *td, int error) { (void)td; (void)error; bool r = replaced; replaced = false; return r; }
static uint64_t guest_rip = 0x9876;
static int contain_calls, frames, fpu_calls, fetch_error;
static int probe_code;
static uint64_t probe_rip;
#define ORBIS_NOSYS_PPS 10
#define LOG_WARNING 1
#define SDT_PROBE2(provider, module, function, name, code, rip) \
    (probe_code = (code), probe_rip = (rip))
static int ppsratecheck(struct timeval *last, int *pps, int limit) {
    (void)last; (void)pps; (void)limit; return 0;
}
static void host_log(int level, const char *format, ...) { (void)level; (void)format; }
#define log host_log
static bool sce_xi_translated(struct proc *p) { (void)p; return translated; }
static void sce_thread_context_syscall_enter(struct thread *td) { (void)td; entered++; }
static void sce_thread_context_syscall_leave(struct thread *td) { (void)td; left++; }
static int cpu_fetch_syscall_args(struct thread *td) {
    assert(td->td_frame->tf_trapno == 0 && td->td_frame->tf_addr == 0);
    fetched++; td->td_sa.callp = &nosys_sysent; return fetch_error;
}
static int sce_xi_fetch_syscall_args(struct thread *td, struct sysent *table,
    u_int size, struct sysent *nosys) {
    assert(td->td_frame->tf_r10 == td->td_frame->tf_rcx);
    assert(td->td_frame->tf_r11 == td->td_frame->tf_rflags);
    assert(td->td_frame->tf_trapno == 0 && td->td_frame->tf_addr == 0);
    assert(table == orbis_sysent && size == 10 && nosys == &orbis_nosys_sysent);
    xi_fetched++; return 7;
}
static void cpu_set_syscall_retval(struct thread *td, int error) {
    (void)td; retval_calls++; retval_error = error;
}
static void orbis_sendsig_abi(void (*catcher)(int), ksiginfo_t *ksi, sigset_t *mask) {
    (void)catcher; (void)ksi; (void)mask; frames++;
}
static void orbis_fpu_init(struct thread *td) { (void)td; fpu_calls++; }
'''
        source += no_includes((SCE / 'sce_xi.h').read_text())
        # Keep this test about the sysvec boundary. Real XI function bodies
        # have kernel state and their own lock-checked host tests now.
        source += r'''
void sce_xi_set_syscall_retval(struct thread *td, int error) {
    assert(translated); xi_retval_calls++; cpu_set_syscall_retval(td, error);
}
uint64_t sce_xi_guest_rip(struct thread *td) {
    guest_rip_calls++;
    return translated ? guest_rip : td->td_frame->tf_rip;
}
bool sce_xi_sendsig_contain(void (*catcher)(int), struct ksiginfo *ksi, sigset_t *mask) {
    (void)catcher; (void)ksi; (void)mask;
    assert(translated); contain_calls++; return contained;
}
'''
        sysvec = (REPO / 'kernel/sys/compat/orbis/orbis_sysvec.c').read_text()
        for name in ('orbis_nosys', 'orbis_fetch_syscall_args',
                     'orbis_set_syscall_retval', 'orbis_sendsig'):
            source += function(sysvec, name)
        source += r'''
int main(void) {
    struct proc p = {0};
    struct trapframe tf = {.tf_rip = 0x1234, .tf_rcx = 0x5678, .tf_rflags = 0x202,
        .tf_trapno = 0xdead, .tf_addr = 0xbeef};
    struct thread td = {.td_proc = &p, .td_frame = &tf};
    curthread = &td;
    assert(orbis_fetch_syscall_args(&td) == 0);
    assert(entered == 1 && fetched == 1 && xi_fetched == 0);
    assert(td.td_sa.callp == &orbis_nosys_sysent);
    assert(tf.tf_r10 == tf.tf_rcx && tf.tf_r11 == tf.tf_rflags);
    orbis_set_syscall_retval(&td, 9);
    assert(left == 1 && retval_calls == 1 && retval_error == 9 && xi_retval_calls == 0);
    fetch_error = 5;
    tf.tf_trapno = 0xdead; tf.tf_addr = 0xbeef;
    assert(orbis_fetch_syscall_args(&td) == 5);
    assert(td.td_sa.callp == &nosys_sysent);
    translated = true;
    tf.tf_trapno = 0xdead; tf.tf_addr = 0xbeef;
    assert(orbis_fetch_syscall_args(&td) == 7);
    assert(entered == 2 && fetched == 2 && xi_fetched == 1);
    orbis_set_syscall_retval(&td, 4);
    assert(left == 1 && retval_calls == 2 && retval_error == 4 && xi_retval_calls == 1);
    td.td_sa.original_code = 635;
    assert(orbis_nosys(&td, NULL) == ENOSYS);
    assert(probe_code == 635 && probe_rip == guest_rip && guest_rip_calls == 1);
    orbis_sendsig(NULL, NULL, NULL);
    assert(contain_calls == 1 && frames == 1 && fpu_calls == 1);
    contained = true;
    orbis_sendsig(NULL, NULL, NULL);
    assert(contain_calls == 2 && frames == 1 && fpu_calls == 1);
    // Same translated sysvec: replacement bypasses XI before new mode lookup.
    replaced = true;
    orbis_set_syscall_retval(&td, -2);
    assert(!replaced && xi_retval_calls == 1 && left == 1);
    translated = false;
    replaced = true;
    orbis_set_syscall_retval(&td, -2);
    assert(!replaced && xi_retval_calls == 1 && left == 1);
    assert(orbis_nosys(&td, NULL) == ENOSYS);
    assert(probe_code == 635 && probe_rip == tf.tf_rip && guest_rip_calls == 2);
    orbis_sendsig(NULL, NULL, NULL);
    assert(contain_calls == 2 && frames == 2 && fpu_calls == 2);
    puts("xi sysvec: native translated routing and guest RIP PASS");
}
'''
        with tempfile.TemporaryDirectory(prefix='orbis-xi-skeleton-') as tmp:
            src, exe = Path(tmp, 'skeleton.c'), Path(tmp, 'skeleton')
            src.write_text(amd64_md() + source)
            subprocess.run([shutil.which('clang'), '-std=gnu17', '-O1', '-g',
                            '-Wall', '-Wextra', '-Werror', '-Wno-unused-function',
                            '-fsanitize=address,undefined', '-fno-sanitize-recover=undefined',
                            str(src), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('xi sysvec: native translated routing and guest RIP PASS', result.stdout)


if __name__ == '__main__':
    unittest.main()
