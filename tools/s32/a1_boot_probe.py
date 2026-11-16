#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Private A1 boot-probe staging and numeric evidence summaries (stdlib only).

The supervisor invokes a1-hvf-run.sh --boot-probe OUT. This module never boots
on import. Firmware is copied, never inspected, and all artifacts belong to OUT.
"""
from collections import Counter
import base64
import gzip
import json
import os
from pathlib import Path
import re
import shutil
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
import a1_hvf as fixtures

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'tests/orbis'))

CASES = ('xlate_lk_empty', 'xlate_lk_empty_public', 'mini-syscore')
SECTIONS = ('stdout', 'stderr', 'trace', 'traceerr', 'klog', 'terminal', 'deci', 'watchdog')
GUEST_TAG = 0x58490001
REFUSALS = dict(enumerate(('', 'XI_REFUSE_UNREGISTERED', 'XI_REFUSE_INDIRECT',
    'XI_REFUSE_ESCAPE', 'XI_REFUSE_NARG', 'XI_REFUSE_CTL', 'XI_REFUSE_TAG',
    'XI_REFUSE_GUEST_VA', 'XI_REFUSE_NATIVE_VA', 'XI_REFUSE_NATIVE_FD',
    'XI_REFUSE_NATIVE_SIG', 'XI_REFUSE_NATIVE_PROC', 'XI_REFUSE_BAND_FULL',
    'XI_REFUSE_NO_CTX', 'XI_REFUSE_ACCESSIBLE')))
HOST_REASONS = ('unsupported-signal', 'unbound-handle', 'outside-codemap',
    'compiled-no-exact-site', 'compiled-no-recovery-metadata',
    'engine-rejected-recovery-site', 'not-trap', 'exception-mismatch',
    'alignment-signal', 'exception-class', 'access-signal')

# Private scalar mmap arguments/results and VM layout only: no user-memory
# reads, strings or instruction addresses. They stay in the private trace,
# never the compact summary. td_sa is a real CTF member on both hosts.
# Refusal sysents have no Orbis sy_entry: the SDT event below counts guest 251.
# C preprocessor member aliases (notably td_retval) are absent from CTF.
# Declare thread locals before predicates/actions use them. Keep raw syscall
# args here: args[] types vary across the wildcard systrace entry probes.
DTRACE = r'''#pragma D option quiet
#pragma D option bufsize=16m
#pragma D option switchrate=10hz
self int bp_in;
self int bp_mmap;
self uint64_t bp_seq;
BEGIN { printf("BP-READY\n"); }
/* Descendants (for example an rfork child): numbers, first three scalar
 * arguments and errno only, on separate BC records the summary skips. */
syscall:orbis::entry /pid != BP_PID && progenyof(BP_PID)/ {
    printf("BC %u %d %d entry %u %d %d %d\n", timestamp, pid, tid,
        curthread->td_sa.code, (int64_t)curthread->td_sa.args[0],
        (int64_t)curthread->td_sa.args[1], (int64_t)curthread->td_sa.args[2]);
}
syscall:orbis::return /pid != BP_PID && progenyof(BP_PID)/ {
    printf("BC %u %d %d return %u %d %d\n", timestamp, pid, tid,
        curthread->td_sa.code, errno, (int64_t)curthread->td_uretoff.tdu_retval[0]);
}
syscall:orbis::entry /pid == BP_PID/ {
    self->bp_in = 1;
    printf("BP %u %d %d %u entry %u\n", timestamp, pid, tid,
        ++self->bp_seq, curthread->td_sa.code);
    self->bp_mmap = curthread->td_sa.code == 477;
    if (curthread->td_sa.code == 601) {
        printf("BP %u %d %d %u mdbg %d\n", timestamp, pid, tid,
            ++self->bp_seq, (int)curthread->td_sa.args[0]);
    }
}
/* Generated syscall name on both hosts: orbis_mmap, not mmap. Requiring
 * this exact probe also makes a broken/missing mmap provider fail preflight. */
syscall:orbis:orbis_mmap:entry /pid == BP_PID/ {
    printf("BP %u %d %d %u mmap %u %u %d %d %d %d\n",
        timestamp, pid, tid, ++self->bp_seq,
        (uint64_t)curthread->td_sa.args[0], (uint64_t)curthread->td_sa.args[1],
        (int)curthread->td_sa.args[2], (int)curthread->td_sa.args[3],
        (int)curthread->td_sa.args[4], (int64_t)curthread->td_sa.args[5]);
    printf("BP %u %d %d %u layout %u %u %u %u %u %u %u %u %u\n",
        timestamp, pid, tid, ++self->bp_seq,
        curthread->td_proc->p_vmspace->vm_stacktop,
        (uintptr_t)curthread->td_proc->p_vmspace->vm_maxsaddr,
        curthread->td_proc->p_vmspace->vm_ssize,
        curthread->td_proc->p_sysent->sv_usrstack,
        curthread->td_proc->p_sysent->sv_psstrings,
        curthread->td_proc->p_sysent->sv_shared_page_base,
        curthread->td_proc->p_vmspace->vm_shp_base,
        curthread->td_proc->p_vmspace->vm_map.header.start,
        curthread->td_proc->p_vmspace->vm_map.header.end);
}
fbt::kern_mmap:return /pid == BP_PID && self->bp_mmap/ {
    printf("BP %u %d %d %u native-map %d %u\n", timestamp, pid, tid,
        ++self->bp_seq, (int)arg1,
        arg1 == 0 ? curthread->td_uretoff.tdu_retval[0] : 0);
}
fbt::kern_munmap:entry /pid == BP_PID && self->bp_mmap/ {
    printf("BP %u %d %d %u map-undo %u %u\n", timestamp, pid, tid,
        ++self->bp_seq, arg1, arg2);
}
syscall:orbis::return /pid == BP_PID/ {
    printf("BP %u %d %d %u return %u %d\n", timestamp, pid, tid,
        ++self->bp_seq, curthread->td_sa.code, errno);
    self->bp_in = 0;
    self->bp_mmap = 0;
}
orbis:::nosys /pid == BP_PID/ {
    printf("BP %u %d %d %u nosys %u %u\n", timestamp, pid, tid,
        ++self->bp_seq, arg0, self->bp_in);
}
sce:xi::refused /pid == BP_PID/ {
    printf("BP %u %d %d %u refused %u %u %d %u %u\n", timestamp, pid, tid,
        ++self->bp_seq, arg0, arg1, arg2, arg3, self->bp_in);
}
sce:xi::register-process /pid == BP_PID/ {
    printf("BP %u %d %d %u registered\n", timestamp, pid, tid, ++self->bp_seq);
}
sce:xi::report /pid == BP_PID/ {
    printf("BP %u %d %d %u report %u %u %u %u\n", timestamp, pid, tid,
        ++self->bp_seq, arg0, arg1, arg2, arg3);
}
sce:xi::m3-host /pid == BP_PID/ {
    printf("BP %u %d %d %u host %u\n", timestamp, pid, tid,
        ++self->bp_seq, arg1);
}
sce:xi::m3-hostreturn /pid == BP_PID/ {
    printf("BP %u %d %d %u host-return %d\n", timestamp, pid, tid,
        ++self->bp_seq, (int)arg1);
}
proc:::exec-success /pid == BP_PID/ {
    printf("BP %u %d %d %u exec\n", timestamp, pid, tid, ++self->bp_seq);
}
proc:::exit /pid == BP_PID/ {
    /* proc:::exit arg0 is CLD_*, not a wait status. Read both actual fields. */
    printf("BP %u %d %d %u exit %d %d\n", timestamp, pid, tid,
        ++self->bp_seq, curthread->td_proc->p_xexit, curthread->td_proc->p_xsig);
}
ERROR { printf("BP-TRACE-ERROR\n"); }
'''

# Start the 120-second timeout before publishing the PID. This native shell
# waits for the tracer before exec; jexec, the shell and the target share a PID.
LAUNCH = r'''#!/bin/sh
set -eu
echo $$ > /tmp/a1bp.pid
while [ ! -f /tmp/a1bp.go ]; do sleep 0.1; done
cd /root/orbis
exec "$1"
'''

# Observe only the target's guest-entry records, never native startup calls.
# stdout is flushed by DTrace's work loop; recheck at the deadline. A failed
# tracer must not be diagnosed as a guest that made no calls.
WATCHDOG = r'''#!/bin/sh
set -eu
target=$1 monitor=$2 seconds=$3 tracer=$5
bp_dir=${4:-/tmp}
calls() {
    grep -Eq "^BP [0-9]+ $target [0-9]+ [0-9]+ (entry |nosys |refused BP_GUEST_TAG )" \
        "$bp_dir/a1bp.trace"
}
n=0
while [ "$n" -lt "$seconds" ]; do
    kill -0 "$target" 2>/dev/null || exit 0
    calls && exit 0
    sleep 1
    n=$((n+1))
done
calls && exit 0
kill -0 "$target" 2>/dev/null || exit 0
if ! kill -0 "$tracer" 2>/dev/null; then
    echo 'A1BP-WATCH tracer-exited' >> "$bp_dir/a1bp.watchdog"
else
    echo "A1BP-WATCH no-syscalls $seconds" >> "$bp_dir/a1bp.watchdog"
fi
# Our kernel's stacks only. Never request a userspace stack or memory dump.
timeout -k 1 3 procstat -kk "$target" >> "$bp_dir/a1bp.watchdog" 2>&1 || :
# FreeBSD timeout propagates TERM to all descendants and applies its -k bound.
kill -TERM "$monitor" 2>/dev/null || :
'''.replace('BP_GUEST_TAG', str(GUEST_TAG))

# Streaming, bounded-memory guest filter. The marker carries record counts and
# total guest calls; records also include returns and diagnostic events.
TRIM = r'''awk '
/^BP / {
    n++
    if ($6 == "entry" || ($6 == "nosys" && $8 == 0) ||
        ($6 == "refused" && $7 == 1481179137 && $11 == 0)) calls++
    if (n <= 200000) print
    else tail[(n-200001)%50000] = $0
    next
}
{ print }
END {
    if (n > 250000) printf "BP-TRUNCATED %.0f %.0f %.0f\n", n-250000, n, calls
    start = n > 250000 ? n-50000 : 200000
    for (i=start; i<n; i++) print tail[(i-200000)%50000]
}' /tmp/a1bp.trace > /tmp/a1bp.trimmed
mv -f /tmp/a1bp.trimmed /tmp/a1bp.trace
'''

GUEST = r'''#!/bin/sh
exec > /dev/console 2>&1
set -eu
umask 077
trap 'echo A1BP-JOB-FAIL; /sbin/poweroff' EXIT
[ "$(sysctl -n hw.machine_arch)" = aarch64 ]
[ "$(sysctl -n hw.ncpu)" -ge 8 ]
[ "$(sysctl -n debug.sce_xlate.exec_strict)" = 1 ]
kldstat -m virtio_pci/virtio_console >/dev/null 2>&1 || kldload -n virtio_console
bp_wait=0
while [ ! -c /dev/ttyV0.1 ]; do
    [ "$bp_wait" -lt 30 ] || exit 1
    sleep 1; bp_wait=$((bp_wait+1))
done
# The results channel stays out of every target: native fd numbering, which
# original spawn code passes to children (rdup), must not shift by one.
exec 3> /dev/ttyV0.1
stty -f /dev/ttyV0.1 raw -echo -ixon -ixoff clocal
kldload -n systrace_orbis sdt dtraceall
# rc.local runs before rc.d/jail (REQUIRE: LOGIN), so start the configured jail
# here; rc.d/jail later skips a jail that is already running.
jls -j sony jid >/dev/null 2>&1 || service jail onestart sony
jls -j sony jid >/dev/null
[ "$(jexec sony sysctl -n security.jail.vnet)" = 1 ]
# Same provider discovery/identity setup as the amd64 mini boot harness.
sh /root/orbis/retail-storage.sh
sysctl debug.sce_xlate.translator=/root/orbis/orbis-xlate >/dev/null
sysctl debug.sce_xlate.guest_signals=1 debug.sce_xlate.start_flags=0 >/dev/null
# System boot: SysCore spawns Sony services (SceSysAvControl, SceSysCore, ...);
# arm64 has no native x86, so every image without a manifest row translates.
sysctl debug.sce_xlate.exec_translate_all=1 >/dev/null
sysctl debug.sce_xlate.match= kern.coredump=0 kern.logsigexit=1 >/dev/null
no_syscall_seconds=${A1BP_NO_SYSCALL_SECONDS:-15}
case "$no_syscall_seconds" in ''|*[!0-9]*) exit 1;; esac
[ "$no_syscall_seconds" -gt 0 ] && [ "$no_syscall_seconds" -lt 110 ]
emit() {
    echo "A1BP-SECTION $1" >&3
    # Spool first so a failed encoder cannot masquerade as an empty section.
    gzip -c "$2" > /tmp/a1bp.gz
    b64encode -r /tmp/a1bp.gz - > /tmp/a1bp.b64
    sed "s/^/A1BP-DATA $1 /" /tmp/a1bp.b64 >&3
}
while read -r name program; do
    # Select the jail-view vnode, exactly as the amd64 exec manifest does.
    row=$(printf 'translated\t/jails/sony%s' "$program")
    sysctl "debug.sce_xlate.exec_manifest=$row" >/dev/null
    rm -f /tmp/a1bp.pid /tmp/a1bp.go
    : > /tmp/a1bp.trace
    : > /tmp/a1bp.traceerr
    : > /tmp/a1bp.watchdog
    dmesg -c > /dev/null
    # Independent watchdog for each process, with process-group cleanup.
    timeout -k 2 120 proccontrol -m aslr -s disable \
        jexec sony /bin/sh /root/orbis/a1bp-launch.sh "$program" \
        > /tmp/a1bp.stdout 2>/tmp/a1bp.stderr 3>&- & monitor=$!
    n=0
    until [ -s /tmp/a1bp.pid ]; do
        kill -0 "$monitor"
        [ "$n" -lt 100 ]; n=$((n+1)); sleep 0.1
    done
    target=$(cat /tmp/a1bp.pid)
    # Compile on this guest against its actual arm64 CTF and probe inventory.
    # Keep compile diagnostics as well as runtime stderr. No -Z: a missing
    # required probe is an observation failure, never an empty success.
    if dtrace -C -D "BP_PID=$target" -e -s /root/orbis/a1bp.d \
            >/tmp/a1bp.compileout 2>/tmp/a1bp.traceerr; then
        dtrace -C -D "BP_PID=$target" -s /root/orbis/a1bp.d \
            -o /tmp/a1bp.trace 2>>/tmp/a1bp.traceerr & tracer=$!
    else
        # A reapable failure gives the usual framed tracer status below.
        ( exit 1 ) & tracer=$!
    fi
    n=0
    until grep -q '^BP-READY$' /tmp/a1bp.trace; do
        if ! kill -0 "$tracer" 2>/dev/null || [ "$n" -ge 100 ]; then
            # Export a framed failed observation too; never run unobserved.
            break
        fi
        n=$((n+1)); sleep 0.1
    done
    if grep -q '^BP-READY$' /tmp/a1bp.trace; then
        touch /tmp/a1bp.go
        sh /root/orbis/a1bp-watchdog.sh "$target" "$monitor" \
            "$no_syscall_seconds" /tmp "$tracer" & progress=$!
        # Descriptor table of a still-running target, for spawn paths that
        # pass descriptors to children (rdup). Our kernel's view only.
        ( sleep 30; kill -0 "$target" 2>/dev/null || exit 0
          { echo "A1BP-WATCH fds-at-30s"; timeout -k 1 5 procstat -f "$target"; } \
              >> /tmp/a1bp.watchdog 2>&1 || : ) & fds=$!
    else
        echo 'A1BP-WATCH launch-gate tracer-not-ready' > /tmp/a1bp.watchdog
        timeout -k 1 3 procstat -kk "$target" >> /tmp/a1bp.watchdog 2>&1 || :
        kill -TERM "$monitor" 2>/dev/null || :
        progress=
    fi
    if wait "$monitor"; then status=0; else status=$?; fi
    if [ -n "$progress" ]; then
        kill -TERM "$progress" 2>/dev/null || :
        wait "$progress" 2>/dev/null || :
        kill -TERM "$fds" 2>/dev/null || :
        wait "$fds" 2>/dev/null || :
    fi
    # Base DTrace flushes on TERM; bound shutdown just as xlate_trace does.
    kill -TERM "$tracer" 2>/dev/null || :
    ( sleep 5; kill -KILL "$tracer" 2>/dev/null || : ) & watchdog=$!
    if wait "$tracer"; then traced=0; else traced=$?; fi
    kill -TERM "$watchdog" 2>/dev/null || :
    wait "$watchdog" 2>/dev/null || :
    dmesg -a > /tmp/a1bp.klog
    # Bound trace before encoding or sending it.
    BP_TRIM
    echo "A1BP-BEGIN $name $target $status $traced" >&3
    for section in stdout stderr trace traceerr klog watchdog; do
        emit "$section" "/tmp/a1bp.$section"
    done
    emit terminal /var/log/orbis-sony-console.log
    emit deci /var/log/orbis-sony-deci.log
    echo "A1BP-END $name" >&3
done < /root/orbis/a1bp-cases.txt
echo A1BP-JOB-DONE >&3
trap - EXIT
/sbin/poweroff
'''.replace('    BP_TRIM', TRIM)


def stage(out):
    """Supervisor-only: same tree copy and SDK fixture recipe as amd64."""
    import build
    import title_guest
    firmware = Path(os.environ['RETAIL_FIRMWARE']).expanduser().resolve()
    # Validate before any builds. Do not read/analyse any Sony executable.
    for sub in ('system', 'system_ex', 'preinst'):
        if not (firmware / sub).is_dir():
            raise ValueError('missing required firmware tree')
    for name in ('mini-syscore.elf', 'SceSysAvControl.elf'):
        if not (firmware / name).is_file():
            raise ValueError('missing required firmware root executable')
    if not (firmware / 'system/common/lib/libkernel.sprx').is_file():
        raise ValueError('missing firmware libkernel')
    extra = out / 'extra'
    dest = extra / 'root/orbis'
    obj = out / 'fixture-obj'
    dest.mkdir(parents=True)
    obj.mkdir()
    for sub in ('system', 'system_ex', 'preinst'):
        # Copies, never hardlinks: writable private staging cannot alter inputs.
        shutil.copytree(firmware / sub, extra / sub)
    for name in ('mini-syscore.elf', 'SceSysAvControl.elf'):
        shutil.copyfile(firmware / name, extra / name)
        (extra / name).chmod(0o755)
    title_env = dict(os.environ)
    title_env.setdefault('OP_PS4_FW', str(firmware))
    title = title_guest.stage(
        out, title_env, os.environ.get('PS4ABI_CONSOLE_RUN',
            os.path.expanduser('~/src/orbis-ports/ps4-abi-console-run')),
        copy_inputs=True)
    if not title['staged']:
        raise ValueError('boot probe requires title inputs: ' + title['reason'])
    # amd64 swaps this title firmware into /system through the same nullfs jail.
    # Overlay it here while retaining the full tree needed by mini-syscore.
    shutil.copytree(extra / 'root/title/system', extra / 'system', dirs_exist_ok=True)
    shutil.rmtree(extra / 'root/title/system')
    cc = str(Path(build.llvm_bin()) / 'clang')
    lld = str(Path(build.llvm_bin()) / 'ld.lld')
    sdk = os.path.expanduser(os.environ.get('ORBSDK', '~/src/orbis-ports/orbsdk'))
    cases = []
    for name in CASES[:2]:
        if name.endswith('_public') and not (ROOT / 'tests/orbis/images' / (name + '.c')).is_file():
            continue
        executable = build.build_orbsdk_image(cc, lld, sdk, str(obj), name + '.c', name)
        shutil.copyfile(executable, dest / name)
        (dest / name).chmod(0o755)
        cases.append((name, '/root/orbis/' + name))
    cases.append(('mini-syscore', '/mini-syscore.elf'))
    shutil.copyfile(out / 'orbis-xlate', dest / 'orbis-xlate')
    (dest / 'orbis-xlate').chmod(0o755)
    for source, target in (('retail-storage-guest.sh', 'retail-storage.sh'),
                           ('orbis-identity.sh', 'identity.sh')):
        shutil.copyfile(ROOT / 'tools/build' / source, dest / target)
    fixtures.stage_fixtures(list(fixtures.PREFLIGHT), dest, obj)
    (dest / 'a1.d').write_text(fixtures.DTRACE)
    (dest / 'a1bp.d').write_text(DTRACE)
    (dest / 'a1bp-launch.sh').write_text(LAUNCH)
    (dest / 'a1bp-watchdog.sh').write_text(WATCHDOG)
    (dest / 'a1bp-cases.txt').write_text(''.join(f'{n} {p}\n' for n, p in cases))
    (extra / 'etc').mkdir()
    preflight = fixtures.fixture_command(list(fixtures.PREFLIGHT))
    (extra / 'etc/rc.local').write_text(GUEST.replace('emit() {', preflight + '\nemit() {', 1))
    (out / 'boot-probe-cases.json').write_text(json.dumps([n for n, _ in cases]) + '\n')


def parse_frame(console, name):
    """Only our anchored, base64-framed data is eligible for interpretation."""
    if name not in CASES:
        raise ValueError('unknown probe case')
    headers = list(re.finditer(r'^A1BP-BEGIN ' + re.escape(name) +
                              r' (\d+) (\d+) (\d+)\n', console, re.M))
    if len(headers) != 1:
        raise ValueError('missing or duplicate result frame')
    header = headers[0]
    ends = list(re.finditer(r'^A1BP-END ' + re.escape(name) + r'\n', console, re.M))
    if len(ends) != 1 or ends[0].start() < header.end():
        raise ValueError('incomplete result frame')
    block = console[header.end():ends[0].start()]
    sections = {}
    for section in SECTIONS:
        # Older private frames predate the watchdog section.
        if section == 'watchdog' and 'A1BP-SECTION watchdog' not in block.splitlines():
            sections[section] = b''
            continue
        if block.splitlines().count('A1BP-SECTION ' + section) != 1:
            raise ValueError('missing or duplicate evidence section')
        rows = re.findall(r'^A1BP-DATA ' + section + r' ([A-Za-z0-9+/=]+)$', block, re.M)
        if not rows:
            raise ValueError('missing evidence data')
        try:
            sections[section] = gzip.decompress(base64.b64decode(''.join(rows), validate=True))
        except (ValueError, OSError, EOFError):
            raise ValueError('invalid evidence encoding') from None
    return tuple(map(int, header.groups())), sections


def summarize(target, status, traced, sections):
    """Fail closed; only tracer stderr and our watchdog may export literal text."""
    events = []
    problems = []
    trace = sections['trace']
    if trace.splitlines().count('BP-READY') != 1:
        problems.append('tracer-not-ready')
    # DTrace's notice that it lowered the requested buffer size is not a loss;
    # drops and every other tracer message keep the observation incomplete.
    traceerr = [line for line in sections['traceerr'].splitlines()
                if line.strip() and not re.fullmatch(r'dtrace: buffer size lowered to [0-9]+[kmg]', line)]
    if traced != 0 or 'BP-TRACE-ERROR' in trace or traceerr:
        problems.append('trace-incomplete')
    arities = {'entry': 1, 'return': 2, 'nosys': 2, 'refused': 5,
               'mmap': 6, 'layout': 9, 'mdbg': 1, 'native-map': 2, 'map-undo': 2,
               'report': 4, 'host': 1, 'host-return': 1,
               'registered': 0, 'exec': 0, 'exit': 2}
    segment = 0
    marker = None
    record_count = 0
    for line in trace.splitlines():
        if line.startswith("BP-TRUNCATED"):
            match = re.fullmatch(r"BP-TRUNCATED ([0-9]+) ([0-9]+) ([0-9]+)", line)
            if marker is not None or not match:
                problems.append("invalid-truncation-marker")
            else:
                marker = tuple(map(int, match.groups()))
                segment = 1
            continue
        if not line.startswith('BP '):
            # DTrace -o separates flushes with empty lines; BC records are
            # descendants' calls, kept in the private trace only.
            if line != 'BP-READY' and line.strip() and not line.startswith('BC '):
                problems.append('unknown-trace-record')
            continue
        record_count += 1
        fields = line.split()
        try:
            stamp, pid, tid, seq = map(int, fields[1:5])
            kind = fields[5]
            values = tuple(map(int, fields[6:]))
            if pid != target or len(values) != arities[kind]:
                raise ValueError
        except (ValueError, KeyError, IndexError):
            problems.append('invalid-trace-record')
            continue
        events.append((stamp, tid, seq, kind, values, segment))
    # ARM's monotonic timestamp gives the cross-CPU order; per-thread sequence
    # breaks ties and detects lost records, including DTrace buffer drops.
    events.sort(key=lambda e: (e[5], *e[:3]))
    previous = {}
    calls, refusals, exits, returns = [], [], [], []
    registered = False
    for stamp, tid, seq, kind, values, side in events:
        key = (side, tid)
        if seq != previous.get(key, seq - 1 if side else 0) + 1:
            problems.append('trace-sequence-gap')
        previous[key] = seq
        if kind == 'entry':
            calls.append(values[0])
        elif kind == 'nosys' and values[1] == 0:
            calls.append(values[0])
        elif kind == 'refused':
            tag, code, error, reason, entered = values
            if tag == GUEST_TAG and not entered:
                calls.append(code)
            refusals.append(dict(tag=tag, syscall=code, errno=error, reason=reason))
        elif kind == 'exit':
            exits.append(values)
        elif kind == 'return':
            returns.append(values)
        elif kind == 'registered':
            registered = True
    if marker:
        dropped, total, total_calls = marker
        if dropped <= 0 or total != record_count + dropped or not len(calls) <= total_calls <= len(calls) + dropped:
            problems.append('invalid-truncation-marker')
    if len(exits) != 1:
        problems.append('missing-or-duplicate-process-exit')
    watchdog = sections.get('watchdog', '')
    deadline = re.search(r'^A1BP-WATCH no-syscalls ([0-9]+)$', watchdog, re.M)
    no_syscalls = bool(deadline and not calls and 'BP-READY' in trace.splitlines())
    # Keep the final pre-kill phase visible even when the exit event is missing.
    state = next((event[3] for event in reversed(events) if event[3] != 'exit'), 'launch-gate')
    # Match only labels that originate in our own source. No binary-derived
    # strings, PCs, FARs, ESRs, comm values, paths or arbitrary reason text.
    klog = '\n'.join(line for line in sections['klog'].splitlines()
                     if re.search(r'\bsce: (?:xi: )?pid ' + str(target) + r'(?=[: (])', line))
    diagnostics = []
    if 'XI_HOST_NOT_RECOVERABLE' in klog:
        diagnostics.append('XI_HOST_NOT_RECOVERABLE')
        for reason in HOST_REASONS:
            if re.search(r'\breason=' + re.escape(reason) + r'(?:\s|$)', klog):
                diagnostics.append(reason)
    kernel_refusal = bool(re.search(r'\bsce:.*\brefused\b', klog))
    exit_status, signal = (None, None)
    if len(exits) == 1:
        exit_status, raw_signal = exits[0]
        signal = raw_signal & 0x7f
    if trace.splitlines().count('BP-READY') != 1:
        stop = 'tracer-not-ready (target held at launch gate)'
    elif no_syscalls:
        stop = f'no-syscalls ({deadline[1]}s; last={state}; see watchdog kernel stacks)'
    elif diagnostics:
        stop = ' '.join(diagnostics)
    elif refusals:
        last = refusals[-1]
        stop = f"{REFUSALS.get(last['reason'], 'XI_REFUSE_UNKNOWN')} syscall={last['syscall']} errno={last['errno']}"
        if last['tag'] == GUEST_TAG and last['syscall'] == 251 and last['reason'] == 3:
            stop += ' (M3t-4 rfork executor unavailable)'
    elif kernel_refusal:
        stop = 'kernel-refusal (see private klog)'
    elif status in (124, 137):
        stop = 'timeout-120s' if status == 124 else 'SIGKILL-or-timeout-escalation'
    elif signal:
        stop = f'signal={signal}'
    elif exit_status is not None:
        stop = f'exit={exit_status}'
    else:
        stop = 'unobserved-stop'
    termination = (f'signal={signal}' if signal else f'exit={exit_status}') if exits else (
        f'wrapper-status={status}; process-exit-unobserved')
    if status == 124:
        termination = 'timeout-120s; ' + termination
    return dict(syscall_count=marker[2] if marker else len(calls),
                syscalls=calls[:64], last_syscalls=calls[-8:],
                tail_syscall_window=min(len(calls), 256),
                tail_syscall_counts=dict(Counter(calls[-256:]).most_common()),
                notes=['trace-truncated'] if marker else [],
                stop_reason=stop, termination=termination, wrapper_status=status,
                exit_status=exit_status, signal=signal, registered=registered,
                tracer_status=traced, tracer_stderr=sections['traceerr'].strip()[:4096],
                no_syscalls=no_syscalls, last_state=state, watchdog=watchdog[:4096],
                refusals=refusals[-8:], last_returns=returns[-8:],
                failed_syscalls=[dict(syscall=code, errno=error)
                                 for code, error in returns if error != 0][-8:],
                observation_complete=not problems, problems=sorted(set(problems)))


def verdict(console, names, out):
    summaries = {}
    failures = 0
    lines = []
    for name in names:
        try:
            (target, status, traced), sections = parse_frame(console, name)
            for section, content in sections.items():
                (out / (name + '.' + section)).write_bytes(content)
            result = summarize(target, status, traced, {
                key: value.decode('ascii', errors='replace') for key, value in sections.items()})
            summaries[name] = result
            good = result['observation_complete']
            failures += not good
            tail = ','.join(map(str, result['last_syscalls'])) or 'none'
            lines.append(f"{'OBSERVED' if good else 'INCOMPLETE'} {name}: "
                         f"syscalls={result['syscall_count']} last=[{tail}] "
                         f"stop={result['stop_reason']}; {result['termination']}")
            lines.append(f"  tail_counts={result['tail_syscall_counts']} notes={result['notes']}")
            for key in ('tracer_stderr', 'watchdog'):
                if result[key].strip():
                    # JSON quoting preserves diagnostics while escaping terminal
                    # controls and keeping every summary record on one line.
                    lines.append(f"  {name} {key}: {json.dumps(result[key], ensure_ascii=True)}")
        except ValueError:
            # Exception text can include evidence; expose only our fixed label.
            lines.append(f'INCOMPLETE {name}: result frame unavailable')
            failures += 1
    if 'xlate_lk_empty_public' not in names:
        lines.insert(1, 'SKIP xlate_lk_empty_public: no authored source in this checkout')
    (out / 'boot-probe-summary.json').write_text(json.dumps(summaries, indent=2) + '\n')
    (out / 'boot-probe-summary.txt').write_text('\n'.join(lines) + '\n')
    print('\n'.join(lines), flush=True)
    return failures


if __name__ == '__main__':
    op, directory = sys.argv[1:]
    if op != 'stage':
        raise SystemExit('unknown boot-probe operation')
    stage(Path(directory))
