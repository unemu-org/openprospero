/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Pure XI v5 gate and native-policy classification; no process state.
 */
#ifndef _COMPAT_SCE_SCE_XI_DECODE_H_
#define _COMPAT_SCE_SCE_XI_DECODE_H_

#include <sys/types.h>
#include <sys/errno.h>

enum sce_xi_class {
	SCE_XI_GUEST,
	SCE_XI_CTL,
	SCE_XI_NATIVE,
	SCE_XI_NATIVE_INDIRECT,
	SCE_XI_REFUSED,
	SCE_XI_NOSYS
};

struct sce_xi_decoded {
	enum sce_xi_class class;
	uint32_t code;
	int error;
	uint32_t reason;
};

enum sce_xi_native_class {
	SCE_XI_ALLOW,
	SCE_XI_PLACE,
	SCE_XI_CHECK_VA,
	SCE_XI_SIGNAL,
	SCE_XI_NATIVE_REFUSED
};

struct sce_xi_native_decoded {
	enum sce_xi_native_class class;
	int error;
	uint32_t reason;
	uint64_t start;
	uint64_t end;
};

struct sce_xi_decoded sce_xi_decode(uint64_t, bool, bool, u_int);
/* PLACE returns the rewritten hint in start; CHECK_VA returns the page range.
 * Zero-length CHECK_VA passes through to the native call's own validation. */
struct sce_xi_native_decoded sce_xi_native_decode(u_int, const uint64_t[6]);
bool sce_xi_va_conflict(uint64_t, uint64_t);

#endif
