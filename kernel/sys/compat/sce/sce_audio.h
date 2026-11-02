/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_SCE_AUDIO_H_
#define _COMPAT_SCE_SCE_AUDIO_H_

/* READ orbis_audiod.elf@11.00 +0x14d71, +0x15156..+0x152c8.
 * Callsite envelopes only; the retail driver semantics are unknown. */
#define SCE_AUDIO_UPDATE_TICK_PARAMS 0xc004505cU
#define SCE_AUDIO_SETCONTROL 0x80085062U

#ifdef _KERNEL
struct thread;
int sce_audio_load(void);
void sce_audio_unload(void);
void sce_audio_ioctl_result(struct thread *, uint32_t, int);
#endif
#endif
