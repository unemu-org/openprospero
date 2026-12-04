/*-
 * SPDX-License-Identifier: BSD-2-Clause
 */
#ifndef _COMPAT_PROSPERO_H_
#define _COMPAT_PROSPERO_H_
#define PROSPERO_SYS_MAXSYSCALL 1024
struct sysentvec;
extern struct sysent prospero_sysent[PROSPERO_SYS_MAXSYSCALL];
extern const char *prospero_syscallnames[PROSPERO_SYS_MAXSYSCALL];
void prospero_sysent_init(void);
void prospero_sysvec_install(const struct sysentvec *);
int prospero_nosys(struct thread *, void *);
#endif
