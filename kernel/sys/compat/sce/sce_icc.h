/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_ICC_H_
#define _COMPAT_SCE_ICC_H_

/* READ 11.00 libkernel_sys: inline byte arrays, no embedded pointers.
 * These widths describe transport, not a measured hardware value. */
#define SCE_ICC_POWER_CAUSE             0xc0099902UL
#define SCE_ICC_POWER_BOOT_MESSAGE      0xc1009903UL
#define SCE_ICC_POWER_BOOT_COUNTS       0xc00c9904UL
#define SCE_ICC_POWER_OPERATING_TIME    0xc0109905UL
#define SCE_ICC_POWER_SHUTDOWN_CAUSE     0x40019907UL
#define SCE_ICC_CONFIGURATION_CPU_INFO  0xc0029203UL
#define SCE_ICC_DEVICE_USB_STATE        0x40019c04UL

#ifdef _KERNEL
int sce_icc_load(void);
void sce_icc_unload(void);
bool sce_icc_busy(void);
#endif
#endif
