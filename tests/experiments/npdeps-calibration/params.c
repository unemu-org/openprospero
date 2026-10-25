/* SPDX-License-Identifier: BSD-2-Clause
 * Own process blocks, using orbsdk runtime/crt/crt1.c's measured layout.
 * No application libc startup, constructors, cleanup callback or atexit.
 */
#include "params.h"
#define RELRO __attribute__((section(".data.rel.ro")))
_Static_assert(sizeof(struct pp_libc_param) == 0x90, "libc parameter layout");
_Static_assert(sizeof(struct pp_proc_param) == 0x50, "process parameter layout");
/* Same SPC name and old SDK as TMPS10058 suppress the ordinary preload walk. */
__attribute__((visibility("hidden"), used))
const char op_preload_name[17] = "SceSpcPlayerCore";
RELRO static const struct pp_libc_param libc = { 0x90, 12, 1, { 0 } };
RELRO static const struct pp_mem_param mem = { 0x30, { 0 } };
RELRO static const struct pp_fs_param fs = { 0x10, { 0 } };
__attribute__((section(".data.sce_process_param"), aligned(16), used, visibility("hidden")))
const struct pp_proc_param op_preload_param = {
    0x50, 0x4942524f, 3, 0x01000051, op_preload_name, { 0 }, &libc, &mem, &fs
};
