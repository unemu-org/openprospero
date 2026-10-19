#!/usr/sbin/dtrace -s
/*
 * Trace every Orbis personality system call with arguments, result and
 * errno, plus unknown-syscall hits. Needs: kldload systrace_orbis sdt
 * (orbis.ko itself loads at boot; sdt is loaded by dtraceall; orbis:::nosys
 * and sce:::mdbg-out-text are SDT probes).
 * Optional: -p PID or a predicate on execname.
 */
#pragma D option quiet

syscall:orbis::entry
{
	printf("%d %s %s(0x%x, 0x%x, 0x%x, 0x%x, 0x%x)\n", pid, execname,
	    probefunc, arg0, arg1, arg2, arg3, arg4);
}

syscall:orbis::return
{
	printf("%d %s %s = %d errno %d\n", pid, execname, probefunc,
	    (int)arg0, errno);
}

orbis:::nosys
{
	printf("%d %s unknown syscall %d rip 0x%x\n", pid, execname,
	    (int)arg0, arg1);
}

sce:::mdbg-out-text
{
	printf("%d %s klog %s\n", pid, execname, stringof(arg1));
}
