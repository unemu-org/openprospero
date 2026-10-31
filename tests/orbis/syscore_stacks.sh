#!/bin/sh
# S24 final userspace stacks, before teardown. Source with R and JID set.
# At most 32 processes, 4096 threads/process, 64 frames/thread, 1 MiB text/process.
# Do not ptrace live services: a size limit or timeout killing gcore/debugger
# also kills its attached process on FreeBSD. See s28-pad-restart.md.
stack_snapshot() {
    ps -ax -o jid= -o pid= -o comm= | awk -v j="$JID" '
        $1==j && ($3 ~ /GnmCompositor/ || $3=="eboot.bin" || $3 ~ /ShellUI/ || $3 ~ /ShellCore/) {print $2}' |
        head -32 > "$R/stack-pids"
    if [ ! -s "$R/stack-pids" ]; then echo 'stacks: no target processes alive'; fi
    while read -r stack_pid; do
        echo "--- userspace stacks pid=$stack_pid"
        timeout -k 2 5 procstat -t "$stack_pid" 2>&1 | head -4097
        echo 'DTrace ustack snapshot: scheduled threads only; compare tid records with procstat inventory for missing sleepers'
        cat > "$R/stacks.d" <<'EOF'
#pragma D option quiet
#pragma D option bufsize=1m
#pragma D option dynvarsize=4m
BEGIN { printf("STACKS-READY\n"); }
profile-97, sched:::off-cpu
/pid == $1 && !stack_seen[tid] && stack_count[cpu] < 4096 / $2/ {
 stack_seen[tid] = 1; stack_count[cpu]++;
 printf("ustack pid %d tid %d pc 0x%x\n", pid, tid, uregs[R_RIP]);
 ustack(64);
}
tick-2s { exit(0); }
EOF
        (ulimit -f 2048; timeout -k 2 8 dtrace -Z -s "$R/stacks.d" \
            "$stack_pid" "$(sysctl -n hw.ncpu)") > "$R/stack-dtrace.log" 2>&1
        echo "ustack-rc=$?"
        head -c 1048576 "$R/stack-dtrace.log"
    done < "$R/stack-pids"
}
stack_snapshot
