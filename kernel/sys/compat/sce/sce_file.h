/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Regular-file ioctl ABI; docs/research/s29-savedata-backend.md.
 */
#ifndef _COMPAT_SCE_SCE_FILE_H_
#define _COMPAT_SCE_SCE_FILE_H_

#define SCE_FILE_ALLOCATE 0xc02066a1U
#define SCE_FILE_ALLOCATE_FLAG 0x80

struct sce_file_allocate_args {
	uint64_t length;
	uint64_t reserved;
	int64_t flags;		/* READ: 0 or 0x80 (ShellCore 0xb28aa) */
	int64_t sentinel2;
};
_Static_assert(sizeof(struct sce_file_allocate_args) == 32, "file allocate ABI");
_Static_assert(__builtin_offsetof(struct sce_file_allocate_args, reserved) == 8,
    "file allocate reserved");
_Static_assert(__builtin_offsetof(struct sce_file_allocate_args, flags) == 16,
    "file allocate flags");
_Static_assert(__builtin_offsetof(struct sce_file_allocate_args, sentinel2) == 24,
    "file allocate sentinel2");

#ifdef _KERNEL
struct thread;
int sce_file_allocate(struct thread *, int, void *);
#endif
#endif
