#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Opt-in S27.6 S24 metadata; accepts syscore_explore.py arguments.

Use --pad-native-trace for the extra managed page points. The existing worker
checks fingerprints, exact jail, address bounds and per-stage record budgets.
This experiment changes no firmware, input, service reply or network state.
See docs/research/s27-netcheck.md for provenance and evidence limits.
"""
from pathlib import Path
import argparse
import re
import shutil
import sys

import s27_netctl_trace

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'orbis'))
import pad_native_trace
import pad_trace
import syscore_explore

# READ MethodDef-to-AOT table, fingerprinted app.exe.sprx in the research note.
# Keep all points in the existing resolver's app image; registering an unknown
# image kind causes the worker to refuse the entire native observation.
POINTS = {
    'net-page': 0x3ac330,
    'net-cancel': 0x3ac520,
    'net-back': 0x3ac5a0,
    'net-start': 0x3a9dc0,
    'net-stop': 0x3a9f00,
    'net-disconnect-done': 0x3aa180,
    'net-link-start': 0x3aa440,
    'net-link-done': 0x3aa520,
    'net-timeout': 0x3ab9d0,
    'net-wait-timeout': 0x3abcd0,
    'net-page-return': 0x3ac3b9,
    'net-page-gate': 0x3ac381,
    'net-first-gate': 0x3ac3d3,
    'net-active-gate': 0x3ac400,
    'net-state-return': 0x3ac444,
}


def native_template(base):
    d = base()
    for name in POINTS:
        fields = [('seen', '1')]
        if name in ('net-cancel', 'net-back'):
            fields += [('latched', pad_native_trace.u8('uregs[R_RDI]+0x38'))]
        if name in ('net-page-gate', 'net-active-gate'):
            fields += [('started', pad_native_trace.u8('uregs[R_RDI]+0x50')),
                       ('busy', pad_native_trace.u8('uregs[R_RDI]+0x58'))]
        if name == 'net-first-gate':
            fields += [('initial', pad_native_trace.u8('uregs[R_R15]+0x7c'))]
        if name == 'net-state-return':
            fields += [('state', pad_native_trace.u32('uregs[R_RBP]-0x34'))]
        if name in ('net-stop', 'net-link-done', 'net-disconnect-done'):
            fields += [('stopping', pad_native_trace.u8('uregs[R_RDI]+0x51')),
                       ('state', pad_native_trace.u32('uregs[R_RDI]+0x54'))]
        d += pad_native_trace.emit(name, '0', fields, always=True)
    # emit() shares scratch across clauses of a probe, as in the base tracer.
    return d.replace('this->pn_', 'self->pn_')


# Aggregates count every selected call; details retain the first 64 per
# CPU/process/function/selector. Entry reservations survive CPU migration.
# ifdrv's scalar layout is READ; no payload or firmware bytes are captured.
NETWORK = r'''
BEGIN {
 s27_net_details[cpu, pid, "", (uint64_t)0] = 0;
 s27_flag_details[(int)0, (uint64_t)0, (uint64_t)0] = 0;
}
/* Existing S22 flag envelopes; observe only the selected endpoint. Object
 * lifetime is held by the active IPMI syscall. No object addresses emitted. */
fbt:orbis:ipmi_flags:entry { self->s27_flag_active = 0; }
fbt:orbis:ipmi_flags:entry
/curthread->td_ucred->cr_prison->pr_id == $2 &&
 ((struct ipmi_object *)arg1)->connection != 0 &&
 stringof(((struct ipmi_object *)arg1)->connection->server->name) == "SceNetCtl"/ {
 self->s27_flag_active = 1;
 self->s27_flag_op = arg2;
 self->s27_flag_pid = ((struct ipmi_object *)arg1)->connection->client->owner->pid;
 self->s27_flag_index = (uint64_t)*(uint32_t *)copyin(arg3, 4);
 self->s27_flag_mask = *(uint64_t *)copyin(arg3+8, 8);
 self->s27_flag_out = arg2 == 0x493 ? 0 : *(uint64_t *)copyin(arg3+24, 8);
}
fbt:orbis:ipmi_flags:return /self->s27_flag_active/ {
 @s27_flags[execname, self->s27_flag_pid, self->s27_flag_op,
     self->s27_flag_index, self->s27_flag_mask, (int)arg1] = count();
}
fbt:orbis:ipmi_flags:return
/self->s27_flag_active && (self->s27_flag_op == 0x493 || arg1 == 0) &&
 s27_flag_details[self->s27_flag_pid, self->s27_flag_index, self->s27_flag_op] < 64/ {
 s27_flag_details[self->s27_flag_pid, self->s27_flag_index, self->s27_flag_op]++;
 printf("net-ipmi-flag ms %d actor %d client %d op 0x%x bank %d mask 0x%x bits 0x%x errno %d\n",
     (timestamp-t0)/1000000, pid, self->s27_flag_pid, self->s27_flag_op,
     self->s27_flag_index, self->s27_flag_mask,
     arg1 == 0 && self->s27_flag_out != 0 ? *(uint64_t *)copyin(self->s27_flag_out, 8) : 0,
     (int)arg1);
}
fbt:orbis:ipmi_flags:return { self->s27_flag_active = 0; }
syscall:orbis::entry
/curthread->td_ucred->cr_prison->pr_id == $2 &&
 (execname == "SceShellCore.elf" || execname == "eboot.bin") &&
 (probefunc == "orbis_netcontrol" || probefunc == "orbis_socketex" ||
  probefunc == "#125" || probefunc == "orbis_netgetiflist" ||
  (probefunc == "orbis_ioctl" &&
  ((arg1 >> 8) & 255) == 105))/ {
 self->s27_net_active = 1;
 self->s27_net_time = timestamp;
 self->s27_net_command = arg1;
 self->s27_net_buffer = arg2;
 self->s27_net_size = arg3;
 @s27_net_calls[execname, stringof(curthread->td_name), probefunc, arg1] = count();
 self->s27_net_detail = s27_net_details[cpu, pid, probefunc, arg1] < 64;
 s27_net_details[cpu, pid, probefunc, arg1]++;
}
/* Sample the live callback caller once per second per thread, including
 * after Disconnect. Uncapped aggregates above retain total call counts. */
syscall:orbis:orbis_netcontrol:entry
/self->s27_net_active && arg1 == 0x10000002 &&
 s27_net_second[tid] != timestamp/1000000000/ {
 s27_net_second[tid] = timestamp/1000000000;
 self->s27_net_detail = 1;
 @s27_net_stacks[ustack(16)] = count();
}
syscall:orbis:orbis_netcontrol:entry
/self->s27_net_active && self->s27_net_detail &&
 (arg1 == 0x20000003 || arg1 == 0x10000002 || arg1 == 0x20000005)/ {
 printf("net-callback ms %d pid %d tid %d index %d op 0x%x size %d socket %d\n",
     (timestamp-t0)/1000000, pid, tid, (int)arg0, arg1, arg3,
     *(int *)copyin(arg2, 4));
}
syscall:orbis:orbis_netcontrol:entry
/self->s27_net_active && self->s27_net_detail && arg1 == 0x20000005 && arg3 == 32/ {
 printf("net-ack ms %d tid %d retained 0x%x\n", (timestamp-t0)/1000000,
     tid, *(uint64_t *)copyin(arg2+16, 8));
}
syscall:orbis:orbis_ioctl:entry
/self->s27_net_active && self->s27_net_detail &&
 (arg1 == 0xc028697b || arg1 == 0x8028697b)/ {
 printf("net-driver ms %d pid %d tid %d selector 0x%x length %d\n",
     (timestamp-t0)/1000000, pid, tid,
     *(uint64_t *)copyin(arg2+16, 8), *(uint64_t *)copyin(arg2+24, 8));
}
syscall:orbis::return /self->s27_net_active/ {
 @s27_net_returns[execname, stringof(curthread->td_name), probefunc,
     self->s27_net_command, errno] = count();
}
syscall:orbis:orbis_netcontrol:return
/self->s27_net_active && self->s27_net_detail && errno == 0 &&
 self->s27_net_command == 0x10000002 && self->s27_net_size == 32/ {
 printf("net-events ms %d tid %d mask 0x%x error %d\n",
     (timestamp-t0)/1000000, tid,
     *(uint64_t *)copyin(self->s27_net_buffer+16, 8),
     *(int *)copyin(self->s27_net_buffer+24, 4));
}
syscall:orbis::return /self->s27_net_active && self->s27_net_detail/ {
 printf("net-return ms %d pid %d tid %d call %s arg1 0x%x result %d errno %d elapsed_us %d\n",
     (timestamp-t0)/1000000, pid, tid, probefunc, self->s27_net_command,
     (int)arg0, errno, (timestamp-self->s27_net_time)/1000);
}
syscall:orbis::return /self->s27_net_active/ {
 self->s27_net_active = 0; self->s27_net_detail = 0;
}
END {
 printa("net-count %s thread %s call %s arg1 0x%x count %@d\n", @s27_net_calls);
 printa("net-result %s thread %s call %s arg1 0x%x errno %d count %@d\n", @s27_net_returns);
 printf("net-stacks\n");
 printa(@s27_net_stacks);
 printa("net-ipmi-flag-count %s client %d op 0x%x bank %d mask 0x%x errno %d count %@d\n", @s27_flags);
}
'''


def completion_status(status, text, trace=''):
    """The S24 transport finishing does not establish a successful probe."""
    ui = set(re.findall(r'^pad-native-target pid (\d+)\r?$', text, re.M))
    core = set(re.findall(r'^net-worker-target pid (\d+)\r?$', text, re.M))
    requests = re.findall(r'^\s*(\d+) \d+ netctl-probe pad-ipmi-request .*'
                          r'endpoint SceNetCtl kind 0x8041 method_valid 1 method 0x2000d bytes 24$', trace, re.M)
    delivered = False
    if len(ui) == len(core) == 1:
        flags = re.findall(r'^net-ipmi-flag ms (\d+) actor (\d+) client (\d+) '
                           r'op 0x493 bank 0 mask 0x2 bits 0x0 errno 0$', trace, re.M)
        delivered = any(actor in core and client in ui and
                        any(0 <= int(ms)-int(req) <= 20000 for req in requests)
                        for ms, actor, client in flags)
    if (re.search(r'^netctl-probe requested 0x00000001\r?$', text, re.M) and
            re.search(r'^netctl-probe-rc=0\r?$', text, re.M) and delivered):
        return status
    failure = 'NetCtl request failed or real ShellUI completion was not observed; see stdout.txt and trace.txt'
    return failure if status == 'ok' else status + '; ' + failure


def configure(disconnect_probe=None, probe_delay=240):
    # Changes are confined to this diagnostic CLI process. Original S24 stays
    # unchanged. Preserve its trace writer and native worker lifecycle.
    pad_trace.ENDPOINTS = tuple(dict.fromkeys(
        (*pad_trace.ENDPOINTS, 'SceNetCtl')))
    if disconnect_probe:
        pad_trace.SCOPE = ('(' + pad_trace.SCOPE +
            ' || (curthread->td_ucred->cr_prison->pr_id == $2 && execname == "netctl-probe"))')
        base_status = syscore_explore.guest_status
        def guest_status(rc, text):
            try:
                trace = syscore_explore.result_sections(text).get('trace', '')
            except ValueError:
                trace = ''
            return completion_status(base_status(rc, text), text, trace)
        syscore_explore.guest_status = guest_status
    pad_native_trace.POINTS.update(
        {name: ('app', offset) for name, offset in POINTS.items()})
    base_template = pad_native_trace.template
    pad_native_trace.template = lambda: native_template(base_template)
    base_write = syscore_explore.syscore_trace.write_fragments

    def write(*args, **kwargs):
        base_write(*args, **kwargs)
        path = Path(args[0]) / 'pad_trace.d'
        path.write_text(path.read_text() + NETWORK)
        s27_netctl_trace.install(args[0])
        if disconnect_probe:
            directory = Path(args[0])
            shutil.copy2(disconnect_probe, directory / 'netctl-probe')
            path = directory / 'guest.sh'
            s = path.read_text()
            marker = 'echo "started pid $P at $(date +%T)"'
            assert marker in s
            s = s.replace(marker, marker + f'''
# Opt-in authored client; separate from the untouched first-boot acceptance run.
cp -f /mnt/netctl-probe /jails/sony/netctl-probe
( sleep {probe_delay}
  timeout -k 2 45 jexec sony /netctl-probe > "$R/netctl-probe.txt" 2>&1
  echo "netctl-probe-rc=$?" >> "$R/netctl-probe.txt"
) &
''', 1)
            marker = 'echo "=== stdout ==="'
            assert marker in s
            s = s.replace(marker, marker + '\ncat "$R/netctl-probe.txt"', 1)
            path.write_text(s)

    syscore_explore.syscore_trace.write_fragments = write


if __name__ == '__main__':
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument('--disconnect-probe', type=Path,
                        help='opt-in authored netctl_disconnect binary; changes the test stimulus')
    parser.add_argument('--disconnect-probe-delay', type=int, default=240)
    options, remaining = parser.parse_known_args()
    if options.disconnect_probe and not options.disconnect_probe.is_file():
        parser.error('--disconnect-probe must name the authored test executable')
    if not 0 <= options.disconnect_probe_delay <= 3600:
        parser.error('--disconnect-probe-delay must be 0..3600 seconds')
    sys.argv[1:] = remaining
    configure(options.disconnect_probe, options.disconnect_probe_delay)
    raise SystemExit(syscore_explore.main())
