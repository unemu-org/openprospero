#!/bin/sh
# S24 (op-mol.3): one exploratory start of the original SceSysCore in the jail "sony".
# Run by tests/orbis/syscore_explore.py from a read-only ISO mounted at /mnt, as root in prison0,
# with stdout on the result port (/dev/cuau1). NOT part of the gate (tests/orbis/run.py).
#
# /mnt/s24.conf sets:
#   PROG         the Sony executable to start in the jail (default /system/sys/SceSysCore.elf)
#   WAIT         seconds to let it run (bounded; it is killed afterwards)
#   WORKAROUNDS  space-separated names of environment workarounds (case below); each one is
#                recorded in the output, because it changes what the run shows
#
# Output sections start with "=== <name> ===" lines; syscore_explore.py splits them into files.
set -u
echo "=== setup ==="
ncpu=$(sysctl -n hw.ncpu) || ncpu=
echo "hw.ncpu=$ncpu"
case $ncpu in
''|*[!0-9]*)
	echo 'ERROR: Sony guests require at least 8 CPUs; hw.ncpu could not be read'
	echo "=== end ==="
	exit 1 ;;
esac
if [ "$ncpu" -lt 8 ]; then
	echo "ERROR: Sony guests require at least 8 CPUs; hw.ncpu=$ncpu. Boot with SMP=8; logical-core remapping is not implemented."
	echo "=== end ==="
	exit 1
fi
PROG=/system/sys/SceSysCore.elf
WAIT=60
WORKAROUNDS=
. /mnt/s24.conf
J=/jails/sony
R=/tmp/s24          # host-side results
W=/tmp/s24w         # the process's cwd and core directory (same path in the jail: nullfs of /)
rm -rf $R $W; mkdir -p $R $W

uname -v
echo "prog=$PROG wait=$WAIT workarounds=$WORKAROUNDS"
# op-mol.34: record the actual network namespace before Sony startup. S24
# must use the rebuilt image; inherited host networking cannot exercise r39's fix.
jls -n -j sony vnet
if [ "$(jexec sony sysctl -n security.jail.vnet)" != 1 ]; then
	echo 'ERROR: sony must own a VNET; rebuild the VM image'
	exit 1
fi
echo '--- host interfaces before Sony startup'
ifconfig -a
echo '--- sony interfaces before Sony startup'
jexec sony ifconfig -a
kldload -n systrace_orbis sdt dtraceall; echo kldload-rc=$?
sysctl kern.corefile="$W/%N.%P.core" kern.coredump=1 kern.logsigexit=1
for w in $WORKAROUNDS; do
	echo "workaround: $w"
	case $w in
	userdirs)   # writable trees SysCore/ShellCore use (s23 section 3)
		mkdir -p /user/data /user/home /user/system /system_data/settings /system_data/priv \
		    /system_tmp /data ;;
	kernelsys)  # the loader always maps /system/common/lib/libkernel.sprx (SCE_LIBKERNEL_PATH);
		    # put the system variant there (the image runs in snapshot mode)
		cp -f /system/common/lib/libkernel_sys.sprx /system/common/lib/libkernel.sprx ;;
	*)	echo "unknown workaround $w"; exit 2 ;;
	esac
done
ls -la $J/dev | head -40
JID=$(jls -j sony jid)
DRAIN_PIDS=$(pgrep -j sony -f -x '/bin/cat -u')
set -- $DRAIN_PIDS
if [ "$#" -ne 2 ]; then echo "missing or ambiguous jail terminal drains"; exit 1; fi
for d in $DRAIN_PIDS; do
	case "$d" in ''|*[!0-9]*) echo "invalid terminal drain pid"; exit 1 ;; esac
done

cat > $R/trace.d <<'EOF'
#pragma D option quiet
#pragma D option bufsize=32m
#pragma D option switchrate=20hz
#pragma D option dynvarsize=32m
#pragma D option strsize=256
BEGIN { t0 = timestamp; printf("S24-DT-READY\n"); }
syscall:orbis::entry {
	self->a0 = arg0; self->a1 = arg1; self->a2 = arg2; self->a3 = arg3; self->a4 = arg4;
	self->a5 = arg5;
}
syscall:orbis::entry { @calls[execname, probefunc] = count(); }
/* Missing slots have no systrace argument decoder. Read the amd64 syscall
 * registers so #251's zero argN values cannot be mistaken for rfork flags.
 * Keep the live names too, for the implementation re-run. RIP identifies the
 * library syscall site; the remaining registers may be wrapper state, not
 * additional kernel arguments (rfork takes only flags).
 */
syscall:orbis::entry
/probefunc == "#251" || probefunc == "rfork" || probefunc == "orbis_rfork"/ {
	printf("%6d %d %s rfork tid %d flags 0x%x regs(0x%x, 0x%x, 0x%x, 0x%x, 0x%x, 0x%x) rip 0x%x\n",
	    (timestamp - t0) / 1000000, pid, execname, tid, (uint32_t)uregs[R_RDI],
	    uregs[R_RDI], uregs[R_RSI], uregs[R_RDX], uregs[R_R10], uregs[R_R8], uregs[R_R9],
	    uregs[R_RIP]);
}
/* op-mol.15: UNIMPL slots have no argument decoder. Capture raw registers
 * and pair selectors with results; keep these probes when adapters become live.
 * r9 is intentional state in Sony's umtx wrappers; its meaning is unverified.
 */
syscall:orbis::entry
/probefunc == "#454" || probefunc == "_umtx_op" || probefunc == "orbis_umtx_op"/ {
	self->umtx = 1;
	self->umtx_op = (int)uregs[R_RSI];
	printf("%6d %d %s umtx tid %d op %d obj 0x%x val 0x%x uaddr1 0x%x uaddr2 0x%x r9 0x%x rip 0x%x\n",
	    (timestamp - t0) / 1000000, pid, execname, tid, self->umtx_op,
	    uregs[R_RDI], uregs[R_RDX], uregs[R_R10], uregs[R_R8], uregs[R_R9], uregs[R_RIP]);
}
syscall:orbis::return /self->umtx/ {
	printf("%6d %d %s umtx tid %d op %d = %d errno %d\n",
	    (timestamp - t0) / 1000000, pid, execname, tid, self->umtx_op, (int)arg0, errno);
	self->umtx = 0; self->umtx_op = 0;
}
syscall:orbis::entry
/probefunc == "#609" || probefunc == "budget_getid" || probefunc == "orbis_budget_getid"/ {
	self->budget_getid = 1;
	printf("%6d %d %s budget_getid tid %d regs(0x%x, 0x%x, 0x%x, 0x%x, 0x%x, 0x%x) rip 0x%x\n",
	    (timestamp - t0) / 1000000, pid, execname, tid,
	    uregs[R_RDI], uregs[R_RSI], uregs[R_RDX], uregs[R_R10], uregs[R_R8], uregs[R_R9],
	    uregs[R_RIP]);
}
syscall:orbis::return /self->budget_getid/ {
	printf("%6d %d %s budget_getid tid %d = %d errno %d\n",
	    (timestamp - t0) / 1000000, pid, execname, tid, (int)arg0, errno);
	self->budget_getid = 0;
}
/* Observe exec attempts even before 59 is live, including their path. */
syscall:orbis::entry
/probefunc == "#59" || probefunc == "execve" || probefunc == "orbis_execve"/ {
	printf("%6d %d %s execve tid %d regs(0x%x, 0x%x, 0x%x) rip 0x%x\n",
	    (timestamp - t0) / 1000000, pid, execname, tid, uregs[R_RDI], uregs[R_RSI],
	    uregs[R_RDX], uregs[R_RIP]);
}
syscall:orbis::entry
/(probefunc == "#59" || probefunc == "execve" || probefunc == "orbis_execve") &&
    uregs[R_RDI] != 0/ {
	printf("%6d %d %s execve path %s\n", (timestamp - t0) / 1000000, pid, execname,
	    copyinstr(uregs[R_RDI]));
}
orbis:::nosys { printf("%6d %d %s nosys %d\n", (timestamp - t0) / 1000000, pid, execname, (int)arg0); }
syscall:orbis::return /errno != 0/ {
	printf("%6d %d %s fail %s(0x%x, 0x%x, 0x%x, 0x%x) = %d errno %d\n", (timestamp - t0) / 1000000,
	    pid, execname, probefunc, self->a0, self->a1, self->a2, self->a3, (int)arg0, errno);
	@fail[execname, probefunc, errno] = count();
}
/* path or name argument in arg0 */
syscall:orbis::return
/self->a0 != 0 && (probefunc == "open" || probefunc == "access" || probefunc == "mkdir" ||
    probefunc == "compat11.stat" || probefunc == "compat11.lstat" || probefunc == "readlink" ||
    probefunc == "chdir" || probefunc == "unlink" || probefunc == "rename" ||
    probefunc == "rmdir" || probefunc == "truncate" || probefunc == "compat11.statfs" ||
    probefunc == "chmod" || probefunc == "compat12.shm_open" || probefunc == "shm_unlink" ||
    probefunc == "orbis_evf_create" || probefunc == "orbis_evf_open" ||
    probefunc == "orbis_namedobj_create" || probefunc == "dynlib_load_prx" ||
    probefunc == "ksem_open" || probefunc == "kmq_open")/ {
	printf("%6d %d %s path %s(\"%s\", 0x%x) = %d errno %d\n", (timestamp - t0) / 1000000, pid,
	    execname, probefunc, copyinstr(self->a0), self->a1, (int)arg0, errno);
}
/* path in arg1 */
syscall:orbis::return
/self->a1 != 0 && (probefunc == "openat" || probefunc == "mkdirat" ||
    probefunc == "compat11.fstatat" || probefunc == "unlinkat")/ {
	printf("%6d %d %s path %s(%d, \"%s\") = %d errno %d\n", (timestamp - t0) / 1000000, pid,
	    execname, probefunc, (int)self->a0, copyinstr(self->a1), (int)arg0, errno);
}
/* Sony semaphores (549-556): args from registers, systrace has no layout for them */
syscall:orbis::entry /probefunc == "#549" || probefunc == "#550" || probefunc == "#551" ||
    probefunc == "#552" || probefunc == "#553" || probefunc == "#554" || probefunc == "#555" ||
    probefunc == "#556"/ {
	self->sem = 1;
	printf("%6d %d %s sema %s(0x%x, 0x%x, 0x%x, 0x%x)\n", (timestamp - t0) / 1000000, pid,
	    execname, probefunc, uregs[R_RDI], uregs[R_RSI], uregs[R_RDX], uregs[R_R10]);
}
syscall:orbis::entry /(probefunc == "#549" || probefunc == "#551") && uregs[R_RDI] != 0/ {
	printf("%6d %d %s sema name %s\n", (timestamp - t0) / 1000000, pid, execname,
	    copyinstr(uregs[R_RDI]));
}
syscall:orbis::return /self->sem/ {
	self->sem = 0;
	printf("%6d %d %s sema %s = %d errno %d\n", (timestamp - t0) / 1000000, pid, execname,
	    probefunc, (int)arg0, errno);
}
/* the MIB (first two levels) and, for name2oid, the name of a failed sysctl */
syscall:orbis:orbis_sysctl:return /errno != 0/ {
	this->m = (int *)copyin(self->a0, 8);
	printf("%6d %d %s sysctl mib %d.%d len %d = errno %d\n", (timestamp - t0) / 1000000, pid,
	    execname, this->m[0], this->m[1], (int)self->a1, errno);
}
syscall:orbis:orbis_sysctl:return /errno != 0 && self->a1 >= 4/ {
	this->m = (int *)copyin(self->a0, 16);
	printf("%6d %d %s sysctl mib4 %d.%d.%d.%d\n", (timestamp - t0) / 1000000, pid, execname,
	    this->m[0], this->m[1], this->m[2], this->m[3]);
}
syscall:orbis:orbis_sysctl:return /errno != 0 && self->a4 != 0 && self->a5 > 0 && self->a5 < 128/ {
	printf("%6d %d %s sysctl name %s\n", (timestamp - t0) / 1000000, pid, execname,
	    copyinstr(self->a4, self->a5));
}
/* 612: the flag word the kernel answered (op-mol.8) */
syscall:orbis:orbis_get_proc_type_info:return /errno == 0/ {
	this->q = (uint32_t *)copyin(self->a0, 16);
	printf("%6d %d %s proc_type_info flags 0x%x\n", (timestamp - t0) / 1000000, pid, execname,
	    this->q[3]);
}
syscall:orbis:orbis_ipmimgr_call:entry {
	printf("%6d %d %s ipmi op 0x%x kid 0x%x args 0x%x size %d cookie 0x%x tid %d\n",
	    (timestamp - t0) / 1000000, pid, execname, arg0, arg1, arg3, (int)arg4, arg5, tid);
}
/* op 0x10 (diagnostic event, op-mol.10): the argument block as raw words */
syscall:orbis:orbis_ipmimgr_call:entry /arg0 == 0x10 && arg3 != 0 && arg4 >= 64/ {
	this->w = (uint64_t *)copyin(arg3, 64);
	printf("%6d %d %s ipmi 0x10 words %016x %016x %016x %016x %016x %016x %016x %016x\n",
	    (timestamp - t0) / 1000000, pid, execname, this->w[0], this->w[1], this->w[2],
	    this->w[3], this->w[4], this->w[5], this->w[6], this->w[7]);
}
syscall:orbis:orbis_ipmimgr_call:entry /arg0 == 0x10 && arg3 != 0 && arg4 >= 8 && arg4 < 64/ {
	this->w = (uint64_t *)copyin(arg3, 8);
	printf("%6d %d %s ipmi 0x10 word0 %016x\n", (timestamp - t0) / 1000000, pid, execname,
	    this->w[0]);
}
/* every 622 return: syscall status and the result32 word */
syscall:orbis:orbis_ipmimgr_call:return /self->a2 != 0/ {
	this->r = (int *)copyin(self->a2, 4);
	printf("%6d %d %s ipmi op 0x%x = %d errno %d result32 %d\n", (timestamp - t0) / 1000000,
	    pid, execname, self->a0, (int)arg0, errno, this->r[0]);
}
/* kernel side of op 0x10 (absent from kernels before op-mol.10; dtrace -Z tolerates that) */
sce:::ipmi-diag {
	this->k = (uint64_t *)arg5;
	printf("%6d %d %s sdt ipmi-diag kid 0x%x size %d %016x %016x %016x %016x %016x %016x %016x %016x\n",
	    (timestamp - t0) / 1000000, arg0, execname, arg1, (int)arg2, this->k[0], this->k[1],
	    this->k[2], this->k[3], this->k[4], this->k[5], this->k[6], this->k[7]);
}
proc:::create {
	printf("%6d %d %s proc create child %d\n", (timestamp - t0) / 1000000, pid, execname,
	    args[0]->p_pid);
}
proc:::exec { printf("%6d %d %s proc exec %s\n", (timestamp - t0) / 1000000, pid, execname,
	    stringof(arg0)); }
proc:::exec-failure { printf("%6d %d %s proc exec-failure %d\n", (timestamp - t0) / 1000000, pid,
	    execname, arg0); }
proc:::exec-success { printf("%6d %d %s proc exec-success\n", (timestamp - t0) / 1000000, pid,
	    execname); }
proc:::exit { printf("%6d %d %s proc exit reason %d\n", (timestamp - t0) / 1000000, pid, execname,
	    arg0); }
proc:::signal-send /execname != "dtrace"/ {
	printf("%6d %d %s signal-send %d to %d (%s)\n", (timestamp - t0) / 1000000, pid, execname,
	    arg2, args[1]->p_pid, stringof(args[1]->p_comm));
}
sce:::dynlib-map { printf("%6d %d %s map handle %d %s base 0x%x text 0x%x-0x%x\n",
	    (timestamp - t0) / 1000000, arg0, execname, arg1, stringof(arg2), arg3, arg4, arg5); }
sce:::mdbg-out-text { printf("%6d %d %s mdbg %s\n", (timestamp - t0) / 1000000, pid, execname,
	    stringof(arg1)); }
END { printa("count %s %s %@d\n", @calls); printa("failcount %s %s errno %d: %@d\n", @fail); }
EOF
dtrace -Z -s $R/trace.d -o $R/dt.txt 2> $R/dt.err & D=$!
i=0; until grep -q S24-DT-READY $R/dt.txt 2>/dev/null || [ $i -ge 120 ] || ! kill -0 $D 2>/dev/null
do sleep 1; i=$((i+1)); done
echo dtrace-waited=$i
cat $R/dt.err

dmesg -c > /dev/null
cd $W
# jexec execs the command: $! is the Sony process.
jexec -d $W sony $PROG > $R/out.txt 2>&1 < /dev/null & P=$!
echo "started pid $P at $(date +%T)"

# rc.d/jail retains both base cat drains for the whole jail lifetime.
jpids() {
	# DRAIN_PIDS may hold one pid per line; awk -v rejects a newline in a value.
	ps -ax -o jid= -o pid= | awk -v j=$JID -v d="$(printf '%s ' $DRAIN_PIDS)" '
	    BEGIN { n=split(d,a); for(i=1;i<=n;i++) drain[a[i]]=1 }
	    $1 == j && !($2 in drain) { print $2 }'
}
snap() {
	echo "--- snapshot $1 at $(date +%T)"
	ps -axww -o jid,pid,ppid,pgid,stat,wchan,nlwp,time,comm,args | awk -v j=$JID 'NR == 1 || $1 == j'
	for p in $(jpids); do
		procstat -kk $p 2>&1 | head -60
	done
}
t=0
while [ $t -lt $WAIT ]; do
	case $t in 3|10|30) snap $t ;; esac
	if ! kill -0 $P 2>/dev/null && [ -z "$(jpids)" ]; then
		echo "jail empty after ${t}s"; break
	fi
	sleep 1; t=$((t+1))
done
alive=0; kill -0 $P 2>/dev/null && alive=1
echo "waited=$t prog-alive=$alive"

echo "=== final ==="
snap final
sysctl -n kern.sce.dynlib_maps
for p in $(jpids); do
	echo "--- procstat -f/-v/-t $p"
	# Bounded: a kernel bug in a descriptor or thread walk must not wedge the run.
	timeout -k 2 10 procstat -f $p 2>&1; echo "procstat-f-rc=$?"
	timeout -k 2 10 procstat -t $p 2>&1; echo "procstat-t-rc=$?"
	timeout -k 2 10 procstat -v $p 2>&1 | head -150
done
# Keep the jail-owned drain until clients' final output has been collected.
# Signal from inside the jail so a recycled pid cannot select a host process.
for p in $(jpids); do jexec sony kill -KILL "$p" 2>/dev/null; done
# Backstop independent of jpids: never wait unbounded on a live program.
i=0
while kill -0 $P 2>/dev/null && [ $i -lt 10 ]; do sleep 1; i=$((i+1)); done
if kill -0 $P 2>/dev/null; then
	echo "S24-WARN: program still alive after kill; jpids returned '$(jpids | tr '\n' ' ')'"
	kill -KILL $P 2>/dev/null
fi
wait $P; echo "prog-status=$?"
echo "left=$(jpids | wc -l | tr -d ' ')"

kill $D; wait $D
echo "=== stdout ==="
cat $R/out.txt
echo "=== terminal ==="
cat /var/log/orbis-sony-console.log
echo "=== deci ==="
cat /var/log/orbis-sony-deci.log
echo "=== klog ==="
dmesg
echo "=== trace ==="
grep -v S24-DT-READY $R/dt.txt
echo "=== cores ==="
for c in $W/*.core; do
	[ -e "$c" ] || continue
	echo "--- core $c"
	procstat -v $c 2>&1 | head -200
	lldb --batch -c $c -o 'register read' -o 'thread list' -o 'bt' 2>&1 | head -80
done
echo "=== files ==="
for d in /user /system_data /data /system_tmp; do
	[ -e $d ] && find $d -ls 2>&1 | head -40
done
echo "=== end ==="
