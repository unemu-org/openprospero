#!/usr/bin/env python3
"""Focused S24 observer VM validation using own fixtures, never firmware/S24.

Usage: python3 tests/orbis/gpu_capture_probe.py --out /private/tmp/gpu-probes
       [--image /path/to/existing/openprospero.qcow2]
Boots the existing image in QEMU snapshot mode. Needs its S26 gc/DCE driver,
DTrace, gcore and lldb/gdb. Builds only tiny test executables on the host.
"""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

import build
import gpu_capture
import syscore_trace
import syscore_explore as s24

GUEST = r'''#!/bin/sh
set -u
R=/tmp/capture-probe; mkdir -p "$R"
kldload -n systrace_orbis sdt dtraceall
uname -v
sha256 /boot/kernel/orbis.ko
ncpu=$(sysctl -n hw.ncpu)
for script in trace-no-gnm.d trace.d trace-snapshot.d trace-admission.d; do
 dtrace -e -Z -s "/mnt/$script" "$ncpu" "$(jls -j sony jid)" >"$R/compile.txt" 2>&1
 rc=$?; cat "$R/compile.txt"; echo "full-trace-compile $script rc=$rc"
 [ "$rc" = 0 ] || exit 1
done
dtrace -Z -s /mnt/trace-admission.d -o "$R/trace.txt" "$ncpu" "$(jls -j sony jid)" 2>"$R/trace.err" & D=$!
i=0
until grep -q S24-DT-READY "$R/trace.txt" 2>/dev/null || [ "$i" -ge 90 ] || ! kill -0 "$D" 2>/dev/null; do sleep 1; i=$((i+1)); done
cat "$R/trace.err"
if ! grep -q S24-DT-READY "$R/trace.txt"; then exit 1; fi
mkdir -p /jails/sony/tmp/capture-probe
for name in GnmCompositor eboot.bin SceShellCore; do
 cp -f "/mnt/$name" "/jails/sony/tmp/capture-probe/$name"; chmod 755 "/jails/sony/tmp/capture-probe/$name"
done
jexec sony /tmp/capture-probe/GnmCompositor & A=$!
sleep 1
jexec sony /tmp/capture-probe/eboot.bin & B=$!
jexec sony /tmp/capture-probe/SceShellCore & C=$!
sleep 2
JID=$(jls -j sony jid)
echo '=== stacks ==='
. /mnt/stacks.sh
# Force the documented fallback through a PATH containing no core/debugger
# tools; exercise the actual script without a production-only test switch.
echo '=== fallback ==='
mkdir -p "$R/fallback-bin"
for tool in ps awk head timeout dtrace cat rm sysctl; do
 ln -sf "$(command -v "$tool")" "$R/fallback-bin/$tool"
done
saved_path=$PATH; PATH="$R/fallback-bin"
. /mnt/stacks.sh
PATH=$saved_path
kill "$A" "$B" "$C" 2>/dev/null
kill "$D"; wait "$D"
echo '=== trace ==='
cat "$R/trace.txt" "$R/trace.err"
echo PROBE-DONE
'''


def validate(text, directory):
    """Assert real probe output, including bytes, truncation, PC and thread coverage."""
    for script in ('trace-no-gnm.d', 'trace.d', 'trace-snapshot.d', 'trace-admission.d'):
        assert f'full-trace-compile {script} rc=0' in text, text[:4000]
    trace = text.split('=== trace ===\n', 1)[-1]
    assert not re.search(r'dtrace:.*(error|fault|failed|drop)', trace, re.I), trace[-4000:]
    records, errors = gpu_capture.parse(trace)
    assert not errors, errors
    tables = [r for r in records if r['kind'] == 'gc_descriptors']
    entry_tails = [r for r in records if r['kind'] == 'gc_entry_tail']
    tails = [r for r in records if r['kind'] == 'gc_tail']
    assert len(tables) == 3 and all(r['complete'] and r['count'] == 10 for r in tables), tables
    assert len(tails) == 30 and all(r['complete'] and r['size'] == 131072 and
        r['offset'] == 131008 and r['captured'] == 64 for r in tails), tails
    assert len(entry_tails) == 30, entry_tails
    import struct
    keyed = {(r['pid'], r['tid'], r['seq']): r for r in tables}
    for tail in entry_tails + tails:
        table = keyed[(tail['pid'], tail['tid'], tail['seq'])]
        raw = struct.unpack_from('<IIII', table['data'], tail['index'] * 16)
        assert raw[0] == tail['header']
        assert raw[1] | ((raw[2] & 0xff) << 32) == tail['address']
        assert (raw[3] & 0xfffff) * 4 == tail['size']
        assert raw[2] & 0x7000 == 0x7000 and raw[3] & 0xa0000000 == 0xa0000000
        assert tail['data'] == struct.pack('<I', 0x80000000) * 16
    ibs = [r for r in records if r['kind'] == 'ib']
    assert len(ibs) == 30, len(ibs)
    assert sum(len(r['data']) for r in ibs) == 524288
    assert sum(len(r['data']) == 65536 for r in ibs) == 8
    assert all(r['size'] == 131072 and r['queue'] == 3 and r['complete'] for r in ibs)
    assert all(r['flip_token_known'] == 0 and r['flip_seq'] and r['flip_token_out'] for r in ibs)
    dce = [r for r in records if r['kind'] == 'dce']
    assert len(dce) == 9 and all(r['pc'] != 0 for r in dce), dce
    assert {r['captured'] for r in dce} == {48, 64}
    assert 'filter -14 ident 0x41 flags 0x1 udata 0xabcdef' in trace
    assert 'filter -14 ident 0x12345600000042 flags 0x1 udata 0xfedcba9876543210' in trace
    stacks = text.split('=== stacks ===\n', 1)[-1].split('=== fallback ===\n', 1)[0]
    assert stacks.count('gcore-rc=0') == 3, stacks
    assert len(re.findall(r'thread #\d+', stacks)) >= 6, stacks
    fallback = text.split('=== fallback ===\n', 1)[-1].split('=== trace ===\n', 1)[0]
    assert fallback.count('ustack-rc=0') == 3, fallback
    assert len(re.findall(r'ustack pid \d+ tid \d+', fallback)) >= 6, fallback
    assert not re.search(r'dtrace:.*(error|fault|failed|drop)', fallback, re.I), fallback
    (directory / 'stacks-fallback.txt').write_text(fallback)
    gpu_capture.write_artifacts(trace, directory, s24.REPO)
    (directory / 'stacks.txt').write_text(stacks)
    decoded = (directory / 'gpu-ib-decoded.txt').read_text()
    for expected in ('EVENT_WRITE_EOP', 'RELEASE_MEM', 'WRITE_DATA', 'WAIT_REG_MEM',
                     'value=0x11223344aabbccdd', 'address=0x40000abcc'):
        assert expected in decoded, expected
    return dict(ibs=len(ibs), captured_bytes=524288, dce=len(dce), processes=3,
                threads=6, fallback=True, full_trace_compiles=4, kevent_changes=2,
                admission_tables=len(tables), admission_tails=len(tails),
                entry_tails=len(entry_tails))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--image', type=Path, default=Path(s24.OBJ) / 'image/openprospero.qcow2')
    args = parser.parse_args()
    root = args.out.resolve()
    iso_dir = root / 'iso'
    iso_dir.mkdir(parents=True, exist_ok=True)
    cc = shutil.which('clang')
    lld = shutil.which('ld.lld') or '/opt/homebrew/opt/lld/bin/ld.lld'
    exe = build.build_image(cc, lld, 'GnmCompositor', [str(Path(build.IMAGES) / n)
        for n in ('sce_crt.S', 'gpu_capture_probe.c')], str(iso_dir))
    for name in ('eboot.bin', 'SceShellCore'):
        shutil.copy2(exe, iso_dir / name)
    shutil.copy2(Path(s24.HERE) / 'syscore_stacks.sh', iso_dir / 'stacks.sh')
    for enabled, snapshot, admission, name in ((False, False, False, 'trace-no-gnm.d'),
                                             (True, False, False, 'trace.d'),
                                             (True, True, False, 'trace-snapshot.d'),
                                             (True, False, True, 'trace-admission.d')):
        script = syscore_trace.compose(gnm_payload=enabled, snapshot=snapshot,
                                      admission_tails=admission)
        assert not syscore_trace.pointer_type_errors(script)
        (iso_dir / name).write_text(script)
    (iso_dir / 'guest.sh').write_text(GUEST)
    iso = root / 'probes.iso'
    iso.unlink(missing_ok=True)
    subprocess.run(['hdiutil', 'makehybrid', '-quiet', '-iso', '-o', str(iso), str(iso_dir)], check=True)
    with (root / 'console.log').open('wb') as log:
        console = s24.Console([str(Path(s24.REPO) / 'tools/qemu/run.sh'), *s24.iso_args(iso)],
            log, env=dict(os.environ, IMAGE=str(args.image.resolve()), RESULTS=str(root / 'results.log'), PERSIST="0"))
        try:
            console.expect(r'login: ', 900)
            console.send('root\r')
            console.expect(r'root@[^ ]+:~ # ', 120)
            console.send(s24.ISO_MOUNT + ' && sh /mnt/guest.sh > /dev/cuau1 2>&1; echo PROBE-EXIT=$?\r')
            result = console.expect(r'PROBE-EXIT=(\d+)', 600)
            assert result.group(1) == b'0', (root / 'results.log').read_text()
            # quit() stops this snapshot VM; no persistent guest writes.
        finally:
            console.quit()
    text = (root / 'results.log').read_text().replace('\r', '')
    summary = validate(text, root)
    (root / 'checks.json').write_text(json.dumps(summary, indent=2) + '\n')
    print(json.dumps(summary))


if __name__ == '__main__':
    main()
