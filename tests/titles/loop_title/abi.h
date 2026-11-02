/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef LOOP_ABI_H
#define LOOP_ABI_H
/* The installed SDK incorrectly declares these outputs as integers. Rename
 * those declarations while including it, then supply the userspace-read ABI.
 * No SDK modification. Addresses and reasoning are in README.md. */
#define sceKernelAvailableDirectMemorySize loop_sdk_unused_direct_size
#define sceKernelAvailableFlexibleMemorySize loop_sdk_unused_flexible_size
#include <orbis/libkernel.h>
#undef sceKernelAvailableDirectMemorySize
#undef sceKernelAvailableFlexibleMemorySize
int32_t sceKernelAvailableDirectMemorySize(off_t, off_t, size_t, off_t *, size_t *);
int32_t sceKernelAvailableFlexibleMemorySize(size_t *);
typedef int32_t (*LoopConfiguredFlexible)(size_t *);
#define LOOP_POLL_TIMEOUT ((int32_t)0x8002003c)
#define LOOP_SAVE_NOT_FOUND ((int32_t)0x809f0008)
#define LOOP_FILE_NOT_FOUND ((int32_t)0x80020002)
#define LOOP_SAVE_CREATE 4
#endif
