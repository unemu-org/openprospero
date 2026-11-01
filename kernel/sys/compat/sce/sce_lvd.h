/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_LVD_H_
#define _COMPAT_SCE_LVD_H_

#define SCE_LVD_ATTACH 0xc0286d00UL
#define SCE_LVD_DETACH 0xc0286d01UL
struct sce_lvd_request {
	uint32_t zero, unit, blocksize, blocksize2;
	uint16_t flags, type;
	uint32_t count;
	uint64_t length, descriptor;
};
struct sce_lvd_descriptor {
	uint16_t type;
	uint8_t count, zero[5];
	uint64_t path, offset, length, secondary, reserved1, reserved2;
};
_Static_assert(sizeof(struct sce_lvd_request) == 40, "LVD envelope size");
_Static_assert(__builtin_offsetof(struct sce_lvd_request, unit) == 4,
    "LVD unit offset");
_Static_assert(__builtin_offsetof(struct sce_lvd_request, descriptor) == 32,
    "LVD descriptor offset");
_Static_assert(sizeof(struct sce_lvd_descriptor) == 56, "LVD descriptor size");
_Static_assert(__builtin_offsetof(struct sce_lvd_descriptor, path) == 8,
    "LVD path offset");

#ifdef _KERNEL
/* Orbis 54's private transport: the public envelope is always first.
 * As with dmem, delivery belongs to the driver so faults can roll back. */
struct sce_lvd_io {
	struct sce_lvd_request arg;
	void *user_arg;
	bool delivered;
};
struct thread;
int sce_lvd_user_ioctl(struct thread *, int, void *);
int sce_lvd_load(void);
void sce_lvd_unload(void);
bool sce_lvd_busy(void);
int sce_lvd_release_orphans(struct thread *);
/* Successful lookup pins the entry, without holding the registry lock. */
int sce_lvd_mount_acquire(struct thread *, u_int);
void sce_lvd_mount_release(u_int);
#endif
#endif
