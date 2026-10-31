/* SPDX-License-Identifier: BSD-2-Clause
 * CPU framebuffer and original 5x7 glyphs, following s27_pad_probe/screen.c.
 */
#include "menu.h"
#include <orbis/VideoOut.h>
#include <orbis/libkernel.h>
#include <stdint.h>

enum { WIDTH = 1280, HEIGHT = 720, STRIDE = WIDTH * HEIGHT,
       ALLOC = 8 * 1024 * 1024, FLIP_POLLS = 100 };
static int video = -1, buffer_index, first_flip;
static uint32_t *pixels;
static int64_t serial;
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

static void text(uint32_t *fb, unsigned y, const char *s, uint32_t color)
{
    /* Internal strings only. Both text length and glyph writes are bounded. */
    for (unsigned i = 0; i < 60 && s[i] && y + 21 <= HEIGHT; ++i) {
        unsigned x = 80 + i * 18;
        unsigned char c = (unsigned char)s[i];
        if (c >= 'a' && c <= 'z') c -= 'a' - 'A';
        const unsigned char *g = c >= 'A' && c <= 'Z' ? glyphs[c - 'A'] :
            c >= '0' && c <= '9' ? glyphs[26 + c - '0'] : 0;
        if (g) for (unsigned row = 0; row < 7; ++row)
            for (unsigned col = 0; col < 5; ++col)
                if (g[row] & (16 >> col))
                    for (unsigned dy = 0; dy < 3; ++dy)
                        for (unsigned dx = 0; dx < 3; ++dx)
                            fb[(y + row * 3 + dy) * WIDTH + x + col * 3 + dx] = color;
    }
}

int screen_open(void)
{
    off_t offset = 0;
    void *memory = 0;
    video = sceVideoOutOpen(ORBIS_VIDEO_USER_MAIN, ORBIS_VIDEO_OUT_BUS_MAIN, 0, 0);
    if (video < 0) return video;
    menu_log("VideoOut opened", video);
    int rc = sceKernelAllocateDirectMemory(0, sceKernelGetDirectMemorySize(),
        ALLOC, 0x200000, 3, &offset);
    if (rc < 0) goto close_video;
    rc = sceKernelMapDirectMemory(&memory, ALLOC, 0x33, 0, offset, 0x200000);
    if (rc < 0) {
        menu_log("release framebuffer", sceKernelReleaseDirectMemory(offset, ALLOC));
        goto close_video;
    }
    void *buffers[2] = { memory, (uint32_t *)memory + STRIDE };
    OrbisVideoOutBufferAttribute attribute = {0};
    sceVideoOutSetBufferAttribute(&attribute, 0x80000000, 1, 0, WIDTH, HEIGHT, WIDTH);
    rc = sceVideoOutRegisterBuffers(video, 0, buffers, 2, &attribute);
    if (rc < 0) {
        /* Close the video handle before releasing even partially registered memory. */
        int closed = sceVideoOutClose(video);
        menu_log("VideoOut close", closed);
        video = -1;
        if (closed == 0) {
            int unmapped = sceKernelMunmap(memory, ALLOC);
            menu_log("unmap framebuffer", unmapped);
            if (unmapped == 0)
                menu_log("release framebuffer", sceKernelReleaseDirectMemory(offset, ALLOC));
        }
        /* On cleanup failure retain memory; never reuse it. Five setup tries
         * cap retained allocations at 40 MiB for the lifetime of this title. */
        return rc;
    }
    pixels = memory;
    return 0;

close_video:
    menu_log("VideoOut close", sceVideoOutClose(video));
    video = -1;
    return rc;
}

int screen_show(unsigned highlight, unsigned selected, const char *error)
{
    if (!pixels || video < 0) return -1;
    for (unsigned poll = 0; poll < FLIP_POLLS; ++poll) {
        OrbisVideoOutFlipStatus status = {0};
        int rc = sceVideoOutGetFlipStatus(video, &status);
        if (rc < 0) return rc;
        if (!status.numFlipPending) {
            if (serial && status.flipArg == serial && !first_flip) {
                first_flip = 1;
                menu_log("first frame flipped", (int)serial);
            }
            uint32_t *fb = pixels + buffer_index * STRIDE;
            for (unsigned i = 0; i < STRIDE; ++i) fb[i] = 0xff18212e;
            text(fb, 80, "OpenProspero Menu", 0xffe8eef5);
            const char *items[] = { "1  Start", "2  Settings", "3  About" };
            for (unsigned item = 0; item < 3; ++item) {
                unsigned y = 210 + item * 80;
                if (item == highlight)
                    for (unsigned row = y - 15; row < y + 40; ++row)
                        for (unsigned x = 64; x < 800; ++x)
                            fb[row * WIDTH + x] = 0xff326cb0;
                text(fb, y, items[item], 0xffe8eef5);
            }
            text(fb, 500, "UP DOWN to move   X to select", 0xffe8eef5);
            if (selected >= 1 && selected <= 3) {
                char line[] = "selected 0";
                line[9] = (char)('0' + selected);
                text(fb, 550, line, 0xff9ce6bc);
            }
            if (error) text(fb, 620, error, 0xffffa060);
            /* Avoid signed overflow even if left running indefinitely. */
            serial = serial == INT64_MAX ? 1 : serial + 1;
            rc = sceVideoOutSubmitFlip(video, buffer_index, ORBIS_VIDEO_OUT_FLIP_VSYNC, serial);
            if (rc < 0) return rc;
            if (serial == 1) menu_log("first frame submitted", 1);
            buffer_index ^= 1;
            return 0;
        }
        sceKernelUsleep(1000);
    }
    return -1; /* At most 100 one-millisecond sleeps; keep the menu loop alive. */
}
