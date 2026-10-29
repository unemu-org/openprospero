"""Compose the production S24 observer without booting or launching firmware.

The host lint catches explicit pointer cast conflicts across DTrace clauses;
it is deliberately not a replacement for compilation with guest kernel CTF.
"""
from pathlib import Path
import re
import shlex
import subprocess
import tempfile

import evf_trace
import exec_snapshot
import gpu_ipc_trace
import pad_trace
import pad_script

HERE = Path(__file__).resolve().parent


def write_fragments(directory, names=evf_trace.DEFAULT_NAMES, all_ops=False,
                    snapshot=False, admission_tails=False, native_controls=False):
    directory = Path(directory)
    (directory / 'evf_trace.d').write_text(evf_trace.script(names, all_ops) +
        (exec_snapshot.script() if snapshot else ''))
    (directory / 'gpu_trace.d').write_text(gpu_ipc_trace.GPU + gpu_ipc_trace.CAPTURE +
        (gpu_ipc_trace.ADMISSION if admission_tails else ''))
    (directory / 'gnm_trace.d').write_text(gpu_ipc_trace.payload_script())
    (directory / 'pad_trace.d').write_text(pad_trace.script(native_controls=native_controls))


def compose(gnm_payload=True, snapshot=False, admission_tails=False, pad=False):
    """Execute syscore_guest.sh's exact heredoc/append/conditional shell block.

    Only fragment paths and the probe-listing command are substituted. No
    guest setup, DTrace enabling, Sony executable or S24 run is performed.
    """
    guest = (HERE / 'syscore_guest.sh').read_text()
    start = guest.index("cat > $R/trace.d <<'EOF'\n")
    end = guest.index('# $1 is the CPU count', start)
    base, appends = guest[start:end].split('\nEOF\n', 1)
    with tempfile.TemporaryDirectory(prefix='s24-trace-') as tmp:
        write_fragments(tmp, snapshot=snapshot, admission_tails=admission_tails)
        (Path(tmp) / 'pad-script-trace.d').write_text(pad_script.trace_script())
        appends = re.sub(r'/mnt/([\w-]+\.d)',
                         lambda m: shlex.quote(str(Path(tmp) / m[1])), appends)
        shell = (f'R={shlex.quote(tmp)}\nGNM_PAYLOAD={int(gnm_payload)}\nOPGPU_NO_DRAW=0\nPAD_SCRIPT={int(pad)}\n'
                 'dtrace() { test "$1" = -l || return 1; '
                 'echo "1 syscall orbis fixture entry"; }\n' + base + '\nEOF\n' + appends)
        subprocess.run(['sh', '-eu'], input=shell, text=True, check=True,
                       capture_output=True)
        return (Path(tmp) / 'trace.d').read_text()


def pointer_type_errors(script):
    """Find conflicting explicit pointer types assigned to the same D variable.

    DTrace's this-> and self-> types persist across clauses, including generated
    fragments. Ignore comments/strings, retain line numbers, and permit NULL/0
    resets. This checks struct/struct and scalar/struct conflicts without CTF.
    Implicit member types and general D syntax require the guest compiler.
    """
    clean = re.sub(r'/\*.*?\*/|//[^\n]*|"(?:\\.|[^"\\])*"',
                   lambda m: re.sub(r'[^\n]', ' ', m[0]), script, flags=re.S)
    assignment = re.compile(
        r'\b((?:(?:this|self)->)?\w+)\s*=(?!=)\s*'
        r'\(\s*((?:struct\s+)?\w+)\s*\*\s*\)')
    types, errors = {}, []
    for match in assignment.finditer(clean):
        name, kind = match[1], ' '.join(match[2].split()) + ' *'
        line = clean.count('\n', 0, match.start()) + 1
        if name in types and types[name][0] != kind:
            previous, first_line = types[name]
            errors.append(f'line {line}: {name}: {previous} (line {first_line}) = {kind}')
        else:
            types[name] = kind, line
    return errors
