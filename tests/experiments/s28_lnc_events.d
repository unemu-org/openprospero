/* Read-only VM observer for op-hdt.30, not a retail measurement or an ABI
 * implementation. Arguments $1/$2: target PID and initial TID, supplied by
 * S24 --observer; they are printed only.
 *
 * Records the Lnc event queue around a title launch, in every process of
 * the jail: queue sends (IPMI 0x254) and receives (0x251/0x252) whose
 * message is exactly 0x1558 bytes, the Lnc event size READ from ShellCore's
 * broadcaster and libSceSystemService's ShellUI receive. Only the event
 * type (+0x0), title (+0x4, 16 bytes), app ID (+0x14), app type (+0x18) and
 * error code (+0x102c) are decoded; no other payload is copied. SceLncService
 * invocations of methods 0x3002f (app status list) and 0x3001b (title ID by
 * app ID) record only their transport and method results; 0x30013 (the
 * caller's own app status) also records its three output words. eboot.bin faults
 * add RBP and R12-R15 to the main trace's fault record.
 * Raw records are bounded; counts at END are uncapped.
 * Print numeric registers, never ustack()/usym() (see
 * s27_automounter_boundary.d). */
#pragma D option quiet
#pragma D option bufsize=8m
#pragma D option dynvarsize=8m
#pragma D option strsize=32

BEGIN {
 origin = timestamp;
 printf("S28-LNC pid %d main %d uptime_ms %d\n", $1, $2, timestamp/1000000);
}

syscall:orbis:orbis_ipmimgr_call:entry /arg0 == 0x254 && arg4 >= 24/ {
 this->a = (uint64_t *)copyin(arg3, 24);
 self->send = this->a[2] == 0x1558 ? this->a[1] : 0;
 self->kid = arg1; self->queue = this->a[0];
}
syscall:orbis:orbis_ipmimgr_call:entry /self->send != 0/ {
 this->h = (uint32_t *)copyin(self->send, 0x1c);
 self->type = this->h[0]; self->app = this->h[5]; self->apptype = this->h[6];
 self->err = *(int32_t *)copyin(self->send + 0x102c, 4);
 self->title = copyinstr(self->send + 4, 16);
}
syscall:orbis:orbis_ipmimgr_call:return /self->send != 0/ {
 @sends[execname, errno] = count();
}
syscall:orbis:orbis_ipmimgr_call:return /self->send != 0 && sends < 512/ {
 sends++;
 printf("%d lnc-send pid %d %s tid %d kid 0x%x queue %d errno %d type 0x%x title %s app 0x%x apptype %d error 0x%x\n",
     timestamp/1000000, pid, execname, tid, self->kid, self->queue, errno,
     self->type, self->title, self->app, self->apptype, self->err);
}
syscall:orbis:orbis_ipmimgr_call:return /self->send != 0/ {
 self->send = 0;
}

syscall:orbis:orbis_ipmimgr_call:entry
/(arg0 == 0x252 && arg4 >= 32) || (arg0 == 0x251 && arg4 >= 40)/ {
 this->a = (uint64_t *)copyin(arg3, 32);
 self->recv = this->a[3] == 0x1558 ? this->a[1] : 0;
 self->size = this->a[2]; self->kid = arg1; self->queue = this->a[0];
 self->op = arg0;
}
syscall:orbis:orbis_ipmimgr_call:return /self->recv != 0/ {
 @receives[execname, self->op, errno] = count();
}
syscall:orbis:orbis_ipmimgr_call:return /self->recv != 0 && errno == 0 && receives < 512/ {
 receives++;
 this->h = (uint32_t *)copyin(self->recv, 0x1c);
 printf("%d lnc-recv pid %d %s tid %d op 0x%x kid 0x%x queue %d size %d type 0x%x title %s app 0x%x apptype %d error 0x%x\n",
     timestamp/1000000, pid, execname, tid, self->op, self->kid, self->queue,
     *(uint64_t *)copyin(self->size, 8), this->h[0],
     copyinstr(self->recv + 4, 16), this->h[5], this->h[6],
     *(int32_t *)copyin(self->recv + 0x102c, 4));
}
syscall:orbis:orbis_ipmimgr_call:return /self->recv != 0/ {
 self->recv = 0;
}

/* struct sce_ipmi_invoke: method at +0x0, method-result pointer at +0x20. */
syscall:orbis:orbis_ipmimgr_call:entry /arg0 == 0x320 && arg4 >= 48/ {
 this->i = (uint32_t *)copyin(arg3, 48);
 self->method = this->i[0] == 0x3002f || this->i[0] == 0x3001b ||
     this->i[0] == 0x30013 ? this->i[0] : 0;
 self->mresult = *(uint64_t *)copyin(arg3 + 0x20, 8);
 self->mout = this->i[0] == 0x30013 && this->i[2] >= 1 ?
     *(uint64_t *)copyin(arg3 + 0x18, 8) : 0;
 self->kid = arg1;
}
/* READ: 0x30013 (LncUtil.GetAppStatus) has one 12-byte output: app ID,
 * launch-request app ID, app type. struct sce_ipmi_buffer: data at +0x0. */
syscall:orbis:orbis_ipmimgr_call:return /self->mout != 0 && errno == 0 && status_records < 64/ {
 status_records++;
 this->o = (uint32_t *)copyin(*(uint64_t *)copyin(self->mout, 8), 12);
 printf("%d lnc-appstatus pid %d %s tid %d method_result 0x%x app 0x%x request 0x%x type %d\n",
     timestamp/1000000, pid, execname, tid, *(uint32_t *)copyin(self->mresult, 4),
     this->o[0], this->o[1], this->o[2]);
}
syscall:orbis:orbis_ipmimgr_call:return /self->mout != 0/ {
 self->mout = 0;
}
syscall:orbis:orbis_ipmimgr_call:return /self->method != 0 && invokes < 256 && errno == 0/ {
 invokes++;
 printf("%d lnc-invoke pid %d %s tid %d kid 0x%x method 0x%x errno 0 method_result 0x%x\n",
     timestamp/1000000, pid, execname, tid, self->kid, self->method,
     *(uint32_t *)copyin(self->mresult, 4));
}
syscall:orbis:orbis_ipmimgr_call:return /self->method != 0 && invokes < 256 && errno != 0/ {
 invokes++;
 printf("%d lnc-invoke pid %d %s tid %d kid 0x%x method 0x%x errno %d\n",
     timestamp/1000000, pid, execname, tid, self->kid, self->method, errno);
}
syscall:orbis:orbis_ipmimgr_call:return /self->method != 0/ {
 @invokes[execname, self->method, errno] = count();
 self->method = 0;
}

proc:::exec-success /exec_records < 64/ {
 exec_records++;
 printf("%d exec pid %d %s\n", timestamp/1000000, pid, execname);
}
proc:::exit /execname == "eboot.bin"/ {
 printf("%d exit pid %d %s reason %d\n", timestamp/1000000, pid, execname, arg0);
}
fbt::trapsignal:entry /execname == "eboot.bin" && fault_records < 16/ {
 fault_records++;
 this->ksi = (struct ksiginfo *)arg1;
 printf("%d fault pid %d tid %d signal %d rip 0x%x rbp 0x%x r12 0x%x r13 0x%x r14 0x%x r15 0x%x\n",
     timestamp/1000000, pid, tid, this->ksi->ksi_info.si_signo, uregs[R_RIP],
     uregs[R_RBP], uregs[R_R12], uregs[R_R13], uregs[R_R14], uregs[R_R15]);
}
/* READ (op-hdt.30): at the app.exe.sprx +0x11feee8 fault RBX holds the
 * AppInfo constructor's closure (captured app ID at +0x18, returned managed
 * title string at +0x10) and R15 the AppInfo object (Metadata at +0x28).
 * Only these scalars and at most 16 UTF-16 title units are copied, for the
 * first SIGSEGV of each process. */
fbt::trapsignal:entry /execname == "eboot.bin" && closure_records[pid] == 0 &&
 ((struct ksiginfo *)arg1)->ksi_info.si_signo == 11 && uregs[R_RBX] != 0/ {
 closure_records[pid] = 1;
 this->c = (uint64_t *)copyin(uregs[R_RBX] + 0x10, 16);
 self->title_ptr = this->c[0];
 printf("%d fault-closure pid %d tid %d rbx 0x%x app 0x%x title_ptr 0x%x\n",
     timestamp/1000000, pid, tid, uregs[R_RBX], (uint32_t)this->c[1], this->c[0]);
}
fbt::trapsignal:entry /self->title_ptr != 0/ {
 this->s = (uint32_t *)copyin(self->title_ptr + 0x10, 4);
 this->u = (uint16_t *)copyin(self->title_ptr + 0x14, 32);
 printf("fault-title len %d units %c%c%c%c%c%c%c%c%c%c%c%c\n", this->s[0],
     this->u[0], this->u[1], this->u[2], this->u[3], this->u[4], this->u[5],
     this->u[6], this->u[7], this->u[8], this->u[9], this->u[10], this->u[11]);
}
fbt::trapsignal:entry /self->title_ptr != 0/ {
 self->title_ptr = 0;
}
/* READ: ApplicationMonitor's static AppStatus (12 bytes, app ID first) is
 * reached through the pointer slot at app.exe.sprx +0x297ec00; the image
 * base is the fault RIP minus +0x11feee8. */
fbt::trapsignal:entry /execname == "eboot.bin" && self_records[pid] == 0 &&
 ((struct ksiginfo *)arg1)->ksi_info.si_signo == 11 &&
 (uregs[R_RIP] & 0xfff) == 0xee8/ {
 self_records[pid] = 1;
 this->slot = *(uint64_t *)copyin(uregs[R_RIP] - 0x11feee8 + 0x297ec00, 8);
 this->st = (uint32_t *)copyin(this->slot, 12);
 printf("fault-self pid %d slot 0x%x app 0x%x request 0x%x type %d\n", pid,
     this->slot, this->st[0], this->st[1], this->st[2]);
}
fbt::trapsignal:entry /execname == "eboot.bin" && closure_metadata[pid] == 0 &&
 ((struct ksiginfo *)arg1)->ksi_info.si_signo == 11 && uregs[R_R15] != 0/ {
 closure_metadata[pid] = 1;
 printf("fault-appinfo pid %d r15 0x%x metadata 0x%x\n", pid, uregs[R_R15],
     *(uint64_t *)copyin(uregs[R_R15] + 0x28, 8));
}

END {
 printa("count send %s errno %d: %@d\n", @sends);
 printa("count recv %s op 0x%x errno %d: %@d\n", @receives);
 printa("count invoke %s method 0x%x errno %d: %@d\n", @invokes);
}
