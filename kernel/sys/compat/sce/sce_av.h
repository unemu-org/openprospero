/*- SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_AV_H_
#define _COMPAT_SCE_AV_H_

/* READ request ABI, MEASURED topology, MEASURED no-sink replies:
 * docs/research/t2-av-devices.md. No HDCP/CEC emulation. */
#define SCE_HDMI_GET_STATE	0xc0088d0cUL
#define SCE_HDMI_GET_CONFIG	0xc0108d10UL
#define SCE_HDMI_GET_DP_STATE	0xc0108d1aUL
#define SCE_HDMI_NO_SINK		((int32_t)0x80370009U)
#define SCE_HDMI_GET_EDID		0xc0108d1bUL

struct sce_av_pointer {
	uint64_t address;
};
struct sce_av_pair {
	uint64_t first;
	uint64_t second;
};
struct sce_av_event {
	uint32_t system;
	uint32_t event;
	uint64_t payload;
	uint8_t reserved[32];
};
#include <compat/sce/sce_av_layout.h>

#ifdef _KERNEL
int sce_av_load(void);
void sce_av_unload(void);
bool sce_av_busy(void);
#endif
#endif
