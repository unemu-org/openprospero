/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_HMD_H_
#define _COMPAT_SCE_HMD_H_
#define SCE_HMD_STATUS_SIZE 0x4000
struct file;
int sce_hmd_load(void);
void sce_hmd_unload(void);
bool sce_hmd_busy(void);
bool sce_hmd_device(struct file *);
#endif
