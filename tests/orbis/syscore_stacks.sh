#!/bin/sh
# S24 final userspace stacks, before teardown. Source with R and JID set.
# At most 32 processes, 4096 threads/process, 64 frames/thread, 256 MiB/core,
# 1 MiB text/process; every external debugger has a deadline. Cores are transient.
stack_snapshot() {
    ps -ax -o jid= -o pid= -o comm= | awk -v j="$JID" '
        $1==j && ($3 ~ /GnmCompositor/ || $3=="eboot.bin" || $3 ~ /ShellUI/ || $3 ~ /ShellCore/) {print $2}' |
        head -32 > "$R/stack-pids"
    if [ ! -s "$R/stack-pids" ]; then echo 'stacks: no target processes alive'; fi
    while read -r stack_pid; do
        echo "--- userspace stacks pid=$stack_pid"
        timeout -k 2 5 procstat -t "$stack_pid" 2>&1 | head -4097
        stack_ok=0
        stack_debugger=
        if command -v lldb >/dev/null 2>&1; then stack_debugger=lldb
        elif command -v gdb >/dev/null 2>&1; then stack_debugger=gdb; fi
        if command -v gcore >/dev/null 2>&1 && [ -n "$stack_debugger" ]; then
            (ulimit -f 524288; timeout -k 2 20 gcore -c "$R/stacks.core" "$stack_pid") > "$R/stack-core.log" 2>&1
            stack_core_rc=$?
            echo "gcore-rc=$stack_core_rc"
            head -c 4096 "$R/stack-core.log"
            if [ "$stack_core_rc" -eq 0 ]; then
                if [ "$stack_debugger" = lldb ]; then
                    (ulimit -f 2048; timeout -k 2 20 lldb --batch -c "$R/stacks.core" \
                        -o 'thread backtrace all -c 64') > "$R/stack-debug.log" 2>&1
                else
                    (ulimit -f 2048; timeout -k 2 20 gdb -nx -batch -c "$R/stacks.core" \
                        -ex 'set pagination off' -ex 'thread apply all bt 64') > "$R/stack-debug.log" 2>&1
                fi
                stack_debug_rc=$?
                echo "debugger=$stack_debugger rc=$stack_debug_rc"
                head -c 1048576 "$R/stack-debug.log"
                [ "$stack_debug_rc" -ne 0 ] || stack_ok=1
            fi
            rm -f "$R/stacks.core"
        fi
        if [ "$stack_ok" -eq 0 ]; then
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
        fi
    done < "$R/stack-pids"
}
stack_snapshot
