/* Authored dev-deploy observer. $1 is the Sony jail ID, not a title PID.
 * READ FreeBSD stable/15: cddl/lib/libdtrace/psinfo.d: pr_jailid;
 * sys/kern/kern_exec.c: proc exec/exec-success use kernel char *fname;
 * sys/kern/kern_sig.c: signal-send (thread *, proc *, int);
 * sys/kern/kern_exit.c: exit1(thread *, int rval, int signo).
 * No instruction bytes, buffers or keys are read. Paths are diagnostics.
 */
#pragma D option strsize=256

BEGIN
{
    launch_t0 = timestamp;
}

proc:::exec
/curpsinfo->pr_jailid == $1/
{
    candidate[pid] = stringof(args[0]) == "/app0/eboot.bin";
}

proc:::exec-failure
/candidate[pid]/
{
    printf("%d pid %d tid %d exec-failure errno %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, (int)arg0);
    candidate[pid] = 0;
}

proc:::exec-success
/curpsinfo->pr_jailid == $1/
{
    tracked[pid] = candidate[pid];
    candidate[pid] = 0;
}

proc:::exec-success
/tracked[pid]/
{
    printf("%d pid %d tid %d exec-success /app0/eboot.bin jail %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, curpsinfo->pr_jailid);
}

syscall:orbis::entry
/tracked[pid]/
{
    /* Raw amd64 arguments also cover slots without a systrace decoder. */
    self->a0 = uregs[R_RDI]; self->a1 = uregs[R_RSI];
    self->a2 = uregs[R_RDX]; self->a3 = uregs[R_R10];
    printf("%d pid %d tid %d entry %s(0x%x, 0x%x, 0x%x, 0x%x)\n",
        (timestamp - launch_t0) / 1000000, pid, tid, probefunc,
        self->a0, self->a1, self->a2, self->a3);
}

/* Text the title writes to stdout/stderr (bounded diagnostics). */
syscall:orbis::entry
/tracked[pid] && probefunc == "write" && (self->a0 == 1 || self->a0 == 2) && self->a1 != 0/
{
    printf("%d pid %d tid %d write fd %d text \"%s\"\n",
        (timestamp - launch_t0) / 1000000, pid, tid, (int)self->a0,
        copyinstr(self->a1, self->a2 < 512 ? self->a2 : 512));
}

syscall:orbis::return
/tracked[pid]/
{
    printf("%d pid %d tid %d return %s = %d errno %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, probefunc, (int64_t)arg0, errno);
}

/* Keep these arg0/arg1 lists identical to syscore_guest.sh's path probes. */
syscall:orbis::return
/tracked[pid] && self->a0 != 0 && (probefunc == "open" || probefunc == "access" || probefunc == "mkdir" ||
    probefunc == "compat11.stat" || probefunc == "compat11.lstat" || probefunc == "readlink" ||
    probefunc == "chdir" || probefunc == "unlink" || probefunc == "rename" ||
    probefunc == "rmdir" || probefunc == "truncate" || probefunc == "compat11.statfs" ||
    probefunc == "chmod" || probefunc == "compat12.shm_open" || probefunc == "shm_unlink" ||
    probefunc == "orbis_evf_create" || probefunc == "orbis_evf_open" ||
    probefunc == "orbis_namedobj_create" || probefunc == "dynlib_load_prx" ||
    probefunc == "ksem_open" || probefunc == "kmq_open")/
{
    printf("%d pid %d tid %d path %s(\"%s\", 0x%x) = %d errno %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, probefunc,
        copyinstr(self->a0), self->a1, (int64_t)arg0, errno);
}

syscall:orbis::return
/tracked[pid] && self->a1 != 0 && (probefunc == "openat" || probefunc == "mkdirat" ||
    probefunc == "compat11.fstatat" || probefunc == "unlinkat")/
{
    printf("%d pid %d tid %d path %s(%d, \"%s\") = %d errno %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, probefunc,
        (int)self->a0, copyinstr(self->a1), (int64_t)arg0, errno);
}

/* Module placement for mapping fault addresses. sce_dynlib_load(td, sp, vp,
 * path, role, objp); struct sce_obj (sce_dynlib.h) without CTF: handle at
 * +16, path at +30, base at +1056, map_start/map_end at +1072/+1080. The
 * printed handle and path cross-check those offsets. candidate[] covers the
 * eboot and libkernel loads inside exec, before exec-success. */
fbt::sce_dynlib_load:entry
/tracked[pid] || candidate[pid]/
{
    self->objp = arg5;
}

fbt::sce_dynlib_load:return
/(tracked[pid] || candidate[pid]) && self->objp != 0 && arg1 == 0/
{
    this->obj = *(uintptr_t *)self->objp;
    printf("%d pid %d tid %d module handle %d base 0x%x map 0x%x-0x%x path %s\n",
        (timestamp - launch_t0) / 1000000, pid, tid, *(int *)(this->obj + 16),
        *(uintptr_t *)(this->obj + 1056), *(uintptr_t *)(this->obj + 1072),
        *(uintptr_t *)(this->obj + 1080), stringof((char *)(this->obj + 30)));
}

fbt::sce_dynlib_load:return
/tracked[pid] || candidate[pid]/
{
    self->objp = 0;
}

syscall:orbis::return
/tracked[pid] && probefunc == "dynlib_dlsym" && self->a1 != 0/
{
    printf("%d pid %d tid %d dlsym handle %d name %s = %d value 0x%x\n",
        (timestamp - launch_t0) / 1000000, pid, tid, (int)self->a0,
        copyinstr(self->a1), (int)arg0,
        (int)arg0 == 0 ? *(uint64_t *)copyin(self->a2, 8) : 0);
}

orbis:::nosys
/tracked[pid]/
{
    printf("%d pid %d tid %d nosys %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, (int)arg0);
}

/* Fault-generated signals. No CTF needed: ksiginfo_t is a TAILQ link
 * (16 bytes) then siginfo_t: si_code at +8, si_addr at +24, _trapno at +40. */
fbt::trapsignal:entry
/tracked[pid]/
{
    printf("%d pid %d tid %d trapsignal signo %d code %d addr 0x%x trapno %d err 0x%x rip 0x%x rsp 0x%x\n",
        (timestamp - launch_t0) / 1000000, pid, tid, *(int *)(arg1 + 16),
        *(int *)(arg1 + 24), *(uintptr_t *)(arg1 + 40), *(int *)(arg1 + 56),
        uregs[R_ERR], uregs[R_RIP], uregs[R_RSP]);
    ustack(24);
}

fbt::exit1:entry
/tracked[pid]/
{
    printf("%d pid %d tid %d exit1 rval %d signal %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, (int)arg1, (int)arg2);
}

proc:::signal-send
/tracked[args[1]->p_pid]/
{
    printf("%d pid %d tid %d signal-send %d to %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, (int)arg2, args[1]->p_pid);
}

proc:::exit
/tracked[pid] || candidate[pid]/
{
    tracked[pid] = 0;
    candidate[pid] = 0;
}
