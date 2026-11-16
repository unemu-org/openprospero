"""Portable packet W checks. No kernel/image build or guest execution."""
import importlib.util
import os
from pathlib import Path
import re
import shlex
import signal
import subprocess
import tempfile
import unittest

import build
import m3t1_fixtures as m3
import xlate_trace as xl

HERE = Path(__file__).with_name('m3t1')
spec = importlib.util.spec_from_file_location('m3_observer', HERE / 'observer.py')
observer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(observer)


def undeclared_d_state(source):
    """Conservative source-order lint for the observer's persistent D state.

    Explicit declarations are required even when the first use is an assignment:
    that keeps predicates, ++ and associative key types independent of probe
    order. Ignore comments/strings and clause-local this-> temporaries. This is
    a static guard, not a substitute for FreeBSD's D compiler/CTF/probe checks.
    """
    source = re.sub(r'/\*.*?\*/|//[^\n]*|"(?:\\.|[^"\\])*"',
                    lambda m: ' ' * len(m[0]), source, flags=re.S)
    declarations = {}
    spans = []
    for m in re.finditer(r'(?m)^\s*(?:(self|this)\s+)?'
                         r'(?:string|int|uint(?:8|16|32|64)_t|struct\s+\w+)\s+\*?'
                         r'([A-Za-z_]\w*)(?:\[[^;]*\])?;', source):
        scope, name = m[1], m[2]
        declarations[(scope + '->' if scope else '') + name] = m.start()
        spans.append(m.span())
    # State names are derived from uses as well as declarations: removing a
    # declaration or adding a new self/global use cannot evade this check.
    # Mask declarations, preprocessor directives and probe descriptors while
    # preserving positions. All remaining bare identifiers must be known D
    # builtins/types/functions or explicitly declared observer globals.
    masked = list(source)
    for a, b in spans:
        masked[a:b] = ' ' * (b-a)
    for m in re.finditer(r'(?m)^\s*#[^\n]*|[A-Za-z_$][\w$]*:[^\n{]*', source):
        masked[m.start():m.end()] = ' ' * len(m[0])
    masked = ''.join(masked)
    builtins = {'pid', 'tid', 'timestamp', 'target', 'uint8_t', 'uint16_t',
                'uint32_t', 'uint64_t', 'struct', 'ksiginfo', 'M3_TARGET', 'M3_PROFILE',
                'printf', 'copyin', 'copyinstr', 'substr', 'htonll', 'curthread'}
    builtins.update(f'arg{i}' for i in range(10))
    uses = re.finditer(r'\bself->\w+|\bthis->\w+|(?<![>\w.])\b[A-Za-z_]\w*', masked)
    return [m[0] for m in uses if not m[0].startswith('this->')
            and m[0] not in builtins
            and (m[0] not in declarations or declarations[m[0]] > m.start())]


def forbidden_d_providers(source):
    """Only known kernel providers; also rejects arbitrary custom USDT names."""
    source = re.sub(r'/\*.*?\*/|//[^\n]*', '', source, flags=re.S)
    providers = re.findall(r'(?:^|,)\s*([A-Za-z_$][\w$]*):[^\n]*?', source, re.M)
    return [p for p in providers if p not in {'dtrace', 'syscall', 'sce', 'sdt', 'fbt', 'proc'}]


class Witnesses(unittest.TestCase):
    def test_generated_observer_matches_grammar_and_hex_byte_order(self):
        self.assertEqual((HERE/'observer.d').read_text(), observer.generate())
        self.assertEqual(observer.FIELDS, xl.M3_STATE_FIELDS)
        for xi in (False, True):
            for stage in ('handler', 'context', 'resume'):
                text = observer.state(stage, xi)
                fmt = re.search(r'printf\("(.*?)", pid', text)[1].replace('\\n', '\n')
                # Render the actual generated format, not a separate wire template.
                raw = bytes(range(256))*3
                hexargs = [int.from_bytes(raw[i:i+8], 'big') for i in range(0,768,8)]
                values = [1]*len(observer.FIELDS)
                values[observer.FIELDS.index('signo')] = 11
                line = fmt % (100, 101, 102, 1, 'exact', 'load', 1, 1, *values, *hexargs)
                run = xl.Run('xlate_exact_fault','block',100)
                xl._parse_trace_line(run, line)
                payload = run.events[0][3][4:]
                parsed = xl._m3_state(payload, m3.DEFINED_FLAGS)
                self.assertEqual(parsed[:2], (stage,1))
                self.assertEqual(payload[-2], raw[:512].hex())
                self.assertEqual(payload[-1], raw[512:].hex())
        text=observer.generate()
        self.assertNotIn('REPORT', text)
        self.assertNotIn(' pass', text)
        self.assertNotIn(' return417"', text)
        self.assertIn('sce:xi::m3-runtime', text)
        self.assertEqual(forbidden_d_providers(text), [])
        self.assertIn('sce:xi::m3-hostreturn', text)
        self.assertIn('arg1 == 0 && arg0 == self->fault_token && self->fault', text)

    def test_fault_profile_uses_owned_path_before_final_exit(self):
        text = observer.generate()
        self.assertIn('arg0 == 19', text)
        self.assertIn('arg0 == 18', text)
        self.assertIn('arg0 == 13 && self->path', text)
        self.assertIn('self->path_host, self->path_entry, self->path_rip', text)
        self.assertIn('self->path=0;', text)

    def test_s28_starts_before_first_path_site_without_a_host_callback(self):
        text = observer.generate()
        start = next(part for part in text.split('\n\n')
                     if 'self->cell == 0 && arg0 == 19' in part)
        self.assertIn('self->fixture="s28"; self->cell="frame"', start)
        self.assertIn('observe', start)
        path_site = text.index('self->path_rip=arg1;')
        self.assertLess(text.index(start), path_site)
        # The fallback still starts native legs at frame construction and
        # translated legs whose first boundary really is a host callback.
        self.assertIn('sce:xi::m3-host, sce:xi::m3-admit, sce:xi::m3-frame', text)

    def test_arm64_raw_abort_is_bound_to_the_actual_host_token(self):
        text = observer.generate()
        clause = next(part for part in text.split('\n\n') if 'host-abort ' in part)
        self.assertIn('#ifdef __aarch64__', clause)
        self.assertIn('sce:xi::m3-host', clause)
        self.assertIn('arg1 == 1', clause)
        self.assertIn('arg0, curthread->td_frame->tf_esr, curthread->td_frame->tf_far', clause)

    def test_observer_state_is_declared_before_use(self):
        text = observer.generate()
        self.assertEqual(undeclared_d_state(text), [])
        refusal = next(part for part in text.split('\n\n') if 'fetch-refuse' in part)
        self.assertIn('arg0 == 13 && (arg3 == 5 || arg3 == 7)', refusal)
        self.assertIn('self->sequence+1', refusal)
        self.assertIn('+ 960)', refusal)  # K's copied exact denied byte
        self.assertIn('+ 136)', refusal)  # instruction-start RIP
        self.assertIn('+ 968)', refusal)  # independent projected error, not verdict-to-P
        for decl, name in [('uint64_t m3_stack[pid_t, id_t, uint64_t];', 'm3_stack'),
                           ('self uint64_t depth;', 'self->depth'),
                           ('self string cell;', 'self->cell')]:
            with self.subTest(name=name):
                broken = text.replace(decl, '')
                self.assertIn(name, undeclared_d_state(broken))
                self.assertIn(name, undeclared_d_state(broken + '\n' + decl))
        self.assertIn('self->new_state', undeclared_d_state(text + '\nself->new_state++;'))
        self.assertIn('m3_new', undeclared_d_state(text + '\nm3_new[pid, tid]++;'))
        self.assertIn('forgotten', undeclared_d_state(text + '\nself->depth = forgotten;'))
        self.assertEqual(undeclared_d_state(text + '\n/* self->absent m3_absent */'), [])
        # FreeBSD D's tuple types must match pid/tid plus uint64_t depth/event.
        for name in ('stack', 'signo', 'si_code', 'si_trapno', 'si_addr',
                     'mask0', 'mask1', 'mask2', 'mask3', 'altstack_sp',
                     'altstack_size', 'altstack_flags'):
            self.assertRegex(text, rf'm3_{name}\[pid_t, id_t, uint64_t\];')

    def test_async_compiled_site_waits_for_its_successful_host_return(self):
        text = observer.generate()
        clause = next(part for part in text.split('\n\n')
                      if 'profile block' in part and 'site_token' in part)
        self.assertIn('arg1 == 0 && arg0 == self->site_token', clause)
        self.assertIn('(self->mode & 0x1c00) == 0x400', clause)
        self.assertNotIn('recover ', clause)
        self.assertNotIn('deferred ', clause)
        self.assertIn('self->async_site=0; self->site_token=0;', text)

    def test_observer_probe_names_exist_in_our_sources(self):
        repo = Path(__file__).resolve().parents[2]
        common = '\n'.join((repo / name).read_text() for name in (
            'kernel/sys/compat/orbis/orbis_signal.c',
            'kernel/sys/compat/sce/sce_xi.c',
            'kernel/sys/compat/sce/sce_xi_signal.c'))
        required = set(re.findall(r'sce:xi::([\w-]+)', observer.generate()))
        for host in ('sce_xi_host_signal.c', 'sce_xi_host_signal_arm64.c'):
            with self.subTest(host=host):
                sources = common + (repo / 'kernel/sys/compat/sce' / host).read_text()
                defined = {name.replace('__', '-') for name in re.findall(
                    r'SDT_PROBE_DEFINE\d\(sce, xi, , (\w+),', sources)}
                self.assertLessEqual(required, defined)

    def test_runtime_report_transport_is_enabled_for_both_freebsd_hosts(self):
        # Host Rust tests inject a report sink. Guard the real FreeBSD syscall
        # selection too: A2-02 lost the direct witnesses to an amd64-only cfg.
        repo = Path(__file__).resolve().parents[2]
        source = (repo / 'runtime/orbis-xlate/xlate/src/m3_witness.rs').read_text()
        bridge = source.split('pub(crate) fn report(', 1)[1].split('\n}\n', 1)[0]
        self.assertIn('#[cfg(all(target_os = "freebsd", not(test)))]\n'
                      '    crate::sys::report(kind, a, b, c);', bridge)
        self.assertNotIn('target_arch', bridge)
        boundary = (repo / 'runtime/orbis-xlate/xlate/src/syscall.rs').read_text()
        self.assertIn('#[cfg(target_arch = "aarch64")]', boundary)
        self.assertIn('"svc #0"', boundary)

    def test_pid_and_usdt_providers_are_rejected(self):
        text = observer.generate()
        self.assertNotIn('copyin(', text)  # XI copies are owned kernel snapshots.
        for provider in ('pid$target', 'pid123', 'usdt', 'our_runtime'):
            with self.subTest(provider=provider):
                broken = text + f'\n{provider}::witness:entry {{}}\n'
                self.assertEqual(forbidden_d_providers(broken), [provider])
        self.assertEqual(forbidden_d_providers(text + '\nfbt::our_fn:entry {}\n'), [])

    def test_profile_arguments_sysctl_failure_and_readback(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            stub=root/'sysctl'
            stub.write_text('''#!/bin/sh
[ "${FAIL:-0}" = 0 ] || exit 9
if [ "$1" = -n ]; then cat "$STATE"; else printf '%s\\n' "${1#*=}" > "$STATE"; fi
''')
            stub.chmod(0o755)
            env={**os.environ,'PATH':tmp+':'+os.environ['PATH'],'STATE':str(root/'value')}
            def run(*args, extra=None):
                return subprocess.run(['sh',str(HERE/'profile'),*args],env=env | (extra or {}),text=True,capture_output=True)
            for mode,flags in [('ordinary','0'),('interpreter','3072'),('block','1024'), ('region','5120'), ('interpreter_deferral','11264'), ('block_deferral','9216'), ('region_deferral','13312'), ('helper','1024'), ('fetch','1024'), ('compiled_helper','1024'), ('lifter_fetch','1024')]:
                self.assertEqual(run(mode).returncode,0)
                self.assertEqual((root/'value').read_text().strip(),flags)
            for args in [(),('bad',),('block','ordinary'),('--help',),('block; true',)]:
                self.assertEqual(run(*args).returncode,2)
            self.assertEqual(run('ordinary',extra={'FAIL':'1'}).returncode,9)
            stub.write_text('#!/bin/sh\n[ "$1" != -n ] || echo 999\n')
            self.assertEqual(run('interpreter').returncode,1)

    def test_staging_and_harness_contract(self):
        with tempfile.TemporaryDirectory() as tmp:
            build.stage_m3t1_witnesses(tmp)
            for source,target,mode in [('observer.d','m3t1-observer.d',0o644),('profile','m3t1-profile',0o755),('run.sh','m3t1-run.sh',0o644)]:
                dest=Path(tmp)/target
                self.assertEqual(dest.read_bytes(),(HERE/source).read_bytes())
                self.assertEqual(dest.stat().st_mode & 0o777,mode)
        for image in xl.M3_IMAGES:
            command=xl.m3_command(image)
            subprocess.run(['sh','-n'],input=command,text=True,check=True)
            self.assertIn('cat /root/orbis/m3t1-observer.d >> /tmp/xl.d',command)
            self.assertIn('dtrace -C -Z -q',command)
            self.assertIn('. /root/orbis/m3t1-run.sh',command)
            self.assertIn('m3t1-profile ordinary',command)
            self.assertIn('xl_bounded_stop "$xl_observer"',command)
            self.assertIn('cat /tmp/xl.dt /tmp/m3-all.dt',command)
        script=(HERE/'run.sh').read_text()
        subprocess.run(['sh','-n'],input=script,text=True,check=True)
        self.assertLess(script.index('case "$xl_state"'),script.index('dtrace -C'))
        self.assertLess(script.index('dtrace -C'),script.index('kill -CONT'))
        trace_command = next(line for line in script.splitlines() if line.lstrip().startswith('dtrace '))
        self.assertNotIn(' -p ', trace_command)
        self.assertIn('-D "M3_TARGET=$xl_pid"', script)
        self.assertIn('xl_i" -ge 100',script)

    def test_native_leg_attaches_before_resume_and_keeps_target_status(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            program=root/'program'
            program.write_text('#!/bin/sh\necho authored-output\nexit 7\n')
            program.chmod(0o755)
            tracer=root/'dtrace'
            tracer.write_text('''#!/bin/sh
if [ "${M3_TEST_TRACER_FAIL:-0}" = 1 ]; then
    echo 'dtrace: authored probe compilation error' >&2
    exit 9
fi
while [ "$#" -gt 0 ]; do
    case "$1" in -o) output=$2; shift 2 ;; *) shift ;; esac
done
trap 'exit 0' TERM INT
printf 'M3-READY\\n' > "$output"
while :; do sleep 0.05; done
''')
            tracer.chmod(0o755)
            ps=root/'ps'
            ps.write_text('#!/bin/sh\necho T\n')
            ps.chmod(0o755)
            timeout=root/'timeout'
            timeout.write_text('#!/bin/sh\nshift 3\nexec "$@"\n')
            timeout.chmod(0o755)
            driver=root/'driver.sh'
            text=(HERE/'run.sh').read_text().replace('/tmp/',tmp+'/')
            text=text.replace('exec proccontrol -m aslr -s disable jexec -d "$PWD" sony "./$1"',
                              'exec "$M3_TEST_PROGRAM"')
            driver.write_text(text)
            script=('''xl_manifest=
sysctl() { :; }
xl_bounded_stop() {
    kill -TERM "$1" 2>/dev/null || :
    wait "$1"
}
'''+'. '+shlex.quote(str(driver))+'\n'
                    +': > '+shlex.quote(tmp+'/m3-all.dt')+'\n'
                    +': > '+shlex.quote(tmp+'/m3-all.err')+'\n'
                    +'xl_run authored native1\n')
            # Mirror the generated command's EXIT cleanup; a failed attach
            # leaves its stopped target holding the capture descriptors open.
            script = ('''trap 'kill -TERM "${xl_pid:-}" 2>/dev/null || :;
kill -CONT "${xl_pid:-}" 2>/dev/null || :;
if [ -n "${xl_runner:-}" ]; then wait "$xl_runner" 2>/dev/null || :; fi' EXIT
''' + script)
            for fail in (False, True):
                # A failed tracer must not inherit readiness from a prior leg.
                (root/'m3-leg.dt').write_text('M3-READY\n')
                with subprocess.Popen(['sh'], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                      stderr=subprocess.PIPE, text=True, start_new_session=True,
                                      env={**os.environ,'PATH':tmp+':'+os.environ['PATH'],
                                           'M3_TEST_PROGRAM':str(program),
                                           'M3_TEST_TRACER_FAIL':str(int(fail))}) as process:
                    try:
                        stdout, stderr = process.communicate(script, timeout=10)
                    finally:
                        try:
                            os.killpg(process.pid, signal.SIGKILL)
                        except ProcessLookupError:
                            pass
                    result = subprocess.CompletedProcess(process.args, process.returncode, stdout, stderr)
                self.assertEqual(result.returncode,int(fail),result.stderr)
                if fail:
                    self.assertIn('dtrace: authored probe compilation error',result.stdout)
                    ok, detail = xl.m3_verdict(result.stdout,'xlate_exact_fault')
                    self.assertFalse(ok)
                    self.assertIn('M3 observer attach failed',detail)
                    self.assertNotIn('authored probe',detail)
                else:
                    self.assertIn('XL-STATUS authored native1 7',result.stdout)
                    self.assertIn('xl-m3-observer-rc=0',result.stdout)
                    self.assertNotIn('XL-ERROR',result.stdout)

    def test_unexercised_is_explicit_and_never_a_pass(self):
        for mode in ['region','compiled_helper','lifter_fetch']:
            ok,reason=xl.m3_verdict('XL-M3-NOT-EXERCISED xlate_exact_fault '+mode+'\n','xlate_exact_fault')
            self.assertFalse(ok)
            self.assertIn('NOT EXERCISED',reason)
        # Old H value 1 must fail; the actual XI v3 CONTEXT bit is 4.
        from test_xlate_trace import M3Integrity, evidence
        runs=M3Integrity().runs()
        text=evidence(runs)
        self.assertTrue(xl.m3_verdict(text,'xlate_exact_fault')[0])
        self.assertTrue(M3Integrity().verdict(runs)[0])
        self.assertFalse(xl.m3_verdict(text.replace('return417 1 0 4','return417 1 0 1'),'xlate_exact_fault')[0])
        self.assertFalse(xl.m3_verdict('xl-m3-observer-rc=9\n'+text,'xlate_exact_fault')[0])

if __name__=='__main__':
    unittest.main()
