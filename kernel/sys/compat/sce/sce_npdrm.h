/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_NPDRM_H_
#define _COMPAT_SCE_NPDRM_H_

/* READ: ShellCore 11.00 +0xd15830; signed operation result, not flags. */
#define SCE_NPDRM_EMPTY_QUERY 0xc0044e05UL

#ifdef _KERNEL
int sce_npdrm_load(void);
void sce_npdrm_unload(void);
bool sce_npdrm_busy(void);
#endif
#endif
