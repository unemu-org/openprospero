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

/* READ: exact boot-queue identities, t2-av-control.md. */
#define SCE_AV_ENABLE_CRTC	0xc0089a01UL
#define SCE_AV_BLANK	0xc0089a02UL
#define SCE_AV_ENABLE_DATA_REQ	0xc0089a03UL
#define SCE_AV_SET_DBUFF	0xc0089a04UL
#define SCE_AV_MASTER_UPDATE_LOCK	0xc0089a05UL
#define SCE_AV_ENABLE_DCFE_CLOCK	0xc0089a06UL
#define SCE_AV_SET_TIMING	0xc0189a07UL
#define SCE_AV_ENABLE_PREFETCH	0xc0089a08UL
#define SCE_AV_CANCEL_VGA	0x20009a0aUL
#define SCE_AV_PLL_SET_APLL	0xc0049a0cUL
#define SCE_AV_PLL_SET_PPLL	0xc0109a0dUL
#define SCE_AV_PLL_SET_DISPCLK	0xc0109a0eUL
#define SCE_AV_DP_ON	0xc0189a0fUL
#define SCE_AV_DP_OFF	0xc0189a10UL
#define SCE_AV_DP_SET_MSA	0xc0109a11UL
#define SCE_AV_MPCT_SETUP	0x20009a12UL
#define SCE_AV_FMT_PIXEL_ENCODING	0xc0089a13UL
#define SCE_AV_FMT_SPATIAL_DITHER	0xc0109a16UL
#define SCE_AV_FMT_CLAMP	0xc0109a19UL
#define SCE_AV_FMT_ENABLE_TRUNC	0xc0089a1aUL
#define SCE_AV_FMT_DISABLE_TRUNC	0xc0049a1bUL
#define SCE_AV_FMT_SET_SRC	0xc0089a1cUL
#define SCE_AV_BLND_ENABLE_PTI	0xc0089a1eUL
#define SCE_AV_UPDATE_VMODE_PARAMS	0xc0609a23UL
#define SCE_AV_NOTIFY_HDMI_CONNECT_STATE	0xc0049a24UL
#define SCE_AV_UPDATE_HDMI_CONNECT_STATE_BY_SETMODE	0x20009a25UL
#define SCE_AV_BLND_DMIF_CLEAR_UF_INT	0xc0049a27UL
#define SCE_AV_PRE_BLANK	0xc0089a28UL
#define SCE_AV_CHECK_READY_FLAG	0xc0089a29UL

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
