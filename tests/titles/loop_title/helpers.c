/* SPDX-License-Identifier: BSD-2-Clause */
#include "loop.h"
#include <orbis/libkernel.h>

typedef struct { char *out; size_t size, used; } Text;
static void append(Text *t, const char *s)
{
    while (*s && t->used + 1 < t->size) t->out[t->used++] = *s++;
    if (t->size) t->out[t->used] = 0;
}
static void number(Text *t, uint64_t n, unsigned base, unsigned width)
{
    char digits[21];
    unsigned count = 0;
    do { digits[count++] = "0123456789abcdef"[n % base]; n /= base; } while (n);
    while (count < width) digits[count++] = '0';
    while (count) { char c[2] = { digits[--count], 0 }; append(t, c); }
}
void loop_record(LoopResult *r, int rc, int failed)
{
    ++r->calls; r->last = rc;
    if (failed) { ++r->failures; r->error = rc; }
}
void loop_format_second(char *out, size_t size, unsigned second, const char *name,
    const LoopResult *r, const LoopField *fields, unsigned count)
{
    Text t = { out, size, 0 };
    if (size) out[0] = 0;
    append(&t, "loop: second="); number(&t, second, 10, 0);
    append(&t, " "); append(&t, name);
    append(&t, " rc=0x"); number(&t, (uint32_t)r->last, 16, 8);
    append(&t, " calls="); number(&t, r->calls, 10, 0);
    append(&t, " failures="); number(&t, r->failures, 10, 0);
    append(&t, " error=0x"); number(&t, (uint32_t)r->error, 16, 8);
    for (unsigned i = 0; i < count; ++i) {
        append(&t, " "); append(&t, fields[i].name); append(&t, "=0x");
        number(&t, fields[i].value, 16, 16);
    }
    append(&t, "\n");
}
void loop_report(unsigned second, const char *name, const LoopResult *r,
    const LoopField *fields, unsigned count)
{
    char line[LOG_BYTES];
    loop_format_second(line, sizeof(line), second, name, r, fields, count);
    (void)sceKernelDebugOutText(0, line);
}
void loop_call(const char *name, int rc)
{
    LoopResult r = {0};
    loop_record(&r, rc, rc < 0);
    loop_report(0, name, &r, 0, 0);
}
uint64_t loop_deadline(uint64_t frame) { return frame * SECOND_US / LOOP_HZ; }

/* A 1 kHz sine at 48 kHz, amplitude 4096. Quarter-wave samples rounded to
 * nearest integer; no libm, heap, floating drift or discontinuity at block edges. */
void loop_sine(int16_t *stereo, unsigned frames, unsigned *phase)
{
    static const int16_t quarter[13] = {
        0, 535, 1060, 1567, 2048, 2493, 2896, 3250, 3547, 3784, 3956, 4061, 4096
    };
    unsigned p = *phase % 48;
    for (unsigned i = 0; i < frames; ++i) {
        unsigned q = p < 24 ? p : p - 24;
        int16_t v = quarter[q <= 12 ? q : 24 - q];
        if (p >= 24) v = (int16_t)-v;
        stereo[2 * i] = stereo[2 * i + 1] = v;
        p = (p + 1) % 48;
    }
    *phase = p;
}
