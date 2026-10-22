/*- SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_SCANIN_H_
#define _COMPAT_SCE_SCANIN_H_

#define SCE_SCANIN_REGISTER   0x80a89e04UL
#define SCE_SCANIN_UNREGISTER 0x80049e05UL
#define SCE_SCANIN_INITIALIZE 0xc0209e06UL
#define SCE_SCANIN_CONTROL    0xc0209e07UL

/* READ SceSysAvControl 11.00 0x40e370; no driver byte fixtures. */
struct sce_scanin_buffers {
	uint64_t primary[8], secondary[8];
	uint64_t token;
	uint32_t len, align, width, height, pitch, width_duplicate, zero, checksum;
};
struct sce_scanin_control {
	uint32_t word[8];
};
#include <compat/sce/sce_scanin_layout.h>

#ifdef _KERNEL
struct sce_proc;
int sce_scanin_load(void);
void sce_scanin_unload(void);
bool sce_scanin_busy(void);
void sce_scanin_detach(struct sce_proc *owner);
#endif
#endif
