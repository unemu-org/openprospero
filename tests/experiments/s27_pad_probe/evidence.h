/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef S27_EVIDENCE_H
#define S27_EVIDENCE_H
#include <stddef.h>
#include <string.h>
enum { S27_CAP = 512, S27_GUARD = 32 };
struct guarded { _Alignas(16) unsigned char pre[S27_GUARD], data[S27_CAP], post[S27_GUARD]; };
static inline void guard_fill(struct guarded *g, unsigned fill)
{
    memset(g->pre, 0xd3, sizeof g->pre);
    memset(g->data, (int)fill, sizeof g->data);
    memset(g->post, 0x7b, sizeof g->post);
}
static inline int guard_ok(const struct guarded *g, size_t logical, unsigned fill)
{
    if (logical > S27_CAP) return 0;
    for (size_t i = 0; i < S27_GUARD; ++i)
        if (g->pre[i] != 0xd3 || g->post[i] != 0x7b) return 0;
    for (size_t i = logical; i < S27_CAP; ++i)
        if (g->data[i] != fill) return 0;
    return 1;
}
#endif
