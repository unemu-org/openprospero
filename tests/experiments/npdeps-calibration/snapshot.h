/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef OP_PRELOAD_SNAPSHOT_H
#define OP_PRELOAD_SNAPSHOT_H
#include "../dynlib_common.h"
#define PP_CAP 128
#define PP_TARGETS 8
enum { PP_UNKNOWN, PP_NO, PP_YES };
enum { PP_OTHER, PP_PROVIDER, PP_RESOLVER, PP_UNAVAILABLE };
struct pp_target {
    unsigned matches, loaded, binding;
    struct s04_info_ex info;
};
struct pp_snapshot {
    unsigned complete, census_complete, count, proc_ok, name_ok;
    int proc_failed;
    char names[PP_CAP][256];
    struct pp_target targets[PP_TARGETS];
    struct pp_target nputility;
};
extern const char *const pp_targets[PP_TARGETS];
void pp_capture(struct pp_snapshot *s);
int pp_name(const char *name);
#endif
