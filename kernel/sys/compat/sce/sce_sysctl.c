/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis 202 adapter. Sony leaves are never registered in the native tree;
 * kern.sce.openpsid_seed is a native-only installation-state handoff. In particular
 * Sony 1.14.35/36.pid must not reach FreeBSD's KERN_PROC_ENV/AUXV. Appinfo writes
 * affect only visible Sony process state (t2-appinfo-write.md). Boot-mode
 * writes are rejected and logged (t2-bootmode.md). Other writes
 * pass through to FreeBSD; a Sony process runs only in a jail (op-gf6.24),
 * so FreeBSD itself refuses a write unless the OID is CTLFLAG_PRISON or
 * CTLFLAG_ANYBODY (this closed op-s98.11). name2oid is a meta operation.
 * Sources, assumptions and unavailable names: docs/research/m3-sysctl-sony.md.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/jail.h>
#include <sys/kernel.h>
#include <sys/malloc.h>
#include <sys/lock.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/signalvar.h>
#include <sys/sx.h>
#include <sys/sysctl.h>
#include <sys/sysent.h>
#include <sys/sysproto.h>
#include <sys/user.h>
#include <machine/atomic.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>

_Static_assert(sizeof(struct orbis_sysctl_args) == sizeof(struct __sysctl_args),
    "orbis_sysctl_args is __sysctl_args");
_Static_assert(sizeof(((struct sce_proc *)0)->appinfo) == 0x48,
    "S05 V2: appinfo is 72 bytes");

/* MEASURED t2_syscore_threads: size, pid and comm offsets only. Keeping
 * other native fields and adding a zero tail is ASSUMED, not a recovered
 * Sony layout. See docs/research/t3-sysctl-dce-audit.md. */
#define SCE_KINFO_PROC_SIZE 1096
_Static_assert(sizeof(struct kinfo_proc) == 1088, "native kinfo_proc size");
_Static_assert(offsetof(struct kinfo_proc, ki_pid) == 0x48, "ki_pid offset");
_Static_assert(offsetof(struct kinfo_proc, ki_comm) == 0x1bf, "ki_comm offset");

/* sysctl_old_user/userland_sysctl: copy a short prefix, ENOMEM, and report
 * the bytes copied; a size query reports the full size. Do not fault user
 * memory while holding a proc or SCE lock. */
static int
sce_sysctl_out(struct orbis_sysctl_args *uap, const void *data, size_t size)
{
	size_t len, copied;
	int error;

	len = 0;
	if (uap->oldlenp != NULL) {
		error = copyin(uap->oldlenp, &len, sizeof(len));
		if (error != 0)
			return (error);
	}
	copied = uap->old != NULL ? MIN(len, size) : size;
	if (uap->old != NULL && copied != 0) {
		error = copyout(data, uap->old, copied);
		if (error != 0)
			return (error);
	}
	if (uap->oldlenp != NULL) {
		error = copyout(&copied, uap->oldlenp, sizeof(copied));
		if (error != 0)
			return (error);
	}
	return (uap->old != NULL && len < size ? ENOMEM : 0);
}

/* Use the native handler for process visibility, locking and snapshots.
 * Its list size query includes room for five extra processes. If that room
 * is exhausted by a concurrent spawn, fail ENOMEM rather than emit a partial
 * table with native strides. The next query can obtain a fresh snapshot. */
static int
sce_sysctl_kinfo(struct thread *td, int *name, struct orbis_sysctl_args *uap)
{
	uint8_t *records;
	size_t cap, len, count;
	int error, size = SCE_KINFO_PROC_SIZE;

	cap = len = 0;
	error = kernel_sysctl(td, name, uap->namelen, NULL, &cap, NULL, 0,
	    &len, 0);
	if (error != 0)
		return (error);
	count = len / sizeof(struct kinfo_proc);
	if (len % sizeof(struct kinfo_proc) != 0 ||
	    count > SIZE_MAX / SCE_KINFO_PROC_SIZE)
		return (EOVERFLOW);
	if (uap->old == NULL || len == 0)
		return (sce_sysctl_out(uap, NULL, count * SCE_KINFO_PROC_SIZE));
	records = mallocarray(count, SCE_KINFO_PROC_SIZE, M_TEMP, M_WAITOK);
	cap = len;
	error = kernel_sysctl(td, name, uap->namelen, records, &cap, NULL, 0,
	    &len, 0);
	if (error == 0 && len % sizeof(struct kinfo_proc) != 0)
		error = EOVERFLOW;
	if (error == 0) {
		count = len / sizeof(struct kinfo_proc);
		for (size_t i = count; i-- > 0;) {
			uint8_t *record = records + i * SCE_KINFO_PROC_SIZE;

			memmove(record, records + i * sizeof(struct kinfo_proc),
			    sizeof(struct kinfo_proc));
			memcpy(record, &size, sizeof(size));
			bzero(record + sizeof(struct kinfo_proc),
			    SCE_KINFO_PROC_SIZE - sizeof(struct kinfo_proc));
		}
		error = sce_sysctl_out(uap, records, count * SCE_KINFO_PROC_SIZE);
	}
	free(records, M_TEMP);
	return (error);
}

/* Orbis-only metadata, not registered in the host tree. OID 41's Sony name
 * is unknown: the numeric leaf is an adapter alias, not a semantic claim.
 * "S" denotes an uninterpreted opaque blob; size queries give its 72 bytes.
 * The scalar "I" values are sizeof(int), not native sigtramp structures. */
static const struct sce_sysctl_oid {
	int mib[4];
	u_int len;
	const char *name;
	u_int kind;
	const char *fmt;
	const char *descr;
} sce_sysctl_oids[] = {
	{ { CTL_KERN, SCE_KERN_PROC_PTC }, 2,
	    "kern.proc.ptc", CTLTYPE_U64 | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "QU", "Process-birth TSC projection (8 bytes; adapter-private MIB)" },
	{ { CTL_MACHDEP, SCE_MACHDEP_TSC_FREQ }, 2,
	    "machdep.tsc_freq", CTLTYPE_U64 | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "QU", "Process counter frequency (8 bytes; identity TSC domain)" },
	{ { CTL_KERN, SCE_KERN_SCHED_CPUSETSIZE }, 2,
	    "kern.sched.cpusetsize", CTLTYPE_INT | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "I", "Orbis affinity set size (MEASURED 8; 4 bytes)" },
	{ { CTL_VM, SCE_VM_MLOCK_TOTAL }, 2,
	    "vm.budgets.mlock_total", CTLTYPE_U64 | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "QU", "Orbis configured flexible memory budget (8 bytes)" },
	{ { CTL_VM, SCE_VM_MLOCK_AVAIL }, 2,
	    "vm.budgets.mlock_avail", CTLTYPE_U64 | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "QU", "Orbis available flexible memory budget (8 bytes)" },
	{ { CTL_KERN, KERN_PROC, SCE_KERN_PROC_APPINFO }, 3,
	    "kern.proc.appinfo", CTLTYPE_OPAQUE | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "S", "Orbis process appinfo (72 opaque bytes; append pid)" },
	{ { CTL_KERN, KERN_PROC, SCE_KERN_PROC_41 }, 3,
	    "kern.proc.41", CTLTYPE_INT | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "I", "Orbis PS4 11.00 game-process value (4 bytes; meaning unknown)" },
	{ { CTL_KERN, KERN_PROC, SCE_KERN_PROC_SDK_VERSION }, 3,
	    "kern.proc.sdk_version", CTLTYPE_INT | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "I", "Orbis compiled SDK version (4 bytes; append pid; adapter name)" },
	{ { CTL_KERN, SCE_KERN_SDK_VERSION }, 2,
	    "kern.sdk_version", CTLTYPE_INT | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "I", "Orbis personality firmware SDK version (4 bytes)" },
	{ { CTL_MACHDEP, SCE_MACHDEP_IDPS }, 2,
	    "machdep.idps", CTLTYPE_OPAQUE | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "S", "Orbis console IDPS (16 bytes; retail CEX product code)" },
	{ { CTL_MACHDEP, SCE_MACHDEP_OPENPSID_SYS }, 2,
	    "machdep.openpsid_for_sys", CTLTYPE_OPAQUE | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "S", "Synthetic installation OpenPSID (16 bytes)" },
	{ { CTL_MACHDEP, SCE_MACHDEP_OPENPSID }, 2,
	    "machdep.openpsid", CTLTYPE_OPAQUE | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "S", "Synthetic installation OpenPSID (16 bytes)" },
	{ { CTL_KERN, SCE_KERN_RNG_PSEUDO }, 2,
	    "kern.rng_pseudo", CTLTYPE_OPAQUE | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "S", "Orbis pseudo-random bytes (up to 64 per read)" },
	{ { CTL_KERN, SCE_KERN_BACKUP_RESTORE_MODE }, 2,
	    "kern.backup_restore_mode", CTLTYPE_INT | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "I", "Orbis normal boot: no backup/restore (ASSUMED; 4 bytes)" },
	{ { CTL_KERN, SCE_KERN_INIT_SAFE_MODE }, 2,
	    "kern.init_safe_mode", CTLTYPE_INT | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "I", "Orbis normal boot: no safe mode (ASSUMED; 4 bytes)" },
	{ { CTL_MACHDEP, SCE_MACHDEP_CURR_MANUMODE }, 2,
	    "machdep.curr_manumode", CTLTYPE_INT | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "I", "Orbis retail boot: no manufacturing mode (ASSUMED; 4 bytes)" },
	{ { CTL_MACHDEP, SCE_MACHDEP_ICC_THERMAL, 0, 0 }, 4,
	    "machdep.aeolia.alert.thermal0", CTLTYPE_INT | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "I", "Orbis no thermal alert (MEASURED; 4 bytes)" },
	{ { CTL_MACHDEP, SCE_MACHDEP_ICC_THERMAL, 0, 1 }, 4,
	    "machdep.aeolia.alert.thermal1", CTLTYPE_INT | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "I", "Orbis no thermal alert (MEASURED; 4 bytes)" },
	{ { CTL_MACHDEP, SCE_MACHDEP_ICC_THERMAL, 0, 2 }, 4,
	    "machdep.aeolia.alert.thermal2", CTLTYPE_INT | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "I", "Orbis no thermal alert (MEASURED; 4 bytes)" },
	{ { CTL_MACHDEP, SCE_MACHDEP_ICC_ERR_LOG }, 2,
	    "machdep.icc.err_log", CTLTYPE_OPAQUE | CTLFLAG_RD | CTLFLAG_MPSAFE,
	    "S", "Orbis empty ICC log (ASSUMED: fresh console; 0x404 bytes)" },
};

/*
 * machdep.idps (op-gf6.5, docs/research/m3-authinfo.md). name2oid succeeds
 * for every Orbis process (MEASURED: 8-byte OID on a PS4 11.00 title). A
 * title reading the value is killed with SIGSYS (MEASURED, same run,
 * tests/experiments/m3_authinfo.app.expected); here the signal goes to the
 * calling thread for this read only and the call fails ENOSYS, as nosys()
 * does (SV_SIGSYS stays off for Orbis). A process with a listed (non-title)
 * profile reads the 16 bytes (ASSUMED: libkernel's IsDevKit/IsCEX family,
 * READ 0x1ba10-0x1c07c, reads only the u16 at +4 and a bit of +6; IsCEX is
 * true for the big-endian value 0x0183..0x0191). Retail: the lowest CEX
 * value, every other byte zero (ASSUMED; no console IDPS is copied here).
 */
static const uint8_t sce_idps[SCE_MACHDEP_IDPS_SIZE] = {
	[4] = 0x01, [5] = 0x83,
};

/* Owner policy 2026-10-26: generated once on persistent data, supplied by
 * prison0 before Sony startup. No boot-random fallback or real console ID.
 * MEASURED (t2_openpsid_readonly.expected): both names return one value.
 * The native write-only handoff is not an Orbis setter. No PRISON/ANYBODY
 * flags: native privilege checks apply, and jailed callers are refused even
 * if subsequently granted other sysctl privileges. Idempotent same-value
 * handoff permits startup retries; replacement is forbidden until reboot. */
static struct mtx sce_openpsid_mtx;
MTX_SYSINIT(sce_openpsid_mtx, &sce_openpsid_mtx, "sce OpenPSID", MTX_DEF);
static uint8_t sce_openpsid[SCE_OPENPSID_SIZE];
static bool sce_openpsid_ready;

static int
sce_openpsid_seed(SYSCTL_HANDLER_ARGS)
{
	char hex[SCE_OPENPSID_SIZE * 2 + 1];
	uint8_t value[SCE_OPENPSID_SIZE];
	int error, nibble;

	if (jailed(req->td->td_ucred) || req->newptr == NULL)
		return (EPERM);
	memset(hex, 0, sizeof(hex));
	error = sysctl_handle_string(oidp, hex, sizeof(hex), req);
	if (error != 0)
		return (error);
	if (strlen(hex) != sizeof(hex) - 1)
		return (EINVAL);
	memset(value, 0, sizeof(value));
	for (u_int i = 0; i < sizeof(hex) - 1; i++) {
		if (hex[i] >= '0' && hex[i] <= '9')
			nibble = hex[i] - '0';
		else if (hex[i] >= 'a' && hex[i] <= 'f')
			nibble = hex[i] - 'a' + 10;
		else {
			error = EINVAL;
			goto out;
		}
		value[i / 2] |= nibble << (i % 2 == 0 ? 4 : 0);
	}
	mtx_lock(&sce_openpsid_mtx);
	if (sce_openpsid_ready && memcmp(sce_openpsid, value, sizeof(value)) != 0)
		error = EBUSY;
	else {
		memcpy(sce_openpsid, value, sizeof(value));
		sce_openpsid_ready = true;
	}
	mtx_unlock(&sce_openpsid_mtx);
out:
	explicit_bzero(value, sizeof(value));
	explicit_bzero(hex, sizeof(hex));
	return (error);
}

SYSCTL_DECL(_kern_sce);
SYSCTL_PROC(_kern_sce, OID_AUTO, openpsid_seed,
    CTLTYPE_STRING | CTLFLAG_WR | CTLFLAG_MPSAFE, NULL, 0,
    sce_openpsid_seed, "A", "Write-once synthetic installation identity handoff");

/* Unlike the general sysctl prefix-copy helper, MEASURED short OpenPSID
 * reads return ENOMEM without changing any byte or oldlen. No additional
 * title gate is imposed: retail title/ShellUI privilege policy is unmeasured.
 * Do not copy the measured IDPS title SIGSYS policy onto a different leaf. */
static int
sce_sysctl_openpsid(struct orbis_sysctl_args *uap)
{
	uint8_t value[SCE_OPENPSID_SIZE];
	size_t len;
	int error;

	len = 0;
	if (uap->oldlenp != NULL) {
		error = copyin(uap->oldlenp, &len, sizeof(len));
		if (error != 0)
			return (error);
	}
	if (uap->old == NULL)
		return (sce_sysctl_out(uap, NULL, sizeof(value)));
	if (len < sizeof(value))
		return (ENOMEM);
	mtx_lock(&sce_openpsid_mtx);
	if (!sce_openpsid_ready) {
		mtx_unlock(&sce_openpsid_mtx);
		return (ENXIO);
	}
	memcpy(value, sce_openpsid, sizeof(value));
	mtx_unlock(&sce_openpsid_mtx);
	error = copyout(value, uap->old, sizeof(value));
	if (error == 0 && uap->oldlenp != NULL) {
		len = sizeof(value);
		error = copyout(&len, uap->oldlenp, sizeof(len));
	}
	explicit_bzero(value, sizeof(value));
	return (error);
}

/*
 * kern.rng_pseudo (op-mol.4, docs/research/m3-sysctl-sony.md). READ: every
 * PS4 11.00 caller is an inlined sceRandomGetRandomNumber (libSceRandom
 * 0x150, libSceSsl2 0xe8630, SceSysCore, ...): sysctlbyname with a zeroed
 * 64-byte buffer, oldlen 64, no new value; it ignores the returned length,
 * copies the first 1..64 bytes out as seed material, and maps any failure to
 * 0x817c00ff. Fresh arc4random bytes on every read, as kern.arandom
 * (sysctl_kern_arnd): a short buffer gets that many bytes and no ENOMEM; a
 * size query reports 64 (ASSUMED; console behavior beyond 64-byte reads is
 * not measured).
 */
static int
sce_sysctl_rng_pseudo(struct orbis_sysctl_args *uap)
{
	uint8_t buf[SCE_KERN_RNG_PSEUDO_SIZE];
	size_t len;
	int error;

	len = 0;
	if (uap->old != NULL && uap->oldlenp != NULL) {
		error = copyin(uap->oldlenp, &len, sizeof(len));
		if (error != 0)
			return (error);
	}
	len = uap->old != NULL ? MIN(len, sizeof(buf)) : sizeof(buf);
	arc4random_buf(buf, sizeof(buf));
	error = sce_sysctl_out(uap, buf, len);
	explicit_bzero(buf, sizeof(buf));
	return (error);
}

static const struct sce_sysctl_oid *
sce_sysctl_find(const int *mib, u_int len)
{
	u_int i;

	for (i = 0; i < nitems(sce_sysctl_oids); i++) {
		if (len >= sce_sysctl_oids[i].len &&
		    memcmp(mib, sce_sysctl_oids[i].mib,
		    sce_sysctl_oids[i].len * sizeof(int)) == 0)
			return (&sce_sysctl_oids[i]);
	}
	return (NULL);
}

static int
sce_sysctl_metadata(const struct sce_sysctl_oid *oid, int op,
    const int *mib, u_int len, struct orbis_sysctl_args *uap)
{
	char name[64];
	uint8_t fmt[sizeof(oid->kind) + 4];

	/* Accept process handler prefixes and one pid, including for oidfmt.
	 * Never let malformed shadowed OIDs fall back to native metadata. */
	if (len != oid->len && !((oid->mib[1] == KERN_PROC &&
	    (oid->mib[2] == SCE_KERN_PROC_APPINFO ||
	    oid->mib[2] == SCE_KERN_PROC_SDK_VERSION)) &&
	    len == oid->len + 1))
		return (EINVAL);
	switch (op) {
	case CTL_SYSCTL_NAME:
		if (len == oid->len)
			return (sce_sysctl_out(uap, oid->name,
			    strlen(oid->name) + 1));
		snprintf(name, sizeof(name), "%s.%d", oid->name, mib[oid->len]);
		return (sce_sysctl_out(uap, name, strlen(name) + 1));
	case CTL_SYSCTL_OIDFMT:
		memcpy(fmt, &oid->kind, sizeof(oid->kind));
		memcpy(fmt + sizeof(oid->kind), oid->fmt, strlen(oid->fmt) + 1);
		return (sce_sysctl_out(uap, fmt, sizeof(oid->kind) + strlen(oid->fmt) + 1));
	case CTL_SYSCTL_OIDDESCR:
		return (sce_sysctl_out(uap, oid->descr, strlen(oid->descr) + 1));
	case CTL_SYSCTL_OIDLABEL:
		/* No aggregation label, as with an unlabeled native node. */
		return (ENOENT);
	default:
		return (EINVAL);
	}
}

static int
sce_sysctl_cmp(const int *a, u_int alen, const int *b, u_int blen)
{
	u_int i;

	for (i = 0; i < MIN(alen, blen); i++) {
		if (a[i] != b[i])
			return (a[i] < b[i] ? -1 : 1);
	}
	return (alen < blen ? -1 : alen > blen ? 1 : 0);
}

/* Merge Sony leaves with the live native walk, in numeric OID order. A
 * collision appears once and its metadata comes from our table. No pid
 * instances are enumerated, just the appinfo handler prefix, like env. */
static int
sce_sysctl_next(struct thread *td, int *name, u_int namelen,
    struct orbis_sysctl_args *uap)
{
	const struct sce_sysctl_oid *oid;
	int next[CTL_MAXNAME], error;
	size_t cap, len;
	u_int i;

	cap = sizeof(next);
	len = 0;
	error = kernel_sysctl(td, name, namelen, next, &cap, NULL, 0, &len, 0);
	if (error != 0 && error != ENOENT)
		return (error);
	for (i = 0; i < nitems(sce_sysctl_oids); i++) {
		oid = &sce_sysctl_oids[i];
		if (sce_sysctl_cmp(oid->mib, oid->len, name + 2, namelen - 2) > 0 &&
		    (error == ENOENT || sce_sysctl_cmp(oid->mib, oid->len,
		    next, len / sizeof(int)) < 0)) {
			memcpy(next, oid->mib, oid->len * sizeof(int));
			len = oid->len * sizeof(int);
			error = 0;
		}
	}
	if (error != 0)
		return (error);
	return (sce_sysctl_out(uap, next, len));
}

/* Whether the caller runs with the default (title) authinfo profile. */
static bool
sce_sysctl_title(struct thread *td)
{
	struct sce_proc *sp;
	bool title;

	PROC_LOCK(td->td_proc);
	sp = sce_proc_hold(td->td_proc);
	PROC_UNLOCK(td->td_proc);
	if (sp == NULL)
		return (true);
	sx_slock(&sp->lock);
	title = sp->title;
	sx_sunlock(&sp->lock);
	sce_proc_release(sp);
	return (title);
}

/* Keep S24 evidence bounded per target/image, separately for reads and
 * writes. Log kernel snapshots only, with no locks held across printf. */
static void
sce_appinfo_trace(struct thread *td, struct sce_proc *sp, int pid,
    bool write, const uint8_t *info, int error)
{
	uint32_t words[2];
	u_int count;

	do {
		count = atomic_load_acq_int(&sp->appinfo_logged[write]);
		if (count >= 64)
			return;
	} while (!atomic_cmpset_int(&sp->appinfo_logged[write], count, count + 1));
	memcpy(words, info, sizeof(words));
	printf("sce: appinfo %s caller %d target %d appId %#x flags %#x error %d\n",
	    write ? "write" : "read", td->td_proc->p_pid, pid, words[0],
	    words[1], error);
}

static int
sce_sysctl_compiled_sdk(struct thread *td, int pid,
    struct orbis_sysctl_args *uap)
{
	struct sce_proc *sp;
	struct sce_obj *obj;
	struct proc *p;
	uint32_t sdk;
	int error;

	if (uap->new != NULL || uap->newlen != 0)
		return (EPERM);
	if (pid <= 0 || (p = pfind(pid)) == NULL)
		return (ESRCH);
	if (sce_exec_sysvec == NULL || p->p_sysent != sce_exec_sysvec ||
	    (p->p_flag & P_WEXIT) != 0) {
		PROC_UNLOCK(p);
		return (ESRCH);
	}
	error = p_cansee(td, p);
	sp = error == 0 ? sce_proc_hold(p) : NULL;
	PROC_UNLOCK(p);
	if (error != 0)
		return (error);
	if (sp == NULL)
		return (ESRCH);
	sx_slock(&sp->aspace->lock);
	obj = sp->aspace->static_exec;
	if (obj == NULL)
		obj = sce_dynlib_find_handle(sp, SCE_DYNLIB_HANDLE_EXEC);
	/* ASSUMED: no ProcParam => 0 (unknown), not the firmware SDK.
	 * The snapshot is reset on exec and copied/shared at fork with obj. */
	sdk = obj != NULL ? obj->compiled_sdk_version : 0;
	sx_sunlock(&sp->aspace->lock);
	sce_proc_release(sp);
	return (sce_sysctl_out(uap, &sdk, sizeof(sdk)));
}

static int
sce_sysctl_appinfo(struct thread *td, int pid, struct orbis_sysctl_args *uap)
{
	uint8_t info[SCE_APPINFO_SIZE], newinfo[SCE_APPINFO_SIZE];
	struct sce_proc *sp;
	struct proc *p;
	bool write;
	int error;

	write = uap->new != NULL || uap->newlen != 0;
	if (write) {
		/* READ: SetAppInfo writes exactly 0x48 bytes, without a read.
		 * ASSUMED: only listed/system profiles may write, including self.
		 * A fork child inherits that identity (ADR-013). */
		if (uap->newlen != sizeof(newinfo))
			return (EINVAL);
		if (sce_sysctl_title(td))
			return (EPERM);
		error = copyin(uap->new, newinfo, sizeof(newinfo));
		if (error != 0)
			return (error);
	}
	if (pid <= 0 || (p = pfind(pid)) == NULL)
		return (ESRCH);
	/* pfind returns a locked process. p_emuldata may belong to another ABI. */
	if (sce_exec_sysvec == NULL || p->p_sysent != sce_exec_sysvec ||
	    (p->p_flag & P_WEXIT) != 0) {
		PROC_UNLOCK(p);
		return (ESRCH);
	}
	error = p_cansee(td, p);
	sp = error == 0 ? sce_proc_hold(p) : NULL;
	PROC_UNLOCK(p);
	if (error != 0)
		return (error);
	if (sp == NULL)
		return (ESRCH);
	sx_slock(&sp->lock);
	memcpy(info, sp->appinfo, sizeof(info));
	sx_sunlock(&sp->lock);
	if (!write) {
		error = sce_sysctl_out(uap, info, sizeof(info));
		sce_appinfo_trace(td, sp, pid, false, info, error);
		sce_proc_release(sp);
		return (error);
	}
	/* As for a native sysctl, return the old value before accepting a new
	 * one. User faults/short old buffers leave the record untouched. The
	 * snapshot and replacement are separate operations, not an exchange.
	 * No proc or SCE lock spans user memory access. */
	error = sce_sysctl_out(uap, info, sizeof(info));
	if (error == 0) {
		sx_xlock(&sp->lock);
		memcpy(sp->appinfo, newinfo, sizeof(newinfo));
		sx_xunlock(&sp->lock);
	}
	sce_appinfo_trace(td, sp, pid, true, newinfo, error);
	sce_proc_release(sp);
	return (error);
}

int
sys_orbis_sysctl(struct thread *td, struct orbis_sysctl_args *uap)
{
	const struct sce_sysctl_oid *meta;
	char lookup[MAXPATHLEN];
	int name[CTL_MAXNAME], val, error;
	size_t n;
	u_int i;

	if (uap->namelen < 2 || uap->namelen > CTL_MAXNAME)
		return (EINVAL);
	error = copyin(uap->name, name, uap->namelen * sizeof(int));
	if (error != 0)
		return (error);
	/* MEASURED: these thread-list nodes are absent, even for SysCore.
	 * Native 17/24 are real handlers; do not expose them through Orbis.
	 * Native 16 is absent too (not KERN_PROC_ALL with a thread flag). */
	if (uap->namelen >= 3 && name[0] == CTL_KERN &&
	    name[1] == KERN_PROC &&
	    (name[2] == 16 || name[2] == 17 || name[2] == 24))
		return (ENOENT);
	if (uap->namelen == 2 && name[0] == CTL_SYSCTL &&
	    name[1] == CTL_SYSCTL_NAME2OID && uap->new != NULL &&
	    uap->newlen != 0 && uap->newlen < sizeof(lookup)) {
		error = copyin(uap->new, lookup, uap->newlen);
		if (error != 0)
			return (error);
		lookup[uap->newlen] = '\0';
		/* FreeBSD accepts a trailing dot and a name with/without NUL. */
		n = strlen(lookup);
		if (n != 0 && lookup[n - 1] == '.')
			lookup[n - 1] = '\0';
		for (i = 0; i < nitems(sce_sysctl_oids); i++) {
			meta = &sce_sysctl_oids[i];
			if (strcmp(lookup, meta->name) == 0)
				return (sce_sysctl_out(uap, meta->mib,
				    meta->len * sizeof(int)));
		}
		/* These native names are shadowed by Sony leaves in Orbis. */
		if (strcmp(lookup, "kern.proc.env") == 0 ||
		    strcmp(lookup, "kern.proc.auxv") == 0 ||
		    strcmp(lookup, "kern.proc.sigtramp") == 0)
			return (ENOENT);
		if (strcmp(lookup, "vm.ps4dev.trcmem_total") == 0 ||
		    strcmp(lookup, "vm.ps4dev.trcmem_avail") == 0) {
			sce_unsupported(td, "sysctl", "%s: value not measured",
			    lookup);
			return (ENOENT);
		}
	}
	/* Own the complete routing subtree, including malformed descendants and
	 * writes. Native machdep.tsc_freq remains untouched for FreeBSD callers. */
	if ((name[0] == CTL_KERN && name[1] == SCE_KERN_PROC_PTC) ||
	    (name[0] == CTL_MACHDEP && name[1] == SCE_MACHDEP_TSC_FREQ)) {
		uint64_t ptc, freq, value;

		if (uap->new != NULL || uap->newlen != 0)
			return (EPERM);
		if (uap->namelen != 2)
			return (EINVAL);
		error = sce_clock_snapshot(td, &ptc, &freq);
		if (error != 0)
			return (error);
		value = name[0] == CTL_KERN ? ptc : freq;
		return (sce_sysctl_out(uap, &value, sizeof(value)));
	}
	/* Keep the original pagesize adapter's zero-newlen behavior. */
	if (uap->namelen == 2 && name[0] == CTL_HW &&
	    name[1] == HW_PAGESIZE && uap->newlen == 0) {
		val = SCE_PAGE_SIZE;
		return (sce_sysctl_out(uap, &val, sizeof(val)));
	}
	/* Shadow the whole Sony appinfo subtree before native write dispatch;
	 * malformed writes must not reach FreeBSD's KERN_PROC_ENV either. */
	if (uap->namelen >= 3 && name[0] == CTL_KERN &&
	    name[1] == KERN_PROC && name[2] == SCE_KERN_PROC_APPINFO) {
		if (uap->namelen != 4)
			return (EINVAL);
		return (sce_sysctl_appinfo(td, name[3], uap));
	}
	/* Sony 36 collides with native AUXV. Shadow all shapes and writes. */
	if (uap->namelen >= 3 && name[0] == CTL_KERN &&
	    name[1] == KERN_PROC && name[2] == SCE_KERN_PROC_SDK_VERSION) {
		if (uap->namelen != 4)
			return (EINVAL);
		return (sce_sysctl_compiled_sdk(td, name[3], uap));
	}
	/* READ: libkernel_sys 11.00 getters read four bytes; ShellCore writes
	 * init_safe_mode before requesting a recovery reboot. ASSUMED: a normal
	 * boot reads zero for both; manufacturing mode is also zero (ASSUMED,
	 * four-byte sysKernelGetManufacturingMode at 0x1ca90). Setter effects are
	 * OPEN: do not claim success or mutate a host/global boot latch. Shadow
	 * malformed descendants too, before native write dispatch. */
	if ((name[0] == CTL_KERN &&
	    (name[1] == SCE_KERN_BACKUP_RESTORE_MODE ||
	    name[1] == SCE_KERN_INIT_SAFE_MODE)) ||
	    (name[0] == CTL_MACHDEP && name[1] == SCE_MACHDEP_CURR_MANUMODE)) {
		if (uap->new != NULL || uap->newlen != 0) {
			sce_unsupported(td, "sysctl", "%s: boot-mode write unsupported",
			    name[1] == SCE_KERN_BACKUP_RESTORE_MODE ?
			    "kern.backup_restore_mode" :
			    name[1] == SCE_KERN_INIT_SAFE_MODE ?
			    "kern.init_safe_mode" : "machdep.curr_manumode");
			return (EOPNOTSUPP);
		}
		if (uap->namelen != 2)
			return (EINVAL);
		val = 0;
		return (sce_sysctl_out(uap, &val, sizeof(val)));
	}
	/* READ: thermal0..2 use four OID ints and return an int whose low byte
	 * reaches the caller. MEASURED one=cool; READ zero starts the alert.
	 * Empty error history is ASSUMED: fresh console.
	 * Shadow descendants and reject writes before native dispatch. */
	if (name[0] == CTL_MACHDEP &&
	    (name[1] == SCE_MACHDEP_ICC_THERMAL ||
	    name[1] == SCE_MACHDEP_ICC_ERR_LOG)) {
		if (uap->new != NULL || uap->newlen != 0) {
			sce_unsupported(td, "icc", "sysctl write refused, EPERM");
			return (EPERM);
		}
		if (name[1] == SCE_MACHDEP_ICC_THERMAL) {
			if (uap->namelen != 4 || name[2] != 0 ||
			    name[3] < 0 || name[3] > 2)
				return (EINVAL);
			val = 1; /* MEASURED retail probe; READ confirms no-alert polarity. */
			return (sce_sysctl_out(uap, &val, sizeof(val)));
		} else {
			static const uint8_t empty[0x404];

			if (uap->namelen != 2)
				return (EINVAL);
			return (sce_sysctl_out(uap, empty, sizeof(empty)));
		}
	}
	/* Shadow both measured OIDs, including writes and malformed descendants. */
	if (name[0] == CTL_MACHDEP &&
	    (name[1] == SCE_MACHDEP_OPENPSID || name[1] == SCE_MACHDEP_OPENPSID_SYS)) {
		if (uap->new != NULL || uap->newlen != 0)
			return (EPERM);
		if (uap->namelen != 2)
			return (EINVAL);
		return (sce_sysctl_openpsid(uap));
	}
	/* MEASURED t4_dmem_ctx 5-6: TITLE 448 MiB; payload B1: 768 MiB.
	 * ASSUMED payload values for SERVICE. READ userspace libkernel 11.00
	 * 0x19120, oldlen=8 at 0x1915c: the wrapper expects a uint64_t.
	 * MEASURED read-only, 8-byte values. READ: the available wrapper
	 * subtracts 1 MiB and floors in userspace; return raw bytes here. */
	if (name[0] == CTL_VM && (name[1] == SCE_VM_MLOCK_TOTAL ||
	    name[1] == SCE_VM_MLOCK_AVAIL)) {
		struct sce_aspace *sa = sce_proc_get(td->td_proc)->aspace;
		uint64_t value;

		/* ASSUMED transitional SERVICE policy, until S7. */
		if (name[1] == SCE_VM_MLOCK_AVAIL && !sa->mem->flex_charge)
			return (ENOENT);
		if (uap->new != NULL || uap->newlen != 0)
			return (EPERM);
		if (uap->namelen != 2)
			return (EINVAL);
		sx_slock(&sa->lock);
		value = sa->mem->flex_total;
		if (name[1] == SCE_VM_MLOCK_AVAIL)
			value -= sa->flex_charged;
		sx_sunlock(&sa->lock);
		return (sce_sysctl_out(uap, &value, sizeof(value)));
	}
	/* MEASURED-CONSOLE tests/experiments/t6_cpusetsize.expected: retail
	 * 11.00 answers int 8 (kern.smp.cpus 8). READ libkernel 11.00 caches it;
	 * its affinity setter builds a 16-byte set, returns ERANGE without a
	 * syscall above 16 and needs zero bytes beyond the size below it.
	 * FreeBSD 15's native 128 broke every title affinity setter.
	 * Shadow only Orbis name2oid/read dispatch; the native leaf is unchanged. */
	if (name[0] == CTL_KERN && name[1] == SCE_KERN_SCHED_CPUSETSIZE) {
		if (uap->new != NULL || uap->newlen != 0)
			return (EPERM);
		if (uap->namelen != 2)
			return (EINVAL);
		val = 8;
		return (sce_sysctl_out(uap, &val, sizeof(val)));
	}
	/* Other writes retain native jail/privilege checks. */
	if (uap->new != NULL || uap->newlen != 0)
		return (sys___sysctl(td, (struct __sysctl_args *)uap));
	/* Only the process-record nodes covered by t2_syscore_threads. */
	if (uap->namelen >= 3 && name[0] == CTL_KERN &&
	    name[1] == KERN_PROC && (name[2] == 1 || name[2] == 8))
		return (sce_sysctl_kinfo(td, name, uap));
	if (name[0] == CTL_SYSCTL) {
		switch (name[1]) {
		case CTL_SYSCTL_NEXT:
		case CTL_SYSCTL_NEXTNOSKIP:
			return (sce_sysctl_next(td, name, uap->namelen, uap));
		case CTL_SYSCTL_NAME:
		case CTL_SYSCTL_OIDFMT:
		case CTL_SYSCTL_OIDDESCR:
		case CTL_SYSCTL_OIDLABEL:
			meta = sce_sysctl_find(name + 2, uap->namelen - 2);
			if (meta != NULL)
				return (sce_sysctl_metadata(meta, name[1], name + 2,
				    uap->namelen - 2, uap));
			break;
		}
	}
	if (name[0] == CTL_KERN && name[1] == KERN_PROC &&
	    uap->namelen >= 3) {
		if (name[2] == SCE_KERN_PROC_41) {
			if (uap->namelen != 3)
				return (EINVAL);
			val = 0;	/* S05 V3, PS4 11.00 game process, 4 bytes. */
			return (sce_sysctl_out(uap, &val, sizeof(val)));
		}
	}
	if (uap->namelen == 2 && name[0] == CTL_KERN &&
	    name[1] == SCE_KERN_SDK_VERSION) {
		val = SCE_SDK_VERSION;
		return (sce_sysctl_out(uap, &val, sizeof(val)));
	}
	if (uap->namelen == 2 && name[0] == CTL_KERN &&
	    name[1] == SCE_KERN_RNG_PSEUDO)
		return (sce_sysctl_rng_pseudo(uap));
	if (uap->namelen == 2 && name[0] == CTL_MACHDEP &&
	    name[1] == SCE_MACHDEP_IDPS) {
		if (sce_sysctl_title(td)) {
			PROC_LOCK(td->td_proc);
			tdsignal(td, SIGSYS);
			PROC_UNLOCK(td->td_proc);
			return (ENOSYS);
		}
		return (sce_sysctl_out(uap, sce_idps, sizeof(sce_idps)));
	}
	return (sys___sysctl(td, (struct __sysctl_args *)uap));
}
