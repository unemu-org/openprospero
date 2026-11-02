/* MEASURED TITLE: t4_dmem_ctx 5-6,9,12-19. SERVICE remains payload-derived
 * (ASSUMED for listed services). 628 errors inherit 477 (ASSUMED).
 * Token windows remain zero until S6; bounds stay relative to capacity. */
#ifndef ORBIS_MEMORY_EXPECT_H
#define ORBIS_MEMORY_EXPECT_H
#include "dmem_select.h"
struct memory_expectation {
    int unit;
    u64 capacity[3];
    int closed_errno[3];
    u64 flexible_total;
    int map_direct2_errno;
};
enum { MEMORY_TITLE, MEMORY_SYSTEM };
static const struct memory_expectation memory_expected[2] = {
    [MEMORY_TITLE] = {1, {0, 0x120000000UL, 0}, {1, 0, 0}, 448UL << 20, 22},
    [MEMORY_SYSTEM] = {0, {768UL << 20, 0, 0}, {0, 0, 0}, 768UL << 20, 22},
};
static inline int memory_profile_matches(int system)
{
    int f;
    i64 unit = sc6(586, -1, 0, 0, 0, 0, 0, &f);
    return !f && unit == memory_expected[system].unit;
}
#endif
