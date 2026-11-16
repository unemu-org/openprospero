/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * XI terminal exec adapter. Private kernel interfaces, never wire fields.
 */
#ifndef _COMPAT_SCE_SCE_XI_EXEC_H_
#define _COMPAT_SCE_SCE_XI_EXEC_H_

struct image_params;
struct thread;
struct vnode;
struct proc;

/* Selection owns a translator vnode reference until the loader releases it.
 * Mode and start flags are one configuration snapshot, taken before commit. */
struct sce_xi_exec_selection {
	struct vnode *translator;
	uint32_t start_flags;
	bool selected;
};

#if defined(SCE_HOST_AMD64) || defined(SCE_HOST_ARM64)
int sce_xi_exec_select_image(struct image_params *, struct sce_xi_exec_selection *);
int sce_xi_execve(struct thread *, void *);
void sce_xi_exec_proc_exit(struct proc *);
void sce_xi_exec_commit(struct thread *); /* sv_onexec_old, before old state dies */
bool sce_xi_exec_replaced(struct thread *, int); /* retval before XI lookup */
void sce_xi_exec_failed(struct thread *, int); /* after authoritative publication */

/* K installs this immutable kernel table before lifecycle admission becomes
 * available. An absent adapter refuses guest59 with ENOSYS, never raw exec.
 * enter consumes terminal EXEC authority and validates original guest59 args,
 * owner, registration generation and image. failed records the native error
 * and releases EXECUTING after E publishes the authoritative completion.
 * Neither callback waits for peer ACKs, joins workers or accesses user locks.
 * K's common BEGIN admits EXEC59 into PREPARING with the saved original entry
 * and O4 gate, without copying-member ACKs/disposal. The terminal branches in
 * sce_xi_exec_state.h apply ARM, consume, pre-consume ROLLBACK and failed-return
 * transitions to that same record after K's common layout/echo validation.
 * revoke detaches/cancels the shared record before old emuldata is freed and
 * owns waiter lifetime safety. Successful guest59 has no old FINISH call. */
struct sce_xi_exec_lifecycle_ops {
	int (*enter)(struct thread *);
	void (*failed)(struct thread *, int);
	void (*revoke)(struct proc *); /* terminal exec/exit, no userspace barrier */
};
extern const struct sce_xi_exec_lifecycle_ops *sce_xi_exec_lifecycle_ops;
#else
static inline int
sce_xi_exec_select_image(struct image_params *imgp __unused,
    struct sce_xi_exec_selection *selection)
{
	selection->translator = NULL;
	selection->start_flags = 0;
	selection->selected = false;
	return (EOPNOTSUPP);
}
#endif
#endif
