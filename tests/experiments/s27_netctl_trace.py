"""S27-only scalar probes in fingerprinted 11.00 ShellCore userspace.

Installed into the existing native observer's lifecycle; no second daemon,
firmware writes or fabricated events. Sources: s27-netcheck.md.
"""
from pathlib import Path

POINTS = {
    'worker-disconnect': (0x2db370, []),
    'worker-dispatch': (0x2deb1b, [('state', 'RBX', 0x34), ('flags', 'RBX', 0x48)]),
    'worker-wake': (0x2dc06e, [('bits', 'RBX', 0, 8), ('state', 'R14', 0x34)]),
    'worker-notify': (0x2dac90, [('old', 'RSI'), ('new', 'RDX'), ('event', 'RCX')]),
    'worker-callback': (0x2db840, [('selector', 'RDI'), ('mask', 'RSI')]),
    'ipc-notify': (0x2d56a0, [('old', 'RDI'), ('new', 'RSI'), ('event', 'RDX')]),
}


def template():
    d = '''BEGIN {
 nw_second["", (int)0] = (uint64_t)0;
 nw_value["", (int)0, (int)0] = (uint64_t)0;
 nw_used["", cpu] = 0;
}
'''
    for stage, (_, fields) in POINTS.items():
        pred = ('pid == PN_CORE_PID && '
                'curthread->td_ucred->cr_prison->pr_id == $1')
        probe = f'pidPN_CORE_PID*:s27-pad:{stage}:0'
        d += f'\n{probe} /{pred}/ {{\n @nw_hits["{stage}"] = count();\n'
        # A once-per-second sample plus every scalar change; explicit budget.
        changes = [f'nw_second["{stage}", tid] != timestamp/1000000000']
        for i, field in enumerate(fields):
            name, reg, *offset = field
            expr = f'uregs[R_{reg}]'
            if offset:
                size = offset[1] if len(offset) > 1 else 4
                expr = f'*(uint{size*8}_t *)copyin({expr}+{offset[0]}, {size})'
            d += f' self->nw_{i} = (uint64_t)({expr});\n'
            changes.append(f'nw_value["{stage}", tid, {i}] != self->nw_{i}')
        d += ' self->nw_changed = ' + ' || '.join(changes) + ';\n}\n'
        d += f'{probe} /{pred} && self->nw_changed/ {{\n'
        d += f' nw_second["{stage}", tid] = timestamp/1000000000;\n'
        for i in range(len(fields)):
            d += f' nw_value["{stage}", tid, {i}] = self->nw_{i};\n'
        d += f' @nw_changes["{stage}"] = count();\n}}\n'
        d += f'{probe} /{pred} && self->nw_changed && nw_used["{stage}", cpu] < 256/ {{\n'
        d += f' nw_used["{stage}", cpu]++;\n'
        fmt = ''.join(' '+f[0]+' 0x%x' for f in fields)
        args = ''.join(f', self->nw_{i}' for i in range(len(fields)))
        d += (f' printf("net-worker uptime_ms %d tid %d stage {stage}{fmt}\\n", '
              f'timestamp/1000000, tid{args});\n}}\n')
    d += '''END {
 printa("net-worker-count %s %@d\\n", @nw_hits);
 printa("net-worker-changes %s %@d\\n", @nw_changes);
}
'''
    return d


def install(directory):
    directory = Path(directory)
    script = directory / 'pad-native-guest.sh'
    if not script.exists():
        return
    # The regular observer already loads fasttrap, bounds each image and owns
    # its DTrace child. Resolve a distinct, exact-jail original ShellCore.
    resolve = r'''
phase=net-worker-resolution
attempt=0
while :; do
    ps -ax -o jid= -o pid= -o comm= |
        awk -v j="$JID" '$1==j && $3=="SceShellCore.elf" {print $2}' > "$R/net-worker-pids"
    sysctl -n kern.sce.dynlib_maps > "$R/net-worker-maps"
    core_row=$(awk 'NR==FNR {p[$1]=1;next} NF==7 && ($1 in p) &&
        $7=="/system/vsh/SceShellCore.elf" {n++;row=$1 " " $3 " " $4 " " $5 " " $6}
        END {if(n==1)print row}' "$R/net-worker-pids" "$R/net-worker-maps")
    [ -z "$core_row" ] || break
    attempt=$((attempt+1)); [ "$attempt" -lt 120 ] || fail net-worker-resolution
    [ ! -e "$R/pad-native.stop" ] || fail net-worker-stopped
    sleep 1
done
set -- $core_row
[ "$#" -eq 5 ] || fail net-worker-map
core_pid=$1 core_base=$2 core_low=$3 core_high=$4 core_extent=$5
case "$core_pid" in ''|*[!0-9]*) fail net-worker-pid ;; esac
for value in "$core_base" "$core_low" "$core_high" "$core_extent"; do
    case "$value" in ''|*[!0-9a-fA-Fx]*) fail net-worker-map ;; esac
done
core_digest=$(timeout -k 2 20 sha256 -q /jails/sony/system/vsh/SceShellCore.elf) || fail net-worker-fingerprint
[ "$core_digest" = 5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b ] || fail net-worker-fingerprint
'''
    for stage, (offset, _) in POINTS.items():
        resolve += f'''
address=$((core_base+{offset}))
[ "$address" -ge "$((core_low))" ] && [ "$address" -lt "$((core_high))" ] &&
 [ "$address" -lt "$((core_base+core_extent))" ] || fail net-worker-bounds
timeout -k 2 5 /mnt/pad-native-register "$core_pid" "$address" {stage} || fail net-worker-register
'''
    resolve += '''
echo "net-worker-target pid $core_pid"
'''
    s = script.read_text()
    marker = 'phase=fingerprints\n'
    assert marker in s
    s = s.replace(marker, resolve + '\n' + marker, 1)
    marker = 'phase=render\n'
    assert marker in s
    s = s.replace(marker, marker + '''printf 's/PN_CORE_PID/%s/g\\n' "$core_pid" >> "$R/pad-native.sed"
''', 1)
    script.write_text(s)
    path = directory / 'pad-native-template.d'
    path.write_text(path.read_text() + template())
