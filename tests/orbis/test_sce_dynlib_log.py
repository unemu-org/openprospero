"""Host checks of the production refusal helper with pthread/kernel adapters."""
from concurrent.futures import ThreadPoolExecutor
import ctypes
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import threading
import unittest


SCE = Path(__file__).resolve().parents[2] / "kernel/sys/compat/sce"

SHIM = r"""
#include <pthread.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdio.h>
#include <string.h>
#include <sys/time.h>
#define MAXCOMLEN 19
#define SCE_DYNLIB_NAME_MAX 256
#define LOG_WARNING 4
#define MTX_DEF 0
struct proc { int p_pid; char p_comm[MAXCOMLEN + 1]; };
struct thread { struct proc *td_proc; };
struct mtx { pthread_mutex_t mutex; };
#define MTX_SYSINIT(id, addr, name, flags) \
 __attribute__((constructor)) static void id##_init(void) { \
  pthread_mutex_init(&(addr)->mutex, NULL); \
 }
static _Thread_local int lock_depth;
static void mtx_lock(struct mtx *m) { pthread_mutex_lock(&m->mutex); lock_depth++; }
static void mtx_unlock(struct mtx *m) { lock_depth--; pthread_mutex_unlock(&m->mutex); }
static long second;
static atomic_int count, unsafe_checks, locked_logs, next_pid;
static pthread_mutex_t capture = PTHREAD_MUTEX_INITIALIZER;
static char line[1024];
/* Fixed test clock: all parallel callers contend in the same time window.
 * Reject unlocked calls so a missing production lock fails deterministically.
 */
static int ppsratecheck(struct timeval *last, int *curpps, int maxpps) {
 if (!lock_depth) { atomic_fetch_add(&unsafe_checks, 1); return 0; }
 if (last->tv_sec != second) { last->tv_sec = second; *curpps = 0; }
 return ++*curpps <= maxpps;
}
static void host_log(int priority, const char *fmt, ...) {
 va_list ap;
 if (lock_depth) atomic_fetch_add(&locked_logs, 1);
 pthread_mutex_lock(&capture);
 va_start(ap, fmt); vsnprintf(line, sizeof(line), fmt, ap); va_end(ap);
 atomic_fetch_add(&count, 1);
 pthread_mutex_unlock(&capture);
}
#define log host_log
"""

API = r"""
void new_window(void) {
 second++; count=0; unsafe_checks=0; locked_logs=0; next_pid=1; line[0]='\0';
}
void emit_many(const char *comm, const char *path, const char *why, int n) {
 struct proc p; struct thread td={.td_proc=&p};
 p.p_pid=atomic_fetch_add(&next_pid, 1);
 /* Deliberately no NUL after a MAXCOMLEN command: reads must be bounded. */
 memset(p.p_comm, 'Q', sizeof(p.p_comm));
 memcpy(p.p_comm, comm, strnlen(comm, MAXCOMLEN + 1));
 if (strlen(comm) < MAXCOMLEN) p.p_comm[strlen(comm)]='\0';
 for (int i=0; i<n; i++) sce_dynlib_refused(&td, path, why);
}
void emit_missing(const char *module, const char *file) {
 struct proc p={.p_pid=42}; struct thread td={.td_proc=&p};
 sce_dynlib_missing(&td, module, file);
}
void emit_provider(const char *module, const char *provider) {
 struct proc p={.p_pid=42}; struct thread td={.td_proc=&p};
 sce_dynlib_unresolved_provider(&td, module, provider);
}
const char *message(void) { return line; }
int messages(void) { return count; }
int unlocked_checks(void) { return unsafe_checks; }
int logs_under_lock(void) { return locked_logs; }
"""


class RefusalLog(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="sce-log-")
        out = Path(cls.tmp.name)
        cc = os.environ.get("CC") or shutil.which("clang")
        if not cc:
            raise RuntimeError("host clang required (CC)")
        source = (SCE / "sce_dynlib.c").read_text()
        helper = source[source.index("/* Bound both input reads"):
                        source.index("/* Load address of a position-independent")]
        cfile = out / "log.c"
        cfile.write_text(SHIM + helper + API)
        library = out / "log.so"
        subprocess.run([cc, "-shared", "-fPIC", "-O2", "-Wall", "-Werror",
                        "-pthread", str(cfile), "-o", str(library)], check=True)
        cls.lib = ctypes.CDLL(str(library))
        cls.lib.emit_many.argtypes = [ctypes.c_char_p] * 3 + [ctypes.c_int]
        cls.lib.emit_missing.argtypes = [ctypes.c_char_p, ctypes.c_char_p]
        cls.lib.emit_provider.argtypes = [ctypes.c_char_p, ctypes.c_char_p]
        cls.lib.message.restype = ctypes.c_char_p

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def setUp(self):
        self.lib.new_window()

    def test_controls_are_escaped_in_every_field(self):
        for control in (*range(1, 0x20), 0x7f):
            with self.subTest(control=control):
                self.lib.new_window()
                field = b"A" + bytes([control]) + b"B"
                escaped = f"A\\x{control:02x}B".encode()
                self.lib.emit_many(field, field, field, 1)
                self.assertEqual(self.lib.message(),
                                 b"sce: pid 1 (" + escaped + b"): dynlib: refused "
                                 + escaped + b": " + escaped + b"\n")

    def test_all_fields_are_bounded(self):
        for byte, comm, field in ((b"a", b"a" * 19, b"a" * 127),
                                  (b"\x1b", b"\\x1b" * 19, b"\\x1b" * 31)):
            with self.subTest(byte=byte):
                self.lib.new_window()
                self.lib.emit_many(byte * 4096, byte * 4096, byte * 4096, 1)
                self.assertEqual(self.lib.message(),
                                 b"sce: pid 1 (" + comm + b"): dynlib: refused "
                                 + field + b": " + field + b"\n")

    def test_truncation_preserves_whole_escapes(self):
        for prefix, expected in ((123, b"a" * 123 + b"\\x0a"),
                                 (126, b"a" * 126)):
            with self.subTest(prefix=prefix):
                self.lib.new_window()
                self.lib.emit_many(b"fixture", b"a" * prefix + b"\n", b"reason", 1)
                self.assertEqual(self.lib.message(),
                                 b"sce: pid 1 (fixture): dynlib: refused "
                                 + expected + b": reason\n")

    def test_missing_module_has_escaped_name_and_independent_delivery(self):
        self.lib.emit_many(b"fixture", b"path", b"reason", 51)
        self.lib.emit_missing(b"importer\n", b"libOpMissing\t.prx")
        self.assertEqual(self.lib.messages(), 51)
        self.assertEqual(self.lib.message(),
                         b"sce: pid 42: dynlib missing-module: importer\\x0a needs "
                         b"libOpMissing\\x09.prx\n")

    def test_unresolved_provider_diagnostic_escapes_both_names(self):
        self.lib.emit_provider(b"importer\n", b"provider\t")
        self.assertEqual(self.lib.message(),
                         b"sce: pid 42: dynlib unresolved-provider: importer\\x0a needs "
                         b"provider\\x09\n")

    def test_parallel_refusals_share_fifty_per_second(self):
        workers = 16
        for window in range(2):
            with self.subTest(window=window):
                self.lib.new_window()
                start = threading.Barrier(workers)

                def refuse(_):
                    start.wait()
                    self.lib.emit_many(b"fixture", b"ELF", b"reason", 100)

                with ThreadPoolExecutor(max_workers=workers) as pool:
                    list(pool.map(refuse, range(workers)))
                self.assertEqual(self.lib.unlocked_checks(), 0)
                self.assertEqual(self.lib.logs_under_lock(), 0)
                self.assertEqual(self.lib.messages(), 50)


if __name__ == "__main__":
    unittest.main()
