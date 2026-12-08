/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_SCE_TEMPDATA_H_
#define _COMPAT_SCE_SCE_TEMPDATA_H_
#include <sys/module.h>
struct thread;
/* Native open_args ABI and DTrace name; installed only in the Orbis sysvec. */
int sce_tempdata_open(struct thread *, void *);
bool sce_tempdata_busy(void);
int sce_tempdata_load(module_t);
int sce_tempdata_unload(module_t);
struct vnode;
struct cdev;
/* Native devfs completion barrier; the caller must retain a cdev reference. */
void sce_tempdata_devfs_drain(struct cdev *);
/* Jail lookup; return an unlocked vnode plus a device thread reference. */
int sce_tempdata_source(const char *, struct vnode **, struct cdev **, int *);
#endif
