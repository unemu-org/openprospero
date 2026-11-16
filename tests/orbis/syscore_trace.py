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


def arm64_base():
    """Reuse the shared observer, omitting native x86 registers and unwinds.

    These S24 clauses have flat action blocks. Fail if that changes instead of
    silently carrying an unsupported register observer onto the arm64 guest.
    td_sa.args is the decoded guest call on both hosts (as in A1); it is
    independent of the native trapframe and systrace's per-call decoder.
    Dynlib, process, signal and mdbg records stay shared.
    """
    guest = (HERE / 'syscore_guest.sh').read_text()
    base = guest.split("cat > $R/trace.d <<'EOF'\n", 1)[1].split('\nEOF\n', 1)[0] + '\n'
    clause = re.compile(r'^(?:syscall:|fbt:|orbis:|proc:|sce:|profile-|BEGIN\b|END\b)'
                        r'[^{}]*\{[^{}]*\}', re.M)
    def adapt(match):
        text = match[0]
        if text.startswith('syscall:'):
            for index, register in enumerate(('RDI', 'RSI', 'RDX', 'R10', 'R8', 'R9')):
                text = text.replace(f'uregs[R_{register}]', f'curthread->td_sa.args[{index}]')
            # Drop the RIP column only where this clause prints uregs[R_RIP];
            # other clauses print a saved context's RIP from guest memory.
            if re.search(r',\s*uregs\[R_RIP\]', text):
                text = re.sub(r',\s*uregs\[R_RIP\]', '', text).replace(' rip 0x%x', '')
            text = text.replace('regs(', 'args(')
            text = re.sub(r'(self->a([0-5]) = )arg[0-5]',
                          lambda m: m[1] + f'curthread->td_sa.args[{m[2]}]', text)
        if 'uregs[' in text:
            return '/* SKIP amd64-register-observers on arm64. */'
        text = re.sub(r'ustack\([0-9]+\);', '', text)
        if not text.split('{', 1)[1].rsplit('}', 1)[0].strip():
            return '/* SKIP userspace-stacks on arm64. */'
        return text
    result = clause.sub(adapt, base).replace('ui-pc ', 'ui-host-pc ')
    if 'uregs[' in result or 'ustack(' in result:
        raise ValueError('arm64 observer: unrecognized native register/stack clause')
    return result + r'''
/* Refused XI calls have no decoded Orbis syscall provider entry. */
sce:xi::refused {
 printf("%6d %d %s xi-refused tag %u syscall %u errno %d reason %u entered %u\n",
     (timestamp-t0)/1000000, pid, execname, arg0, arg1, arg2, arg3, arg4);
}
sce:xi::report /xi_reports[cpu] < 4096 / $1/ {
 xi_reports[cpu]++;
 printf("%6d %d %s xi-report code %u a 0x%x b 0x%x c 0x%x\n", (timestamp-t0)/1000000,
     pid, execname, arg0, arg1, arg2, arg3);
}
/* Guest traps raised by the translator (x86 exception form/vector, guest
 * RIP, signal). The amd64 observers read these from native trapframes. */
sce:xi::trap {
 printf("%6d %d %s xi-trap form %u detail %u rip 0x%x signo %d\n",
     (timestamp-t0)/1000000, pid, execname, arg0, arg1, arg2, arg3);
}
/* The guest passes the Sony jail ID as $2 for the amd64 pad/IPMI scope;
 * DTrace rejects an unreferenced macro argument, so record it here. */
BEGIN { printf("S24-ARM64-JID %d\n", $2); }
'''


def write_fragments(directory, names=evf_trace.DEFAULT_NAMES, all_ops=False,
                    snapshot=False, admission_tails=False, native_controls=False, arch='amd64'):
    directory = Path(directory)
    (directory / 'evf_trace.d').write_text(evf_trace.script(names, all_ops) +
        (exec_snapshot.script() if snapshot else ''))
    if arch == 'arm64':
        (directory / 'gpu_trace.d').write_text(gpu_ipc_trace.GPU_ARM64)
        (directory / 'gnm_trace.d').write_text('')
        (directory / 'pad_trace.d').write_text('')
        return
    (directory / 'gpu_trace.d').write_text(gpu_ipc_trace.GPU + gpu_ipc_trace.CAPTURE +
        (gpu_ipc_trace.ADMISSION if admission_tails else ''))
    (directory / 'gnm_trace.d').write_text(gpu_ipc_trace.payload_script())
    (directory / 'pad_trace.d').write_text(pad_trace.script(native_controls=native_controls))


def compose(gnm_payload=True, snapshot=False, admission_tails=False, pad=False, arch='amd64', gpu=False):
    """Execute syscore_guest.sh's exact heredoc/append/conditional shell block.

    Only fragment paths and the probe-listing command are substituted. No
    guest setup, DTrace enabling, Sony executable or S24 run is performed.
    """
    guest = (HERE / 'syscore_guest.sh').read_text()
    start = guest.index("cat > $R/trace.d <<'EOF'\n")
    end = guest.index('# $1 is the CPU count', start)
    base, appends = guest[start:end].split('\nEOF\n', 1)
    with tempfile.TemporaryDirectory(prefix='s24-trace-') as tmp:
        write_fragments(tmp, snapshot=snapshot, admission_tails=admission_tails, arch=arch)
        if arch == 'arm64':
            (Path(tmp) / 'arm64-trace.d').write_text(arm64_base())
        (Path(tmp) / 'pad-script-trace.d').write_text(pad_script.trace_script())
        appends = re.sub(r'/mnt/([\w-]+\.d)',
                         lambda m: shlex.quote(str(Path(tmp) / m[1])), appends)
        shell = (f'R={shlex.quote(tmp)}\nGNM_PAYLOAD={int(gnm_payload)}\nOPGPU_NO_DRAW={int(gpu)}\nPAD_SCRIPT={int(pad)}\n'
                 f'S24_ARCH={"aarch64" if arch == "arm64" else "amd64"}\nncpu=8\nJID=3\n'
                 'dtrace() { [ "$1" != -e ] || return 0; test "$1" = -l || return 1; '
                 'echo "1 syscall orbis fixture entry"; }\n' + base + '\nEOF\n' + appends)
        shell_path = Path(tmp) / 'compose.sh'
        shell_path.write_text(shell)
        subprocess.run(['sh', '-eu', str(shell_path)], text=True, check=True,
                       capture_output=True, timeout=10)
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
