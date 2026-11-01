/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_RNG_H_
#define _COMPAT_SCE_RNG_H_

/* READ 11.00 userspace: OUT, 68 inline bytes; +0 is a result (zero means
 * success), +4..+67 are random. No input length or nested pointer.
 * docs/research/s28-dev-rng.md records callers and ASSUMED policies. */
#define SCE_RNG_GET_RANDOM 0x40445302UL
#define SCE_RNG_BYTES 64
struct sce_rng_reply {
	int32_t status;
	uint8_t bytes[SCE_RNG_BYTES];
};
_Static_assert(sizeof(struct sce_rng_reply) == 68, "rng reply size");
_Static_assert(__builtin_offsetof(struct sce_rng_reply, bytes) == 4,
    "rng bytes offset");

#ifdef _KERNEL
int sce_rng_load(void);
void sce_rng_unload(void);
bool sce_rng_busy(void);
#endif
#endif
