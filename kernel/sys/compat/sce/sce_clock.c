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
 *    is nanouptime() minus p_stats->p_start, which FreeBSD sets at fork
 *    (the exact start event on the PS4 is ASSUMED). FreeBSD's 15 is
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
#include <machine/atomic.h>
#include <sys/resourcevar.h>
#include <sys/syscallsubr.h>
#include <sys/sysproto.h>
#include <sys/time.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>

#define	SCE_CLOCK_PROCESS_TIME	15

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

/* Time since the process started: uptime now minus the fork's uptime. */
static void
sce_process_time(struct thread *td, struct timespec *ts)
{
	struct timespec start;

	nanouptime(ts);
	TIMEVAL_TO_TIMESPEC(&td->td_proc->p_stats->p_start, &start);
	timespecsub(ts, &start, ts);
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
		sce_process_time(td, &ts);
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
