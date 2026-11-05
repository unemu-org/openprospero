/* Authored dev-deploy observer, quiet variant: only failing syscalls (not EAGAIN,
 * ETIMEDOUT or EINTR), text, faults, exits, IPMI and RegMgr results, module
 * placement and dlsym names, so a long run fits the observer's output limit.
 * Generated from dev_title_launch.d; keep the two in step. $1 is the Sony jail ID, not a title PID.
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
/tracked[pid] && errno != 0 && errno != 35 && errno != 60 && errno != 4/
{
    printf("%d pid %d tid %d fail %s(0x%x, 0x%x, 0x%x, 0x%x) = %d errno %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, probefunc,
        self->a0, self->a1, self->a2, self->a3, (int64_t)arg0, errno);
}

syscall:orbis::return
/0/
{
    printf("%d pid %d tid %d return %s = %d errno %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, probefunc, (int64_t)arg0, errno);
}

/* Keep these arg0/arg1 lists identical to syscore_guest.sh's path probes. */
syscall:orbis::return
/tracked[pid] && errno != 0 && self->a0 != 0 && (probefunc == "open" || probefunc == "access" || probefunc == "mkdir" ||
    probefunc == "compat11.stat" || probefunc == "compat11.lstat" || probefunc == "readlink" ||
    probefunc == "chdir" || probefunc == "unlink" || probefunc == "rename" ||
    probefunc == "rmdir" || probefunc == "truncate" || probefunc == "compat11.statfs" ||
    probefunc == "chmod" || probefunc == "compat12.shm_open" || probefunc == "orbis_shm_open" || probefunc == "shm_unlink" ||
    probefunc == "orbis_evf_create" || probefunc == "orbis_evf_open" ||
    probefunc == "orbis_namedobj_create" || probefunc == "dynlib_load_prx" ||
    probefunc == "ksem_open" || probefunc == "kmq_open")/
{
    printf("%d pid %d tid %d path %s(\"%s\", 0x%x) = %d errno %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, probefunc,
        copyinstr(self->a0), self->a1, (int64_t)arg0, errno);
}

syscall:orbis::return
/tracked[pid] && errno != 0 && self->a1 != 0 && (probefunc == "openat" || probefunc == "mkdirat" ||
    probefunc == "compat11.fstatat" || probefunc == "unlinkat")/
{
    printf("%d pid %d tid %d path %s(%d, \"%s\") = %d errno %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, probefunc,
        (int)self->a0, copyinstr(self->a1), (int64_t)arg0, errno);
}

/* Module placement for mapping fault addresses. sce_dynlib_load(td, sp, vp,
 * path, role, objp); resolve struct sce_obj fields through kernel CTF so
 * layout changes cannot corrupt these diagnostics. candidate[] covers the
 * eboot and libkernel loads inside exec, before exec-success. */
fbt::sce_dynlib_load:entry
/tracked[pid] || candidate[pid]/
{
    self->objp = arg5;
}

fbt::sce_dynlib_load:return
/(tracked[pid] || candidate[pid]) && self->objp != 0 && arg1 == 0/
{
    this->obj = (struct sce_obj *)*(uintptr_t *)self->objp;
    printf("%d pid %d tid %d module handle %d base 0x%x map 0x%x-0x%x path %s\n",
        (timestamp - launch_t0) / 1000000, pid, tid, this->obj->handle,
        this->obj->base, this->obj->map_start,
        this->obj->map_end, stringof(this->obj->path));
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

/* IPMI replies to the title's own threads, typed through orbis.ko's CTF
 * (as tests/orbis/pad_trace.py does). A sync invoke (kinds 0x8051/0x8041)
 * keeps its method in the wire at word 3; async requests use r->method.
 * LIMIT: the compiler inlines ipmi_finish at several call sites (await,
 * close, remove, control), so error completions and some results never
 * reach this probe; a missing line or 'error 0' proves nothing. */
syscall:orbis::entry
/tracked[pid]/
{
    title_tid[tid] = 1;
}

proc:::lwp-exit
/title_tid[tid]/
{
    title_tid[tid] = 0;
}

fbt::ipmi_finish:entry
/title_tid[((struct ipmi_request *)arg0)->caller]/
{
    this->r = (struct ipmi_request *)arg0;
    printf("%d ipmi-finish caller tid %d kind 0x%x method 0x%x error %d result 0x%x server %s\n",
        (timestamp - launch_t0) / 1000000, this->r->caller, this->r->kind,
        this->r->kind == 0x8051 || this->r->kind == 0x8041 ?
        ((uint32_t *)this->r->wire)[3] : this->r->method,
        (int)arg1, (uint32_t)arg2, stringof(this->r->server->name));
}

/* RegMgr (532) calls by any process while the title runs that end with a
 * nonzero result word: op, id, status and, for the NonSys token ops 0x19 and
 * 0x1b, the 64-bit token at the start of the value packet. */
syscall:orbis::entry
/probefunc == "orbis_regmgr_call" && curpsinfo->pr_jailid == $1/
{
    self->rm_op = (int)uregs[R_RDI]; self->rm_id = (uint32_t)uregs[R_RSI];
    self->rm_res = uregs[R_RDX]; self->rm_val = uregs[R_R10];
}

syscall:orbis::return
/probefunc == "orbis_regmgr_call" && self->rm_res != 0 &&
    *(uint32_t *)copyin(self->rm_res, 4) != 0/
{
    printf("%d regmgr pid %d %s op 0x%x id 0x%x status 0x%x errno %d\n",
        (timestamp - launch_t0) / 1000000, pid, execname, self->rm_op, self->rm_id,
        *(uint32_t *)copyin(self->rm_res, 4), errno);
}

/* Separate clause: a bad value pointer (status SCE_REGMGR_COPYIN) faults
 * only this line, not the status line above. */
syscall:orbis::return
/probefunc == "orbis_regmgr_call" && self->rm_res != 0 && self->rm_val != 0 &&
    (self->rm_op == 0x19 || self->rm_op == 0x1b) &&
    *(uint32_t *)copyin(self->rm_res, 4) != 0 &&
    *(uint32_t *)copyin(self->rm_res, 4) != 0x800d020f/
{
    printf("%d regmgr pid %d token 0x%x\n", (timestamp - launch_t0) / 1000000, pid,
        *(uint64_t *)copyin(self->rm_val, 8));
}

syscall:orbis::return
/probefunc == "orbis_regmgr_call"/
{
    self->rm_res = 0; self->rm_val = 0;
}

/* Async IPMI results the title retrieves (op 0x243): struct
 * sce_ipmi_async_get (sce_ipmi.h) has method at +0 and the result pointer
 * at +8; the kernel writes the server's 32-bit result there. */
syscall:orbis::entry
/tracked[pid] && probefunc == "orbis_ipmimgr_call" && (uint32_t)uregs[R_RDI] == 0x243/
{
    self->ag = uregs[R_R10]; /* (op, kid, result, args, size, cookie) */
}

syscall:orbis::return
/tracked[pid] && probefunc == "orbis_ipmimgr_call" && self->ag != 0 && errno == 0/
{
    this->g = (uint64_t *)copyin(self->ag, 40);
    printf("%d pid %d tid %d ipmi-async-get raw 0x%x 0x%x 0x%x 0x%x 0x%x\n",
        (timestamp - launch_t0) / 1000000, pid, tid, this->g[0], this->g[1],
        this->g[2], this->g[3], this->g[4]);
    self->agr = this->g[1];
}

syscall:orbis::return
/tracked[pid] && probefunc == "orbis_ipmimgr_call" && self->agr != 0/
{
    printf("%d pid %d tid %d ipmi-async-result result 0x%x\n",
        (timestamp - launch_t0) / 1000000, pid, tid, *(uint32_t *)copyin(self->agr, 4));
}

syscall:orbis::return
/tracked[pid] && probefunc == "orbis_ipmimgr_call"/
{
    self->ag = 0; self->agr = 0;
}

/* Device traffic: every ioctl (fd, request, result) and every successful
 * open of a /dev node, so device-level failures that report a status in a
 * buffer (not errno) can be attributed. */
syscall:orbis::return
/tracked[pid] && (probefunc == "ioctl" || probefunc == "orbis_ioctl") &&
 (uint32_t)self->a1 != 0x8030482e && (uint32_t)self->a1 != 0x800c4802 &&
 (uint32_t)self->a1 != 0x800c480a/
{
    printf("%d pid %d tid %d ioctl fd %d req 0x%x arg 0x%x = %d errno %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, (int)self->a0, (uint32_t)self->a1,
        self->a2, (int64_t)arg0, errno);
}

syscall:orbis::return
/tracked[pid] && errno == 0 && self->a0 != 0 && probefunc == "open" &&
    strstr(copyinstr(self->a0), "/dev/") != NULL/
{
    printf("%d pid %d tid %d devopen %s = %d\n", (timestamp - launch_t0) / 1000000,
        pid, tid, copyinstr(self->a0), (int)arg0);
}

/* READ kernel/sys/compat/orbis/dev/ajm/ajm.h:14-22: result at +0;
 * register/unregister module at +8, InstanceCreate codec at +16. */
syscall:orbis::return
/tracked[pid] && (probefunc == "ioctl" || probefunc == "orbis_ioctl") &&
    ((uint32_t)self->a1 == 0xc0288903 || (uint32_t)self->a1 == 0xc0288904 ||
     (uint32_t)self->a1 == 0xc0288905) && self->a2 != 0 && errno == 0/
{
    printf("%d pid %d tid %d ajm req 0x%x result 0x%x codec/module %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, (uint32_t)self->a1,
        *(uint32_t *)copyin(self->a2, 4),
        *(uint32_t *)copyin(self->a2 + ((uint32_t)self->a1 == 0xc0288905 ? 16 : 8), 4));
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
