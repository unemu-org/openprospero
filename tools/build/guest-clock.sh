#!/bin/sh
# PROVIDE: op_clock
# REQUIRE: sysctl
# BEFORE: jail
# KEYWORD: nojail
# The shared image opts into TSC only for the launcher's KVM product marker.
. /etc/rc.subr

name=op_clock
start_cmd=op_clock_start
stop_cmd=":"

op_clock_start()
{
    product=$(kenv -q smbios.system.product) || product=unknown
    if [ "$product" = OpenProspero-KVM-TSC ]; then
        invariant=$(sysctl -n kern.timecounter.invariant_tsc) || return 1
        smp=$(sysctl -n kern.timecounter.smp_tsc) || return 1
        # Keep FreeBSD's synchronization test authoritative. A failed test
        # must not be overridden by forcing a negative-quality counter.
        [ "$invariant:$smp" = 1:1 ] || {
            echo 'op-clock: ERROR KVM TSC invariance/synchronization unavailable'
            return 1
        }
        choices=$(sysctl -n kern.timecounter.choice) || return 1
        selected=
        for choice in $choices; do
            case $choice in
            TSC\(*\)|TSC-low\(*\))
                quality=${choice#*(}; quality=${quality%)}
                case $quality in ''|*[!0-9]*) continue ;; esac
                selected=${choice%%(*}
                break ;;
            esac
        done
        [ -n "$selected" ] || {
            echo 'op-clock: ERROR no usable KVM TSC timecounter'
            return 1
        }
        sysctl "kern.timecounter.hardware=$selected" >/dev/null || return 1
    fi
    active=$(sysctl -n kern.timecounter.hardware) || return 1
    echo "op-clock: product=$product timecounter=$active"
}

load_rc_config "$name"
run_rc_command "$1"
