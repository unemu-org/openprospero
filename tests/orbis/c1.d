/* SPDX-License-Identifier: BSD-2-Clause
 * Sparse amd64 oracle capture. H substitutes @IMAGE@ with its validated
 * MAXCOMLEN basename. No -Z: missing probes are errors. No payload pointer
 * reads, transcripts, profile samples or per-compile reports. The syscall
 * entry frame holds raw r10 in tf_rcx (FreeBSD fast_syscall); decoded getppid
 * args are empty. XI forwards the same six raw registers into this frame.
 * Diagnostic phase snapshots occur BEFORE the corresponding kernel marker.
 * DTrace buffers may reorder lines across CPUs: H validates by timestamp.
 */
#pragma D option quiet
#pragma D option bufsize=4m

BEGIN { printf("C1|1|BEGIN|%llu\n", timestamp); }

proc:::exec-success
/execname == "@IMAGE@"/
{ printf("C1|1|EXEC|%d|%d|%llu\n", pid, tid, timestamp); }

sce:xi::register-process
/execname == "@IMAGE@"/
{ printf("C1|1|REGISTER|%d|%d|%llu|%llu\n", pid, tid, timestamp, arg0); }

sce:xi::report
/execname == "@IMAGE@"/
{ printf("C1|1|REPORT|%d|%d|%llu|%llu|%llu|%llu|%llu\n",
    pid, tid, timestamp, arg0, arg1, arg2, arg3); }

syscall:orbis:getppid:entry
/execname == "@IMAGE@"/
{ printf("C1|1|MARK|%d|%d|%llu|%llu|%llu|%llu|%llu|%llu|%llu\n",
    pid, tid, timestamp, curthread->td_frame->tf_rdi,
    curthread->td_frame->tf_rsi, curthread->td_frame->tf_rdx,
    curthread->td_frame->tf_rcx, curthread->td_frame->tf_r8,
    curthread->td_frame->tf_r9); }

sce:xi::refused,
sce:xi::contained,
fbt:kernel:trapsignal:entry
/execname == "@IMAGE@"/
{ printf("C1|1|INVALID|unexpected-signal-or-refusal\n"); }

proc:::exit
/execname == "@IMAGE@"/
{ printf("C1|1|EXIT|%d|%d|%llu\n", pid, tid, timestamp); }

ERROR { printf("C1|1|INVALID|dtrace-error\n"); exit(1); }
END { printf("C1|1|END|%llu\n", timestamp); }
