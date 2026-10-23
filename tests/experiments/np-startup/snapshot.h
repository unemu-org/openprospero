/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef OP_NP_SNAPSHOT_H
#define OP_NP_SNAPSHOT_H
#include "../dynlib_common.h"

#define NP_CAP 128
#define NP_MANAGER 0
#define NP_COMMON 1
#define NP_TARGETS 2
struct np_result { long rc; int failed; ps4abi_u64 value; };
struct np_target {
    unsigned matches;
    int handle, ordinal;
    struct np_result info_result[2], member[2], symbol[3];
    struct s04_info_ex info[2];
    unsigned state_valid;
    ps4abi_u32 state;
    ps4abi_u64 backing, heap;
};
struct np_list {
    struct np_result result;
    ps4abi_u64 count;
    int handles[NP_CAP];
    struct np_target target[NP_TARGETS];
};
struct np_snapshot {
    unsigned phase, complete;
    struct np_list list[2];
};
__attribute__((visibility("hidden"))) void np_capture(struct np_snapshot *, unsigned);
#endif
