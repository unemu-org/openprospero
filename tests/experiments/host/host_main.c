/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * One experiment per title launch; an invalid configuration never starts a run.
 */
#include "host.h"

#include <errno.h>
#include <fcntl.h>
#include <string.h>
#include <unistd.h>

#define CONFIG_PATH "/data/opexp.cfg"
#define EXP_NAME_MAX 64

static void available(void)
{
    ps4abi_size i;
    ps4abi_note("host: available experiments:");
    for (i = 0; i < exp_count; i++) {
        ps4abi_note("host: %s", exp_table[i].name);
    }
}

/* Read through EOF before accepting anything. A second name, even a duplicate,
 * invalidates the whole file. Never accept a truncated line or an embedded NUL.
 * CRLF is accepted; all other name bytes are compared literally.
 */
static const struct experiment *select_experiment(void)
{
    char name[EXP_NAME_MAX + 1], line[EXP_NAME_MAX + 1];
    unsigned length = 0, names = 0;
    int comment = 0, pending_cr = 0, fd;
    const char *reason = 0;
    ps4abi_size i;

    fd = open(CONFIG_PATH, O_RDONLY);
    if (fd < 0) {
        ps4abi_note("host: %s %s (errno %d), nothing run", CONFIG_PATH,
                    errno == ENOENT ? "missing" : "cannot open", errno);
        return 0;
    }
    for (;;) {
        unsigned char ch;
        ssize_t n = read(fd, &ch, 1);
        if (n < 0 && errno == EINTR) {
            continue;
        }
        if (n < 0) {
            ps4abi_note("host: %s read failed (errno %d), nothing run", CONFIG_PATH, errno);
            close(fd);
            return 0;
        }
        if (n == 0 || ch == '\n') {
            if (!comment && length != 0) {
                line[length] = 0;
                if (++names > 1) {
                    reason = "multiple experiment names";
                    break;
                }
                memcpy(name, line, length + 1);
            }
            length = 0;
            comment = pending_cr = 0;
            if (n == 0) {
                break;
            }
            continue;
        }
        if (ch == 0) {
            reason = "invalid byte in configuration (NUL)";
            break;
        }
        if (comment) {
            continue;
        }
        if (length == 0 && !pending_cr && ch == '#') {
            comment = 1;
            continue;
        }
        if (pending_cr) {
            reason = "invalid byte in experiment name";
            break;
        }
        if (ch == '\r') {
            pending_cr = 1;
            continue;
        }
        if (length == EXP_NAME_MAX) {
            reason = "experiment name longer than 64 bytes";
            break;
        }
        line[length++] = (char)ch;
    }
    close(fd);
    if (reason != 0) {
        ps4abi_note("host: %s: %s, nothing run", CONFIG_PATH, reason);
        return 0;
    }
    if (names == 0) {
        ps4abi_note("host: %s has no experiment name, nothing run", CONFIG_PATH);
        return 0;
    }
    for (i = 0; i < exp_count; i++) {
        if (strcmp(name, exp_table[i].name) == 0) {
            return &exp_table[i];
        }
    }
    ps4abi_note("host: unknown experiment '%s', nothing run", name);
    return 0;
}

int main(void)
{
    const struct experiment *experiment = select_experiment();
    int publish_end = 0;
    if (experiment == 0) {
        available();
    } else if (experiment->budget_us != 0 && !ps4abi_host_arm(experiment->budget_us)) {
        /* Armed before the log is opened and before any export lookup. */
        ps4abi_note("host: run enforcer for %s unavailable, nothing run", experiment->name);
    } else if (ps4abi_host_open() && ps4abi_host_log_ok()) {
        publish_end = ps4abi_host_run(experiment);
    }
    ps4abi_note("host: done; close the title with the PS button");
    ps4abi_host_finish(publish_end);
    /* The kit's orbis-new.sh documents SIGSYS in _exit on this console.
     * Idling also prevents an invalid configuration from resembling a crash.
     */
    for (;;) {
        sleep(1);
    }
}
