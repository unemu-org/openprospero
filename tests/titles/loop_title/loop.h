/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef LOOP_TITLE_H
#define LOOP_TITLE_H
#include <stddef.h>
#include <stdint.h>

enum { LOOP_SECONDS = 90, LOOP_HZ = 60, AUDIO_FRAMES = 256,
       DIRECT_BYTES = 2 * 1024 * 1024, FLEX_BYTES = 8 * 1024 * 1024,
       PAGE_BYTES = 4096, LOG_BYTES = 512 };
#define SECOND_US UINT64_C(1000000)
/* Title-local diagnostic, never presented as a Sony API error. */
#define LOOP_LOCAL_ERROR (-1)

typedef struct { const char *name; uint64_t value; } LoopField;
typedef struct { int last, error; unsigned calls, failures; } LoopResult;
void loop_record(LoopResult *result, int rc, int failed);
void loop_format_second(char *out, size_t size, unsigned second, const char *name,
    const LoopResult *result, const LoopField *fields, unsigned count);
void loop_report(unsigned second, const char *name, const LoopResult *result,
    const LoopField *fields, unsigned count);
void loop_call(const char *name, int rc);
void loop_sine(int16_t *stereo, unsigned frames, unsigned *phase);
uint64_t loop_deadline(uint64_t frame);
int loop_save(int32_t user, uint64_t *old, uint64_t *next);
#endif
