/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis 11.00 /dev/dipsw, the console's configuration switches, as a title
 * reads them (op-gf6.12). Commands and payloads are READ from the 11.00
 * callers; the values are a retail console's, provisional until measured:
 * docs/research/t1-dipsw.md. Records: contracts/orbis/devices.toml.
 */
#ifndef _COMPAT_SCE_DIPSW_H_
#define _COMPAT_SCE_DIPSW_H_

/* Switch n as 0/1 (libSceDipsw sceKernelCheckDipsw, libkernel IsKratos). */
#define SCE_DIPSW_CHECK		0xc0088803UL
/* Development mode, an int (libkernel, Sysmodule and VideoOut copies). */
#define SCE_DIPSW_DEVMODE	0x40048806UL
/* An int the Sysmodule/VideoOut copies compare with 1 (meaning not READ). */
#define SCE_DIPSW_VALUE7	0x40048807UL
/* Two dwords, the caller uses the second; read only in development mode. */
#define SCE_DIPSW_VALUE8	0x40088808UL
#define SCE_DIPSW_VALUE9	0x40088809UL
/* The whole switch bitmap into a user buffer (libSceDipsw module start). */
#define SCE_DIPSW_SWITCHES	0x8010880aUL

#define SCE_DIPSW_COUNT		256	/* switches; libSceDipsw checks n < 0x100 */
#define SCE_DIPSW_BYTES		(SCE_DIPSW_COUNT / 8)

struct sce_dipsw_check_args {
	uint16_t index;		/* in: switch number */
	uint16_t pad;
	uint32_t value;		/* out: 0 or 1 */
};
struct sce_dipsw_value_args {
	uint32_t first;		/* not read by any 11.00 caller */
	uint32_t value;
};
struct sce_dipsw_switches_args {
	uint64_t buf;		/* user address of SCE_DIPSW_BYTES bytes */
	uint64_t size;
};
#include <compat/sce/sce_dipsw_layout.h>

#ifdef _KERNEL
int sce_dipsw_load(void);
void sce_dipsw_unload(void);
#endif
#endif
