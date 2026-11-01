/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_UFS_MKFS_H_
#define _COMPAT_SCE_UFS_MKFS_H_
struct vnode;
struct thread;
/* Caller holds an exclusively locked, writable regular vnode and brackets
 * the operation with vn_start_write/vn_finished_write. No global state.
 * The file must already have exactly length bytes. Flushes on success. */
int sce_ufs_mkfs(struct vnode *, uint64_t length, struct thread *);
#endif
