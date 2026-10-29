/* SPDX-License-Identifier: BSD-2-Clause
 * Narrow C adapters for the SDK clock-id/stat-layout defects documented by
 * orbis-compat src/orbis_clock.cpp and src/orbis_stat.cpp (MIT, copyright
 * 2026 Mikołaj Mikołajczyk). No path rewriting, environment or file writers.
 */
#include "platform.h"
#include <errno.h>
#include <stdint.h>
#include <string.h>
#include <sys/time.h>
#include <time.h>

/* Do not include the SDK's stat typedef: that is the incompatible layout.
 * These are the same declarations used by the reviewed compatibility shims. */
extern uint64_t sceKernelGetProcessTime(void);
extern uint64_t sceKernelGetProcessTimeCounter(void);
extern uint64_t sceKernelGetProcessTimeCounterFrequency(void);
extern int32_t sceKernelGettimeofday(struct timeval *);
extern int sceKernelStat(const char *, void *);

int clock_gettime(clockid_t id, struct timespec *ts)
{
    if (id == CLOCK_MONOTONIC) {
        uint64_t freq = sceKernelGetProcessTimeCounterFrequency();
        uint64_t ticks = freq ? sceKernelGetProcessTimeCounter() : sceKernelGetProcessTime();
        if (!freq) freq = 1000000;
        ts->tv_sec = (time_t)(ticks / freq);
        ts->tv_nsec = (long)((ticks % freq) * 1000000000 / freq);
        return 0;
    }
    if (id == CLOCK_REALTIME) {
        struct timeval tv;
        int rc = sceKernelGettimeofday(&tv);
        if (rc) return -1;
        ts->tv_sec = tv.tv_sec;
        ts->tv_nsec = tv.tv_usec * 1000;
        return 0;
    }
    errno = EINVAL;
    return -1;
}

int s27_stat_mode(const char *path, unsigned *mode)
{
    /* Kernel stat is 0x78 bytes; reserve 256 as in the compatibility shim.
     * Only the publicly established uint16 mode at offset 8 is consumed. */
    unsigned char raw[256] = {0};
    int rc = sceKernelStat(path, raw);
    uint16_t value = 0;
    if (!rc) memcpy(&value, raw + 8, sizeof value);
    *mode = value;
    return rc;
}
