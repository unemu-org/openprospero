/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Process identity of Sony processes (authinfo, process type), op-gf6.5.
 * Chapter 08 "Permissions"; design, evidence and assumptions:
 * docs/research/m3-authinfo.md. The values come only from
 * runtime/policies/authinfo.toml (generated sce_authinfo_policy.h).
 */
#ifndef _COMPAT_SCE_SCE_AUTHINFO_H_
#define	_COMPAT_SCE_SCE_AUTHINFO_H_

#define	SCE_AUTHINFO_SIZE	0x88
#define	SCE_IDPS_SIZE		16

/*
 * What 587/607 copy out (S16; 607 file-profile policy: t2-fs-sandbox-type.md):
 * libkernel 11.00's predicates clear 0x88 bytes, read authid at +0 and
 * caps[0]/caps[1] and attrs[0]/attrs[2] in these arrays. A PS4 11.00 title
 * gets exactly 0x88 bytes with +0x48..+0x87 zero (MEASURED,
 * tests/experiments/m3_authinfo.app.expected).
 */
struct sce_authinfo {
	uint64_t	authid;
	uint64_t	caps[4];
	uint64_t	attrs[4];
	uint8_t		unknown[0x40];
};

/* One entry of the policy table (path NULL: the default profile). */
struct sce_authinfo_policy {
	const char	*path;
	uint64_t	authid;
	uint64_t	caps[4];
	uint64_t	attrs[4];
	int		ptype;
	uint32_t	proc_type_flags;	/* 612 flag word (op-mol.8) */
};

#ifdef _KERNEL
struct sce_proc;
struct thread;
struct vnode;

/* imgact_sce, with sp->lock held exclusively and vp unlocked. */
void	sce_authinfo_exec(struct thread *td, struct sce_proc *sp,
	    struct vnode *vp);
/* 612: the calling Sony process's flag word, from its profile. */
int	sce_authinfo_proc_type_flags(struct thread *td, uint32_t *flagsp);
#endif

#include <compat/sce/sce_authinfo_layout.h>

#endif /* !_COMPAT_SCE_SCE_AUTHINFO_H_ */
