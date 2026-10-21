/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Orbis semaphores. ABI provenance and provisional policy: t2-sema.md.
 * The ABI has scalar syscall arguments and a uint32 usec pointer; no packed
 * argument structure or user-resident kernel object is accepted.
 */
#ifndef _COMPAT_SCE_SCE_SEMA_H_
#define _COMPAT_SCE_SCE_SEMA_H_
struct sce_sema_owner;
void sce_sema_detach(struct sce_sema_owner *);
#endif
