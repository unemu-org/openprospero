/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef OP_DYNLIB599_SNAPSHOT_H
#define OP_DYNLIB599_SNAPSHOT_H
#include "../dynlib_common.h"
#define D599_CAP 128
#define D599_TARGETS 3
enum { D599_RANDOM, D599_RTC, D599_KERNEL };
enum { D599_UNKNOWN, D599_NO, D599_YES };
enum { D599_OTHER, D599_PROVIDER, D599_RESOLVER, D599_UNAVAILABLE };
struct d599_result { long rc; int failed; ps4abi_u64 value; };
struct d599_target {
    unsigned matches, loaded, binding, slot_valid;
    int handle;
    struct s04_info_ex info[2];
    struct d599_result info_result[2], member[2], symbol;
    ps4abi_u64 plt, slot, value, initial;
    unsigned index;
};
struct d599_snapshot {
    unsigned complete;
    struct d599_result list;
    ps4abi_u64 count;
    int handles[D599_CAP];
    struct d599_target target[D599_TARGETS];
};
void d599_capture(struct d599_snapshot *);
#endif
