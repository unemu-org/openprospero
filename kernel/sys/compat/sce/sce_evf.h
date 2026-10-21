/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Orbis event flags. ABI provenance and provisional policy: m3-evf.md.
 * The ABI has scalar syscall arguments, uint64 result bits and uint32 usec;
 * no packed argument structure or user-resident kernel object is accepted.
 */
#ifndef _COMPAT_SCE_SCE_EVF_H_
#define _COMPAT_SCE_SCE_EVF_H_
struct sce_evf_owner;
void sce_evf_detach(struct sce_evf_owner *);
#endif
