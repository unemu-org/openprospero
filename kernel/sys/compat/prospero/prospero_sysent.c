/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * A deliberately small admission table. Matching numbers alone never admit a
 * handler. Decision-20 and S13 keep every other slot unnamed and ENOSYS.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/proc.h>
#include <sys/sysent.h>
#include <bsm/audit_kevents.h>
#include <compat/prospero/prospero.h>

extern struct sysent orbis_sysent[];
extern const char *orbis_syscallnames[];
struct sysent prospero_sysent[PROSPERO_SYS_MAXSYSCALL];
const char *prospero_syscallnames[PROSPERO_SYS_MAXSYSCALL];

/* Each admitted number cites both stubs AND userspace argument evidence.
 * Sources: orbdata measured/{ps4,ps5}/libkernel/{kernel,core}.json at
 * 9ba1c240da6e3a61e7fcab0a41f212c9d58271ac (measured files unchanged).
 * These are userspace compatibility evidence, not PS5 kernel prototypes.
 */
static const unsigned prospero_shared[] = {
	/* ATL-88 kernel.stubs.found: PS4 @0x2910, PS5 @0x400, nr 4,
	 * NID FxVZqBAA7ks. core functions.FxVZqBAA7ks.flows: unchanged
	 * argument positions 0..5 forwarded to nr 4 on both. PS5 ABI-7
	 * arity.ceiling=3 (libc @0x5b03d/@0x5b06b); PS4 wrapper nr 4,
	 * ABI-89 corroborates args 1,2 via FN4gaPmuFV8, own fd arg 0.
	 * ASSUMED: the same fd/buffer/length contract behind those stubs. */
	4,
	/* ATL-88 kernel.stubs.found: PS4 @0x6f0, PS5 @0x4e0, nr 20,
	 * NID HoLVWNanBBc. core functions.HoLVWNanBBc.arity.ceiling=0
	 * on BOTH (49 PS4 / 68 PS5 call sites); direct stubs take no args.
	 * ASSUMED: the same process-id result contract. */
	20,
};

void
prospero_sysent_init(void)
{
	unsigned i, nr;

	for (i = 0; i < PROSPERO_SYS_MAXSYSCALL; i++) {
		prospero_sysent[i] = (struct sysent) {
			.sy_call = prospero_nosys,
			.sy_auevent = AUE_NULL,
			.sy_thrcnt = SY_THR_STATIC,
		};
		prospero_syscallnames[i] = "unknown";
	}
	for (i = 0; i < nitems(prospero_shared); i++) {
		nr = prospero_shared[i];
		prospero_sysent[nr] = orbis_sysent[nr];
		/* DTrace Orbis probe IDs must not leak into the other ABI. */
		prospero_sysent[nr].sy_entry = 0;
		prospero_sysent[nr].sy_return = 0;
		prospero_syscallnames[nr] = orbis_syscallnames[nr];
	}
}
