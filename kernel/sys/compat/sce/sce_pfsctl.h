/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_PFSCTL_H_
#define _COMPAT_SCE_PFSCTL_H_
#define SCE_PFS_FORMAT 0x8078910fUL
struct sce_pfs_format {
	uint64_t zero0, length, rounded, zero18, zero20, zero28;
	uint32_t field400, zero34, blocksize, one3c, three40, one44;
	uint8_t key[32], options[8];
	uint64_t path;
};
_Static_assert(sizeof(struct sce_pfs_format) == 120, "format envelope");
_Static_assert(__builtin_offsetof(struct sce_pfs_format, length) == 0x08, "length");
_Static_assert(__builtin_offsetof(struct sce_pfs_format, blocksize) == 0x38, "blocksize");
_Static_assert(__builtin_offsetof(struct sce_pfs_format, key) == 0x48, "key");
_Static_assert(__builtin_offsetof(struct sce_pfs_format, options) == 0x68, "options");
_Static_assert(__builtin_offsetof(struct sce_pfs_format, path) == 0x70, "path");
#ifdef _KERNEL
int sce_pfsctl_load(void);
void sce_pfsctl_unload(void);
bool sce_pfsctl_busy(void);
#endif
#endif
