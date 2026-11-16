/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis __sysctl read namespace. See docs/research/m3-sysctl-sony.md.
 */
#ifndef _COMPAT_SCE_SCE_SYSCTL_H_
#define	_COMPAT_SCE_SCE_SYSCTL_H_

#define	SCE_APPINFO_SIZE		0x48
#define	SCE_KERN_PROC_APPINFO	35
#define	SCE_KERN_PROC_SDK_VERSION 36
#define	SCE_KERN_PROC_41		41
#define	SCE_SDK_VERSION		0x11008001
/* Adapter-private name2oid result, NOT a measured Sony MIB number. */
#define	SCE_KERN_SDK_VERSION	0x53434501
/* machdep.idps (op-gf6.5): adapter-private MIB number as above, 16 bytes. */
#define	SCE_MACHDEP_IDPS	0x53434502
#define	SCE_MACHDEP_IDPS_SIZE	16
/* MEASURED PS4 11.00, t2_openpsid_readonly.expected. */
#define SCE_MACHDEP_OPENPSID_SYS 1075
#define SCE_MACHDEP_OPENPSID 1076
#define SCE_OPENPSID_SIZE 16
/* kern.rng_pseudo (op-mol.4): adapter-private MIB number as above. Every
 * 11.00 caller READ asks for 64 bytes; a read returns at most this many. */
#define	SCE_KERN_RNG_PSEUDO	0x53434503
#define	SCE_KERN_RNG_PSEUDO_SIZE	64
/* op-mol.45: adapter-private numbers, NOT measured Sony MIBs. Four-byte
 * normal-boot zero values are ASSUMED until the read-only probe runs. */
#define	SCE_KERN_BACKUP_RESTORE_MODE	0x53434504
#define	SCE_KERN_INIT_SAFE_MODE		0x53434505
#define	SCE_MACHDEP_CURR_MANUMODE	0x53434506

/* ICC adapter-private OIDs: READ thermal wrapper requires four components. */
#define SCE_MACHDEP_ICC_THERMAL 0x53434507
#define SCE_MACHDEP_ICC_ERR_LOG 0x53434508

/* ASSUMED adapter-private numeric leaf; no native vm.budgets registration. */
#define SCE_VM_MLOCK_TOTAL 0x53434509
#define SCE_VM_MLOCK_AVAIL 0x5343450a

/* Adapter-private name2oid result, NOT a Sony MIB number. */
#define SCE_KERN_SCHED_CPUSETSIZE 0x5343450b

/* M2t-3: adapter-private routing, NOT measured Sony numeric MIBs.
 * orbdata@f35563c2bf5f:measured/ps4/libkernel/kernel.json records name-based
 * calls only. These two-component results report 8 BYTES of MIB, not leaf
 * numbers or a measured Sony MIB length. Never register in the native tree. */
#define SCE_KERN_PROC_PTC 0x5343450c
#define SCE_MACHDEP_TSC_FREQ 0x5343450d

#endif /* !_COMPAT_SCE_SCE_SYSCTL_H_ */
