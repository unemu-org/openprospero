/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Reporting budgets: t2-budgets.md (op-mol.13), s28-budget.md (op-hdt.15).
 */
#ifndef _COMPAT_SCE_SCE_BUDGET_H_
#define _COMPAT_SCE_SCE_BUDGET_H_

#define SCE_BUDGET_NENTRIES 11
struct sce_budget_entry {
	uint32_t kind, flags;
	uint64_t limit, used;
};
_Static_assert(sizeof(struct sce_budget_entry) == 24, "budget entry size");
_Static_assert(__offsetof(struct sce_budget_entry, limit) == 8, "budget limit");
_Static_assert(__offsetof(struct sce_budget_entry, used) == 16, "budget use");

#ifdef _KERNEL
struct sce_budget;
struct sce_proc;
struct proc;
struct thread;
void sce_budget_hold(struct sce_budget *);
void sce_budget_drop(struct sce_budget *);
int sce_budget_ptype(const struct sce_budget *);
/* No process-state/aspace/vnode locks held. */
void sce_budget_default(struct thread *, struct sce_proc *);
struct sce_budget *sce_budget_exec_hold(struct proc *);
#endif
#endif
