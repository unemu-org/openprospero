/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_SCE_CPUSET_H_
#define _COMPAT_SCE_SCE_CPUSET_H_

struct thread;
int sce_cpuset_exec(struct thread *, uintptr_t);

#endif
