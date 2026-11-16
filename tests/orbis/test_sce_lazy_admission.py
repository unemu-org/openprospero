"""Production XI RIP accessor + lazy admission, with authored kernel doubles.

Supervisor: python3 -B tests/orbis/test_sce_lazy_admission.py
Worker syntax check only:
  M2T3_L_SYNTAX_ONLY=1 python3 -B tests/orbis/test_sce_lazy_admission.py
No FreeBSD source tree, firmware, translator build or guest is used.
"""
from pathlib import Path
import os
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SCE = ROOT / "kernel/sys/compat/sce"
SCRATCH = Path("/private/tmp/m2t3/L")


def function(source, signature):
    """Extract the unchanged production definition, including its signature."""
    start = source.index(signature)
    opening = source.index("{", start)
    depth = 1
    end = opening + 1
    while depth:
        if source[end] == "{":
            depth += 1
        elif source[end] == "}":
            depth -= 1
        end += 1
    return source[start:end] + "\n"


SHIM = r'''
#include <sys/queue.h>
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <stdarg.h>
#include <string.h>
#include <limits.h>
#include <errno.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define SCE_HOST_AMD64 1
#define SCE_DYNLIB_MAX_JMPREL 8192
#define SCE_DYNLIB_NAME_MAX 256
#define MAXCOMLEN 19
#define R_X86_64_JMP_SLOT 7
#define ELF64_R_SYM(x) ((x) >> 32)
#define ELF64_R_TYPE(x) ((uint32_t)(x))
/* FreeBSD contract values, independent of the build host's signal.h. */
#define SIGBUS 10
#define BUS_OBJERR 3
#define SCE_TRAP_PROTFLT 9
#define LOG_WARNING 4
typedef uintptr_t vm_offset_t;
typedef struct { uint64_t r_offset, r_info; int64_t r_addend; } Elf64_Rela;
typedef struct { uint32_t st_name; } Elf64_Sym;
typedef struct { int ksi_signo, ksi_code, ksi_trapno; void *ksi_addr; } ksiginfo_t;
struct ref { int id; const char *name; };
struct sce_obj {
    TAILQ_ENTRY(sce_obj) link;
    bool unloaded, relocated, plt_ready, plt_compact[2];
    int handle;
    size_t njmprel, nplt_rela, nrela, nsyms, strsz;
    uint32_t plt_rela[2];
    uintptr_t plt_cont[2];
    Elf64_Rela *jmprel, *rela;
    Elf64_Sym *symtab;
    char *strtab;
    uint64_t lazy_miss_logged[1];
    struct ref module, needed[1], imports[1], exports[1];
    int nneeded, nimports, nexports;
};
struct sx { bool held; };
struct sce_aspace {
    uintptr_t resolver_stub;
    struct sx lock;
    TAILQ_HEAD(, sce_obj) objs;
};
struct sce_proc { struct sce_aspace *aspace; };
struct proc { bool translated; int p_pid; char p_comm[20]; };
struct frame { uint64_t tf_rip; };
struct xi_ctx { uint64_t xc_rip; };
struct thread { struct proc *td_proc; struct frame *td_frame; struct xi_ctx *ctx; };
static struct sce_aspace aspace;
static struct sce_proc emul = {&aspace};
static struct xi_ctx context;
static bool unreadable;
static unsigned accessor_calls, reads, locks, signals, logs, want_accessor;
static ksiginfo_t last_signal;
static char last_log[1024];

static struct sce_proc *sce_proc_get(struct proc *p) { (void)p; return &emul; }
static bool sce_xi_translated(struct proc *p) {
    assert(!aspace.lock.held); accessor_calls++; return p->translated;
}
static uintptr_t sce_thread_xi_ctx(struct thread *td) {
    assert(!aspace.lock.held); return (uintptr_t)td->ctx;
}
static int fueword64(const void *p, int64_t *value) {
    assert(!aspace.lock.held); assert(p == &context.xc_rip); reads++;
    if (unreadable) return -1;
    memcpy(value, p, sizeof(*value)); return 0;
}
static void sx_xlock(struct sx *lock) {
    assert(!lock->held && accessor_calls == want_accessor);
    locks++; lock->held = true;
}
static void sx_xunlock(struct sx *lock) { assert(lock->held); lock->held = false; }
static struct sce_obj *sce_dynlib_find_handle(struct sce_proc *sp, int h) {
    struct sce_obj *obj;
    assert(sp->aspace->lock.held);
    TAILQ_FOREACH(obj, &sp->aspace->objs, link)
        if (!obj->unloaded && obj->handle == h) return obj;
    return NULL;
}
static int sce_dynlib_import_name(struct sce_obj *obj, const char *s,
    char nid[12], int *library, int *module) {
    (void)obj; assert(!strcmp(s, "AAAAAAAAAAA#A#B"));
    memcpy(nid, s, 11); nid[11] = 0; *library = 0; *module = 1; return 0;
}
static void sce_dynlib_escape(char *dst, size_t n, const char *s, size_t limit) {
    (void)limit; snprintf(dst, n, "%s", s);
}
static void test_log(int level, const char *fmt, ...) {
    assert(level == LOG_WARNING && aspace.lock.held); logs++;
    va_list ap; va_start(ap, fmt); vsnprintf(last_log, sizeof(last_log), fmt, ap); va_end(ap);
}
#define log test_log
static void ksiginfo_init_trap(ksiginfo_t *ksi) { memset(ksi, 0, sizeof(*ksi)); }
static void sce_xi_guest_trapsignal(struct thread *td, ksiginfo_t *ksi,
    uint64_t error, uint64_t fault_addr) {
    (void)td; assert(!aspace.lock.held);
    assert(error == 0 && fault_addr == 0);
    signals++; last_signal = *ksi;
}
'''

CHECKS = r'''
static struct sce_obj importer;
static unsigned cases;
static void invoke(struct thread *td, uint64_t handle, uint64_t ordinal,
    int expected, unsigned expected_reads, bool diagnostic) {
    unsigned old_reads = reads, old_locks = locks, old_logs = logs, old_signals = signals;
    uintptr_t pending = importer.plt_cont[0];
    importer.lazy_miss_logged[0] = diagnostic ? 0 : 1;
    want_accessor = accessor_calls + 1;
    assert(sce_dynlib_lazy_miss(td, handle, ordinal) == expected);
    assert(accessor_calls == want_accessor && reads == old_reads + expected_reads);
    assert(locks == old_locks + 1 && !aspace.lock.held);
    assert(importer.plt_cont[0] == pending);
    assert(signals == old_signals + (expected == 0));
    assert(logs == old_logs + (expected == 0 && diagnostic));
    if (expected == 0) {
        assert(last_signal.ksi_signo == SIGBUS && last_signal.ksi_code == BUS_OBJERR);
        assert(last_signal.ksi_trapno == SCE_TRAP_PROTFLT);
        assert((uintptr_t)last_signal.ksi_addr == aspace.resolver_stub + 19);
        if (diagnostic) {
            assert(strstr(last_log, "dynlib lazy-miss ownabsent ownlib AAAAAAAAAAA pid 42 comm own"));
            assert(strstr(last_log, "importer ownimport handle 3 ordinal 0 provider-state absent"));
            assert(importer.lazy_miss_logged[0] == 1);
        }
    } else {
        assert(importer.lazy_miss_logged[0] == (diagnostic ? 0U : 1U));
    }
    cases++;
}

int main(void) {
    /* Authored, deliberately distinct addresses, never firmware addresses. */
    const uint64_t stub = 0x400000, host = 0x70000000;
    Elf64_Rela reloc = {0, (UINT64_C(1) << 32) | R_X86_64_JMP_SLOT, 0};
    Elf64_Sym symbols[2] = {{0}, {1}};
    char strings[] = "\0AAAAAAAAAAA#A#B";
    struct proc proc = {.translated = true, .p_pid = 42, .p_comm = "own"};
    struct frame frame = {.tf_rip = host};
    struct thread td = {&proc, &frame, &context};
    importer.handle = 3; importer.relocated = importer.plt_ready = true;
    importer.njmprel = 1; importer.jmprel = &reloc;
    importer.nsyms = 2; importer.symtab = symbols;
    importer.strtab = strings; importer.strsz = sizeof(strings);
    importer.plt_cont[0] = 0x410006;
    importer.module = (struct ref){2, "ownimport"};
    importer.nneeded = importer.nimports = 1;
    importer.needed[0] = (struct ref){1, "ownabsent"};
    importer.imports[0] = (struct ref){0, "ownlib"};
    TAILQ_INIT(&aspace.objs); TAILQ_INSERT_TAIL(&aspace.objs, &importer, link);
    aspace.resolver_stub = stub; context.xc_rip = stub + 21;
    invoke(&td, 3, 0, 0, 1, true); /* valid guest, invalid host */
    invoke(&td, 3, 0, 0, 1, false); /* repeated call: fault, no duplicate log */
    frame.tf_rip = stub + 21; context.xc_rip = host;
    invoke(&td, 3, 0, EINVAL, 1, true); /* invalid guest, valid host */
    context.xc_rip = stub + 19; invoke(&td, 3, 0, EINVAL, 1, true);
    context.xc_rip = stub + 23; invoke(&td, 3, 0, EINVAL, 1, true);
    context.xc_rip = stub + 21; unreadable = true;
    invoke(&td, 3, 0, EINVAL, 1, true); /* valid host cannot rescue failed copyin */
    unreadable = false;
    invoke(&td, 4, 0, EINVAL, 1, true);
    invoke(&td, (uint64_t)INT_MAX + 1, 0, EINVAL, 1, true);
    invoke(&td, UINT64_MAX, 0, EINVAL, 1, true);
    invoke(&td, 3, 1, EINVAL, 1, true);
    invoke(&td, 3, SCE_DYNLIB_MAX_JMPREL, EINVAL, 1, true);
    invoke(&td, 3, UINT64_MAX, EINVAL, 1, true);
    aspace.resolver_stub = 0; invoke(&td, 3, 0, EINVAL, 1, true);
    aspace.resolver_stub = stub;
    importer.unloaded = true; invoke(&td, 3, 0, EINVAL, 1, true);
    importer.unloaded = false;
    importer.relocated = false; invoke(&td, 3, 0, EINVAL, 1, true);
    importer.relocated = true;
    importer.plt_ready = false; invoke(&td, 3, 0, EINVAL, 1, true);
    importer.plt_ready = true;
    importer.plt_cont[0] = 0; invoke(&td, 3, 0, EINVAL, 1, true);
    importer.plt_cont[0] = 0x410006;
    /* The accessor's existing native/no-context fallbacks remain covered. */
    proc.translated = false; frame.tf_rip = stub + 21; context.xc_rip = host;
    invoke(&td, 3, 0, 0, 0, true);
    frame.tf_rip = host; invoke(&td, 3, 0, EINVAL, 0, true);
    proc.translated = true; td.ctx = NULL; frame.tf_rip = stub + 21;
    invoke(&td, 3, 0, 0, 0, true);
    frame.tf_rip = host; invoke(&td, 3, 0, EINVAL, 0, true);
    printf("lazy admission: %u cases, guest/host RIP, pre-lock copyin and SIGBUS PASS\n", cases);
    return 0;
}
'''


def host_source():
    xi = (SCE / "sce_xi.c").read_text()
    bind = (SCE / "sce_dynlib_bind.c").read_text()
    return (SHIM + function(xi, "uint64_t\nsce_xi_guest_rip(") +
            function(bind, "static const Elf64_Rela *\nsce_dynlib_plt_reloc(") +
            function(bind, "int\nsce_dynlib_lazy_miss(") + CHECKS)


class LazyAdmission(unittest.TestCase):
    def test_production_accessor_and_admission(self):
        syntax_only = os.environ.get("M2T3_L_SYNTAX_ONLY") == "1"
        SCRATCH.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="admission-", dir=SCRATCH) as tmp:
            src, exe = Path(tmp, "admission.c"), Path(tmp, "admission")
            src.write_text(host_source())
            command = [shutil.which("clang"), "-std=c11", "-Wall", "-Wextra", "-Werror"]
            if syntax_only:
                command += ["-fsyntax-only", str(src)]
            else:
                command += ["-fsanitize=address,undefined", "-fno-sanitize-recover=undefined",
                            str(src), "-o", str(exe)]
            subprocess.run(command, check=True, timeout=30)
            if not syntax_only:
                result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn("21 cases, guest/host RIP, pre-lock copyin and SIGBUS PASS", result.stdout)


if __name__ == "__main__":
    unittest.main()
