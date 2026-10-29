/* SPDX-License-Identifier: BSD-2-Clause
 * Own tiny uppercase font and CPU framebuffer. No SDL input backend: it can
 * initialize/change pad settings behind the experiment's back.
 */
#include "screen.h"
#include <orbis/libkernel.h>
#include <orbis/VideoOut.h>
#include <stdint.h>
#include <string.h>

enum { WIDTH = 1280, HEIGHT = 720, STRIDE = WIDTH * HEIGHT, ALLOC = 8 * 1024 * 1024 };
static int video = -1, buffer_index, ready;
static uint32_t *pixels;
static int64_t serial;
/* Rows, five low bits per row. Original drawing data, not a firmware font. */
static const unsigned char glyphs[][7] = {
 {14,17,17,31,17,17,17}, {30,17,17,30,17,17,30}, {15,16,16,16,16,16,15},
 {30,17,17,17,17,17,30}, {31,16,16,30,16,16,31}, {31,16,16,30,16,16,16},
 {15,16,16,19,17,17,15}, {17,17,17,31,17,17,17}, {31,4,4,4,4,4,31},
 {1,1,1,1,17,17,14}, {17,18,20,24,20,18,17}, {16,16,16,16,16,16,31},
 {17,27,21,21,17,17,17}, {17,25,21,19,17,17,17}, {14,17,17,17,17,17,14},
 {30,17,17,30,16,16,16}, {14,17,17,17,21,18,13}, {30,17,17,30,20,18,17},
 {15,16,16,14,1,1,30}, {31,4,4,4,4,4,4}, {17,17,17,17,17,17,14},
 {17,17,17,17,17,10,4}, {17,17,17,21,21,27,17}, {17,17,10,4,10,17,17},
 {17,17,10,4,4,4,4}, {31,1,2,4,8,16,31},
 {14,17,19,21,25,17,14}, {4,12,4,4,4,4,14}, {14,17,1,2,4,8,31},
 {30,1,1,14,1,1,30}, {2,6,10,18,31,2,2}, {31,16,16,30,1,1,30},
 {14,16,16,30,17,17,14}, {31,1,2,4,8,8,8}, {14,17,17,14,17,17,14},
 {14,17,17,15,1,1,14}
};
static void text(uint32_t *fb, int y, const char *s)
{
    int x = 64;
    for (; *s && y < HEIGHT - 60; ++s) {
        unsigned char c = (unsigned char)*s;
        if (c == '\n' || x > WIDTH - 90) { y += 32; x = 64; if (c == '\n') continue; }
        if (c >= 'a' && c <= 'z') c -= 'a' - 'A';
        const unsigned char *g = c >= 'A' && c <= 'Z' ? glyphs[c-'A'] :
            c >= '0' && c <= '9' ? glyphs[26+c-'0'] : 0;
        if (g) for (int row = 0; row < 7; row++) for (int col = 0; col < 5; col++)
            if (g[row] & (16 >> col)) for (int dy = 0; dy < 3; dy++) for (int dx = 0; dx < 3; dx++)
                fb[(y + row * 3 + dy) * WIDTH + x + col * 3 + dx] = 0xffe8eef5;
        if (c == '_' || c == '-')
            for (int dx = 0; dx < 15; ++dx)
                for (int dy = 0; dy < 3; ++dy)
                    fb[(y + (c == '_' ? 20 : 10) + dy) * WIDTH + x + dx] = 0xffe8eef5;
        x += 18;
    }
}
int screen_open(void)
{
    off_t offset;
    void *memory = 0;
    video = sceVideoOutOpen(ORBIS_VIDEO_USER_MAIN, ORBIS_VIDEO_OUT_BUS_MAIN, 0, 0);
    if (video < 0) return video;
    int rc = sceKernelAllocateDirectMemory(0, sceKernelGetDirectMemorySize(), ALLOC, 0x200000, 3, &offset);
    if (rc < 0) return rc;
    rc = sceKernelMapDirectMemory(&memory, ALLOC, 0x33, 0, offset, 0x200000);
    if (rc < 0) { sceKernelReleaseDirectMemory(offset, ALLOC); return rc; }
    pixels = memory;
    void *buffers[2] = { pixels, pixels + STRIDE };
    OrbisVideoOutBufferAttribute attribute;
    memset(&attribute, 0, sizeof attribute);
    sceVideoOutSetBufferAttribute(&attribute, 0x80000000, 1, 0, WIDTH, HEIGHT, WIDTH);
    rc = sceVideoOutRegisterBuffers(video, 0, buffers, 2, &attribute);
    ready = rc == 0;
    return rc;
}
int screen_show(const char *phase, const char *action, const char *detail)
{
    if (!ready) return -1;
    /* Wait only for our preceding flip. A deadline prevents an invisible probe
     * continuing if scanout fails. This function is called outside sampling. */
    for (unsigned i = 0; i < 200; ++i) {
        OrbisVideoOutFlipStatus status;
        int rc = sceVideoOutGetFlipStatus(video, &status);
        if (rc < 0) return rc;
        if (!status.numFlipPending) {
            uint32_t *fb = pixels + buffer_index * STRIDE;
            for (unsigned k = 0; k < STRIDE; ++k) fb[k] = 0xff18212e;
            text(fb, 48, "OPENPROSPERO S27 PAD PROBE");
            text(fb, 112, phase);
            text(fb, 208, action);
            text(fb, 368, detail);
            text(fb, 568, "PRIVATE RESULTS IN DATA S27 PAD PROBE LOG\nPS MAY OPEN SHELL   RETURN TO THIS TITLE");
            rc = sceVideoOutSubmitFlip(video, buffer_index, ORBIS_VIDEO_OUT_FLIP_VSYNC, ++serial);
            if (rc < 0) return rc;
            buffer_index ^= 1;
            return 0;
        }
        sceKernelUsleep(10000);
    }
    return -1;
}
