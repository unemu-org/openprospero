#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Host fault injection for the real menu loop; no SDK/firmware modules loaded."""
from pathlib import Path
import os
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
# Deliberately minimal host mocks, not console ABI declarations. The kit build
# separately compiles production sources against the SDK and local declarations.
MOCK = r'''
#include <stddef.h>
#include <stdint.h>
#include <sys/types.h>
#define ORBIS_VIDEO_USER_MAIN 0xff
#define ORBIS_VIDEO_OUT_BUS_MAIN 0
#define ORBIS_VIDEO_OUT_FLIP_VSYNC 1
#define ORBIS_KERNEL_PRIO_FIFO_NORMAL 700
#define ORBIS_USER_SERVICE_USER_ID_INVALID -1
#define ORBIS_USER_SERVICE_MAX_LOGIN_USERS 4
#define ORBIS_USER_SERVICE_MAX_USER_NAME_LENGTH 16
#define ORBIS_SAVE_DATA_BLOCKS_MIN2 96
#define ORBIS_SAVE_DATA_MOUNT_MODE_RDWR 2
#define ORBIS_SAVE_DATA_MOUNT_MODE_CREATE2 32
#define ORBIS_PAD_PORT_TYPE_STANDARD 0
#define ORBIS_PAD_BUTTON_UP 0x10
#define ORBIS_PAD_BUTTON_DOWN 0x40
#define ORBIS_PAD_BUTTON_CROSS 0x4000
typedef struct { unsigned priority; } OrbisUserServiceInitializeParams;
typedef struct { int32_t userId[4]; } OrbisUserServiceLoginUserIdList;
typedef struct { char data[32]; } OrbisSaveDataDirName;
typedef struct { char data[16]; } OrbisSaveDataMountPoint;
typedef struct {
    int32_t userId;
    unsigned unk1;
    const OrbisSaveDataDirName *dirName;
    uint64_t blocks;
    unsigned mountMode;
    unsigned char reserved[32];
    unsigned unk2;
} OrbisSaveDataMount2;
typedef struct { char mountPathName[16]; } OrbisSaveDataMountResult;
typedef struct { uint32_t buttons; unsigned connected; } OrbisPadData;
typedef struct { int unused; } OrbisVideoOutBufferAttribute;
typedef struct { int numFlipPending; int64_t flipArg; } OrbisVideoOutFlipStatus;
int sceKernelDebugOutText(int, const char *, ...);
int sceKernelUsleep(unsigned);
int sceKernelAllocateDirectMemory(off_t, off_t, size_t, size_t, int, off_t *);
off_t sceKernelGetDirectMemorySize(void);
int sceKernelMapDirectMemory(void **, size_t, int, int, off_t, size_t);
int sceKernelReleaseDirectMemory(off_t, size_t);
int sceKernelMunmap(void *, size_t);
int sceSystemServiceHideSplashScreen(void);
int sceUserServiceInitialize(void *);
int sceUserServiceGetInitialUser(int32_t *);
int sceUserServiceGetLoginUserIdList(OrbisUserServiceLoginUserIdList *);
int sceUserServiceGetUserName(int32_t, char *, size_t);
int sceSaveDataInitialize3(int32_t);
int sceSaveDataMount2(const OrbisSaveDataMount2 *, OrbisSaveDataMountResult *);
int sceSaveDataUmount(OrbisSaveDataMountPoint *);
int sceKernelOpen(const char *, int32_t, mode_t);
size_t sceKernelWrite(int32_t, const void *, size_t);
size_t sceKernelRead(int32_t, void *, size_t);
int sceKernelClose(int32_t);
int sceKernelUnlink(const char *);
int scePadInit(void);
int scePadOpen(int32_t, int32_t, int32_t, void *);
int scePadReadState(int32_t, OrbisPadData *);
int sceVideoOutOpen(int, int, int, void *);
int sceVideoOutClose(int);
void sceVideoOutSetBufferAttribute(void *, uint32_t, uint32_t, uint32_t,
                                  uint32_t, uint32_t, uint32_t);
int sceVideoOutRegisterBuffers(int, int, void **, int, const void *);
int sceVideoOutGetFlipStatus(int, OrbisVideoOutFlipStatus *);
int sceVideoOutSubmitFlip(int, int, int, int64_t);
'''
HARNESS = r'''
#include <assert.h>
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define main title_main
#include "main.c"
#undef main
#include "services.c"
#include "screen.c"

static jmp_buf done;
static int scenario, ticks, opens, pad_opens, closes, releases, unmaps, polls;
static int flips, submissions, selections, highlights, read_failures, read_recoveries;
static int64_t completed;
static uint32_t memory[ALLOC / 4];
static int initial_calls, file_opens, file_closes, service_logs, mounts;
static unsigned matrix_creates, matrix_existing, matrix_unlinks, matrix_log_count;
static unsigned matrix_created[14], matrix_closed[14], matrix_removed[14], existing_closed[5];
static char matrix_logs[52][SERVICE_LINE_SIZE];
static int rendered;
static char calls[32], logs[SERVICE_LINES][SERVICE_LINE_SIZE];
static unsigned call_count;
static void called(char c) { assert(call_count + 1 < sizeof(calls)); calls[call_count++] = c; }
static int row_contains(const char *text) {
    for (int i = 0; i < service_logs; ++i) if (strstr(logs[i], text)) return 1;
    return 0;
}
static int failed(int s) { return scenario == s || (scenario == 26 && (s == 10 || s == 11 || s == 12)); }

static void check_matrix(void) {
    int ran_matrix = scenario >= 7 && scenario != 9 && scenario != 12 && scenario != 13 &&
        scenario != 24 && scenario != 26 && scenario != 27 && scenario != 28;
    if (!ran_matrix) {
        assert(matrix_creates == 0 && matrix_existing == 0 && matrix_unlinks == 0 && matrix_log_count == 0);
        return;
    }
    static const unsigned modes[] = {0400, 0444, 0600, 0604, 0606, 0640, 0644,
                                     0660, 0664, 0666, 0700, 0755, 0777, 0000};
    static const unsigned existing_flags[] = {0, 1, 2, 0x401, 0x402};
    unsigned log = 0, created_count = 0;
    char expected[SERVICE_LINE_SIZE];
    assert(matrix_creates == 14);
    for (unsigned i = 0; i < 14; ++i) {
        int succeeds = scenario != 14 && !(scenario == 39 && !(modes[i] & 0077));
        snprintf(expected, sizeof(expected), "S28MENU matrix create flags 0x202 mode %04o rc 0x%08x\n",
                 modes[i], succeeds ? 100 + i : 0x80020016u);
        assert(strcmp(matrix_logs[log++], expected) == 0);
        assert(matrix_created[i] == (unsigned)succeeds && matrix_closed[i] == (unsigned)succeeds &&
               matrix_removed[i] == (unsigned)succeeds);
        if (succeeds) {
            ++created_count;
            snprintf(expected, sizeof(expected), "S28MENU matrix close m%02u rc 0x00000000\n", i);
            assert(strcmp(matrix_logs[log++], expected) == 0);
        }
    }
    assert(matrix_existing == (created_count ? 5u : 0u));
    for (unsigned i = 0; i < matrix_existing; ++i) {
        snprintf(expected, sizeof(expected), "S28MENU matrix existing flags 0x%x rc 0x%08x\n",
                 existing_flags[i], 200 + i);
        assert(strcmp(matrix_logs[log++], expected) == 0 && existing_closed[i] == 1);
        snprintf(expected, sizeof(expected), "S28MENU matrix close m%02u rc 0x00000000\n",
                 scenario == 39 ? 1u : 0u);
        assert(strcmp(matrix_logs[log++], expected) == 0);
    }
    for (unsigned i = 0; i < 14; ++i) {
        if (!matrix_created[i]) continue;
        snprintf(expected, sizeof(expected), "S28MENU matrix unlink m%02u rc 0x00000000\n", i);
        assert(strcmp(matrix_logs[log++], expected) == 0);
    }
    assert(matrix_unlinks == created_count && log == matrix_log_count);
}

int sceKernelDebugOutText(int channel, const char *line, ...) {
    assert(channel == 0 && strncmp(line, "S28MENU ", 8) == 0);
    if (strncmp(line + 8, "matrix ", 7) == 0) {
        assert(matrix_log_count < 52 && strlen(line) < SERVICE_LINE_SIZE);
        strcpy(matrix_logs[matrix_log_count++], line);
    }
    if (strncmp(line + 8, "sce", 3) == 0 ||
        strncmp(line + 8, "App status", 10) == 0 ||
        strncmp(line + 8, "NpManager", 9) == 0 ||
        strncmp(line + 8, "SaveData file", 13) == 0) {
        assert(service_logs < SERVICE_LINES);
        size_t length = strlen(line);
        assert(length > 9 && length < SERVICE_LINE_SIZE + 9 && line[length - 1] == '\n');
        memcpy(logs[service_logs], line + 8, length - 9);
        /* finish logs the same bounded row that the screen will read. */
        assert(strcmp(logs[service_logs], answers[service_logs]) == 0);
        ++service_logs;
    }
    if (strstr(line, "first frame flipped")) { assert(completed > 0); ++flips; }
    if (strstr(line, "selected")) {
        if (scenario == 0) assert(strstr(line, "0x00000001"));
        ++selections;
    }
    if (strstr(line, "highlight")) ++highlights;
    if (strstr(line, "pad read failed")) ++read_failures;
    if (strstr(line, "pad read recovered")) ++read_recoveries;
    return 0;
}
int sceKernelUsleep(unsigned us) {
    if (us == 16667) {
        assert(polls <= FLIP_POLLS);
        polls = 0;
        if (++ticks == 300) longjmp(done, 1);
    } else assert(us == 1000);
    return 0;
}
int sceSystemServiceHideSplashScreen(void) { assert(opens == 0); return 0; }
int32_t sceSystemServiceGetStatus(MenuSystemStatus *p) {
    called('T'); assert(sizeof(*p) == 136);
    for (unsigned i = 0; i < sizeof(*p); ++i) assert(p->reserved[i] == 0);
    memset(p->reserved, 0, sizeof(*p));
    p->reserved[0] = 3; p->reserved[4] = 1; p->reserved[8] = 1;
    /* Fault injection also checks a future/wrapped error cannot stop the rest. */
    return scenario == 29 || scenario == 36 ? (int32_t)0x8000001d : 0;
}
int32_t sceSystemServiceGetAppStatus(MenuAppStatus *p) {
    called('A'); assert(sizeof(*p) == 12);
    for (unsigned i = 0; i < sizeof(*p); ++i) assert(p->reserved[i] == 0);
    memset(p->reserved, 0xcd, sizeof(*p)); /* Poison even on error: never display it. */
    if (scenario == 30 || scenario == 36) return (int32_t)0x80940001;
    if (scenario == 37) return (int32_t)0x80940005;
    p->reserved[0] = 1; p->reserved[4] = 2; p->reserved[8] = 3;
    p->reserved[1] = p->reserved[2] = p->reserved[3] = 0;
    p->reserved[5] = p->reserved[6] = p->reserved[7] = 0;
    p->reserved[9] = p->reserved[10] = p->reserved[11] = 0;
    return 0;
}
int32_t sceNpGetState(int32_t user, int32_t *p) {
    called('P'); assert(user == 1 && *p == 0 && sizeof(*p) == 4);
    *p = 0x12345678; /* Error output must not be used. */
    if (scenario == 31 || scenario == 36) return (int32_t)0x80550002;
    if (scenario == 33) return (int32_t)0x80550003;
    *p = 0; return 0;
}
int32_t sceNpGetOnlineId(int32_t user, MenuNpOnlineId *p) {
    called('Q'); assert(user == 1 && sizeof(*p) == 20);
    for (unsigned i = 0; i < sizeof(*p); ++i) assert(p->bytes[i] == 0);
    memset(p->bytes, 'Z', sizeof(*p));
    if (scenario == 32 || scenario == 36) return (int32_t)0x80550002;
    if (scenario == 34) return (int32_t)0x80550007; /* Arbitrary backend error fixture. */
    if (scenario != 35) memcpy(p->bytes, "OFFLINE%ID\1", 12);
    return 0;
}
int sceUserServiceInitialize(void *p) { assert(p); return 0; }
int sceUserServiceGetInitialUser(int32_t *p) {
    if (++initial_calls == 2) {
        called('I');
        if (scenario == 9) { *p = 99; return (int32_t)0x80000009; }
        if (scenario == 27) { *p = -1; return 0; }
    }
    *p = 1; return 0;
}
int sceUserServiceGetLoginUserIdList(OrbisUserServiceLoginUserIdList *p) {
    called('L');
    p->userId[0] = 1; p->userId[1] = 2; p->userId[2] = -1; p->userId[3] = -1;
    return failed(10) ? (int32_t)0x8000000a : 0;
}
int sceUserServiceGetUserName(int32_t u, char *p, size_t size) {
    called('N'); assert(u == 1 && size == 17);
    if (scenario == 25) memset(p, 'Z', size); /* Even a missing terminator is bounded. */
    else memcpy(p, "USER%ONE", 9);
    return failed(11) ? (int32_t)0x8000000b : 0;
}
int sceSaveDataInitialize3(int32_t p) {
    called('S'); assert(p == 0);
    return failed(12) ? (int32_t)0x8000000c : 0;
}
int sceSaveDataMount2(const OrbisSaveDataMount2 *m, OrbisSaveDataMountResult *r) {
    called('M');
    assert(m->userId == 1 && !m->unk1 && !m->unk2);
    assert(strcmp(m->dirName->data, "S28SERVICES") == 0);
    /* Scenarios 38/39: an old-SDK CREATE2 miss, then the explicit CREATE retry. */
    assert(m->blocks == 96 && m->mountMode == (++mounts == 1 ? 34 : 6));
    assert(mounts == 1 || scenario == 38 || scenario == 39);
    for (unsigned i = 0; i < sizeof(m->reserved); ++i) assert(m->reserved[i] == 0);
    if ((scenario == 38 || scenario == 39) && mounts == 1) return (int32_t)0x809f0008;
    if (scenario == 24) memset(r->mountPathName, 'X', sizeof(r->mountPathName));
    else strcpy(r->mountPathName, scenario == 28 ? "relative" : "/savedata0");
    return scenario == 13 ? (int32_t)0x8000000d : 0;
}
int sceKernelOpen(const char *p, int32_t flags, mode_t mode) {
    if (strncmp(p, "/savedata0/m", 12) == 0) {
        assert(strlen(p) == 14 && p[12] >= '0' && p[12] <= '1' &&
               p[13] >= '0' && p[13] <= '9');
        unsigned index = (unsigned)(p[12] - '0') * 10 + (unsigned)(p[13] - '0');
        assert(index < 14);
        if (flags & 0x200) {
            static const mode_t modes[] = {0400, 0444, 0600, 0604, 0606, 0640, 0644,
                                          0660, 0664, 0666, 0700, 0755, 0777, 0000};
            assert(index == matrix_creates++ && flags == 0x202 && mode == modes[index]);
            if (scenario == 14 || (scenario == 39 && !(mode & 0077))) return (int32_t)0x80020016;
            assert(!matrix_created[index]); matrix_created[index] = 1;
            return 100 + (int)index;
        }
        static const int existing_flags[] = {0, 1, 2, 0x401, 0x402};
        assert(mode == 0 && matrix_creates == 14 && matrix_created[index] && matrix_closed[index] &&
               matrix_unlinks == 0 && index == (scenario == 39 ? 1u : 0u));
        assert(matrix_existing < 5 && flags == existing_flags[matrix_existing]);
        return 200 + (int)matrix_existing++;
    }
    assert(strcmp(p, "/savedata0/probe.txt") == 0);
    /* All matrix files are removed before the unchanged probe is attempted. */
    for (unsigned i = 0; i < 14; ++i) assert(matrix_removed[i] == matrix_created[i]);
    if (++file_opens == 1) {
        called('O'); assert(flags == 0x601 && mode == 0600);
        if (scenario == 39) return (int32_t)0x80020016;
        return scenario == 14 ? (int32_t)0x8000000e : 10;
    }
    if (scenario == 39 && file_opens == 2) {
        called('F'); assert(flags == 0x202 && mode == 0444); return 10;
    }
    called('o'); assert(file_opens == (scenario == 39 ? 3 : 2) && flags == 0 && mode == 0);
    return scenario == 18 ? (int32_t)0x80000012 : 11;
}
size_t sceKernelWrite(int32_t fd, const void *p, size_t size) {
    called('W'); assert(fd == 10 && size == 7 && memcmp(p, "S28MENU", size) == 0);
    return scenario == 15 ? (size_t)(int64_t)(int32_t)0x8000000f : scenario == 16 ? 3 : size;
}
size_t sceKernelRead(int32_t fd, void *p, size_t size) {
    called('R'); assert(fd == 11 && size == 8);
    memcpy(p, scenario == 21 ? "CORRUPT" : "S28MENU", 7);
    return scenario == 19 ? (size_t)(int64_t)(int32_t)0x80000013 : scenario == 20 ? 3 : 7;
}
int sceKernelClose(int32_t fd) {
    if (fd >= 200) {
        assert(fd < 205 && (unsigned)(fd - 200) < matrix_existing && !existing_closed[fd - 200]++);
        return 0;
    }
    if (fd >= 100) {
        assert(fd < 114 && matrix_created[fd - 100] && !matrix_closed[fd - 100]++);
        return 0;
    }
    assert(++file_closes <= 2);
    called(fd == 10 ? 'C' : 'c');
    return scenario == 17 && fd == 10 ? (int32_t)0x80000011 :
        scenario == 22 && fd == 11 ? (int32_t)0x80000016 : 0;
}
int sceKernelUnlink(const char *p) {
    assert(matrix_creates == 14 && matrix_existing == 5);
    for (unsigned i = 0; i < 5; ++i) assert(existing_closed[i] == 1);
    for (unsigned i = 0; i < 14; ++i) {
        char expected[32]; snprintf(expected, sizeof(expected), "/savedata0/m%02u", i);
        if (strcmp(p, expected)) continue;
        assert(matrix_created[i] && matrix_closed[i] == 1 && !matrix_removed[i]++);
        ++matrix_unlinks;
        return 0;
    }
    assert(!"unexpected unlink path"); return -1;
}
int sceSaveDataUmount(OrbisSaveDataMountPoint *p) {
    called('U');
    if (scenario != 24) assert(strcmp(p->data, scenario == 28 ? "relative" : "/savedata0") == 0);
    return scenario == 23 ? (int32_t)0x80000017 : 0;
}
int scePadInit(void) { return 0; }
int scePadOpen(int32_t u, int32_t t, int32_t i, void *p) {
    assert(u == 1 && t == 0 && i == 0 && !p);
    ++pad_opens;
    return scenario == 2 || (scenario == 3 && pad_opens < 3) ? -1 : 7;
}
int scePadReadState(int32_t p, OrbisPadData *d) {
    assert(p == 7);
    if (scenario == 7 && ticks < 4) return -1;
    d->connected = !(scenario == 7 && ticks == 5);
    if (scenario >= 8) {
        /* Select Settings, hold X, release and select again: queries run once. */
        d->buttons = ticks == 1 ? ORBIS_PAD_BUTTON_DOWN :
            ticks == 3 || ticks == 4 || ticks == 6 ? ORBIS_PAD_BUTTON_CROSS : 0;
        return 0;
    }
    /* UP wraps 1->3; holding cannot repeat; DOWN wraps 3->1; X selects 1. */
    d->buttons = ticks == 1 || ticks == 2 ? ORBIS_PAD_BUTTON_UP :
        ticks == 4 ? ORBIS_PAD_BUTTON_DOWN :
        ticks == 6 || ticks == 7 ? ORBIS_PAD_BUTTON_CROSS : 0;
    return 0;
}
int sceVideoOutOpen(int u, int b, int i, void *p) {
    (void)u; (void)b; (void)i; (void)p;
    ++opens;
    return scenario == 1 || (scenario == 3 && opens < 3) ? -1 : 2;
}
int sceVideoOutClose(int v) { assert(v == 2); ++closes; return 0; }
off_t sceKernelGetDirectMemorySize(void) { return ALLOC * 2; }
int sceKernelAllocateDirectMemory(off_t a, off_t b, size_t s, size_t align, int t, off_t *p) {
    (void)a; (void)b; (void)align; (void)t;
    assert(s == ALLOC); *p = 0; return 0;
}
int sceKernelMapDirectMemory(void **p, size_t s, int prot, int flags, off_t off, size_t align) {
    (void)s; (void)prot; (void)flags; (void)off; (void)align;
    if (scenario == 6) return -1;
    *p = memory; return 0;
}
int sceKernelMunmap(void *p, size_t s) { assert(p == memory && s == ALLOC); ++unmaps; return 0; }
int sceKernelReleaseDirectMemory(off_t o, size_t s) { assert(o == 0 && s == ALLOC); ++releases; return 0; }
void sceVideoOutSetBufferAttribute(void *a, uint32_t f, uint32_t t, uint32_t ar,
                                  uint32_t w, uint32_t h, uint32_t pitch) {
    (void)a; (void)f; (void)t; (void)ar;
    assert(w == WIDTH && h == HEIGHT && pitch == WIDTH);
}
int sceVideoOutRegisterBuffers(int v, int start, void **b, int n, const void *a) {
    (void)v; (void)a;
    assert(start == 0 && n == 2 && b[0] == memory && b[1] == memory + STRIDE);
    return scenario == 5 ? -1 : 0;
}
int sceVideoOutGetFlipStatus(int v, OrbisVideoOutFlipStatus *s) {
    assert(v == 2); ++polls;
    s->numFlipPending = scenario == 4 && submissions > 0;
    s->flipArg = completed;
    return 0;
}
int sceVideoOutSubmitFlip(int v, int index, int mode, int64_t serial) {
    assert(v == 2 && (index == 0 || index == 1) && mode == 1);
    ++submissions;
    if (services_count()) {
        /* Result glyphs reached the framebuffer, with all rows within 720p. */
        for (unsigned row = 0; row < services_count(); ++row) {
            unsigned ink = 0, top = 245 + row * 24;
            assert(top + 14 < 680); /* Leave room for the error line. */
            for (unsigned y = top; y < top + 14; ++y)
                for (unsigned x = 80; x < 1200; ++x)
                    if (memory[index * STRIDE + y * WIDTH + x] == 0xff9ce6bc) ++ink;
            assert(ink > 0);
        }
        ++rendered;
    }
    if (scenario != 4) completed = serial;
    return 0;
}
int main(int argc, char **argv) {
    assert(argc == 2); scenario = atoi(argv[1]);
    if (!setjmp(done)) { title_main(); assert(!"title returned"); }
    static const unsigned row_counts[] = {
        0, 0, 0, 0, 0, 0, 0, 16, 16, 9, 16, 16, 8, 9, 11, 16, 16, 13, 14, 16,
        16, 16, 16, 16, 11, 16, 8, 9, 11, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 18
    };
    assert(SERVICE_LINES == 18 && services_count() == row_counts[scenario]);
    check_matrix();
    assert(opens == (scenario == 1 || scenario == 5 || scenario == 6 ? 5 : scenario == 3 ? 3 : 1));
    assert(pad_opens == (scenario == 2 ? 5 : scenario == 3 ? 3 : 1));
    assert(flips == (scenario == 1 || scenario == 4 || scenario == 5 || scenario == 6 ? 0 : 1));
    if (scenario == 0) { assert(selections == 1); assert(highlights == 2); }
    if (scenario == 5) { assert(closes == 5 && unmaps == 5 && releases == 5); }
    if (scenario == 6) { assert(closes == 5 && unmaps == 0 && releases == 5); }
    if (scenario == 7) { assert(read_failures == 1 && read_recoveries == 1); }
    if (scenario >= 8 || scenario == 7) {
        assert(service_logs == (int)services_count() && service_logs <= SERVICE_LINES && rendered > 0);
        assert(row_contains("sceSystemServiceGetStatus 0x"));
        assert(row_contains("sceSystemServiceGetAppStatus 0x"));
        if (scenario != 9 && scenario != 27) {
            assert(row_contains("sceNpGetState 0x"));
            assert(row_contains("sceNpGetOnlineId 0x"));
        } else {
            assert(row_contains("sceNpGetState rc NA SKIPPED NO INITIAL USER"));
            assert(row_contains("sceNpGetOnlineId rc NA SKIPPED NO INITIAL USER"));
        }
        const char *expected = scenario == 9 || scenario == 27 ? "TAILS" :
            failed(12) ? "TAIPQLNS" : scenario == 13 ? "TAIPQLNSM" :
            scenario == 24 || scenario == 28 ? "TAIPQLNSMU" :
            scenario == 14 ? "TAIPQLNSMOU" : scenario == 17 ? "TAIPQLNSMOWCU" :
            scenario == 18 ? "TAIPQLNSMOWCoU" : scenario == 38 ? "TAIPQLNSMMOWCoRcU" :
            scenario == 39 ? "TAIPQLNSMMOFWCoRcU" :
            "TAIPQLNSMOWCoRcU";
        assert(strcmp(calls, expected) == 0);
        if (scenario >= 8) assert(selections == 2 && initial_calls == 2);
        if (scenario == 8 || scenario == 10 || scenario == 11 || scenario == 25) {
            assert(service_logs == 16);
            assert(strstr(logs[13], "sceKernelRead 0x00000007 BYTES 0x00000007 S28MENU MATCH"));
        }
        if (scenario == 8) {
            assert(strstr(logs[5], "0x00000001 0x00000002 0xffffffff 0xffffffff"));
            assert(strstr(logs[6], "0x00000001 USER%ONE"));
        }
        if (scenario == 25) assert(strstr(logs[6], "ZZZZZZZZZZZZZZZZZ"));
        if (scenario == 9 || scenario == 10 || scenario == 11 || scenario == 12 || scenario == 13 || scenario == 26) {
            unsigned row = scenario == 9 ? 2 : scenario == 10 || scenario == 26 ? 5 :
                scenario == 11 ? 6 : scenario == 12 ? 7 : 8;
            assert(strstr(logs[row], "0x800000") && strstr(logs[row], "FAILED"));
        }
        if (scenario >= 14 && scenario <= 23) {
            unsigned row = scenario == 14 ? 9 : scenario == 15 || scenario == 16 ? 10 :
                scenario == 17 ? 11 : scenario == 18 ? 12 :
                scenario <= 21 ? 13 : scenario == 22 ? 14 : 15;
            if (scenario != 16 && scenario != 20 && scenario != 21)
                assert(strstr(logs[row], "0x800000"));
            if (scenario == 16) assert(strstr(logs[row], "0x00000003 FAILED OR SHORT WRITE"));
            if (scenario == 20 || scenario == 21) assert(strstr(logs[row], "MISMATCH"));
            assert(strstr(logs[service_logs - 1], "sceSaveDataUmount"));
        }
        if (scenario == 24 || scenario == 28) assert(strstr(logs[9], "SKIPPED INVALID MOUNT POINT"));
        if (scenario == 8) {
            assert(row_contains("sceSystemServiceGetStatus 0x00000000 RAW0 0x00000003 RAW4 0x00000001 RAW8 0x00000001"));
            assert(row_contains("sceSystemServiceGetAppStatus 0x00000000 RAW0 0x00000001 RAW4 0x00000002 RAW8 0x00000003"));
            assert(row_contains("sceNpGetState 0x00000000 0x00000000"));
            assert(row_contains("sceNpGetOnlineId 0x00000000 OFFLINE%ID?"));
        }
        if (scenario == 29 || scenario == 36) assert(row_contains("sceSystemServiceGetStatus 0x8000001d FAILED"));
        if (scenario == 30 || scenario == 36) assert(row_contains("sceSystemServiceGetAppStatus 0x80940001 FAILED"));
        if (scenario == 37) assert(row_contains("sceSystemServiceGetAppStatus 0x80940005 FAILED"));
        if (scenario == 31 || scenario == 36) assert(row_contains("sceNpGetState 0x80550002 NOT INITIALIZED"));
        if (scenario == 32 || scenario == 36) assert(row_contains("sceNpGetOnlineId 0x80550002 NOT INITIALIZED"));
        if (scenario == 33) assert(row_contains("sceNpGetState 0x80550003 FAILED"));
        if (scenario == 34) assert(row_contains("sceNpGetOnlineId 0x80550007 FAILED"));
        if (scenario == 35) assert(row_contains("sceNpGetOnlineId 0x00000000 ZZZZZZZZZZZZZZZZZZZZ"));
        if (scenario >= 29) {
            assert(row_contains("sceSaveDataUmount 0x00000000 SAVE END"));
            assert(service_logs == (scenario == 39 ? 18 : scenario == 38 ? 17 : 16));
        }
        if (scenario == 38) {
            assert(strstr(logs[8], "sceSaveDataMount2 0x809f0008 FAILED"));
            assert(strstr(logs[9], "sceSaveDataMount2 CREATE 0x00000000 /savedata0"));
            assert(strstr(logs[14], "sceKernelRead 0x00000007 BYTES 0x00000007 S28MENU MATCH"));
        }
        if (scenario == 39) {
            assert(strstr(logs[10], "sceKernelOpen 0x80020016 SAVE WRITE"));
            assert(strstr(logs[11], "sceKernelOpen 0x0000000a SAVE WRITE FALLBACK flags 0x202 mode 0444"));
            assert(strstr(logs[12], "sceKernelWrite 0x00000007 7 BYTES"));
            assert(strstr(logs[13], "sceKernelClose 0x00000000 SAVE WRITE"));
            assert(strstr(logs[14], "sceKernelOpen 0x0000000b SAVE READ"));
            assert(strstr(logs[15], "sceKernelRead 0x00000007 BYTES 0x00000007 S28MENU MATCH"));
            assert(strstr(logs[16], "sceKernelClose 0x00000000 SAVE READ"));
        }
        /* A second direct request also preserves all answers and makes no calls. */
        unsigned before = call_count;
        services_run(); assert(call_count == before);
    } else assert(services_count() == 0 && service_logs == 0);
    puts("runtime scenario passed");
    return 0;
}
'''


def main():
    with tempfile.TemporaryDirectory(prefix='s28-menu-test-') as temp:
        root = Path(temp)
        (root / 'orbis').mkdir()
        for name in ('Pad', 'SystemService', 'UserService', 'SaveData', 'libkernel', 'VideoOut'):
            (root / 'orbis' / f'{name}.h').write_text('/* injected host mock */\n')
        (root / 'mock.h').write_text(MOCK)
        (root / 'harness.c').write_text(HARNESS)
        subprocess.run([os.environ.get('CC', 'clang'), '-std=c11', '-O1', '-g',
                        '-Wall', '-Wextra', '-Werror', '-fsanitize=address,undefined',
                        '-include', str(root / 'mock.h'), '-I', str(root), '-I', str(HERE),
                        str(root / 'harness.c'), '-o', str(root / 'test')], check=True)
        for scenario in range(40):
            subprocess.run([str(root / 'test'), str(scenario)], check=True, timeout=30)
    print('S28MENU: 40 host runtime scenarios passed (ASan/UBSan)')


if __name__ == '__main__':
    main()
