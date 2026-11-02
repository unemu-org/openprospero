#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Exercise production C with a virtual clock and fault injection, no firmware."""
from pathlib import Path
import os
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
# Minimal host types only. The kit build checks production declarations.
MOCK = r'''
#include <stddef.h>
#include <stdint.h>
#include <sys/types.h>
#define ORBIS_KERNEL_PRIO_FIFO_NORMAL 700
#define ORBIS_USER_SERVICE_USER_ID_INVALID -1
#define ORBIS_PAD_PORT_TYPE_STANDARD 0
#define ORBIS_SAVE_DATA_BLOCKS_MIN2 96
#define ORBIS_SAVE_DATA_MOUNT_MODE_RDWR 2
#define ORBIS_SAVE_DATA_MOUNT_MODE_CREATE2 32
#define ORBIS_KERNEL_PROT_CPU_READ 1
#define ORBIS_KERNEL_PROT_CPU_WRITE 2
#define ORBIS_AUDIO_OUT_PORT_TYPE_MAIN 0
#define ORBIS_AUDIO_OUT_PARAM_FORMAT_S16_STEREO 1
typedef struct { int priority; } OrbisUserServiceInitializeParams;
typedef struct { unsigned connected; uint32_t buttons; } OrbisPadData;
typedef struct { char data[32]; } OrbisSaveDataDirName;
typedef struct { char data[16]; } OrbisSaveDataMountPoint;
typedef struct {
    int32_t userId; unsigned unk1; const OrbisSaveDataDirName *dirName;
    uint64_t blocks; unsigned mountMode; unsigned char reserved[32]; unsigned unk2;
} OrbisSaveDataMount2;
typedef struct { char mountPathName[16]; } OrbisSaveDataMountResult;
typedef uint64_t OrbisKernelEqueue;
typedef uint32_t OrbisKernelUseconds;
typedef struct { uintptr_t ident; short filter; uint16_t flags; uint32_t fflags;
                 intptr_t data; void *udata; } OrbisKernelEvent;
int sceKernelDebugOutText(int, const char *, ...);
uint64_t sceKernelGetProcessTime(void);
int sceKernelUsleep(unsigned);
int sceUserServiceInitialize(void *);
int sceUserServiceGetInitialUser(int32_t *);
int scePadInit(void);
int scePadOpen(int32_t, int32_t, int32_t, void *);
int scePadReadState(int32_t, OrbisPadData *);
int scePadClose(int32_t);
int sceAudioOutInit(void);
int sceAudioOutOpen(int, int, int, unsigned, unsigned, unsigned);
int sceAudioOutOutput(int, const void *);
int sceAudioOutClose(int);
int sceKernelCreateEqueue(OrbisKernelEqueue *, const char *);
int sceKernelAddTimerEvent(OrbisKernelEqueue, int32_t, OrbisKernelUseconds, void *);
int sceKernelWaitEqueue(OrbisKernelEqueue, OrbisKernelEvent *, int, int *, OrbisKernelUseconds *);
int sceKernelDeleteEqueue(OrbisKernelEqueue);
off_t sceKernelGetDirectMemorySize(void);
int sceKernelDlsym(int, const char *, void **);
int sceKernelAllocateDirectMemory(off_t, off_t, size_t, size_t, int, off_t *);
int sceKernelMapDirectMemory(void **, size_t, int, int, off_t, size_t);
int sceKernelMunmap(void *, size_t);
int sceKernelReleaseDirectMemory(off_t, size_t);
int sceSaveDataInitialize3(int);
int sceSaveDataMount2(const OrbisSaveDataMount2 *, OrbisSaveDataMountResult *);
int sceSaveDataUmount(OrbisSaveDataMountPoint *);
int sceKernelOpen(const char *, int32_t, mode_t);
size_t sceKernelRead(int, void *, size_t);
size_t sceKernelWrite(int, const void *, size_t);
int sceKernelClose(int);
'''
HARNESS = r'''
#include <assert.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
static void *title_malloc(size_t);
static void title_free(void *);
#define malloc title_malloc
#define free title_free
#define main title_main
#include "main.c"
#undef main
#undef malloc
#undef free
#include "helpers.c"
#include "save.c"

static int scenario, pad_reads, audio_calls, waits, sleeps, allocs, frees;
static int mounts, unmounts, read_opens, write_opens, read_closes, write_closes;
static int releases, unmaps, pad_closes, audio_closes, queue_deletes;
static int init_user, initial_user, init_pad, open_pad, init_audio, open_audio, init_queue, add_timer;
static int query_direct, query_configured, query_flexible, save_init, direct_alloc, direct_map;
static uint64_t clock_us, last_timer;
static int16_t expected_audio[2 * AUDIO_FRAMES];
static unsigned audio_phase;
static uint32_t direct_memory[DIRECT_BYTES / 4];
static char logs[800][LOG_BYTES];
static unsigned log_count, reports[8], flex_second;
static const int err = (int32_t)0x80020016;
static const char *const names[] = {
    "pad", "audio", "timers", "pacing", "save_counter", "direct_pattern_local", "flexible_malloc_free_local"
};
static int has(const char *s) {
    for (unsigned i = 0; i < log_count; ++i) if (strstr(logs[i], s)) return 1;
    return 0;
}
int sceKernelDebugOutText(int channel, const char *line, ...) {
    assert(channel == 0 && strncmp(line, "loop:", 5) == 0);
    assert(strlen(line) < LOG_BYTES && line[strlen(line)-1] == '\n');
    if (scenario == 1) return err;
    assert(log_count < 800); strcpy(logs[log_count++], line);
    unsigned second; char name[100];
    if (sscanf(line, "loop: second=%u %99s", &second, name) == 2 && second) {
        assert(second <= 90);
        for (unsigned i = 0; i < 7; ++i) if (!strcmp(name, names[i])) {
            assert(second == ++reports[i]);
        }
        if (!strcmp(name, "flexible_malloc_free_local")) flex_second = second;
    }
    /* A final report stall crossing 90 s must still emit every final row. */
    if (scenario == 37 && strstr(line, "second=89 flexible_malloc_free_local")) clock_us += 1000000;
    return 0;
}
uint64_t sceKernelGetProcessTime(void) {
    /* With interrupted sleeps the clock still advances; no wall-clock waits. */
    if (scenario == 21) clock_us += 1000;
    return clock_us;
}
int sceKernelUsleep(unsigned usec) {
    assert(usec && usec <= 16667); ++sleeps;
    if (scenario == 22 && sleeps == 1) { clock_us += 500; return err; }
    clock_us += usec;
    if (scenario == 22 && sleeps == 2) clock_us += 75000;
    if (scenario == 38 && sleeps == 2) clock_us += 2500000;
    return scenario == 21 ? err : 0;
}
int sceUserServiceInitialize(void *p) { assert(p); ++init_user; return scenario == 33 ? err : 0; }
int sceUserServiceGetInitialUser(int32_t *p) {
    ++initial_user; *p = scenario == 30 ? -1 : 1; return scenario == 30 ? err : 0;
}
int scePadInit(void) { ++init_pad; return scenario == 2 ? err : 0; }
int scePadOpen(int32_t u, int32_t t, int32_t i, void *p) {
    assert(u == 1 && t == 0 && i == 0 && !p); ++open_pad; return scenario == 3 ? err : 7;
}
int scePadReadState(int32_t h, OrbisPadData *p) {
    assert(h == 7); ++pad_reads;
    p->connected = pad_reads % 60 != 2; p->buttons = pad_reads % 60 == 1 ? 0x4000 : 0;
    /* Poison output on a failed read; the production loop must ignore it. */
    if ((scenario == 20 && pad_reads == 1) || scenario == 21) {
        p->buttons = 0xdeadbeef; return err;
    }
    return 0;
}
int scePadClose(int32_t h) { assert(h == 7); ++pad_closes; return scenario == 31 ? err : 0; }
int sceAudioOutInit(void) { ++init_audio; return scenario == 4 ? err : 0; }
int sceAudioOutOpen(int user, int type, int index, unsigned grain, unsigned rate, unsigned fmt) {
    assert(user == 0xff && type == 0 && index == 0 && grain == 256 && rate == 48000 && fmt == 1);
    ++open_audio; return scenario == 5 ? err : 8;
}
int sceAudioOutOutput(int h, const void *samples) {
    assert(h == 8); ++audio_calls;
    loop_sine(expected_audio, AUDIO_FRAMES, &audio_phase);
    assert(memcmp(expected_audio, samples, sizeof(expected_audio)) == 0);
    return (scenario == 20 && audio_calls == 2) || scenario == 21 ? err : 0;
}
int sceAudioOutClose(int h) { assert(h == 8); ++audio_closes; return 0; }
int sceKernelCreateEqueue(OrbisKernelEqueue *p, const char *name) {
    assert(!strcmp(name, "loop_title")); ++init_queue; *p = 9; return scenario == 6 ? err : 0;
}
int sceKernelAddTimerEvent(OrbisKernelEqueue q, int id, OrbisKernelUseconds us, void *p) {
    assert(q == 9 && id == 1 && us == 1000000 && !p); ++add_timer;
    return scenario == 7 ? err : 0;
}
int sceKernelWaitEqueue(OrbisKernelEqueue q, OrbisKernelEvent *event, int n, int *got, OrbisKernelUseconds *t) {
    assert(q == 9 && n == 1 && *t == 0 && *got == 0); ++waits;
    if ((scenario == 20 && waits == 3) || scenario == 21) return err;
    if (scenario == 32 && waits == 1) {
        *got = 1; event->ident = 1; event->filter = -7; event->flags = 0x4000; event->fflags = 22; return 0;
    }
    if (clock_us - last_timer >= SECOND_US) {
        *got = 1; event->ident = 1; event->filter = -7;
        event->data = (intptr_t)((clock_us - last_timer) / SECOND_US);
        last_timer += (uint64_t)event->data * SECOND_US; return 0;
    }
    return LOOP_POLL_TIMEOUT;
}
int sceKernelDeleteEqueue(OrbisKernelEqueue q) { assert(q == 9); ++queue_deletes; return 0; }
off_t sceKernelGetDirectMemorySize(void) { return DIRECT_BYTES * 4; }
int sceKernelAvailableDirectMemorySize(off_t a, off_t b, size_t align, off_t *at, size_t *bytes) {
    assert(!a && b == DIRECT_BYTES * 4 && align == DIRECT_BYTES); ++query_direct;
    *at = DIRECT_BYTES; *bytes = DIRECT_BYTES * 3; return scenario == 23 ? err : 0;
}
static int configured(size_t *p) { ++query_configured; *p = FLEX_BYTES * 20; return scenario == 23 ? err : 0; }
int sceKernelDlsym(int handle, const char *name, void **p) {
    assert(handle == 0x2001 && !strcmp(name, "sceKernelConfiguredFlexibleMemorySize"));
    *p = (void *)configured; if (scenario == 36) *p = NULL;
    return scenario == 24 ? err : 0;
}
int sceKernelAvailableFlexibleMemorySize(size_t *p) {
    ++query_flexible; *p = scenario == 39 ? 0xbad : 436UL << 20;
    return scenario == 39 ? err : 0;
}
int sceKernelAllocateDirectMemory(off_t a, off_t b, size_t n, size_t align, int type, off_t *p) {
    assert(!a && b == DIRECT_BYTES * 4 && n == DIRECT_BYTES && align == DIRECT_BYTES && type == 3);
    ++direct_alloc; *p = DIRECT_BYTES; return scenario == 8 ? err : 0;
}
int sceKernelMapDirectMemory(void **p, size_t n, int prot, int flags, off_t at, size_t align) {
    assert(n == DIRECT_BYTES && prot == 3 && !flags && at == DIRECT_BYTES && align == DIRECT_BYTES);
    ++direct_map; *p = direct_memory; return scenario == 9 ? err : 0;
}
int sceKernelMunmap(void *p, size_t n) {
    assert(p == direct_memory && n == DIRECT_BYTES);
    for (unsigned i = 0; i < DIRECT_BYTES / 4; ++i) assert(direct_memory[i] == (0x5aa50000u ^ i));
    ++unmaps; return scenario == 31 ? err : 0;
}
int sceKernelReleaseDirectMemory(off_t at, size_t n) {
    assert(at == DIRECT_BYTES && n == DIRECT_BYTES); ++releases; return scenario == 31 ? err : 0;
}
static void *title_malloc(size_t n) {
    assert(n == FLEX_BYTES); ++allocs;
    return scenario == 19 ? NULL : malloc(n);
}
static void title_free(void *p) {
    unsigned char *bytes = p;
    for (unsigned i = 0; i < FLEX_BYTES; i += PAGE_BYTES)
        assert(bytes[i] == (unsigned char)(i / PAGE_BYTES + flex_second + 1));
    ++frees; free(p);
}
int sceSaveDataInitialize3(int n) { assert(!n); ++save_init; return scenario == 10 ? err : 0; }
int sceSaveDataMount2(const OrbisSaveDataMount2 *m, OrbisSaveDataMountResult *r) {
    assert(m->userId == 1 && !strcmp(m->dirName->data, "OPLOOP") && m->blocks == 96);
    assert(!m->unk1 && !m->unk2);
    for (unsigned i = 0; i < sizeof(m->reserved); ++i) assert(!m->reserved[i]);
    ++mounts; assert(m->mountMode == (mounts == 1 ? 34u : 6u));
    if (scenario == 11 && mounts == 1) return LOOP_SAVE_NOT_FOUND;
    if (scenario == 12) return err;
    if (scenario == 18) memset(r->mountPathName, 'x', sizeof(r->mountPathName));
    else strcpy(r->mountPathName, "/savedata0");
    return 0;
}
int sceSaveDataUmount(OrbisSaveDataMountPoint *p) {
    assert(scenario == 18 || !strcmp(p->data, "/savedata0")); ++unmounts;
    return scenario == 17 ? err : 0;
}
int sceKernelOpen(const char *path, int32_t flags, mode_t mode) {
    assert(!strcmp(path, "/savedata0/counter.bin"));
    if (!flags) { assert(!mode); ++read_opens;
        return scenario == 26 ? LOOP_FILE_NOT_FOUND : scenario == 27 ? err : 10; }
    assert(flags == 0x202 && mode == 0444); ++write_opens; return scenario == 35 ? err : 11;
}
size_t sceKernelRead(int h, void *p, size_t n) {
    assert(h == 10 && n == 9); unsigned char *bytes = p;
    uint64_t old = scenario == 25 ? UINT64_MAX : 41;
    for (unsigned i = 0; i < 8; ++i) bytes[i] = (unsigned char)(old >> (8*i));
    return scenario == 13 ? 3 : scenario == 34 ? 9 : scenario == 28 ? (size_t)err : 8;
}
size_t sceKernelWrite(int h, const void *p, size_t n) {
    assert(h == 11 && n == 8); const unsigned char *bytes = p;
    assert(bytes[0] == (scenario == 26 ? 1 : 42));
    for (unsigned i = 1; i < 8; ++i) assert(!bytes[i]);
    return scenario == 14 ? (size_t)err : scenario == 29 ? 3 : n;
}
int sceKernelClose(int h) {
    assert(h == 10 || h == 11);
    if (h == 10) { ++read_closes; return scenario == 15 ? err : 0; }
    ++write_closes; return scenario == 16 ? err : 0;
}
static void helpers(void) {
    int16_t samples[2 * 1000]; unsigned phase = 0;
    loop_sine(samples, 1000, &phase); assert(phase == 1000 % 48);
    for (unsigned i = 0; i < 1000; ++i) {
        int expected = (int)lround(4096 * sin(2 * 3.14159265358979323846 * i / 48));
        assert(samples[2*i] == samples[2*i+1] && abs(samples[2*i] - expected) <= 1);
    }
    int16_t chunks[2 * 1000]; phase = 0;
    loop_sine(chunks, 257, &phase); loop_sine(chunks + 514, 743, &phase);
    assert(memcmp(chunks, samples, sizeof(samples)) == 0);
    for (unsigned i = 0; i <= 5400; ++i) assert(loop_deadline(i) == (uint64_t)i * 1000000 / 60);
    char line[LOG_BYTES]; LoopResult r = {0}; loop_record(&r, err, 1); loop_record(&r, 0, 0);
    LoopField f[] = {{"buttons", 0x4000}};
    loop_format_second(line, sizeof(line), 3, "pad", &r, f, 1);
    assert(!strcmp(line, "loop: second=3 pad rc=0x00000000 calls=2 failures=1 error=0x80020016 buttons=0x0000000000004000\n"));
    char small[10]; memset(small, 'x', sizeof(small));
    loop_format_second(small, 8, 90, "pad", &r, f, 1);
    assert(small[7] == 0 && small[8] == 'x');
    loop_format_second(NULL, 0, 3, "pad", &r, NULL, 0);
}
int main(int argc, char **argv) {
    assert(argc == 2); scenario = atoi(argv[1]); helpers();
    assert(title_main() == (scenario == 1 ? 1 : 0));
    if (scenario == 1) { assert(!init_user && !allocs); return 0; }
    assert(clock_us >= 90000000 && clock_us <= 90020000);
    for (unsigned i = 0; i < 7; ++i) assert(reports[i] == 90);
    assert(init_user == 1 && initial_user == 1 && init_pad == 1 && init_audio == 1 && init_queue == 1);
    assert(open_pad == (scenario != 2 && scenario != 30));
    assert(open_audio == (scenario != 4));
    assert(add_timer == (scenario != 6));
    assert(save_init == 1 && direct_alloc == 1 && direct_map == (scenario != 8));
    assert(query_direct == 1 && query_flexible == 1 && query_configured == (scenario != 24 && scenario != 36));
    assert(allocs == 90 && frees == (scenario == 19 ? 0 : 90));
    assert(releases == (scenario != 8) && unmaps == (scenario != 8 && scenario != 9));
    assert(pad_closes == (scenario != 2 && scenario != 3 && scenario != 30));
    assert(audio_closes == (scenario != 4 && scenario != 5));
    assert(queue_deletes == (scenario != 6));
    assert(unmounts == (scenario != 10 && scenario != 12 && scenario != 30));
    assert(read_closes == (read_opens && scenario != 26 && scenario != 27));
    assert(write_closes == (write_opens && scenario != 35));
    if (scenario == 39)
        assert(has("sceKernelAvailableFlexibleMemorySize rc=0x80020016") && !has("0000000000000bad"));
    else
        assert(has("sceKernelAvailableFlexibleMemorySize rc=0x00000000 calls=1 failures=0") &&
               has("bytes=0x000000001b400000"));
    assert(has("second=90") && has("exit rc=0x00000000"));
    if (scenario == 0) {
        assert(pad_reads == 5400 && audio_calls == 5400 && waits == 5400 && sleeps == 5400);
        assert(has("audio rc=0x00000000 calls=60 failures=0"));
        assert(has("old=0x0000000000000029 new=0x000000000000002a"));
        assert(has("changes=0x0000000000000003"));
        assert(has("events=0x0000000000000001"));
        assert(has("max_overrun_us=0x0000000000000000"));
    }
    if (scenario == 20) {
        assert(has("pad rc=0x00000000 calls=60 failures=1 error=0x80020016"));
        assert(has("audio rc=0x00000000 calls=60 failures=1 error=0x80020016"));
        assert(has("timers rc=0x8002003c calls=60 failures=1 error=0x80020016"));
        assert(!has("00000000deadbeef"));
    }
    if (scenario == 22) { assert(pad_reads < 5400); assert(has("max_overrun_us=0x00000000000124f8")); }
    if (scenario == 26) assert(has("old=0x0000000000000000 new=0x0000000000000001"));
    if (scenario == 11) assert(mounts == 2);
    if (scenario == 13 || scenario == 15 || scenario == 25 || scenario == 27 || scenario == 28 || scenario == 34)
        assert(write_opens == 0);
    if (scenario == 14 || scenario == 16 || scenario == 29) assert(has("new=0x0000000000000000"));
    if (scenario == 32) assert(has("error=0x00000016"));
    if (scenario == 38) assert(has("events=0x0000000000000002"));
    puts("loop runtime scenario passed"); return 0;
}
'''


def main():
    with tempfile.TemporaryDirectory(prefix='loop-title-test-') as temp:
        root = Path(temp)
        (root / 'orbis').mkdir()
        for name in ('libkernel', 'AudioOut', 'Pad', 'UserService', 'SaveData'):
            (root / 'orbis' / f'{name}.h').write_text('/* injected host mock */\n')
        (root / 'mock.h').write_text(MOCK)
        (root / 'harness.c').write_text(HARNESS)
        subprocess.run([os.environ.get('CC', 'clang'), '-std=c11', '-O1', '-g',
                        '-Wall', '-Wextra', '-Werror', '-fsanitize=address,undefined',
                        '-include', str(root / 'mock.h'), '-I', str(root), '-I', str(HERE),
                        str(root / 'harness.c'), '-lm', '-o', str(root / 'test')], check=True)
        for scenario in range(40):
            subprocess.run([str(root / 'test'), str(scenario)], check=True, timeout=30)
    print('LOOPTITLE: 40 host runtime scenarios passed (ASan/UBSan)')


if __name__ == '__main__':
    main()
