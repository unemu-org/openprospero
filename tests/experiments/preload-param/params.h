/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef OP_PRELOAD_PARAMS_H
#define OP_PRELOAD_PARAMS_H
struct pp_libc_param { unsigned long size; unsigned count, version; const void *slot[16]; };
struct pp_mem_param { unsigned long size; const void *slot[5]; };
struct pp_fs_param { unsigned long size; const void *slot[1]; };
struct pp_proc_param {
    unsigned long size;
    unsigned magic, version;
    unsigned long sdk;
    const char *name;
    const void *thread[3];
    const struct pp_libc_param *libc;
    const struct pp_mem_param *mem;
    const struct pp_fs_param *fs;
};
extern const struct pp_proc_param op_preload_param;
extern const char op_preload_name[17];
#endif
