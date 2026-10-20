/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis __sysctl read namespace. See docs/research/m3-sysctl-sony.md.
 */
#ifndef _COMPAT_SCE_SCE_SYSCTL_H_
#define	_COMPAT_SCE_SCE_SYSCTL_H_

#define	SCE_APPINFO_SIZE		0x48
#define	SCE_KERN_PROC_APPINFO	35
#define	SCE_KERN_PROC_41		41
#define	SCE_SDK_VERSION		0x11008001
/* Adapter-private name2oid result, NOT a measured Sony MIB number. */
#define	SCE_KERN_SDK_VERSION	0x53434501
/* machdep.idps (op-gf6.5): adapter-private MIB number as above, 16 bytes. */
#define	SCE_MACHDEP_IDPS	0x53434502
#define	SCE_MACHDEP_IDPS_SIZE	16

#endif /* !_COMPAT_SCE_SCE_SYSCTL_H_ */
