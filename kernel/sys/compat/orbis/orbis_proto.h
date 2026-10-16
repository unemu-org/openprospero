/*
 * System call prototypes.
 *
 * DO NOT EDIT-- this file is automatically @generated.
 */

#ifndef _ORBIS_SYSPROTO_H_
#define	_ORBIS_SYSPROTO_H_

#include <sys/types.h>
#include <sys/signal.h>
#include <sys/cpuset.h>
#include <sys/domainset.h>
#include <sys/_ffcounter.h>
#include <sys/_semaphore.h>
#include <sys/ucontext.h>
#include <sys/wait.h>

#include <bsm/audit_kevents.h>

struct proc;

struct thread;

#define	PAD_(t)	(sizeof(syscallarg_t) <= sizeof(t) ? \
		0 : sizeof(syscallarg_t) - sizeof(t))

#if BYTE_ORDER == LITTLE_ENDIAN
#define	PADL_(t)	0
#define	PADR_(t)	PAD_(t)
#else
#define	PADL_(t)	PAD_(t)
#define	PADR_(t)	0
#endif

struct orbis_mmap_args {
	char addr_l_[PADL_(void *)]; void * addr; char addr_r_[PADR_(void *)];
	char len_l_[PADL_(size_t)]; size_t len; char len_r_[PADR_(size_t)];
	char prot_l_[PADL_(int)]; int prot; char prot_r_[PADR_(int)];
	char flags_l_[PADL_(int)]; int flags; char flags_r_[PADR_(int)];
	char fd_l_[PADL_(int)]; int fd; char fd_r_[PADR_(int)];
	char pos_l_[PADL_(off_t)]; off_t pos; char pos_r_[PADR_(off_t)];
};
struct orbis_mdbg_service_args {
	char op_l_[PADL_(int)]; int op; char op_r_[PADR_(int)];
	char arg1_l_[PADL_(const void *)]; const void * arg1; char arg1_r_[PADR_(const void *)];
	char arg2_l_[PADL_(const void *)]; const void * arg2; char arg2_r_[PADR_(const void *)];
};
int	sys_orbis_mmap(struct thread *, struct orbis_mmap_args *);
int	sys_orbis_mdbg_service(struct thread *, struct orbis_mdbg_service_args *);
#define	ORBIS_SYS_AUE_orbis_mmap	AUE_MMAP
#define	ORBIS_SYS_AUE_orbis_mdbg_service	AUE_NULL

#undef PAD_
#undef PADL_
#undef PADR_

#endif /* !_ORBIS_SYSPROTO_H_ */
