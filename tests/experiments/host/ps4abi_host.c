/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * ps4abi.h in a packaged title: SDK entry and libkernel name lookup, with the
 * payload's formatter and markers. No payload entry point or logging syscall.
 */
#include "host.h"
#include "stamp.h"

#include <errno.h>
#include <fcntl.h>
#include <orbis/libkernel.h>
#include <pthread.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define PS4ABI_LINE 1024
#define PS4ABI_MAX_MODULES 256
#ifndef PS4ABI_LOG_PATH
#define PS4ABI_LOG_PATH "/data/opexp.log"
#endif
#define LOG_PATH PS4ABI_LOG_PATH
#ifndef PS4ABI_LOG_MODE
#define PS4ABI_LOG_MODE 0666
#endif

static int log_fd = -1;
static _Atomic int log_failed;
static _Atomic int run_incomplete;

void ps4abi_host_incomplete(const char *reason)
{
    (void)reason;
    run_incomplete = 1;
}

/* The shared formatter may fill the buffer before appending its newline.
 * Reserve the terminator and mark that case; collapse trailing newlines too.
 */
static void finish_line(char *line)
{
    size_t length = strlen(line);
    if (length == PS4ABI_LINE - 1 && line[length - 1] != '\n') {
        memcpy(line + PS4ABI_LINE - sizeof " [cut]\n", " [cut]\n", sizeof " [cut]\n");
        return;
    }
    while (length != 0 && line[length - 1] == '\n') {
        length--;
    }
    line[length++] = '\n';
    line[length] = 0;
}

/* File copy only; returns 0 if the line did not fully reach the file. */
static int file_line(const char *line)
{
    size_t at = 0, length = strlen(line);
    if (log_fd < 0 || log_failed) {
        return 0;
    }
    /* Normally one unbuffered write. Finish a short write and retry EINTR so
     * the file contains the same bytes as the console, including the newline.
     */
    while (at < length) {
        ssize_t n = write(log_fd, line + at, length - at);
        if (n < 0 && errno == EINTR) {
            continue;
        }
        if (n <= 0) {
            char error[PS4ABI_LINE];
            int saved_errno = n < 0 ? errno : EIO;
            log_failed = 1;
            /* A partial file copy is a partial run: never print run.end. */
            run_incomplete = 1;
            ps4abi_line(error, sizeof error, PS4ABI_NOTE_PREFIX,
                        "host: %s write failed (errno %d); file copy incomplete",
                        LOG_PATH, saved_errno);
            finish_line(error);
            sceKernelDebugOutText(0, error);
            return 0;
        }
        at += (size_t)n;
    }
    return 1;
}

static void write_line(char *line)
{
    finish_line(line);
    sceKernelDebugOutText(0, line);
    (void)file_line(line);
}

static void say(const char *prefix, const char *fmt, ...)
{
    char line[PS4ABI_LINE];
    __builtin_va_list ap;
    __builtin_va_start(ap, fmt);
    ps4abi_vline(line, sizeof line, prefix, fmt, ap);
    __builtin_va_end(ap);
    write_line(line);
}

void ps4abi_record(const char *tag, const char *fmt, ...)
{
    char prefix[64];
    char line[PS4ABI_LINE];
    __builtin_va_list ap;
    ps4abi_join(prefix, sizeof prefix, PS4ABI_RECORD_PREFIX, tag, " ");
    __builtin_va_start(ap, fmt);
    ps4abi_vline(line, sizeof line, prefix, fmt, ap);
    __builtin_va_end(ap);
    write_line(line);
}

void ps4abi_note(const char *fmt, ...)
{
    char line[PS4ABI_LINE];
    __builtin_va_list ap;
    __builtin_va_start(ap, fmt);
    ps4abi_vline(line, sizeof line, PS4ABI_NOTE_PREFIX, fmt, ap);
    __builtin_va_end(ap);
    write_line(line);
}

/* Normal completed-subcase checkpoint only; fsync itself can block.
 * Fatal/watchdog paths must never call this or wait for evidence I/O.
 * Lines already use unbuffered write; bound EINTR retries at this checkpoint. */
int ps4abi_host_flush(void)
{
    int rc = -1;
    for (unsigned tries = 0; tries < 3; ++tries) {
        if (log_fd < 0 || log_failed) return 0;
        rc = fsync(log_fd);
        if (rc == 0) return 1;
        if (errno != EINTR) break;
    }
    ps4abi_note("host: evidence flush failed (errno %d)", errno);
    run_incomplete = 1;
    return 0;
}

static int close_log_fd(int fd)
{
    if (close(fd) < 0) {
        ps4abi_note("host: %s close failed (errno %d); file copy may be incomplete",
                    LOG_PATH, errno);
        return 0;
    }
    return 1;
}

int ps4abi_host_open(void)
{
    int high_fd;
    /* Only called after configuration validation. Each valid launch replaces
     * the previous run's log: this title runs one experiment per launch.
     */
    int fd = open(LOG_PATH, O_WRONLY | O_CREAT | O_TRUNC | O_APPEND, PS4ABI_LOG_MODE);
    if (fd < 0) {
        ps4abi_note("host: %s cannot open (errno %d), nothing run", LOG_PATH, errno);
        return 0;
    }
    /* Experiments probe low descriptors with raw syscalls, so a higher copy
     * is preferred. In a PS4 11.00 title every fcntl(F_DUPFD, n) failed with
     * EINVAL (2026-10-19, two launches), so fall back to the descriptor
     * open() gave and say so; no experiment closes descriptors it did not
     * open.
     */
    high_fd = -1;
    for (int min = 100; min > fd && high_fd < 0; min /= 2)
        high_fd = fcntl(fd, F_DUPFD, min);
    if (high_fd < 0) {
        ps4abi_note("host: %s stays on fd %d (F_DUPFD errno %d)", LOG_PATH, fd, errno);
        log_fd = fd;
        return 1;
    }
    if (!close_log_fd(fd)) {
        close_log_fd(high_fd);
        return 0;
    }
    ps4abi_note("host: %s on fd %d", LOG_PATH, high_fd);
    log_fd = high_fd;
    return 1;
}

int ps4abi_host_log_ok(void)
{
    return log_fd >= 0 && !log_failed;
}

/* Returns 1 only if the file copy is complete, synced and closed. */
static int host_close(void)
{
    int ok = log_fd >= 0 && !log_failed;
    if (log_fd >= 0) {
        int fd = log_fd, rc;
        /* All finalization errors go to the console only. Do not retry close:
         * after an error it is unsafe to assume the descriptor is still open.
         */
        log_fd = -1;
        do {
            rc = fsync(fd);
        } while (rc < 0 && errno == EINTR);
        if (rc < 0) {
            ok = 0;
            ps4abi_note("host: %s fsync failed (errno %d); file copy may be incomplete",
                        LOG_PATH, errno);
        }
        if (!close_log_fd(fd)) {
            ok = 0;
        }
    }
    return ok;
}

static void *resolve_quiet(const char *function, int *handle_out, int *error)
{
    OrbisKernelModule handles[PS4ABI_MAX_MODULES];
    size_t count = 0, i;
    int rc = sceKernelGetModuleList(handles, PS4ABI_MAX_MODULES, &count);
    *handle_out = -1;
    *error = rc;
    if (rc != 0) {
        return 0;
    }
    if (count > PS4ABI_MAX_MODULES) {
        *error = EOVERFLOW;
        return 0;
    }
    for (i = 0; i < count; i++) {
        void *address = 0;
        *error = sceKernelDlsym(handles[i], function, &address);
        if (*error == 0 && address != 0) {
            *handle_out = handles[i];
            return address;
        }
    }
    return 0;
}

ps4abi_fn ps4abi_resolve(const char *function)
{
    int handle, error;
    void *address = resolve_quiet(function, &handle, &error);
    if (address == 0) {
        ps4abi_note("%s resolved in no module, last error 0x%x", function, (unsigned)error);
        return 0;
    }
    ps4abi_note("%s is %p, handle %d, asked by name", function, address, handle);
    return (ps4abi_fn)address;
}

ps4abi_fn ps4abi_call(const char *tag, const char *function)
{
    ps4abi_fn address = ps4abi_resolve(function);
    if (address == 0) {
        ps4abi_note("%s: not called, %s did not resolve", tag, function);
        return 0;
    }
    say("", PS4ABI_MARK_CALL, tag, function);
    return address;
}

/* Same carry-flag convention and clobbers as the payload runtime. */
long ps4abi_syscall3(long nr, long a, long b, long c, int *failed)
{
    long rax;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "=a"(rax), "=r"(carry)
                     : "a"(nr), "D"(a), "S"(b), "d"(c)
                     : "rcx", "r11", "r8", "r9", "r10", "memory", "cc");
    *failed = carry != 0;
    return rax;
}

static void stamp_firmware(void)
{
    ps4abi_u64 sw[8] = { 0 };
    unsigned char *bytes = (unsigned char *)sw;
    ps4abi_fn f = ps4abi_resolve("sceKernelGetSystemSwVersion");
    int rc;
    if (f == 0) {
        return;
    }
    sw[0] = 0x28;
    rc = ((int (*)(void *))f)(bytes);
    say(PS4ABI_STAMP_PREFIX, PS4ABI_STAMP_FIRMWARE, (const char *)(bytes + 8),
        *(ps4abi_u32 *)(bytes + 0x24), rc);
}

/* Process-wide run enforcer for experiments that declare an exp-host budget.
 * Armed by main() right after the configuration is accepted, before the log is
 * opened and before any export lookup, using only linked primitives. It does
 * no I/O. It stands down only once the evidence is finalized (ps4abi_host_finish);
 * until then any block (logging, joins, fsync, close) ends in its _exit. */
static _Atomic int enforcer_standdown;
static struct timespec enforcer_deadline;

static int enforcer_expired(void)
{
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now) != 0) {
        return 1; /* Fail closed. */
    }
    return now.tv_sec > enforcer_deadline.tv_sec ||
           (now.tv_sec == enforcer_deadline.tv_sec && now.tv_nsec >= enforcer_deadline.tv_nsec);
}

static void *run_enforcer(void *unused)
{
    (void)unused;
    while (!enforcer_standdown && !enforcer_expired()) {
        usleep(10000);
    }
    if (!enforcer_standdown) {
        _exit(1);
    }
    return 0;
}

int ps4abi_host_arm(ps4abi_u64 budget_us)
{
    pthread_t thread;
    if (budget_us == 0 || clock_gettime(CLOCK_MONOTONIC, &enforcer_deadline) != 0) {
        return 0;
    }
    enforcer_deadline.tv_sec += (time_t)(budget_us / 1000000);
    enforcer_deadline.tv_nsec += (long)(budget_us % 1000000) * 1000;
    if (enforcer_deadline.tv_nsec >= 1000000000) {
        enforcer_deadline.tv_sec++;
        enforcer_deadline.tv_nsec -= 1000000000;
    }
    if (pthread_create(&thread, 0, run_enforcer, 0) != 0) {
        return 0;
    }
    (void)pthread_detach(thread);
    return 1;
}

static char end_line[PS4ABI_LINE];

/* Returns 1 when run.end may be published: the experiment returned complete and
 * the run.end line is ready for ps4abi_host_finish. */
int ps4abi_host_run(const struct experiment *experiment)
{
    say("", PS4ABI_MARK_BEGIN "%s", experiment->name);
    ps4abi_note("sceKernelDebugOutText is %p, linked symbol", (void *)sceKernelDebugOutText);
    say(PS4ABI_STAMP_PREFIX, "   commit %s   package %s   title %s",
        PS4ABI_COMMIT, PS4ABI_PACKAGE, TITLE_ID);
    stamp_firmware();
    if (!ps4abi_host_log_ok()) {
        ps4abi_note("host: file copy failed before experiment entry, nothing run");
        return 0;
    }
    run_incomplete = 0;
    experiment->main();
    if (run_incomplete || log_failed) {
        ps4abi_note("host: incomplete experiment; run.end suppressed");
        return 0;
    }
    ps4abi_line(end_line, sizeof end_line, "", PS4ABI_MARK_END "%s", experiment->name);
    finish_line(end_line);
    return 1;
}

/* Finalize the evidence, then publish. By default the file gets run.end last,
 * then fsync and close; klog gets run.end only after all of that succeeded.
 * A title built with PS4ABI_RUN_END_KLOG_ONLY keeps run.end out of the file:
 * a file cannot attest to its own successful close, so klog is its only
 * receipt. Any failure means no run.end anywhere. Afterwards the enforcer
 * stands down: the title idles (no clean exit exists on this console, see
 * host_main.c). */
int ps4abi_host_finish(int publish_end)
{
    int published = publish_end && !run_incomplete;
#ifndef PS4ABI_RUN_END_KLOG_ONLY
    if (published && !file_line(end_line)) {
        ps4abi_note("host: run.end not written to %s; run.end suppressed", LOG_PATH);
        published = 0;
    }
#endif
    if (!host_close()) {
        published = 0;
    }
    if (published) {
        sceKernelDebugOutText(0, end_line);
    } else if (publish_end) {
        ps4abi_note("host: evidence not finalized; run.end suppressed");
    }
    enforcer_standdown = 1;
    return published;
}
