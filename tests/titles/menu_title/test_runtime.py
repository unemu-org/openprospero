#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Host fault injection for the real menu loop; no SDK/firmware modules loaded."""
from pathlib import Path
import os
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
# Deliberately minimal host mocks, not console ABI declarations. The kit build
# separately compiles all production sources against the actual corrected SDK.
MOCK = r'''
#include <stddef.h>
#include <stdint.h>
#include <sys/types.h>
#define ORBIS_VIDEO_USER_MAIN 0xff
#define ORBIS_VIDEO_OUT_BUS_MAIN 0
#define ORBIS_VIDEO_OUT_FLIP_VSYNC 1
#define ORBIS_KERNEL_PRIO_FIFO_NORMAL 700
#define ORBIS_USER_SERVICE_USER_ID_INVALID -1
#define ORBIS_PAD_PORT_TYPE_STANDARD 0
#define ORBIS_PAD_BUTTON_UP 0x10
#define ORBIS_PAD_BUTTON_DOWN 0x40
#define ORBIS_PAD_BUTTON_CROSS 0x4000
typedef struct { unsigned priority; } OrbisUserServiceInitializeParams;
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
#include "screen.c"

static jmp_buf done;
static int scenario, ticks, opens, pad_opens, closes, releases, unmaps, polls;
static int flips, submissions, selections, highlights, read_failures, read_recoveries;
static int64_t completed;
static uint32_t memory[ALLOC / 4];

int sceKernelDebugOutText(int channel, const char *line, ...) {
    assert(channel == 0 && strncmp(line, "S28MENU ", 8) == 0);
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
int sceUserServiceInitialize(void *p) { assert(p); return 0; }
int sceUserServiceGetInitialUser(int32_t *p) { *p = 1; return 0; }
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
    if (scenario != 4) completed = serial;
    return 0;
}
int main(int argc, char **argv) {
    assert(argc == 2); scenario = atoi(argv[1]);
    if (!setjmp(done)) { title_main(); assert(!"title returned"); }
    assert(opens == (scenario == 1 || scenario == 5 || scenario == 6 ? 5 : scenario == 3 ? 3 : 1));
    assert(pad_opens == (scenario == 2 ? 5 : scenario == 3 ? 3 : 1));
    assert(flips == (scenario == 1 || scenario == 4 || scenario == 5 || scenario == 6 ? 0 : 1));
    if (scenario == 0) { assert(selections == 1); assert(highlights == 2); }
    if (scenario == 5) { assert(closes == 5 && unmaps == 5 && releases == 5); }
    if (scenario == 6) { assert(closes == 5 && unmaps == 0 && releases == 5); }
    if (scenario == 7) { assert(read_failures == 1 && read_recoveries == 1); }
    puts("runtime scenario passed");
    return 0;
}
'''


def main():
    with tempfile.TemporaryDirectory(prefix='s28-menu-test-') as temp:
        root = Path(temp)
        (root / 'orbis').mkdir()
        for name in ('Pad', 'SystemService', 'UserService', 'libkernel', 'VideoOut'):
            (root / 'orbis' / f'{name}.h').write_text('/* injected host mock */\n')
        (root / 'mock.h').write_text(MOCK)
        (root / 'harness.c').write_text(HARNESS)
        subprocess.run([os.environ.get('CC', 'clang'), '-std=c11', '-O1', '-g',
                        '-Wall', '-Wextra', '-Werror', '-fsanitize=address,undefined',
                        '-include', str(root / 'mock.h'), '-I', str(root), '-I', str(HERE),
                        str(root / 'harness.c'), '-o', str(root / 'test')], check=True)
        for scenario in range(8):
            subprocess.run([str(root / 'test'), str(scenario)], check=True, timeout=30)
    print('S28MENU: 8 host runtime scenarios passed (ASan/UBSan)')


if __name__ == '__main__':
    main()
