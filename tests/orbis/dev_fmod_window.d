/* Authored fragment: append after dev_title_quiet.d and dev_fmod_init.d
 * (it needs tracked[pid], launch_t0 and the fm_* clauses of the FMOD
 * fragment, so it must come last).
 *
 *   cat dev_title_quiet.d dev_fmod_init.d dev_fmod_window.d > title-fmod.d
 *   syscore_explore.py ... dev deploy APP --observer title-fmod.d
 *
 * In the process whose loader thread resolved FMOD_Studio_System_Initialize,
 * every AudioOut port reservation (0x12340001) opens a 250 ms window. In the
 * window every orbis syscall of that process is logged, including the
 * EAGAIN/ETIMEDOUT/EINTR results the quiet observer drops, and every thread
 * except the main (exec) thread also prints a raw user stack. Map stack
 * addresses with the observer's "module handle" lines.
 *
 * Why not the pid provider: dtrace -p cannot grab an Orbis title. libproc
 * opens the exec path to pick the data model and refuses a SELF with EINVAL
 * (MEASURED celeste18: "failed to grab pid ...: Invalid argument").
 * No title instructions, Sony bytes or keys are read.
 */
proc:::exec-success
/tracked[pid]/
{
    fw_main[pid] = tid;
}

/* Only the process whose loader thread resolves FMOD's Initialize. */
syscall:orbis::return
/tracked[pid] && probefunc == "dynlib_dlsym" && self->a1 != 0 && errno == 0 &&
 copyinstr(self->a1) == "FMOD_Studio_System_Initialize"/
{
    fw_fmod[pid] = 1;
}

syscall:orbis:orbis_ipmimgr_call:entry
/self->fm_invoke && self->fm_method == 0x12340001 && fw_fmod[pid]/
{
    fw_t0[pid] = timestamp;
    printf("%d pid %d tid %d win-open main %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, fw_main[pid]);
    /* READ: libkernel 11.00 caches kern.sched.cpusetsize at +0x583d8 and
     * its affinity setter refuses a size above 16. The title's libkernel
     * is mapped at 0x800000000 (observer module lines). */
    printf("%d pid %d tid %d win-libkernel-cpusetsize %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid,
        *(int32_t *)copyin(0x8000583d8, 4));
}

syscall:orbis::entry
/fw_t0[pid] != 0 && timestamp - fw_t0[pid] < 250000000/
{
    self->fw_in = timestamp;
    printf("%d pid %d tid %d win-enter %s 0x%x 0x%x 0x%x 0x%x 0x%x 0x%x\n",
        (timestamp - launch_t0) / 1000000, pid, tid, probefunc,
        uregs[R_RDI], uregs[R_RSI], uregs[R_RDX], uregs[R_R10],
        uregs[R_R8], uregs[R_R9]);
}

syscall:orbis::return
/self->fw_in/
{
    printf("%d pid %d tid %d win-return %s rv 0x%x errno %d us %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, probefunc,
        (uint64_t)arg0, errno, (timestamp - self->fw_in) / 1000);
}

syscall:orbis::return
/self->fw_in && tid != fw_main[pid]/
{
    ustack(14);
}

syscall:orbis::return
/self->fw_in/
{
    self->fw_in = 0;
}

proc:::signal-send
/fw_t0[pid] != 0 && timestamp - fw_t0[pid] < 250000000/
{
    printf("%d pid %d tid %d win-signal-send to %d sig %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, args[1]->p_pid, arg2);
}
