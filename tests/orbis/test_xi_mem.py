"""Normal memory REPORT admission and production kernel syntax, host only."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_metadbg import KERNEL_WARNINGS
from test_xi_skeleton import amd64_md
from xi_kernel_headers import prepare_headers

REPO = Path(__file__).resolve().parents[2]


class XiMemory(unittest.TestCase):
    def test_normal_report_is_scalar_sdt_only_without_witness_flags(self):
        owner = (REPO / 'kernel/sys/compat/sce/sce_xi.c').read_text()
        production = owner[owner.index('static int\nxi_report('):
                           owner.index('/* Static refusal entries')]
        source = amd64_md() + r'''
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <stdbool.h>
#include <sys/time.h>
#include <compat/sce/sce_xi.h>
typedef uint64_t syscallarg_t;
struct sce_proc { struct { struct xi_start start; } xi; };
struct proc { int p_pid; char *p_comm; struct sce_proc *p_emuldata; };
struct thread { struct proc *td_proc; };
static unsigned probes, logs, ratechecks;
static uint64_t observed[4];
static int xi_child_fault_report(struct thread *td, uint64_t b, uint64_t c) {
    (void)td; (void)b; (void)c; assert(0); return EINVAL;
}
static int xi_m3t3_report(struct thread *td, syscallarg_t *a) {
    (void)td; (void)a; assert(0); return EINVAL;
}
static int xi_m3_report(struct thread *td, syscallarg_t *a) {
    (void)td; (void)a; assert(0); return EINVAL;
}
static void observe(uint64_t kind, uint64_t a, uint64_t b, uint64_t c) {
    probes++; observed[0]=kind; observed[1]=a; observed[2]=b; observed[3]=c;
}
#define SDT_PROBE4(p,m,f,n,k,a,b,c) observe(k,a,b,c)
#define LOG_WARNING 1
static void host_log(int level, const char *format, ...) {
    (void)level; (void)format; logs++;
}
#define log host_log
static int ppsratecheck(struct timeval *last, int *curpps, int limit) {
    (void)last; (void)curpps; (void)limit; ratechecks++; return 1;
}
''' + production + r'''
int main(void) {
    struct sce_proc sp = {0};
    struct proc p = {.p_pid=10, .p_comm="fixture", .p_emuldata=&sp};
    struct thread td = {.td_proc=&p};
    for (unsigned pass=0; pass<2; pass++) {
        /* Even bootstrap reports need no registered context or test flags. */
        if (pass) p.p_emuldata=NULL;
        for (unsigned kind=XI_REPORT_MEM; kind<=XI_REPORT_TIME; kind++) {
        for (unsigned field=1; field<=(kind==XI_REPORT_MEM ? XI_MEM_SHARED_CHILD_RETIRE_NOT_FOUND : XI_TIME_FETCH_MISS_OTHER_NS); field++) {
            uint64_t identity=(UINT64_C(7)<<32)|1;
            syscallarg_t a[]={kind,field,UINT64_MAX,identity};
            unsigned before=probes;
            assert(!xi_report(&td,a));
            assert(probes==before+1 && observed[0]==kind);
            assert(observed[1]==field && observed[2]==UINT64_MAX && observed[3]==identity);
            assert(!sp.xi.start.xs_flags && !logs && !ratechecks);
        }
        }
    }
}
'''
        with tempfile.TemporaryDirectory(prefix='xi-mem-report-') as tmp:
            src, exe = Path(tmp) / 'report.c', Path(tmp) / 'report'
            src.write_text(source)
            subprocess.run(['clang', '-std=c11', '-Wall', '-Wextra', '-Werror',
                            '-I', str(REPO / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True)

    def test_kernel_syntax_both_architectures(self):
        freebsd = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        for arch, target in (('amd64', 'x86_64'), ('arm64', 'aarch64')):
            with self.subTest(arch=arch), tempfile.TemporaryDirectory(prefix='xi-mem-headers-') as tmp:
                includes = prepare_headers(tmp, freebsd, arch=arch)
                flags = [shutil.which('clang'), '-target', target + '-unknown-freebsd15',
                         '-ffreestanding', '-fsyntax-only', '-std=gnu17', '-nostdinc',
                         *KERNEL_WARNINGS, *includes, '-I', str(freebsd / 'sys'),
                         '-I', str(freebsd / 'include'), '-I', str(REPO / 'kernel/sys'),
                         '-D_KERNEL', '-DKLD_MODULE', '-DWITNESS', '-DINVARIANTS',
                         '-D__printf__=__freebsd_kprintf__']
                result = subprocess.run([*flags, str(REPO / 'kernel/sys/compat/sce/sce_xi.c')],
                                        capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == '__main__':
    unittest.main()
