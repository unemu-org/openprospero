/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * op-1y2.13: r203 memory/receiver follow-up, derived from private rpd-decision.d.
 * OPENPROSPERO ONLY. Never attach to a retail kernel.
 *
 * Mandatory guest preflight: dtrace -e -s dev_rpd_memory.d JAILID
 * Capture: dtrace -q -s dev_rpd_memory.d JAILID > rpd-memory.txt 2> rpd-memory.stderr
 * Use the boot-attached harness, observer-at=0, observer-duration=240.
 * Arm eboot exec candidates after +90s, identify ONE process by its existing
 * LoginMgrUtilityInitialize log, then detail the first 16 loop intervals.
 * Continue errors, scalar counts, 1Hz process snapshots, XI reports and exit/signal
 * records for that instance until exit+3s or +230s. No global LOG/MDBG flood.
 * Resolve the selected PID/title using terminal.txt, as in rpd-decision.d.
 * No credentials, registry values, message payloads, stacks or code copied.
 * Retain stderr and END/COUNT records; drops/ERROR/missing END invalidate totals.
 *
 * ns= is the monotonic join key. Cross-CPU output must be sorted by ns.
 * All mmap results use td_uretoff.tdu_retval[0] on s32early: systrace arg0
 * is truncated to signed int. RSS is in native host pages, not KiB.
 * zdefs permits an absent xi-report probe; no XI records then means no data.
 * VM/thread fields are unlocked diagnostic snapshots, not atomic accounting.
 */
#pragma D option quiet
#pragma D option zdefs
#pragma D option bufsize=32m
#pragma D option dynvarsize=32m
#pragma D option strsize=512

int candidate[int];
int target;
int secs;
int loops;
int detail;
int exited_at;
int sampled_second;
int watched[uintptr_t];

BEGIN { printf("RPD4 BEGIN ns=%d\n", timestamp); }
tick-1s { secs++; }
proc:::exec-success
/execname == "eboot.bin" && curthread->td_ucred->cr_prison->pr_id == $1 && secs >= 90 && target == 0/
{
 candidate[pid]=1;
 printf("RPD4 CANDIDATE ns=%d pid=%d ppid=%d\n",timestamp,pid,ppid);
}
/* Match the exact short marker; do not scan arbitrary buffers for keys/data. */
syscall::write:entry
/(candidate[pid] || pid == target) && arg0 == 1 && arg1 && arg2 == 31/
{
 this->marker=(char *)alloca(32);
 bcopy(copyin(arg1,31),this->marker,31); this->marker[31]=0;
 self->init = stringof(this->marker) == "sceLoginMgrUtilityInitialize()\n";
}
syscall::write:entry
/self->init && target == 0/
{
 target=pid; sampled_second=-1;
 printf("RPD4 SELECT ns=%d pid=%d tid=%d\n",timestamp,pid,tid);
}
syscall::write:entry
/self->init && pid == target/
{
 loops++; detail=loops <= 16;
 printf("RPD4 LOOP ns=%d pid=%d tid=%d iteration=%d detail=%d\n",timestamp,pid,tid,loops,detail);
 self->init=0;
}
syscall::write:entry
/self->init/ { self->init=0; }

/* Sample in the target's own syscall context; no tick pointer survives exit.
 * A stuck process has no new snapshot: absence must not be read as stability. */
syscall:::entry
/pid == target && sampled_second != secs/
{
 sampled_second=secs;
 printf("RPD4 SNAP ns=%d pid=%d threads=%d rss_pages=%d map_bytes=%d map_entries=%d iteration=%d\n",
 timestamp,pid,curthread->td_proc->p_numthreads,curthread->td_proc->p_vmspace->vm_pmap.pm_stats.resident_count,
 curthread->td_proc->p_vmspace->vm_map.size,
 curthread->td_proc->p_vmspace->vm_map.nentries,loops);
}
syscall:::entry
/pid == target/
{
 @entries[probemod,probefunc]=count();
 self->r4_counted=1;
 self->r4_start=timestamp; self->r4_detail=detail;
 self->r4_a0=arg0; self->r4_a1=arg1; self->r4_a2=arg2;
 self->r4_a3=arg3; self->r4_a4=arg4; self->r4_a5=arg5;
}
syscall:::entry
/pid == target && detail/
{
 printf("RPD4 ENTER ns=%d pid=%d tid=%d mod=%s fn=%s a=%x,%x,%x,%x,%x,%x\n",
 timestamp,pid,tid,probemod,probefunc,arg0,arg1,arg2,arg3,arg4,arg5);
}
syscall:::return
/self->r4_counted && (self->r4_detail || errno != 0)/
{
 printf("RPD4 RETURN ns=%d pid=%d tid=%d mod=%s fn=%s errno=%d retval_valid=%d retval64=%x us=%d a=%x,%x,%x,%x,%x,%x\n",
 timestamp,pid,tid,probemod,probefunc,errno,errno == 0,
 errno == 0 ? curthread->td_uretoff.tdu_retval[0] : 0,(timestamp-self->r4_start)/1000,
 self->r4_a0,self->r4_a1,self->r4_a2,self->r4_a3,self->r4_a4,self->r4_a5);
}
syscall:::return
/self->r4_counted/
{
 @returns[probemod,probefunc,errno]=count();
 self->r4_counted=0; self->r4_detail=0; self->r4_start=0;
}
syscall::orbis_ipmimgr_call:entry
/pid == target/
{
 self->r4_ipc_all=1; self->r4_op_all=arg0;
 @ipc_entries[arg0]=count();
}
syscall::orbis_ipmimgr_call:return
/self->r4_ipc_all/
{
 @ipc_returns[self->r4_op_all,errno]=count();
 self->r4_ipc_all=0;
}
/* Scalars only. A NULL timeout means infinite under our current contract;
 * the actual 32-bit pointed value distinguishes a missing timeout wake. */
syscall::orbis_ipmimgr_call:entry
/pid == target && detail && arg0 == 0x251 && arg3 && arg4 >= 40/
{
 this->a=(uint64_t *)copyin(arg3,40);
 printf("RPD4 RECEIVE ns=%d pid=%d tid=%d kid=%x queue=%d capacity=%d timeout_ptr=%x timeout_us=%d iteration=%d\n",
 timestamp,pid,tid,arg1,(uint32_t)this->a[0],this->a[3],this->a[4],
 this->a[4] ? (int64_t)*(uint32_t *)copyin(this->a[4],4) : -1,loops);
}
/* Guest start/stack/TLS and child ID link a persistent receiver to its
 * per-thread guest/native mappings without a stack or instruction dump. */
syscall::orbis_thr_new:entry
/pid == target && detail && arg0 && arg1 == 104/
{
 self->r4_thr=arg0;
 this->a=(uint64_t *)copyin(arg0,64);
 printf("RPD4 THREAD ns=%d pid=%d tid=%d start=%x stack=%x stack_size=%x tls=%x tls_size=%x\n",
 timestamp,pid,tid,this->a[0],this->a[2],this->a[3],this->a[4],this->a[5]);
}
syscall::orbis_thr_new:return
/self->r4_thr/
{
 this->a=(uint64_t *)copyin(self->r4_thr,64);
 printf("RPD4 THREADRESULT ns=%d pid=%d tid=%d errno=%d child_valid=%d child=%d\n",
 timestamp,pid,tid,errno,errno == 0 && this->a[6] != 0,
 errno == 0 && this->a[6] ? *(uint64_t *)copyin(this->a[6],8) : 0);
 self->r4_thr=0;
}
/* Socket option 0x04000000 was the first recurring network error before the
 * round-3 adapter. Match both kernel versions; read only its scalar value. */
syscall::setsockopt:entry, syscall::orbis_setsockopt:entry
/pid == target && detail && arg1 == 0xffff && arg2 == 0x4000000 && arg3 && arg4 == 4/
{
 printf("RPD4 SOCKOPT ns=%d pid=%d tid=%d fd=%d level=%x option=%x value32=%x\n",
 timestamp,pid,tid,arg0,arg1,arg2,*(uint32_t *)copyin(arg3,4));
}
/* Read kevent metadata, never a pointer's target. Distinguishes harmless
 * EV_DELETE ENOENT from a failed add; first event is sufficient in this loop. */
syscall::orbis_kevent:entry
/pid == target && detail && arg1 && arg2 == 1/
{
 this->k=(uint64_t *)copyin(arg1,32);
 printf("RPD4 KEVENT ns=%d pid=%d tid=%d kq=%d ident=%x filter=%d flags=%x fflags=%x data=%x\n",
 timestamp,pid,tid,arg0,this->k[0],(int16_t)this->k[1],
 (uint16_t)(this->k[1]>>16),(uint32_t)(this->k[1]>>32),this->k[2]);
}
/* Include internal frees, even ones without a syscall wrapper. */
fbt::kern_munmap:entry
/pid == target && detail/
{
 self->r4_unmap=1; self->r4_va=arg1; self->r4_len=arg2;
}
fbt::kern_munmap:return
/self->r4_unmap/
{
 printf("RPD4 UNMAP ns=%d pid=%d tid=%d va=%x len=%x errno=%d\n",
 timestamp,pid,tid,self->r4_va,self->r4_len,(int)arg1);
 self->r4_unmap=0;
}

syscall::orbis_ipmimgr_call:entry
/pid == target && detail/
{
 self->ip=1; self->op=arg0; self->kid=arg1;
 self->res=arg2; self->block=arg3; self->size=arg4;
 printf("RPD4 IPC ns=%d pid=%d tid=%d op=%x kid=%x size=%d cookie=%x\n",
 timestamp,pid,tid,arg0,arg1,arg4,arg5);
}
syscall::orbis_ipmimgr_call:entry
/pid == target && detail && (arg0 == 0 || arg0 == 2) && arg3 && arg4 >= 24/
{
 this->a=(uint64_t *)copyin(arg3,24);
 printf("RPD4 NAME ns=%d pid=%d tid=%d op=%x name=%s\n",
 timestamp,pid,tid,arg0,copyinstr(this->a[1],256));
}
syscall::orbis_ipmimgr_call:entry
/pid == target && detail && arg0 == 0x320 && arg3 && arg4 >= 48/
{
 this->a=(uint64_t *)copyin(arg3,48);
 printf("RPD4 INVOKE ns=%d pid=%d tid=%d kid=%x method=%x in=%d out=%d mode=%d\n",
 timestamp,pid,tid,arg1,(uint32_t)this->a[0],(uint32_t)(this->a[0]>>32),
 (uint32_t)this->a[1],(uint32_t)this->a[5]);
}
/* All successful IPC result channels in one clause. RPD2 emitted NO
 * METHODRESULT/OUTPUT records, despite INVOKE out>0. The offsets match
 * sce_ipmi.h/layout.h; absence of a record was NOT a zero reply. Explicit
 * IPCLAYOUT fields now expose NULL pointers/counts instead of hiding them.
 * No output payloads are read: envelope and method status suffice here. */
syscall::orbis_ipmimgr_call:return
/self->ip && errno == 0/
{
 printf("RPD4 IPCRESULT ns=%d pid=%d tid=%d op=%x kid=%x valid=%d result32=%x\n",
 timestamp,pid,tid,self->op,self->kid,self->res != 0,
 self->res ? *(uint32_t *)copyin(self->res,4) : 0);
}
syscall::orbis_ipmimgr_call:return
/self->ip && errno == 0 && self->op == 0x320 && self->block && self->size >= 48/
{
 this->ia=(uint64_t *)copyin(self->block,48);
 this->n=(uint32_t)this->ia[1]; this->outp=this->ia[3]; this->mrp=this->ia[4];
 printf("RPD4 IPCLAYOUT ns=%d pid=%d tid=%d kid=%x method=%x outputs=%d out_ptr=%x result_ptr=%x\n",
 timestamp,pid,tid,self->kid,(uint32_t)this->ia[0],this->n,this->outp,this->mrp);
 printf("RPD4 METHODRESULT ns=%d pid=%d tid=%d kid=%x valid=%d result=%x\n",
 timestamp,pid,tid,self->kid,this->mrp != 0,
 this->mrp ? *(uint32_t *)copyin(this->mrp,4) : 0);
}
syscall::orbis_ipmimgr_call:return
/self->ip/
{
 printf("RPD4 IPCRETURN ns=%d pid=%d tid=%d op=%x kid=%x errno=%d\n",
 timestamp,pid,tid,self->op,self->kid,errno);
 self->ip=0; self->res=0; self->block=0;
}

syscall::orbis_evf_create:entry, syscall::orbis_evf_open:entry
/pid == target && detail && arg0/
{
 printf("RPD4 EVFNAME ns=%d pid=%d tid=%d fn=%s name=%s\n",
 timestamp,pid,tid,probefunc,copyinstr(arg0,256));
}
syscall::orbis_evf_wait:entry
/pid == target && detail/
{
 printf("RPD4 EVFWAIT ns=%d pid=%d tid=%d id=%x bits=%x mode=%x timeout_us=%d\n",
 timestamp,pid,tid,arg0,arg1,arg2,arg4 ? (int64_t)*(uint32_t *)copyin(arg4,4) : -1);
}

sce:::evf-state
/pid == target && detail/
{
 this->v=(uint64_t *)arg2;
 printf("RPD4 EVFSTATE ns=%d pid=%d tid=%d phase=%s name=%s op=%d id=%x pattern=%x mode=%x before=%x after=%x result=%x errno=%d valid=%d result_valid=%d\n",
 timestamp,pid,tid,stringof(arg0),stringof(arg1),this->v[0],this->v[1],this->v[2],
 this->v[3],this->v[5],this->v[6],this->v[7],this->v[8],this->v[9],this->v[10]);
}

fbt:orbis:ipmi_enqueue:entry
/pid == target && detail/
{
 this->r=(struct ipmi_request *)arg0;
 watched[arg0]=pid;
 printf("RPD4 ENQUEUE ns=%d pid=%d tid=%d req=%x server=%s server_pid=%d client_kid=%x kind=%x method=%x\n",
 timestamp,pid,tid,arg0,stringof(this->r->server->name),this->r->server->owner->pid,
 this->r->connection->client->kid,this->r->kind,(this->r->kind == 0x8051 || this->r->kind == 0x8041) ?
 ((uint32_t *)this->r->wire)[3] : this->r->method);
}
fbt:orbis:ipmi_finish:entry
/watched[arg0]/
{
 this->r=(struct ipmi_request *)arg0;
 printf("RPD4 FINISH ns=%d pid=%d tid=%d client_pid=%d req=%x server=%s kind=%x method=%x errno=%d result=%x\n",
 timestamp,pid,tid,watched[arg0],arg0,stringof(this->r->server->name),
 this->r->kind,(this->r->kind == 0x8051 || this->r->kind == 0x8041) ?
 ((uint32_t *)this->r->wire)[3] : this->r->method,arg1,arg2);
 watched[arg0]=0;
}

/* These probes continue after the detailed loop window. Capture the actual
 * native exit1(status, signal), rather than guessing from proc:::exit's CLD. */
syscall::*exit:entry
/pid == target && probefunc != "thr_exit"/
{ printf("RPD4 EXITCODE ns=%d pid=%d mod=%s status=%d\n",timestamp,pid,probemod,arg0); }
fbt::exit1:entry
/pid == target/
{ printf("RPD4 EXIT1 ns=%d pid=%d status=%d signal=%d threads=%d\n",timestamp,pid,(int)arg1,(int)arg2,curthread->td_proc->p_numthreads); }
proc:::signal-send
/target != 0 && args[1]->p_pid == target/
{ printf("RPD4 SIGNAL ns=%d sender=%d target=%d signal=%d\n",timestamp,pid,target,(int)arg2); }
proc:::exit
/pid == target/
{
 printf("RPD4 EXIT ns=%d pid=%d reason=%d iterations=%d\n",timestamp,pid,args[0],loops);
 detail=0; exited_at=secs;
}
proc:::exit
/candidate[pid]/ { candidate[pid]=0; }
/* Report 2/a2/b35 is XI initialization EAGAIN in r212. Report 59 gives
 * process-image/sequence-tagged translator categories including live vCPUs.
 * Let all scalar XI reports through; exclude pointer-bearing witness kinds and
 * kind 4 (XI_REPORT_LIFT), whose b/c carry guest instruction bytes. */
sce:::xi-report
/pid == target && ((arg0 <= 11 && arg0 != 4) || arg0 == 59)/
{ printf("RPD4 XI ns=%d pid=%d tid=%d kind=%d a=%x b=%x c=%x\n",timestamp,pid,tid,arg0,arg1,arg2,arg3); }
/* FMEM is our 613's RSS/map-size approximation in 16KiB frames, not a limit. */
syscall::orbis_get_resident_fmem_count:entry
/target != 0 && arg0 == target && curthread->td_ucred->cr_prison->pr_id == $1/
{ self->r4_fmem=1; self->r4_res=arg1; self->r4_total=arg2; }
syscall::orbis_get_resident_fmem_count:return
/self->r4_fmem/
{
 printf("RPD4 FMEM ns=%d caller=%d target=%d errno=%d valid=%d resident_frames=%d total_frames=%d\n",
 timestamp,pid,target,errno,errno == 0,errno == 0 ? *(uint64_t *)copyin(self->r4_res,8) : 0,
 errno == 0 ? *(uint64_t *)copyin(self->r4_total,8) : 0);
 self->r4_fmem=0;
}
/* Named-object names can identify retained owners; never read object memory. */
syscall::orbis_namedobj_create:entry
/pid == target && detail && arg0/
{ printf("RPD4 NAMED ns=%d pid=%d tid=%d name=%s object=%x type=%x\n",timestamp,pid,tid,copyinstr(arg0,32),arg1,arg2); }
orbis:::nosys
/pid == target && detail/
{ printf("RPD4 NOSYS ns=%d pid=%d tid=%d nr=%d\n",timestamp,pid,tid,arg0); }
/* UNIMPL 101 has sy_narg=0, so systrace's six zeros are not caller args.
 * This is OpenProspero's validated XI register snapshot, not code bytes. */
fbt:orbis:sce_thread_xi_enter:entry
/pid == target && detail && ((struct xi_ctx *)arg1)->xc_gpr[0] == 101/
{
 this->x=(struct xi_ctx *)arg1;
 printf("RPD4 NETABORT ns=%d pid=%d tid=%d a=%x,%x,%x,%x,%x,%x\n",
 timestamp,pid,tid,this->x->xc_gpr[7],this->x->xc_gpr[6],this->x->xc_gpr[2],
 this->x->xc_gpr[10],this->x->xc_gpr[8],this->x->xc_gpr[9]);
}
dtrace:::ERROR
{ printf("RPD4 ERROR ns=%d pid=%d tid=%d epid=%d action=%d offset=%d fault=%d address=%x\n",timestamp,pid,tid,arg1,arg2,arg3,arg4,arg5); }
tick-1s
/secs >= 230 || (exited_at != 0 && secs >= exited_at + 3)/
{
 printf("RPD4 END ns=%d target=%d iterations=%d exited=%d\n",timestamp,target,loops,exited_at != 0);
 exit(0);
}
END
{
 printa("RPD4 ENTRYCOUNT mod=%s fn=%s count=%@d\n",@entries);
 printa("RPD4 RETURNCOUNT mod=%s fn=%s errno=%d count=%@d\n",@returns);
 printa("RPD4 IPCENTRYCOUNT op=%x count=%@d\n",@ipc_entries);
 printa("RPD4 IPCRETURNCOUNT op=%x errno=%d count=%@d\n",@ipc_returns);
}
