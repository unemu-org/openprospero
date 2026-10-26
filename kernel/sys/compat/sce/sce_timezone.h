/*- SPDX-License-Identifier: BSD-2-Clause */
#ifndef _SCE_TIMEZONE_H_
#define _SCE_TIMEZONE_H_

/* READ syscall 636 input and MEASURED 638/639 output prefix. */
struct sce_time_info {
	int64_t transition;
	int32_t standard, daylight;
};
_Static_assert(sizeof(struct sce_time_info) == 16, "Orbis time info");
_Static_assert(__offsetof(struct sce_time_info, daylight) == 12, "DST offset");

/* ASSUMED resource limit, not a measured retail maximum. ShellCore emits
 * at most 300 records; keep room beyond that userspace caller limit. */
#define SCE_TIMEZONE_MAX_RECORDS 1024
struct sce_timezone {
	uint32_t count;
	struct sce_time_info records[];
};
int sce_timezone_validate(const struct sce_timezone *);
int sce_timezone_convert(const struct sce_timezone *, int64_t, int64_t,
    bool, int, int64_t *, struct sce_time_info *, int32_t *);
#endif
