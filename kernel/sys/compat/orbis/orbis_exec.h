/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_ORBIS_ORBIS_EXEC_H_
#define _COMPAT_ORBIS_ORBIS_EXEC_H_

/* Public FreeBSD amd64 LP64 exec ABI, independent of host MAXPAGESIZES.
 * The third slot is zero, as in orbis_copyout_auxargs on amd64. */
#define ORBIS_EXEC_PAGESIZES 3
#define ORBIS_EXEC_CANARY_SIZE 64

#endif
