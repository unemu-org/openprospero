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

struct orbis_test_args {
	char a_l_[PADL_(int)]; int a; char a_r_[PADR_(int)];
	char s_l_[PADL_(const char *)]; const char * s; char s_r_[PADR_(const char *)];
	char c_l_[PADL_(uint64_t)]; uint64_t c; char c_r_[PADR_(uint64_t)];
};
int	sys_orbis_test(struct thread *, struct orbis_test_args *);
#define	ORBIS_SYS_AUE_orbis_test	AUE_NULL

#undef PAD_
#undef PADL_
#undef PADR_

#endif /* !_ORBIS_SYSPROTO_H_ */
