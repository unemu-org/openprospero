/* Follow libkernel's selected-container route; allocation bounds are (0, capacity).
 * Selection is observed here, never inferred from a fixture's launch mode. */
#ifndef ORBIS_DMEM_SELECT_H
#define ORBIS_DMEM_SELECT_H
#include "sce_test.h"
struct dmem_selection { int unit; u64 capacity; };
static inline i64 dmem_open_unit(int unit, int *f)
{
    char path[] = "/dev/dmem0";
    if (unit < 0 || unit > 2) { *f = 1; return -1; }
    path[9] += unit;
    return sc6(5, (i64)path, 2, 0, 0, 0, 0, f);
}
static inline i64 dmem_select(struct dmem_selection *selected, int *f)
{
    *selected = (struct dmem_selection){0, 0};
    i64 unit = sc6(586, -1, 0, 0, 0, 0, 0, f);
    if (*f || unit < 0 || unit > 2) { *f = 1; return -1; }
    selected->unit = unit;
    i64 fd = dmem_open_unit(unit, f);
    if (*f) return -1;
    selected->capacity = 0;
    sc6(54, fd, 0x4008800aUL, (i64)&selected->capacity, 0, 0, 0, f);
    if (*f) {
        int ignored;
        sc6(6, fd, 0, 0, 0, 0, 0, &ignored);
        return -1;
    }
    return fd;
}
#endif
