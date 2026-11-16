/*-
 * SPDX-License-Identifier: BSD-2-Clause
 */
#ifndef _COMPAT_SCE_XI_DYNLIB_H_
#define _COMPAT_SCE_XI_DYNLIB_H_
#include <compat/sce/sce_xi.h>

/* Called under PROC_LOCK; fixed storage, no allocation or user access. Merge
 * equal tags only: an old write must never acquire the FRESH proof by merging. */
static inline void
xi_dynlib_add(struct xi_dynlib_record *r, uint64_t start, uint64_t len,
    uint32_t flags)
{
	struct xi_dynlib_range *v;
	uint64_t end;
	uint32_t i;

	if (r->sequence == 0 || (r->flags & XI_DYNLIB_SEALED) != 0)
		return;
	if (len == 0 || start >= (1ULL << 47) || len > (1ULL << 47) - start ||
	    (flags & ~XI_DYNLIB_FRESH) != 0) {
		r->flags |= XI_DYNLIB_FULL;
		return;
	}
	end = (start + len + 4095) & ~4095ULL;
	start &= ~4095ULL;
	/* Restart after each merge: an insertion can bridge unsorted intervals. */
	for (i = 0; i < r->count;) {
		v = &r->ranges[i];
		if (v->flags == flags && start <= v->end && end >= v->start) {
			if (v->start < start)
				start = v->start;
			if (v->end > end)
				end = v->end;
			*v = r->ranges[--r->count];
			i = 0;
		} else {
			i++;
		}
	}
	if (r->count == XI_DYNLIB_CAPACITY) {
		r->flags |= XI_DYNLIB_FULL;
		return;
	}
	r->ranges[r->count++] = (struct xi_dynlib_range){start, end, flags, 0};
}
#endif
