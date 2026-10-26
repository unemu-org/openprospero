/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_SSHOT_H_
#define _COMPAT_SCE_SSHOT_H_
int sce_sshot_load(void);
void sce_sshot_unload(void);
bool sce_sshot_busy(void);
#endif
