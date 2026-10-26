/*- SPDX-License-Identifier: BSD-2-Clause
 * Userspace supplies transition records through 636. No file/calendar parser.
 * Evidence and explicitly ASSUMED policies: t3-service-syscalls.md.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/stdint.h>
#include <compat/sce/sce_timezone.h>

int
sce_timezone_validate(const struct sce_timezone *z)
{
	int32_t total, min_total = INT32_MAX, max_total = INT32_MIN;
	int32_t min_standard = INT32_MAX, max_standard = INT32_MIN, unused;
	int64_t local;
	uint32_t i;

	if (z->count == 0 || z->count > SCE_TIMEZONE_MAX_RECORDS)
		return (EINVAL);
	for (i = 0; i < z->count; i++) {
		const struct sce_time_info *r = &z->records[i];
		if (i != 0 && r->transition <= z->records[i - 1].transition)
			return (EINVAL);
		if (__builtin_add_overflow(r->standard, r->daylight, &total) ||
		    (i != 0 && __builtin_add_overflow(r->transition,
		    (int64_t)total, &local)))
			return (EOVERFLOW);
		min_total = MIN(min_total, total);
		max_total = MAX(max_total, total);
		min_standard = MIN(min_standard, r->standard);
		max_standard = MAX(max_standard, r->standard);
	}
	/* Every current/historical pair must fit the separate 32-bit word. */
	if (__builtin_sub_overflow(max_total, min_standard, &unused) ||
	    __builtin_sub_overflow(min_total, max_standard, &unused))
		return (EOVERFLOW);
	return (0);
}

/* First record is the baseline, also for times before its transition.
 * Local gaps use the preceding rule; folds choose the later record (ASSUMED).
 * The baseline has no local boundary (including an INT64_MIN sentinel).
 * Validation has checked every later transition + total before publication.
 */
static const struct sce_time_info *
tz_lookup(const struct sce_timezone *z, int64_t seconds, bool local)
{
	const struct sce_time_info *r = &z->records[0];
	uint32_t i;
	int64_t at;

	for (i = 1; i < z->count; i++) {
		at = z->records[i].transition;
		if (local)
			at += (int64_t)z->records[i].standard + z->records[i].daylight;
		if (at <= seconds)
			r = &z->records[i];
	}
	return (r);
}

int
sce_timezone_convert(const struct sce_timezone *z, int64_t now, int64_t input,
    bool reverse, int hint, int64_t *converted, struct sce_time_info *info,
    int32_t *offset)
{
	const struct sce_time_info *r, *current;
	int64_t correction, separate;

	if (reverse && (hint < -1 || hint > 1))
		return (EINVAL); /* ASSUMED rejection of unmeasured hints. */
	/* All measured hints (-1/0/1) give the same converted value. */
	r = tz_lookup(z, input, reverse);
	correction = (int64_t)r->standard + r->daylight;
	if (__builtin_add_overflow(input, reverse ? -correction : correction,
	    converted))
		return (EOVERFLOW);
	*info = *tz_lookup(z, reverse ? *converted : input, false);
	current = tz_lookup(z, now, false);
	/* ASSUMED generalization of the saved zone-37 record: the 638 word
	 * is the current total; 639 reports its difference from the resulting
	 * record's standard field. It is NOT simply historical daylight:
	 * winter 2024 has both fields zero but returns the separate word 3600.
	 * Preserve supplied history verbatim, including its unusual base fields.
	 */
	separate = (int64_t)current->standard + current->daylight;
	if (reverse)
		separate -= info->standard;
	if (separate < INT32_MIN || separate > INT32_MAX)
		return (EOVERFLOW);
	*offset = (int32_t)separate;
	return (0);
}
