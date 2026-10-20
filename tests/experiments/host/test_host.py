#!/usr/bin/env python3
"""Offline selection and log contract tests, with local libkernel/IO doubles.

No console access and no experiment syscalls: only hello601 and a test probe run.
The real host, formatter and NID implementation are compiled without SDK headers.
"""
import errno
import os
from pathlib import Path
import platform
import shlex
import subprocess
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
RUNTIME = Path(os.environ.get(
    "PS4ABI_CONSOLE_RUN", Path.home() / "src/orbis-ports/ps4-abi-console-run"
)) / "abi-core/runtime"

HEADER = """
#include <stddef.h>
#include <stdint.h>
typedef int32_t OrbisKernelModule;
int sceKernelDebugOutText(int, const char *, ...);
int sceKernelGetModuleList(OrbisKernelModule *, size_t, size_t *);
int sceKernelDlsym(int, const char *, void **);
"""

DOUBLES = r'''
#include "host.h"
#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <orbis/libkernel.h>
#include <pthread.h>
#include <time.h>

static int cfg_fd = -1;
static int write_failed, end_in_file;
static int low_log_fd = -1, high_log_fd = -1;
static int entered, ended, synced, explicitly_incomplete;
static int next_minimum = 100;
static int active_log_fd(void)
{
    return getenv("TEST_DUP_FAIL") ? low_log_fd : high_log_fd;
}
int test_open(const char *path, int flags, ...)
{
    if (strcmp(path, "/data/opexp.cfg") == 0) {
        cfg_fd = open(getenv("TEST_CFG"), flags);
        return cfg_fd;
    }
    if (strcmp(path, "/data/opexp.log") != 0) abort();
    if (getenv("TEST_LOG_OPEN_FAIL")) { errno = EACCES; return -1; }
    low_log_fd = open(getenv("TEST_LOG"), flags, 0600);
    return low_log_fd;
}
int test_fcntl(int fd, int cmd, ...)
{
    va_list ap;
    int minimum;
    va_start(ap, cmd);
    minimum = va_arg(ap, int);
    va_end(ap);
    const char *target = getenv("TEST_DUP_MIN");
    if (fd != low_log_fd || cmd != F_DUPFD || minimum != next_minimum ||
        minimum <= fd || high_log_fd >= 0) abort();
    next_minimum /= 2;
    if (getenv("TEST_DUP_FAIL") || (target && minimum > atoi(target))) {
        errno = EINVAL;
        return -1;
    }
    high_log_fd = fcntl(fd, cmd, minimum);
    if (high_log_fd < minimum) abort();
    return high_log_fd;
}
ssize_t test_read(int fd, void *buf, size_t n)
{
    ssize_t rc = read(fd, buf, n);
    if (fd == cfg_fd && rc == 0 && getenv("TEST_READ_FAIL")) {
        errno = EIO;
        return -1;
    }
    return rc;
}
ssize_t test_write(int fd, const void *buf, size_t n)
{
    static int interrupted;
    if (fd != active_log_fd()) abort();
    if (high_log_fd >= 0 && fcntl(low_log_fd, F_GETFD) >= 0) abort();
    if (getenv("TEST_WRITE_FAIL") || (entered && getenv("TEST_WRITE_AFTER_ENTRY_FAIL"))) {
        write_failed = 1;
        errno = ENOSPC;
        return -1;
    }
    if (n >= 12 && !memcmp(buf, "<118>run.end", 12)) end_in_file = 1;
    if (getenv("TEST_SHORT_WRITE")) {
        if (!interrupted++) { errno = EINTR; return -1; }
        if (n > 7) n = 7;
    }
    return write(fd, buf, n);
}
int test_fsync(int fd)
{
    static int interrupted;
    if (fd != active_log_fd() || (entered && !end_in_file && !explicitly_incomplete && !write_failed)) abort();
    if (ended) abort(); /* klog run.end only after fsync and close. */
    if (getenv("TEST_FSYNC_EINTR") && !interrupted++) { errno = EINTR; return -1; }
    synced = 1;
    if (getenv("TEST_FSYNC_FAIL")) { errno = EIO; return -1; }
    return fsync(fd);
}
int test_close(int fd)
{
    int rc;
    if (fd == cfg_fd) cfg_fd = -1;
    if (fd == active_log_fd() && !synced) abort();
    rc = close(fd);
    if (fd == active_log_fd() && getenv("TEST_CLOSE_FAIL")) { errno = EIO; return -1; }
    return rc;
}
unsigned test_sleep(unsigned seconds)
{
    (void)seconds;
    if (low_log_fd >= 0) {
        /* A fallback must exhaust the descending attempts and finalize the
         * original fd; a successful duplicate must close both descriptors.
         */
        if (getenv("TEST_DUP_FAIL") && next_minimum > low_log_fd) abort();
        if (!synced || fcntl(low_log_fd, F_GETFD) >= 0 ||
            (high_log_fd >= 0 && fcntl(high_log_fd, F_GETFD) >= 0)) abort();
    }
    /* Idle well past a short run budget: a stood-down enforcer must not fire. */
    if (getenv("TEST_IDLE_PAST_BUDGET")) usleep(600000);
    exit(0);
}
int sceKernelDebugOutText(int channel, const char *line, ...)
{
    if (channel != 0) abort();
    if (strstr(line, "sce.hello ")) entered = 1;
    if (strstr(line, "<118>run.end ")) ended = 1;
    fputs(line, stdout);
    return 0;
}
int sceKernelGetModuleList(OrbisKernelModule *out, size_t cap, size_t *count)
{
    if (cap < 3) abort();
    if (getenv("TEST_MODULE_FAIL")) return -7;
    out[0] = 0; out[1] = 8193; out[2] = 2;
    *count = getenv("TEST_MODULE_OVERFLOW") ? cap + 1 : 3;
    return 0;
}
static int firmware(void *buf)
{
    unsigned char *p = buf;
    if (*(ps4abi_u64 *)p != 0x28) abort();
    memcpy(p + 8, "11.00", 6);
    *(ps4abi_u32 *)(p + 0x24) = 0x11000000;
    return 0;
}
static void known(void) { ps4abi_record("probe", "called"); }
int test_pthread_create(pthread_t *thread, const pthread_attr_t *attr,
                        void *(*fn)(void *), void *arg)
{
    if (getenv("TEST_NO_THREADS")) return EAGAIN;
    return pthread_create(thread, attr, fn, arg);
}
void test__exit(int status)
{
    if (status != 1) abort();
    fflush(stdout);
    fputs("<118>TEST run enforcer exit\n", stdout);
    fflush(stdout);
    _exit(0);
}
int sceKernelDlsym(int handle, const char *name, void **out)
{
    *out = 0;
    if (handle != 8193) return -3;
    if (!strcmp(name, "sceKernelDebugOutText")) *out = (void *)sceKernelDebugOutText;
    if (!strcmp(name, "sceKernelGetSystemSwVersion")) *out = (void *)firmware;
    if (!strcmp(name, "known")) *out = (void *)known;
    return *out ? 0 : -3;
}
static void probe(void)
{
    entered = 1;
    ps4abi_fn f = ps4abi_call("probe", "known");
    if (f) f();
    if (ps4abi_call("missing", "no_such_export")) abort();
    if (getenv("TEST_INCOMPLETE")) {
        explicitly_incomplete = 1;
        ps4abi_host_incomplete("test incomplete teardown");
        if (!ps4abi_host_flush() && !getenv("TEST_FSYNC_FAIL")) abort();
    }
}
static void longline(void)
{
    char text[2049];
    const char *length = getenv("TEST_LINE_LENGTH");
    unsigned n = length ? (unsigned)atoi(length) : 2048;
    if (n > sizeof text - 1) abort();
    memset(text, 'x', n);
    text[n] = 0;
    entered = 1;
    ps4abi_note("%s", text);
    ps4abi_record("long", "%s", text);
    /* Exercise say() and the bounded tag prefix via the call marker too. */
    if (!ps4abi_call(text, "known")) abort();
    ps4abi_note("one newline\n\n");
    ps4abi_record("after", "separate line");
}
static void hang(void)
{
    entered = 1;
    ps4abi_record("hang", "blocked forever");
    for (;;) usleep(1000);
}
static void fdprobe(void)
{
    int fd;
    entered = 1;
    if (high_log_fd < 100 || fcntl(low_log_fd, F_GETFD) >= 0) abort();
    for (fd = 3; fd < 100; fd++) close(fd);
    ps4abi_record("fdprobe", "low descriptors closed");
}
void exp_hello601_main(void);
const struct experiment exp_table[] = {
    { "hello601", exp_hello601_main, 0 }, { "probe", probe, 0 },
    { "longline", longline, 0 }, { "fdprobe", fdprobe, 0 },
    { "budgeted", probe, 5000000 }, { "short", probe, 200000 }, { "hang", hang, 200000 },
    { "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", probe, 0 }
};
const ps4abi_size exp_count = sizeof exp_table / sizeof exp_table[0];
'''


class HostCases:
    dup_fails = False

    @classmethod
    def setUpClass(cls):
        cls.work = tempfile.TemporaryDirectory(prefix="opexp-test-")
        cls.addClassCleanup(cls.work.cleanup)
        cls.out = Path(cls.work.name)
        (cls.out / "orbis").mkdir()
        (cls.out / "orbis/libkernel.h").write_text(HEADER)
        (cls.out / "doubles.c").write_text(DOUBLES)
        (cls.out / "stamp.h").write_text('#define PS4ABI_COMMIT "test+optest-dirty"\n')
        cc = shlex.split(os.environ.get("CC", "clang"))
        # The runtime's syscall3 is x86_64 assembly. It is linked but never called.
        # On Apple Silicon, use Rosetta (also required by the kit's SDK tools).
        if platform.system() == "Darwin" and platform.machine() == "arm64":
            cc += ["-arch", "x86_64"]
        flags = ["-std=c11", "-Wall", "-Wextra", "-Werror",
                 "-I" + str(HERE), "-I" + str(RUNTIME), "-I" + str(cls.out)]
        objects = []
        units = [(HERE / "host_main.c", []),
                 (HERE / "ps4abi_host.c", ['-DTITLE_ID="TMPS10054"',
                  '-DPS4ABI_PACKAGE="IV0000-TMPS10054_00-OPEXPHOST0000000.pkg"']),
                 (RUNTIME / "ps4abi_text.c", []), (RUNTIME / "ps4abi_nid.c", []),
                 (HERE.parent / "hello601.c", ["-Dps4abi_main=exp_hello601_main"]),
                 (cls.out / "doubles.c", [])]
        for i, (source, extra) in enumerate(units):
            obj = cls.out / f"{i}.o"
            redirects = [] if source.name == "doubles.c" else [
                "-D" + name + "=test_" + name
                for name in ("open", "read", "write", "close", "sleep", "fcntl", "fsync",
                             "_exit", "pthread_create")]
            subprocess.run([*cc, *flags, *extra, *redirects, "-c", str(source), "-o", str(obj)],
                           check=True)
            objects.append(str(obj))
        cls.binary = cls.out / "host-test"
        subprocess.run([*cc, *objects, "-o", str(cls.binary)], check=True)

    def run_host(self, config, *, preserve_log=False, incomplete_log=False, **options):
        cfg, log = self.out / "opexp.cfg", self.out / "opexp.log"
        cfg.unlink(missing_ok=True)
        if config is not None:
            cfg.write_bytes(config)
        log.write_bytes(b"old run must be truncated\n")
        env = {k: v for k, v in os.environ.items() if not k.startswith("TEST_")}
        if self.dup_fails:
            env["TEST_DUP_FAIL"] = "1"
        env.update(TEST_CFG=str(cfg), TEST_LOG=str(log), **options)
        result = subprocess.run([str(self.binary)], env=env, capture_output=True,
                                check=True, timeout=5)
        self.assertEqual(result.stderr, b"")
        output = result.stdout.decode()
        if preserve_log:
            self.assertEqual(log.read_bytes(), b"old run must be truncated\n")
            self.assertNotIn(" on fd ", output)
        else:
            # Exactly one console-only startup note precedes the file copy.
            # Keep every assertion below scoped to the original runtime output.
            note, output = output.split("\n", 1)
            if env.get("TEST_DUP_FAIL"):
                self.assertRegex(note, r"^<118>ps4-abi: host: /data/opexp\.log "
                                 r"stays on fd [3-5] \(F_DUPFD errno " +
                                 str(errno.EINVAL) + r"\)$")
            else:
                minimum = int(env.get("TEST_DUP_MIN", "100"))
                self.assertEqual(note, "<118>ps4-abi: host: /data/opexp.log "
                                 f"on fd {minimum}")
            self.assertNotIn("host: /data/opexp.log on fd ", output)
            self.assertNotIn("host: /data/opexp.log stays on fd ", output)
            if not incomplete_log:
                self.assertEqual(output.encode(), log.read_bytes())
        return output

    def test_incomplete_experiment_suppresses_end_and_flushes(self):
        out = self.run_host(b"probe", TEST_INCOMPLETE="1")
        self.assertIn("run.begin probe", out)
        self.assertIn("incomplete experiment; run.end suppressed", out)
        self.assertNotIn("<118>run.end", out)

    def test_rejected_configurations(self):
        cases = [(None, "missing"), (b"", "no experiment name"),
                 (b"\n# comment\n", "no experiment name"),
                 (b"HELLO601\n", "unknown experiment"),
                 (b"hello\n", "unknown experiment"),
                 (b"hello601 probe\n", "unknown experiment"),
                 (b" hello601\n", "unknown experiment"),
                 (b"hello601 \n", "unknown experiment"),
                 (b"hello601\t\n", "unknown experiment"),
                 (b"hello601\nhello601\n", "multiple experiment names"),
                 (b"hello601\nprobe", "multiple experiment names"),
                 (b"a" * 65, "longer than 64"),
                 (b"hello601\0ignored\n", "invalid byte"),
                 (b"# comment\0ignored\nhello601\n", "invalid byte"),
                 (b"hello601\n# comment\0", "invalid byte"),
                 (b"hello601\rprobe\n", "invalid byte")]
        for config, reason in cases:
            with self.subTest(config=config):
                output = self.run_host(config, preserve_log=True)
                self.assertIn(reason, output)
                self.assertNotIn("run.begin", output)
                self.assertNotIn("run.end", output)
                for name in ("hello601", "probe", "a" * 64):
                    self.assertIn("host: " + name + "\n", output)

    def test_hello_and_stamps(self):
        for config in (b"hello601", b"# comment\n\nhello601\n", b"hello601\r\n# end\r\n"):
            with self.subTest(config=config):
                output = self.run_host(config)
                self.assertTrue(output.startswith("<118>run.begin hello601\n"))
                self.assertEqual(output.count("run.begin"), 1)
                self.assertIn("<118>run.end hello601\n", output)
                self.assertIn("<118>stamp    commit test+optest-dirty   package "
                              "IV0000-TMPS10054_00-OPEXPHOST0000000.pkg   title TMPS10054\n", output)
                self.assertIn("<118>stamp    firmware 11.00 (0x11000000), rc 0\n", output)
                self.assertIn("<118>sce.hello mdbg_service op 7 reached the log\n", output)
                self.assertIn("handle 8193, asked by name", output)
                self.assertRegex(output, r"sceKernelDebugOutText is 0x[0-9a-f]+, linked symbol\n")
                self.assertTrue(all(line.startswith("<118>") for line in output.splitlines()))

    def test_maximum_name(self):
        self.assertIn("<118>run.begin " + "a" * 64 + "\n", self.run_host(b"a" * 64))

    def test_call_only_when_resolved(self):
        output = self.run_host(b"probe\n")
        self.assertIn("<118>run.call probe known\n<118>sce.probe called\n", output)
        self.assertIn("not called, no_such_export did not resolve", output)
        self.assertNotIn("run.call missing", output)

    def test_read_error_after_name(self):
        output = self.run_host(b"hello601\n", preserve_log=True, TEST_READ_FAIL="1")
        self.assertIn("read failed", output)
        self.assertNotIn("run.begin", output)
        self.assertIn("available experiments", output)

    def test_interrupted_short_writes(self):
        self.assertIn("run.end hello601", self.run_host(b"hello601", TEST_SHORT_WRITE="1"))

    def test_log_open_error(self):
        output = self.run_host(b"hello601", preserve_log=True, TEST_LOG_OPEN_FAIL="1")
        self.assertIn("/data/opexp.log cannot open", output)
        self.assertNotIn("run.begin", output)

    def test_log_write_error_prevents_experiment(self):
        output = self.run_host(b"hello601", incomplete_log=True, TEST_WRITE_FAIL="1")
        self.assertIn("file copy incomplete", output)
        self.assertNotIn("sce.hello", output)
        self.assertNotIn("run.end", output)

    def test_long_lines(self):
        # Notes and sce.long have 14 prefix bytes; run.call adds " known".
        # Cover exact-fit lines as well as the first lost LF and larger lines.
        for length, cuts in ((1002, 0), (1003, 1), (1008, 1), (1009, 3),
                             (1023, 3), (2048, 3)):
            with self.subTest(length=length):
                output = self.run_host(b"longline", TEST_LINE_LENGTH=str(length))
                lines = output.splitlines(keepends=True)
                self.assertTrue(output.endswith("\n"))
                self.assertTrue(all(line.startswith("<118>") and line.endswith("\n")
                                    and len(line.encode()) <= 1023 for line in lines))
                self.assertIn("<118>ps4-abi: one newline\n<118>sce.after separate line\n", output)
                self.assertEqual(sum(" [cut]\n" in line for line in lines), cuts)
                self.assertIn("run.end longline\n", output)

    def test_run_enforcer_ends_a_blocked_run(self):
        output = self.run_host(b"hang", incomplete_log=True)
        self.assertIn("run.begin hang", output)
        self.assertIn("sce.hang blocked forever", output)
        self.assertTrue(output.endswith("<118>TEST run enforcer exit\n"))
        self.assertNotIn("run.end", output)

    def test_budgeted_run_completes_normally(self):
        output = self.run_host(b"budgeted")
        self.assertIn("run.end budgeted\n", output)
        self.assertNotIn("TEST run enforcer exit", output)

    def test_enforcer_stands_down_after_finalized_run(self):
        output = self.run_host(b"short", TEST_IDLE_PAST_BUDGET="1")
        self.assertTrue(output.endswith("run.end short\n"))
        self.assertNotIn("TEST run enforcer exit", output)

    def test_missing_run_enforcer_runs_nothing(self):
        # Armed before the log is opened: the old log is left untouched.
        output = self.run_host(b"budgeted", preserve_log=True, TEST_NO_THREADS="1")
        self.assertIn("run enforcer for budgeted unavailable, nothing run", output)
        self.assertNotIn("run.begin", output)
        self.assertNotIn(" on fd ", output)

    def test_log_write_error_after_entry(self):
        output = self.run_host(b"hello601", incomplete_log=True, TEST_WRITE_AFTER_ENTRY_FAIL="1")
        self.assertIn("sce.hello mdbg_service", output)
        # A partial file copy is a partial run: run.end is suppressed.
        self.assertIn("incomplete experiment; run.end suppressed", output)
        self.assertNotIn("run.end hello601", output)
        self.assertEqual(output.count("write failed"), 1)
        log = (self.out / "opexp.log").read_text()
        self.assertEqual(log, output[:output.index("<118>sce.hello ")])

    def test_log_close_error(self):
        output = self.run_host(b"hello601", incomplete_log=True, TEST_CLOSE_FAIL="1")
        # The file copy has run.end, but klog gets it only after a clean close.
        self.assertNotIn("run.end hello601\n", output)
        lines = output.splitlines()
        self.assertTrue(lines[-2].startswith("<118>ps4-abi: host: /data/opexp.log close failed"))
        self.assertEqual(lines[-1], "<118>ps4-abi: host: evidence not finalized; run.end suppressed")
        self.assertNotIn("close failed", (self.out / "opexp.log").read_text())

    def test_log_fsync_error(self):
        output = self.run_host(b"hello601", incomplete_log=True, TEST_FSYNC_FAIL="1")
        self.assertNotIn("run.end hello601\n", output)
        self.assertIn("fsync failed", output)
        self.assertNotIn("fsync failed", (self.out / "opexp.log").read_text())

    def test_log_fsync_interrupted(self):
        self.assertIn("run.end hello601\n", self.run_host(b"hello601", TEST_FSYNC_EINTR="1"))

    def test_module_list_errors(self):
        for option in ("TEST_MODULE_FAIL", "TEST_MODULE_OVERFLOW"):
            with self.subTest(option=option):
                output = self.run_host(b"probe", **{option: "1"})
                self.assertIn("resolved in no module", output)
                self.assertNotIn("run.call", output)
                self.assertIn("run.end probe", output)


class HostTest(HostCases, unittest.TestCase):
    def test_log_fd_is_protected(self):
        output = self.run_host(b"fdprobe")
        self.assertIn("sce.fdprobe low descriptors closed\n", output)
        self.assertIn("run.end fdprobe\n", output)

    def test_duplicate_retries(self):
        for minimum in (50, 25, 12, 6):
            with self.subTest(minimum=minimum):
                output = self.run_host(b"hello601", TEST_DUP_MIN=str(minimum))
                self.assertTrue(output.startswith("<118>run.begin hello601\n"))
                self.assertIn("sce.hello mdbg_service op 7 reached the log\n", output)
                self.assertIn("<118>run.end hello601\n", output)


class HostFallbackTest(HostCases, unittest.TestCase):
    # Replay all applicable contract/error tests with the measured PS4 EINVAL
    # behavior. fdprobe intentionally closes the original fd, so it belongs
    # only to the successful-duplication suite above.
    dup_fails = True

    def test_duplicate_einval_keeps_original_fd(self):
        output = self.run_host(b"hello601")
        self.assertTrue(output.startswith("<118>run.begin hello601\n"))
        self.assertIn("sce.hello mdbg_service op 7 reached the log\n", output)
        self.assertIn("<118>run.end hello601\n", output)
        self.assertNotIn("cannot duplicate fd", output)


if __name__ == "__main__":
    unittest.main()
