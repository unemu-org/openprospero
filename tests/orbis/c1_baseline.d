/* SPDX-License-Identifier: BSD-2-Clause
 * S32 C1 baseline observer; own kernel interfaces, no user memory/PCs/stacks.
 * Generate the source template c1_baseline.d before passing it to DTrace.
 *   python3 c1_project.py --baseline-program --detail 0 > /private/tmp/m2t2/M2/sparse.d
 * Supervisor only, on FreeBSD, after listing/validating the generated probes:
 *   dtrace -q -s /private/tmp/m2t2/M2/sparse.d JAIL_ID 0 SECONDS > private.log 2> private.err
 * DETAIL=0: sparse exec/accepted-flip markers for timing/overhead controls.
 * DETAIL=1: separate scheduler/profile/syscall attribution run, never primary.
 * JAIL_ID must be positive; do not use -p on an Orbis process or -Z to mask
 * missing probes. Require BEGIN, END, exit 0 and no stderr drops/errors.
 *
 * timestamp is guest monotonic ns; host VM-start timestamps are separate.
 * Flip here is successful admission by orbis_dce_flip, NOT scanout completion
 * or the eventual ADR title cadence metric. Correlate the real cadence stream
 * separately. Exec-success is NOT a ShellUI logged-in/home-ready marker.
 *
 * Sched events identify intervals per thread; profile counts only estimate U/K
 * share. Syscall elapsed includes sleeps and boundary work, NOT K on-CPU ns.
 * Reconstruct producer/consumer dependencies privately; neither summing vCPU
 * totals nor inverse flip rate supplies critical-path U+K. Cross-CPU buffered
 * output requires timestamp sorting and causal validation by the supervisor.
 *
 * READ: tests/orbis/syscore_guest.sh proc/create uses args[0]->p_pid;
 * existing own DCE implementation returns errno from orbis_dce_flip.
 * No timer/IPI/MMIO observations are inferred to be QEMU/HVF exits here.
 * Those counts/costs and wait dependencies need separate matched evidence.
 */
#pragma D option quiet
#pragma D option bufsize=16m
#pragma D option dynvarsize=16m
#pragma D option aggsize=16m

BEGIN
/$1 <= 0 || $2 != @DETAIL@ || $3 <= 0/
{
    printf("C1BASE|1|INVALID|arguments\n");
    exit(1);
}

BEGIN
{
    c1_start = timestamp;
    printf("C1BASE|1|BEGIN|%llu|jail=%d|detail=%d|seconds=%d\n", timestamp, $1, $2, $3);
}

proc:::create
/curpsinfo->pr_jailid == $1/
{
    printf("C1BASE|1|CREATE|%llu|%d|%d|%d|child=%d\n",
        timestamp, cpu, pid, tid, args[0]->p_pid);
}

proc:::exec-success
/curpsinfo->pr_jailid == $1/
{
    printf("C1BASE|1|EXEC|%llu|%d|%d|%d\n", timestamp, cpu, pid, tid);
}

proc:::exit
/curpsinfo->pr_jailid == $1/
{
    printf("C1BASE|1|EXIT|%llu|%d|%d|%d\n", timestamp, cpu, pid, tid);
}

fbt::orbis_dce_flip:return
/curpsinfo->pr_jailid == $1 && arg1 == 0/
{
    printf("C1BASE|1|FLIP_ACCEPTED|%llu|%d|%d|%d\n", timestamp, cpu, pid, tid);
}

/* C1_DETAIL_BEGIN */
sched:::on-cpu
/curpsinfo->pr_jailid == $1/
{
    printf("C1BASE|1|ON_CPU|%llu|%d|%d|%d\n", timestamp, cpu, pid, tid);
}

sched:::off-cpu
/curpsinfo->pr_jailid == $1/
{
    printf("C1BASE|1|OFF_CPU|%llu|%d|%d|%d\n", timestamp, cpu, pid, tid);
}

profile-997
/curpsinfo->pr_jailid == $1/
{
    /* args are tested for zero only, never printed or dereferenced. */
    @c1_samples[pid, tid, arg1 != 0 ? "user" : "kernel"] = count();
}

syscall:orbis::entry
/curpsinfo->pr_jailid == $1/
{
    self->c1_entry = timestamp;
    @c1_calls[pid, tid, probefunc] = count();
    printf("C1BASE|1|SVC_ENTRY|%llu|%d|%d|%d|%s\n", timestamp, cpu, pid, tid, probefunc);
}

syscall:orbis::return
/curpsinfo->pr_jailid == $1 && self->c1_entry != 0/
{
    @c1_svc_elapsed[pid, tid, probefunc] = sum(timestamp - self->c1_entry);
    printf("C1BASE|1|SVC_RETURN|%llu|%d|%d|%d|%s\n", timestamp, cpu, pid, tid, probefunc);
    self->c1_entry = 0;
}
/* C1_DETAIL_END */

tick-1s
/timestamp - c1_start >= $3 * 1000000000ULL/
{
    exit(0);
}

ERROR
{
    printf("C1BASE|1|INVALID|dtrace-error\n");
    exit(1);
}

END
{
    printf("C1BASE|1|END|%llu\n", timestamp);
/* C1_DETAIL_BEGIN */
    printa("C1BASE|1|SAMPLES|%d|%d|%s|%@d\n", @c1_samples);
    printa("C1BASE|1|CALLS|%d|%d|%s|%@d\n", @c1_calls);
    printa("C1BASE|1|SVC_ELAPSED_NS|%d|%d|%s|%@d\n", @c1_svc_elapsed);
/* C1_DETAIL_END */
}
