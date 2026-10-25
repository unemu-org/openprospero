#!/usr/bin/env python3
"""Direct-jexec kernel ABI calibration (ADR-014); no console access or kernel changes."""
import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import re

import np_startup_guest
import title_guest

REPO = Path(__file__).resolve().parents[2]
SRC = REPO/'tests/experiments/npdeps-calibration'
spec = importlib.util.spec_from_file_location('npdeps_summary',SRC/'summary.py')
summary = importlib.util.module_from_spec(spec); spec.loader.exec_module(summary)
TITLES = {'spc':'TMPS10059'}

def validate(app):
    meta = json.loads((app/'npdeps-calibration.json').read_text())
    variant = meta.get('variant')
    if (meta.get('schema') != 1 or meta.get('experiment') != 't2_npdeps_calibration' or
            variant not in TITLES or meta.get('title_id') != TITLES[variant] or
            meta.get('capture') != 'main-entry-only' or meta.get('phases') != ['main']):
        raise ValueError('single SPC main-entry-only title manifest required')
    mods = meta.get('modules_sha256',{})
    if set(mods) != {'libc.prx','libSceFios2.prx'}: raise ValueError('unexpected SDK modules')
    files = {p.relative_to(app).as_posix() for p in app.rglob('*') if p.is_file()}
    payload = {'eboot.bin','npdeps-calibration.json','sce_module/libc.prx','sce_module/libSceFios2.prx'}
    if not payload <= files or files-payload-{'sce_sys/param.sfo','pkg.gp4','pkg-build.log'}:
        raise ValueError('unexpected staged file/module')
    for rel, expected in {'eboot.bin':meta.get('eboot_sha256'),**{'sce_module/'+n:h for n,h in mods.items()}}.items():
        if hashlib.sha256((app/rel).read_bytes()).hexdigest() != expected:
            raise ValueError('staged identity mismatch: '+rel)
    return meta

def completed(lines, variant=None):
    return (summary.completed(lines,variant) and
            lines.count(title_guest.end_line('t2_npdeps_calibration')) == 1 and
            lines.count(title_guest.DONE) == 1)

def observation(lines, complete):
    # The shared transport writes one newline even when no title log exists.
    if not any(line.strip() for line in lines):
        return 'ABSENT main-entry log; no census or module-absence inference'
    return 'COMPLETE main-entry observation' if complete else 'INCOMPLETE main-entry observation'

def diagnostic_command():
    """Keep the shared title lifecycle; retain PID and unfiltered kernel sources."""
    command = title_guest.command('jexec -d /app0 sony', 't2_npdeps_calibration', system_ready=True)
    command = command.replace('P=$!\n', 'P=$!\necho title-pid=$P\n')
    # This experimental image can return ENOEXEC without logging a refusal.
    # Trace kernel decisions only; no title imports are called for diagnosis.
    probes = ("-n 'fbt::sce_load_candidate:entry /execname == \"eboot.bin\"/ "
              "{ printf(\"load-candidate %s\\n\", stringof(arg2)); }' "
              "-n 'fbt::sce_load_candidate:return /execname == \"eboot.bin\"/ "
              "{ printf(\"load-candidate-return %d\\n\", (int)arg1); }' "
              "-n 'fbt::sce_dynlib_data_need:entry /execname == \"eboot.bin\"/ "
              "{ printf(\"data-need-enter\\n\"); }' "
              "-n 'fbt::sce_load_graph:return /execname == \"eboot.bin\"/ "
              "{ printf(\"load-graph-return %d\\n\", (int)arg1); }' ")
    command = command.replace('2>/tmp/title-dt.err & D=$!', probes+'2>/tmp/title-dt.err & D=$!')
    return ("sha256 /boot/kernel/orbis.ko /system/common/lib/libSceSsl2.sprx | "
            "sed 's/^/npdeps-input: /'\n") + command + "\ndmesg -a | sed 's/^/npdeps-dmesg: /'\n" + \
        "cat /var/log/messages 2>/dev/null | sed 's/^/npdeps-syslog: /'\n"

def kernel_messages(serial, console):
    """Select only this invocation's PID from dmesg, syslog and console."""
    serial = serial.replace('\r', '')
    console = console.replace('\r', '')
    pids = re.findall(r'^title-pid=([0-9]+)$', serial, re.M)
    if len(pids) != 1: raise ValueError('one recorded title PID required for kernel diagnostics')
    pid = pids[0]
    pattern = re.compile(r'\bpid '+pid+r'(?![0-9])|\['+pid+r' eboot[.]bin\]')
    sources = {}
    for tag in ('dmesg','syslog'):
        prefix = 'npdeps-'+tag+': '
        sources[tag] = [line[len(prefix):] for line in serial.splitlines() if line.startswith(prefix)]
    sources['console'] = console.splitlines()
    rows = []
    for source, lines in sources.items():
        for line in lines:
            if pattern.search(line): rows.append(source+': '+line)
    return pid, sources, rows

def save_kernel_messages(out):
    serial = (out/'serial.log').read_text(errors='replace').replace('\r', '')
    pid, sources, rows = kernel_messages(serial, (out/'console.log').read_text(errors='replace'))
    (out/'title-pid.txt').write_text(pid+'\n')
    for source in ('dmesg','syslog'):
        (out/(source+'.txt')).write_text('\n'.join(sources[source])+'\n')
    (out/'klog.txt').write_text('\n'.join(rows)+'\n')
    (out/'dtrace.txt').write_text('\n'.join(title_guest.lines(serial, 'dt'))+'\n')
    (out/'inputs.txt').write_text('\n'.join(line.removeprefix('npdeps-input: ') for line in
                                             serial.splitlines() if line.startswith('npdeps-input: '))+'\n')

def main():
    p = argparse.ArgumentParser(description=__doc__)
    for n in ('app','image','out'): p.add_argument('--'+n,type=Path,required=True)
    a = p.parse_args()
    if a.out.resolve().is_relative_to(REPO): p.error('keep private artifacts outside the repository')
    meta = validate(a.app)
    rc = np_startup_guest.run(a,meta,experiment='t2_npdeps_calibration',extract=summary.extract,
                             complete=lambda lines:completed(lines,meta['variant']),
                             label='NP dependencies (kernel ABI calibration) '+meta['variant'],
                             guest_command=diagnostic_command())
    save_kernel_messages(a.out)
    lines = (a.out/'opexp.log').read_text().splitlines()
    outcome = observation(lines, rc == 0)
    (a.out/'outcome.txt').write_text(outcome+'\n')
    print(outcome)
    return rc

if __name__ == '__main__': raise SystemExit(main())
