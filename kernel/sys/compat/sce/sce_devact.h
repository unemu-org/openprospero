/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_DEVACT_H_
#define _COMPAT_SCE_DEVACT_H_

/* READ ShellCore 11.00 +0xb288b8: OUT 16 inline bytes, no path/pointers.
 * +0 entire u32 != 0: IsExpired2 short-circuits; +12 entire u32 == 0.
 * MEASURED consumed words; unconsumed +4/+8 zeroed. No flag mask, sign
 * test, or assigned time/identity meaning. docs/research/t2-devact.md. */
#define SCE_DEVACT_NOT_EXPIRED 0x40105303UL
#define SCE_DEVACT_QUERY_SIZE 16

#ifdef _KERNEL
int sce_devact_load(void);
void sce_devact_unload(void);
bool sce_devact_busy(void);
#endif
#endif
