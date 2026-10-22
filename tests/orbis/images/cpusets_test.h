/* SPDX-License-Identifier: BSD-2-Clause */
#include "sce_test.h"

static inline void zero_mask(u64 *mask)
{
    volatile u64 *p = mask;
    for (int i = 0; i < 16; i++) p[i] = 0;
}
static inline int same_mask(const u64 *a, const u64 *b)
{
    for (int i = 0; i < 16; i++) if (a[i] != b[i]) return 0;
    return 1;
}
static inline int get_mask(int level, int which, i64 id, u64 *mask)
{
    int f;
    zero_mask(mask);
    i64 r = sc6(487, level, which, id, 128, (i64)mask, 0, &f);
    return !f && r == 0;
}
static inline int get_id(int level, int which, i64 id, int *set)
{
    int f;
    *set = -1;
    i64 r = sc6(486, level, which, id, (i64)set, 0, 0, &f);
    return !f && r == 0 && *set >= 0;
}
static inline int set_mask(int level, int which, i64 id, int size, const u64 *mask)
{
    int f;
    i64 r = sc6(488, level, which, id, size, (i64)mask, 0, &f);
    return !f && r == 0;
}
static inline i64 number(const char *s)
{
    i64 n = 0;
    while (*s >= '0' && *s <= '9') n = n * 10 + *s++ - '0';
    return n;
}
static inline char *decimal(char *end, i64 n)
{
    *--end = 0;
    do { *--end = '0' + n % 10; n /= 10; } while (n);
    return end;
}
