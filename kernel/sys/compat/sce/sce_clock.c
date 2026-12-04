/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Sony clock ids for 232 clock_gettime and 234 clock_getres (op-5xv.7,
 * docs/research/m1-clocks.md). Measured on PS4 11.00 (tests/experiments/
 * s06_edge and m1_clocks):
 *
 *  - 0-2, 4, 5, 7-14 mean what they mean in FreeBSD: clock_gettime is
 *    FreeBSD's for them.
 *  - 15 advances with 4 at a constant offset in two host processes: the time
 *    since the process started (sceKernelGetProcessTime passes it). Here it
 *    is (TSC - fixed process-birth PTC) / TSC frequency on amd64 (M2t-3)
 *    and the same with the virtual counter CNTVCT_EL0 at CNTFRQ_EL0 on arm64,
 *    the counter the arm64 translator returns for RDTSC. The birth event is
 *    owner policy, not a measured Sony fork/exec rule. Other hosts retain the
 *    uptime implementation. FreeBSD's 15 is
 *    PROCESS_CPUTIME_ID, so it is never passed through.
 *  - 16-19 fail EIO on the PS4 (libSceRtc passes them); so here.
 *  - 3, 6, 20 and every other id fail EINVAL. 20 works on the PS4 (uptime
 *    plus about 2.6 s, in microseconds), but nothing in orbdata passes it,
 *    so it is not guessed at.
 *  - clock_getres answers the PS4's values: 81 ns for 0, 4, 5, 7-12; 1 ms
 *    for 1 and 2; 1 s for 13; 1000 ns for 14; EINVAL for the rest.
 *
 * A refused id is logged once per process and call (a bit per id 0-30 in
 * the process's sce_proc, one word per call, bit 31 for every other id),
 * not through
 * sce_unsupported()'s shared rate limit: libSceRtc may ask for 16-19 every
 * frame, which would use up that budget and hide every other line.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/proc.h>
#include <sys/queue.h>
#include <sys/sx.h>
#include <sys/event.h>
#include <sys/syslog.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/mutex.h>
#include <sys/jail.h>
#include <sys/osd.h>
#include <sys/malloc.h>
#include <machine/atomic.h>
#include <sys/resourcevar.h>
#include <sys/syscallsubr.h>
#include <sys/sysproto.h>
#include <sys/time.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_timezone.h>
#include <compat/orbis/orbis_proto.h>

#define	SCE_CLOCK_PROCESS_TIME	15

#if defined(SCE_HOST_AMD64)
#include <machine/cpufunc.h>
#include <x86/clock.h>
#define SCE_CLOCK_IDENTITY 1

/* Identity TSC domain, shared with the amd64 translator CpuSource. No tick
 * inflation, CPUID frequency, or per-read syscall in translated RDTSC. */
static uint64_t
sce_clock_counter(void)
{
	uint64_t value;

	lfence();
	value = rdtsc();
	lfence();
	return (value);
}

static uint64_t
sce_clock_host_freq(void)
{
	return (tsc_freq);
}
#elif defined(SCE_HOST_ARM64)
#include <machine/armreg.h>
#define SCE_CLOCK_IDENTITY 1

/* The arm64 translator's RDTSC reads the virtual counter (runtime cpu.rs,
 * arm_host::HostCpuSource), so the process clock, kern.proc.ptc and
 * machdep.tsc_freq use CNTVCT_EL0 at CNTFRQ_EL0. An x86-like TSC frequency
 * is a later milestone (ADR-018); the published frequency matches the
 * counter the guest reads, which is what Sony code divides by. */
static uint64_t
sce_clock_counter(void)
{
	isb();
	return (READ_SPECIALREG(cntvct_el0));
}

static uint64_t
sce_clock_host_freq(void)
{
	return (READ_SPECIALREG(cntfrq_el0));
}
#endif

#if defined(SCE_CLOCK_IDENTITY)
#define SCE_CLOCK_MAX_ERROR_NS 1000000
struct sce_clock_correlation {
	struct timespec uptime;
	uint64_t counter, freq, error_ns;
	int cpu;
};

/* Bound F so fractional products fit uint64_t. Wide signed additions and
 * multiplication avoid underflow; division stays 64-bit (no compiler runtime
 * 128-bit divide in the kernel). Birth cannot follow the local correlation,
 * so a successful projection cannot exceed its sampled counter. */
static int
sce_clock_project(const struct sce_clock_correlation *sample,
    const struct timeval *birth, uint64_t *ptc)
{
	__int128 value;
	int64_t ns;
	uint64_t product, fraction;

	if (birth->tv_sec < 0 || birth->tv_usec < 0 || birth->tv_usec >= 1000000)
		return (EINVAL);
	if (birth->tv_sec > sample->uptime.tv_sec ||
	    (birth->tv_sec == sample->uptime.tv_sec &&
	    birth->tv_usec * 1000 > sample->uptime.tv_nsec))
		return (EIO);
	value = (__int128)sample->counter +
	    ((__int128)birth->tv_sec - sample->uptime.tv_sec) * sample->freq;
	ns = birth->tv_usec * 1000 - sample->uptime.tv_nsec;
	product = (uint64_t)(ns < 0 ? -ns : ns) * sample->freq;
	fraction = product / 1000000000;
	/* floor of a negative fraction, rather than C's truncation to zero. */
	if (ns < 0)
		value -= fraction + (product % 1000000000 != 0);
	else
		value += fraction;
	if (value < 0 || value > UINT64_MAX)
		return (EOVERFLOW);
	*ptc = (uint64_t)value;
	return (0);
}

static int
sce_clock_sample(struct sce_clock_correlation *sample)
{
	struct timespec resolution;
	uint64_t before, after, span, f, error_ns;
	int error;

	error = kern_clock_getres(curthread, CLOCK_MONOTONIC, &resolution);
	if (error != 0 || resolution.tv_sec != 0 || resolution.tv_nsec < 0 ||
	    resolution.tv_nsec > SCE_CLOCK_MAX_ERROR_NS)
		return (EOPNOTSUPP);
	/* Prevent migration across the uptime/counter correlation. */
	critical_enter();
	f = sample->freq = sce_clock_host_freq();
	sample->cpu = curcpu;
	if (f == 0 || f > UINT64_MAX / 1000000000) {
		critical_exit();
		return (EOPNOTSUPP);
	}
	before = sce_clock_counter();
	nanouptime(&sample->uptime);
	after = sce_clock_counter();
	error = after < before || sce_clock_host_freq() != f;
	critical_exit();
	if (error != 0)
		return (EOPNOTSUPP);
	span = after - before;
	/* Sampling uncertainty only: full bracket, uptime resolution,
	 * microsecond birth precision, and two conversion ticks. Frequency
	 * estimation adds an error proportional to process age at init,
	 * rather than uptime since boot; it is not included in this bound. */
	if (span > f / 1000)
		return (EOPNOTSUPP);
	error_ns = (span * 1000000000 + f - 1) / f;
	error_ns += resolution.tv_nsec + 1000 +
	    2 * ((1000000000ULL + f - 1) / f);
	if (error_ns > SCE_CLOCK_MAX_ERROR_NS)
		return (EOPNOTSUPP);
	sample->counter = before + span / 2;
	sample->error_ns = error_ns;
	return (0);
}
#endif

/* Called before exec userspace startup and from schedtail after FreeBSD sets
 * the child's p_start. Repeated/concurrent callers publish exactly once.
 * Exec replaces sce_proc and takes a fresh correlation for the same p_start.
 * Errors are sticky, too. No lock survives into a syscall's user copyout. */
void
sce_clock_proc_init(struct proc *p, struct sce_proc *sp)
{
#if defined(SCE_CLOCK_IDENTITY)
	struct sce_clock_correlation sample = { .cpu = -1 };
#endif

	sx_xlock(&sp->lock);
	if (!sp->clock_initialized) {
		sp->clock_error = EOPNOTSUPP;
#if defined(SCE_CLOCK_IDENTITY)
		sp->clock_error = sce_clock_sample(&sample);
		if (sp->clock_error == 0)
			sp->clock_error = sce_clock_project(&sample,
			    &p->p_stats->p_start, &sp->clock_ptc);
		sp->clock_freq = sample.freq;
		sp->clock_error_ns = sample.error_ns;
		sp->clock_cpu = sample.cpu;
#endif
		sp->clock_initialized = true;
	}
	sx_xunlock(&sp->lock);
}

#if defined(SCE_CLOCK_IDENTITY)
/* At most one failure line per Sony image, shared by sysctls and clock 15.
 * Successful reads need neither uptime sampling nor console output. */
static void
sce_clock_failed(struct thread *td, struct sce_proc *sp, int error,
    const char *reason, uint64_t now)
{
	struct timespec uptime;
	uint64_t before, after, freq, ptc, birth_freq, error_ns;
	int cpu, sample_cpu;

	if (atomic_testandset_int(&sp->clock_failure_logged, 0))
		return;
	sx_slock(&sp->lock);
	ptc = sp->clock_ptc;
	birth_freq = sp->clock_freq;
	sample_cpu = sp->clock_cpu;
	error_ns = sp->clock_error_ns;
	sx_sunlock(&sp->lock);
	critical_enter();
	before = sce_clock_counter();
	nanouptime(&uptime);
	after = sce_clock_counter();
	cpu = curcpu;
	freq = sce_clock_host_freq();
	critical_exit();
	log(LOG_WARNING, "sce: pid %d process clock: %s error %d "
	    "birth %ju/%ju init_cpu %d sample_bound %ju ns now %ju freq %ju "
	    "uptime %jd.%09ld bracket %ju..%ju cpu %d p_start %jd.%06ld\n",
	    td->td_proc->p_pid, reason, error, (uintmax_t)ptc,
	    (uintmax_t)birth_freq, sample_cpu, (uintmax_t)error_ns, (uintmax_t)now,
	    (uintmax_t)freq, (intmax_t)uptime.tv_sec, uptime.tv_nsec,
	    (uintmax_t)before, (uintmax_t)after, cpu,
	    (intmax_t)td->td_proc->p_stats->p_start.tv_sec,
	    (long)td->td_proc->p_stats->p_start.tv_usec);
}
#endif

int
sce_clock_snapshot(struct thread *td, uint64_t *ptc, uint64_t *freq)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
#if defined(SCE_CLOCK_IDENTITY)
	uint64_t now;
#endif
	int error;

	sx_slock(&sp->lock);
	error = sp->clock_initialized ? sp->clock_error : EIO;
	*ptc = sp->clock_ptc;
	*freq = sp->clock_freq;
	sx_sunlock(&sp->lock);
#if defined(SCE_CLOCK_IDENTITY)
	/* Reject a changed native frequency rather than mix counter scales. */
	if (error == 0 && (*freq == 0 || sce_clock_host_freq() != *freq)) {
		error = EIO;
		sce_clock_failed(td, sp, error, "frequency changed", sce_clock_counter());
	} else if (error != 0) {
		sce_clock_failed(td, sp, error, "birth unavailable", sce_clock_counter());
	} else {
		now = sce_clock_counter();
		if (now < *ptc) {
			error = EIO;
			sce_clock_failed(td, sp, error, "counter before birth", now);
		}
	}
#endif
	return (error);
}

/* FreeBSD's meaning is the PS4's (MEASURED). */
static bool
sce_clock_is_freebsd(clockid_t id)
{
	return ((id >= 0 && id <= 2) || id == 4 || id == 5 ||
	    (id >= 7 && id <= 14));
}

/* One line per refused id and process (see above). */
static void
sce_clock_refused(struct thread *td, int getres, clockid_t id, int error)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	u_int bit = (id >= 0 && id < 31) ? (u_int)id : 31;

	if (atomic_testandset_int(&sp->clock_logged[getres != 0], bit))
		return;
	log(LOG_WARNING, "sce: pid %d (%s): unsupported %s: id %d: %s%s\n",
	    td->td_proc->p_pid, td->td_proc->p_comm,
	    getres ? "clock_getres" : "clock_gettime", (int)id,
	    error == EIO ? "EIO" : "EINVAL",
	    bit == 31 ? " (further ids outside 0-30 not logged)" : "");
}

/* Time since process birth, in the domain published by the Sony sysctls. */
static int
sce_process_time(struct thread *td, struct timespec *ts)
{
#if defined(SCE_CLOCK_IDENTITY)
	uint64_t ptc, freq, now, ticks;
	int error;

	error = sce_clock_snapshot(td, &ptc, &freq);
	if (error != 0)
		return (error);
	now = sce_clock_counter();
	if (now < ptc) {
		sce_clock_failed(td, sce_proc_get(td->td_proc), EIO,
		    "counter before birth", now);
		return (EIO);
	}
	ticks = now - ptc;
	if (ticks / freq > INT64_MAX)
		return (EOVERFLOW);
	ts->tv_sec = ticks / freq;
	ts->tv_nsec = ((ticks % freq) * 1000000000) / freq;
#else
	struct timespec start;

	nanouptime(ts);
	TIMEVAL_TO_TIMESPEC(&td->td_proc->p_stats->p_start, &start);
	timespecsub(ts, &start, ts);
#endif
	return (0);
}

int
sys_orbis_clock_gettime(struct thread *td, struct orbis_clock_gettime_args *uap)
{
	struct timespec ts;
	int error;

	if (sce_clock_is_freebsd(uap->clock_id)) {
		error = kern_clock_gettime(td, uap->clock_id, &ts);
		if (error != 0)
			return (error);
	} else if (uap->clock_id == SCE_CLOCK_PROCESS_TIME) {
		error = sce_process_time(td, &ts);
		if (error != 0)
			return (error);
	} else if (uap->clock_id >= 16 && uap->clock_id <= 19) {
		sce_clock_refused(td, 0, uap->clock_id, EIO);
		return (EIO);
	} else {
		sce_clock_refused(td, 0, uap->clock_id, EINVAL);
		return (EINVAL);
	}
	return (copyout(&ts, uap->tp, sizeof(ts)));
}

int
sys_orbis_clock_getres(struct thread *td, struct orbis_clock_getres_args *uap)
{
	struct timespec ts = { 0, 0 };

	if (uap->tp == NULL)
		return (0);
	switch (uap->clock_id) {
	case 0: case 4: case 5: case 7: case 8: case 9: case 10: case 11:
	case 12:
		ts.tv_nsec = 81;
		break;
	case 1: case 2:
		ts.tv_nsec = 1000000;
		break;
	case 13:
		ts.tv_sec = 1;
		break;
	case 14:
		ts.tv_nsec = 1000;
		break;
	default:
		sce_clock_refused(td, 1, uap->clock_id, EINVAL);
		return (EINVAL);
	}
	return (copyout(&ts, uap->tp, sizeof(ts)));
}

/* Start timezone handlers. The credential pins the caller's jail throughout
 * each syscall. pr_mtx protects the table pointer and all kernel readers;
 * no user copy, allocation or file access occurs under that mutex. A process
 * chroot or exec cannot affect this state. Distinct jails have distinct tables.
 */
static int sce_timezone_slot;
static u_int sce_timezone_missing_logged;

static void
sce_timezone_drop(void *value)
{
	free(value, M_TEMP);
}

static void
sce_timezone_init(void *arg __unused)
{
	sce_timezone_slot = osd_jail_register(sce_timezone_drop, NULL);
}
SYSINIT(sce_timezone, SI_SUB_EXEC, SI_ORDER_FIRST, sce_timezone_init, NULL);

static void
sce_timezone_uninit(void *arg __unused)
{
	osd_jail_deregister(sce_timezone_slot);
}
SYSUNINIT(sce_timezone, SI_SUB_EXEC, SI_ORDER_FIRST, sce_timezone_uninit, NULL);

int
sys_orbis_set_timezone_info(struct thread *td,
    struct orbis_set_timezone_info_args *uap)
{
	struct prison *pr = td->td_ucred->cr_prison;
	struct sce_timezone *fresh, *old;
	void **rsv;
	size_t bytes;
	int error;

	/* READ: count is a 32-bit record count, not a byte length. */
	if (uap->count == 0 || uap->count > SCE_TIMEZONE_MAX_RECORDS)
		return (EINVAL);
	bytes = (size_t)uap->count * sizeof(struct sce_time_info);
	fresh = malloc(sizeof(*fresh) + bytes, M_TEMP, M_WAITOK);
	fresh->count = uap->count;
	error = copyin(uap->records, fresh->records, bytes);
	if (error == 0)
		error = sce_timezone_validate(fresh);
	if (error != 0) {
		free(fresh, M_TEMP);
		return (error);
	}
	/* Reserve before pr_mtx; replace only the fully validated snapshot.
	 * Readers finish under pr_mtx before the displaced table is freed. */
	rsv = osd_reserve(sce_timezone_slot);
	mtx_lock(&pr->pr_mtx);
	old = osd_jail_get(pr, sce_timezone_slot);
	error = osd_jail_set_reserved(pr, sce_timezone_slot, rsv, fresh);
	mtx_unlock(&pr->pr_mtx);
	if (error != 0)
		free(fresh, M_TEMP);
	else {
		free(old, M_TEMP);
		td->td_retval[0] = 0;
	}
	return (error);
}

static int
sce_time_convert(struct thread *td, int64_t seconds, bool reverse, int hint,
    int64_t *converted, void *info, int32_t *offset)
{
	struct prison *pr = td->td_ucred->cr_prison;
	const struct sce_timezone *zone;
	struct sce_time_info reply;
	int64_t result;
	int32_t correction;
	int error;

	mtx_lock(&pr->pr_mtx);
	zone = osd_jail_get(pr, sce_timezone_slot);
	error = zone == NULL ? ENXIO : sce_timezone_convert(zone, time_second,
	    seconds, reverse, hint, &result, &reply, &correction);
	mtx_unlock(&pr->pr_mtx);
	if (error == ENXIO &&
	    atomic_testandset_int(&sce_timezone_missing_logged, reverse) == 0)
		log(LOG_WARNING, "sce: %s before timezone installation: "
		    "ENXIO (ASSUMED; retail initial state unmeasured)\n",
		    reverse ? "localtime_to_utc" : "utc_to_localtime");
	/* MEASURED nullable outputs; unmeasured fault ordering is sequential. */
	if (error == 0 && converted != NULL)
		error = copyout(&result, converted, sizeof(result));
	if (error == 0 && info != NULL)
		error = copyout(&reply, info, sizeof(reply));
	if (error == 0 && offset != NULL)
		error = copyout(&correction, offset, sizeof(correction));
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}

int
sys_orbis_utc_to_localtime(struct thread *td,
    struct orbis_utc_to_localtime_args *uap)
{
	return (sce_time_convert(td, uap->seconds, false, -1,
	    uap->converted, uap->info, uap->offset));
}

int
sys_orbis_localtime_to_utc(struct thread *td,
    struct orbis_localtime_to_utc_args *uap)
{
	return (sce_time_convert(td, uap->seconds, true, uap->hint,
	    uap->converted, uap->info, uap->offset));
}
