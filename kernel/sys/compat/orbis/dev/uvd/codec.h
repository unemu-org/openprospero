/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * READ 11.00 userspace ABI; ASSUMED policy: t2-uvd-vce-boot.md.
 */
#ifndef _ORBIS_CODEC_H_
#define _ORBIS_CODEC_H_
#define ORBIS_UVD_VERSION 0x4004830bUL
#define ORBIS_UVD_BASE 0x4008830cUL
#define ORBIS_UVD_START 0x20008301UL
#define ORBIS_UVD_STOP 0x20008302UL
#define ORBIS_VCE_VERSION 0xc0048406UL
#define ORBIS_VCE_CONFIG 0x80488401UL
#define ORBIS_VCE_EVENT 0xc0188402UL
#define ORBIS_VCE_UNEVENT 0x80048404UL
#define ORBIS_VCE_STOP 0x80048405UL
#define ORBIS_VCE_SCANIN 0xc0608407UL
#define ORBIS_DCE_SCANIN 0xc020820eUL
#define ORBIS_UVD_HEAP 0x1000000000ULL
struct orbis_vce_config { uint64_t address; uint32_t word[16]; };
struct orbis_vce_event {
	uint64_t reserved;
	uint32_t selector, pad;
	int32_t handle;
	uint32_t pad1;
};
struct orbis_codec_scanin {
	uint64_t token, reserved[2];
	uint32_t size, pad;
};
_Static_assert(sizeof(struct orbis_vce_config) == 72, "VCE config");
_Static_assert(sizeof(struct orbis_vce_event) == 24, "VCE event");
_Static_assert(sizeof(struct orbis_codec_scanin) == 32, "DCE scanin");
#ifdef _KERNEL
struct thread;
struct orbis_codec_file {
	struct sce_aspace *owner;
	unsigned kind;
	uint32_t ajm_modules;
	bool active, event;
};
int orbis_codec_load(void);
void orbis_codec_unload(void);
bool orbis_codec_busy(void);
int orbis_uvd_ioctl(struct orbis_codec_file *, u_long, void *);
int orbis_vce_ioctl(struct orbis_codec_file *, u_long, void *, struct thread *);
int orbis_ajm_ioctl(struct orbis_codec_file *, u_long, void *);
int orbis_codec_scanin(struct thread *, struct orbis_codec_scanin *);
#endif
#endif
