"""Host-only A1 boot-probe evidence tests. No firmware, builds or VM execution."""
import base64
import contextlib
import gzip
import importlib.util
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location('a1_boot_probe', ROOT / 'tools/s32/a1_boot_probe.py')
probe = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(probe)


def evidence(trace, **overrides):
    return dict.fromkeys(probe.SECTIONS, '') | dict(trace=trace) | overrides


def stream(*events, pid=42, tid=43):
    return 'BP-READY\n' + ''.join(
        f'BP {100 + seq} {pid} {tid} {seq} {event}\n'
        for seq, event in enumerate(events, 1))


def frame(name, sections, status=7, traced=0):
    result = f'A1BP-BEGIN {name} 42 {status} {traced}\n'
    for section in probe.SECTIONS:
        content = sections[section]
        if isinstance(content, str):
            content = content.encode('ascii')
        encoded = base64.b64encode(gzip.compress(content)).decode('ascii')
        result += f'A1BP-SECTION {section}\n'
        result += ''.join(f'A1BP-DATA {section} {encoded[i:i+76]}\n'
                          for i in range(0, len(encoded), 76))
    return result + f'A1BP-END {name}\n'


class BootProbeSummary(unittest.TestCase):
    def test_compile_failure_is_reported_with_stderr_and_launch_gate_state(self):
        error = ('dtrace: failed to compile script /root/orbis/a1bp.d: line 35: '
                 'td_retval is not a member of struct thread\n')
        sections = evidence('', traceerr=error)
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()) as output:
            out = Path(tmp)
            self.assertEqual(probe.verdict(frame('mini-syscore', sections, 143, 1),
                                           ['mini-syscore'], out), 1)
            result = json.loads((out / 'boot-probe-summary.json').read_text())['mini-syscore']
            self.assertEqual(result['tracer_stderr'], error.strip())
            self.assertEqual(result['tracer_status'], 1)
            self.assertIn('tracer-not-ready', result['stop_reason'])
            self.assertFalse(result['no_syscalls'])
            self.assertIn('td_retval is not a member of struct thread', output.getvalue())

    def test_no_syscalls_preserves_last_phase_and_kernel_stack_snapshot(self):
        watchdog = 'A1BP-WATCH no-syscalls 15\nPID TID COMM TDNAME KSTACK\n42 43 authored kernel_wait\n'
        for phase in ('exec', 'registered', 'report 4 140737488355328 99 3', 'host 1', 'host-return 0'):
            result = probe.summarize(42, 143, 0, evidence(stream('exec', phase, 'exit 0 15'),
                                                      watchdog=watchdog))
            self.assertTrue(result['no_syscalls'])
            self.assertIn('no-syscalls (15s;', result['stop_reason'])
            self.assertEqual(result['last_state'], phase.split()[0])
            self.assertEqual(result['watchdog'], watchdog)
            self.assertTrue(result['observation_complete'])
            self.assertNotIn('140737488355328', json.dumps(result))
        result = probe.summarize(42, 143, 0, evidence(stream('entry 20', 'exit 0 15'),
                                                  watchdog=watchdog))
        self.assertFalse(result['no_syscalls'])  # flushed record wins the deadline race

    def test_old_frames_without_watchdog_remain_readable(self):
        console = frame('mini-syscore', evidence(stream('exit 0 0')))
        console = re.sub(r'A1BP-SECTION watchdog\n(?:A1BP-DATA watchdog .*\n)+', '', console)
        _, sections = probe.parse_frame(console, 'mini-syscore')
        self.assertEqual(sections['watchdog'], b'')

    def test_private_mmap_layout_and_mdbg_scalars_are_not_exported(self):
        address = 98765432101234  # authored sentinel, not an observed address
        trace = stream('registered', 'entry 477',
                       f'mmap {address} 16384 0 4096 -1 0',
                       'layout ' + ' '.join([str(address)] * 9),
                       f'native-map 0 {address}', f'map-undo {address} 16384',
                       'native-map 0 34359738368', 'return 477 0',
                       'entry 601', 'mdbg 3', 'return 601 78', 'exit 0 10')
        result = probe.summarize(42, 138, 0, evidence(trace))
        self.assertTrue(result['observation_complete'])
        self.assertEqual(result['syscalls'], [477, 601])
        self.assertEqual(result['last_returns'], [(477, 0), (601, 78)])
        self.assertEqual(result['failed_syscalls'], [dict(syscall=601, errno=78)])
        self.assertNotIn(str(address), json.dumps(result))
        for forbidden in ('copyin(', 'copyinstr(', 'stringof('):
            self.assertNotIn(forbidden, probe.DTRACE)
        self.assertIn('curthread->td_sa.args[0]', probe.DTRACE)
        self.assertIn('fbt::kern_mmap:return', probe.DTRACE)

    def test_failure_before_write_tail_survives_compact_summary(self):
        trace = stream('entry 477', 'return 477 12',
                       *['entry 4', 'return 4 0'] * 10,
                       'entry 601', 'return 601 78', 'exit 0 10')
        result = probe.summarize(42, 138, 0, evidence(trace))
        self.assertNotIn((477, 12), result['last_returns'])
        self.assertEqual(result['failed_syscalls'],
                         [dict(syscall=477, errno=12), dict(syscall=601, errno=78)])

    def test_full_native_reference_count_is_not_used_as_an_oracle(self):
        # Authored numeric input: report observed progress even when it differs
        # from the owner's native 93-call baseline. No expected boot threshold.
        for count in (0, 5, 93):
            trace = stream('registered', *['entry 20'] * count,
                           f'refused {probe.GUEST_TAG} 251 78 3 0', 'exit 1 0')
            result = probe.summarize(42, 1, 0, evidence(trace))
            self.assertEqual(result['syscall_count'], count + 1)
            self.assertEqual(result['last_syscalls'][-1], 251)
            self.assertTrue(result['observation_complete'])

    def test_counts_calls_including_refused_rfork_without_an_entry_probe(self):
        trace = stream('exec', 'registered', 'entry 599', 'return 599 0',
                       'entry 20', 'return 20 0',
                       f'refused {probe.GUEST_TAG} 251 78 3 0', 'exit 0 4')
        result = probe.summarize(42, 132, 0, evidence(trace))
        self.assertEqual(result['syscalls'], [599, 20, 251])
        self.assertEqual(result['syscall_count'], 3)
        self.assertEqual(result['signal'], 4)
        self.assertTrue(result['registered'])
        self.assertTrue(result['observation_complete'])
        self.assertIn('XI_REFUSE_ESCAPE syscall=251 errno=78', result['stop_reason'])
        self.assertIn('M3t-4', result['stop_reason'])

    def test_no_double_count_of_in_handler_refusal_or_nosys(self):
        trace = stream('registered', 'entry 20',
                       f'refused {probe.GUEST_TAG} 20 22 5 1', 'return 20 22',
                       'entry 8', 'nosys 8 1', 'return 8 78', 'nosys 999 0',
                       'exit 7 0')
        result = probe.summarize(42, 7, 0, evidence(trace))
        self.assertEqual(result['syscalls'], [20, 8, 999])
        self.assertTrue(result['observation_complete'])

    def test_trimmed_trace_counts_and_continuity(self):
        trace = (stream('registered', 'entry 7') +
                 'BP-TRUNCATED 97 102 50\n' +
                 'BP 200 42 43 100 entry 7\n'
                 'BP 201 42 43 101 entry 3\n'
                 'BP 202 42 43 102 exit 0 0\n')
        result = probe.summarize(42, 0, 0, evidence(trace))
        self.assertTrue(result['observation_complete'])
        self.assertEqual(result['syscall_count'], 50)
        self.assertEqual(result['tail_syscall_counts'], {7: 2, 3: 1})
        self.assertEqual(result['notes'], ['trace-truncated'])
        for bad in (trace.replace('101 entry', '103 entry'),
                    trace.replace('2 entry', '4 entry'),
                    trace + 'BP-TRUNCATED 97 102 50\n',
                    trace.replace('97 102 50', '97 103 50'),
                    trace.replace('97 102 50', 'broken')):
            self.assertFalse(probe.summarize(42, 0, 0, evidence(bad))['observation_complete'])

    def test_guest_trim_is_bounded_and_preserves_ready(self):
        for count in (12, 250000, 250003):
            with self.subTest(count=count), tempfile.TemporaryDirectory() as tmp:
                path = Path(tmp, 'a1bp.trace')
                path.write_text(stream(*(['entry 7'] * count)))
                script = probe.TRIM.replace('/tmp/a1bp.', tmp + '/a1bp.')
                subprocess.run(['sh'], input=script, text=True, check=True)
                rows = path.read_text().splitlines()
                self.assertEqual(rows[0], 'BP-READY')
                self.assertEqual(sum(r.startswith('BP ') for r in rows), min(count, 250000))
                if count > 250000:
                    self.assertIn(f'BP-TRUNCATED 3 {count} {count}', rows)
                    self.assertIn(f' 43 {count} entry 7', rows[-1])

    def test_summary_event_windows_are_bounded(self):
        result = probe.summarize(42, 0, 0, evidence(stream(
            *(['entry 7', 'return 7 22'] * 10000), 'exit 0 0')))
        self.assertEqual(result['syscall_count'], 10000)
        self.assertLess(len(json.dumps(result)), 10000)

    def test_native_refusals_are_diagnostics_not_guest_syscalls(self):
        trace = stream('registered', 'refused 0 2 78 11 0', 'exit 1 0')
        result = probe.summarize(42, 1, 0, evidence(trace))
        self.assertEqual(result['syscall_count'], 0)
        self.assertIn('XI_REFUSE_NATIVE_PROC', result['stop_reason'])

    def test_signal_and_exit_fields_are_not_proc_cld_reason_codes(self):
        for code, raw_signal, shell, expected in ((7, 0, 7, 'exit=7'),
                                                 (0, 0x84, 132, 'signal=4'),
                                                 (0, 15, 124, 'timeout-120s')):
            with self.subTest(expected=expected):
                trace = stream('exec', f'exit {code} {raw_signal}')
                result = probe.summarize(42, shell, 0, evidence(trace))
                self.assertEqual(result['stop_reason'], expected)
                self.assertIn('exit=' if not raw_signal else 'signal=', result['termination'])
                self.assertTrue(result['observation_complete'])

    def test_last_eight_are_ordered_after_cpu_buffer_interleaving(self):
        trace = stream('registered', *[f'entry {n}' for n in range(20, 32)], 'exit 7 0')
        lines = trace.splitlines()
        scrambled = '\n'.join([lines[0], *reversed(lines[1:])]) + '\n'
        result = probe.summarize(42, 7, 0, evidence(scrambled))
        self.assertEqual(result['last_syscalls'], list(range(24, 32)))
        self.assertTrue(result['observation_complete'])

    def test_drops_errors_missing_exits_and_other_pids_fail_observation(self):
        good = stream('registered', 'entry 599', 'exit 7 0')
        for trace, traced, traceerr in ((good + 'BP-TRACE-ERROR\n', 0, ''),
                (good, 137, ''), (good, 0, '1 drop on CPU 0'),
                (good.replace(' 43 2 entry', ' 43 4 entry'), 0, ''),
                (stream('entry 599'), 0, ''), (good.replace('42 43', '9 43'), 0, ''),
                (good.replace('BP-READY\n', ''), 0, ''),
                (good + 'BP malformed private-text\n', 0, '')):
            with self.subTest(trace=trace, traced=traced, traceerr=traceerr):
                result = probe.summarize(42, 7, traced, evidence(trace, traceerr=traceerr))
                self.assertFalse(result['observation_complete'])

    def test_buffer_size_notice_and_flush_blank_lines_keep_observation_complete(self):
        good = stream('registered', 'entry 599', 'exit 7 0')
        lines = good.splitlines()
        spaced = '\n'.join([*lines[:2], '', *lines[2:], '']) + '\n'
        result = probe.summarize(42, 7, 0, evidence(
            spaced, traceerr='dtrace: buffer size lowered to 4m\n'))
        self.assertTrue(result['observation_complete'])
        for notice in ('dtrace: buffer size lowered to 4m\ndtrace: 3 dynamic variable drops\n',
                       'dtrace: buffer size lowered to 4m because of drops\n'):
            with self.subTest(notice=notice):
                result = probe.summarize(42, 7, 0, evidence(good, traceerr=notice))
                self.assertFalse(result['observation_complete'])

    def test_fatal_diagnostics_override_earlier_refusal_and_strip_payload(self):
        trace = stream('registered', f'refused {probe.GUEST_TAG} 20 22 5 0', 'exit 0 4')
        klog = ('sce: xi: pid 42: XI_HOST_NOT_RECOVERABLE stage=runtime '
                'reason=compiled-no-exact-site pc=0x12345678 far=0x87654321 '
                'pc_region=guest-window private-sentinel\n')
        result = probe.summarize(42, 132, 0, evidence(trace, klog=klog))
        self.assertEqual(result['stop_reason'],
                         'XI_HOST_NOT_RECOVERABLE compiled-no-exact-site')
        serialized = json.dumps(result)
        for secret in ('12345678', '87654321', 'private-sentinel', 'guest-window'):
            self.assertNotIn(secret, serialized)
        result = probe.summarize(42, 132, 0, evidence(trace, klog=klog.replace(
            'compiled-no-exact-site', 'unknown-private-reason')))
        self.assertEqual(result['stop_reason'], 'XI_HOST_NOT_RECOVERABLE')

    def test_early_loader_refusal_and_zero_syscalls_are_reported(self):
        trace = stream('exit 126 0')
        result = probe.summarize(42, 126, 0, evidence(trace,
            klog='sce: pid 42 (private-sentinel): dynlib: refused private-reason\n'))
        self.assertEqual(result['syscall_count'], 0)
        self.assertFalse(result['registered'])
        self.assertIn('kernel-refusal', result['stop_reason'])
        self.assertNotIn('private', result['stop_reason'].replace('private klog', ''))

    def test_frames_are_lossless_and_ignore_console_diagnostic_noise(self):
        sections = evidence(stream('registered', 'entry 1', 'exit 7 0'),
                            stdout=b'\xff\x00private-sentinel\nA1BP-END xlate_lk_empty\n')
        console = frame('xlate_lk_empty', sections).replace(
            'A1BP-SECTION stderr\n',
            'sce: xi: pid 42: private-console-sentinel\nA1BP-SECTION stderr\n')
        (pid, status, traced), parsed = probe.parse_frame(console, 'xlate_lk_empty')
        self.assertEqual((pid, status, traced), (42, 7, 0))
        self.assertEqual(parsed['stdout'], sections['stdout'])

    def test_truncation_bad_crc_duplicate_frames_and_sections_are_rejected(self):
        good = frame('xlate_lk_empty', evidence(stream('exit 7 0')))
        for bad in (good.replace('A1BP-END xlate_lk_empty\n', ''), good + good,
                    good.replace('A1BP-SECTION stdout\n', ''),
                    good.replace('A1BP-SECTION stdout\n', 'A1BP-SECTION stdout\n' * 2),
                    good.replace('A1BP-DATA trace ', 'A1BP-DATA trace !', 1)):
            with self.subTest(case=bad[:40]), self.assertRaises(ValueError):
                probe.parse_frame(bad, 'xlate_lk_empty')
        # Valid base64 with damaged gzip integrity must also fail closed.
        data = bytearray(gzip.compress(b'own test'))
        data[-8] ^= 1
        bad = good.replace(re.search(r'^A1BP-DATA stdout (.*)$', good, re.M)[1],
                           base64.b64encode(data).decode('ascii'), 1)
        with self.assertRaises(ValueError):
            probe.parse_frame(bad, 'xlate_lk_empty')

    def test_private_artifacts_and_safe_compact_summary(self):
        sections = evidence(stream('registered', 'entry 599', 'exit 7 0'),
                            stdout=b'\xffprivate-sentinel', stderr='private-sentinel',
                            klog='sce: xi: pid 42: private-sentinel pc=0x12345678\n')
        console = frame('xlate_lk_empty', sections) + frame('mini-syscore', sections)
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()) as output:
            out = Path(tmp)
            self.assertEqual(probe.verdict(console, ['xlate_lk_empty', 'mini-syscore'], out), 0)
            self.assertEqual((out / 'xlate_lk_empty.stdout').read_bytes(), b'\xffprivate-sentinel')
            safe = output.getvalue() + (out / 'boot-probe-summary.json').read_text()
            self.assertNotIn('private-sentinel', safe)
            self.assertNotIn('12345678', safe)
            self.assertIn('syscalls=1 last=[599] stop=exit=7', safe)
            self.assertIn('SKIP xlate_lk_empty_public', safe)
            self.assertEqual(output.getvalue(), (out / 'boot-probe-summary.txt').read_text())

    def test_missing_result_frame_is_incomplete_without_echoing_input(self):
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(probe.verdict('private-sentinel\n', ['mini-syscore'], Path(tmp)), 1)
            self.assertIn('INCOMPLETE mini-syscore', output.getvalue())
            self.assertNotIn('private-sentinel', output.getvalue())


class BootProbeStaging(unittest.TestCase):
    def test_dtrace_ctf_members_declarations_and_mmap_types(self):
        self.assertNotIn('->td_retval', probe.DTRACE)
        self.assertIn('->td_uretoff.tdu_retval[0]', probe.DTRACE)
        for name in ('bp_seq', 'bp_in', 'bp_mmap'):
            self.assertLess(probe.DTRACE.index(' ' + name + ';'),
                            probe.DTRACE.index('self->' + name))
        self.assertIn('mmap %u %u %d %d %d %d', probe.DTRACE)
        self.assertIn('(int64_t)curthread->td_sa.args[5]', probe.DTRACE)
        # The provider is syscall:orbis even on arm64; systrace_orbis is
        # the module filename. Generated names include the handler prefix.
        glue = (ROOT / 'kernel/sys/compat/orbis/orbis_systrace.h').read_text()
        self.assertRegex(glue, r'#define\s+MODNAME\s+"orbis"')
        names = (ROOT / 'kernel/sys/compat/orbis/orbis_syscalls.c').read_text()
        self.assertRegex(names, r'"orbis_mmap",\s*/\* 477')
        self.assertIn('syscall:orbis::entry', probe.DTRACE)
        self.assertIn('syscall:orbis:orbis_mmap:entry', probe.DTRACE)
        self.assertNotIn('syscall:systrace_orbis:', probe.DTRACE)

    def test_guest_compiles_before_live_attach_and_preserves_compile_stderr(self):
        with tempfile.TemporaryDirectory() as tmp:
            # Execute the actual preflight/attach branch with a failing tracer
            # double. No DTrace invocation, kernel build or target launch.
            branch = probe.GUEST.split('    if dtrace -C', 1)[1].split('\n    n=0', 1)[0]
            branch = ('if dtrace -C' + branch).replace('/tmp/a1bp.', tmp + '/a1bp.')
            script = ('dtrace() { echo "authored compile failure" >&2; return 1; }\n'
                      'target=42\n' + branch + '\nwait "$tracer"\n')
            result = subprocess.run(['sh'], input=script, text=True, capture_output=True)
            self.assertEqual(result.returncode, 1)
            self.assertEqual(Path(tmp, 'a1bp.traceerr').read_text(), 'authored compile failure\n')
            self.assertEqual(result.stderr, '')
            self.assertIn('-e -s /root/orbis/a1bp.d', branch)
            self.assertIn('2>>', branch)

    def test_watchdog_counts_guest_calls_and_snapshots_before_kill(self):
        harness = r'''
kill() {
    case "$1" in
        -0) [ "$2" != "$dead" ];;
        -TERM) echo "kill $2" >> "$bp_dir/order";;
        *) return 1;;
    esac
}
sleep() { :; }
timeout() { shift 3; "$@"; }
procstat() {
    echo "procstat $*" >> "$bp_dir/order"
    echo 'authored kernel_stack'
}
'''
        for trace, dead, expected in (
                (stream('registered'), 'none', 'no-syscalls 2'),
                (stream('refused 0 2 78 11 0'), 'none', 'no-syscalls 2'),
                (stream('entry 477'), 'none', None),
                (stream('nosys 999 0'), 'none', None),
                (stream(f'refused {probe.GUEST_TAG} 251 78 3 0'), 'none', None),
                (stream('registered'), '45', 'tracer-exited'),
                (stream('registered'), '42', None)):
            with self.subTest(trace=trace, dead=dead), tempfile.TemporaryDirectory() as tmp:
                Path(tmp, 'a1bp.trace').write_text(trace)
                subprocess.run(['sh', '-s', '--', '42', '44', '2', tmp, '45', dead],
                               input='dead=$6\n' + harness + probe.WATCHDOG, text=True, check=True)
                if expected is None:
                    self.assertFalse(Path(tmp, 'order').exists())
                else:
                    self.assertEqual(Path(tmp, 'order').read_text(), 'procstat -kk 42\nkill 44\n')
                    snapshot = Path(tmp, 'a1bp.watchdog').read_text()
                    self.assertIn('A1BP-WATCH ' + expected, snapshot)
                    self.assertIn('authored kernel_stack', snapshot)

    def test_stage_uses_only_private_copies_and_amd64_dynamic_fixture_recipe(self):
        import build
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            firmware, out = root / 'authored-firmware-double', root / 'out'
            for sub in ('system/common/lib', 'system/priv/lib', 'system_ex', 'preinst'):
                (firmware / sub).mkdir(parents=True)
            for name in ('system/common/lib/libkernel.sprx', 'mini-syscore.elf', 'SceSysAvControl.elf'):
                (firmware / name).write_text('authored placeholder\n')
            app = root / 'authored-app'
            (app / 'sce_module/nested').mkdir(parents=True)
            for name in ('eboot.bin', 'sce_module/libSceFios2.prx', 'sce_module/nested/own.prx'):
                (app / name).write_text('authored app placeholder\n')
            out.mkdir()
            (out / 'orbis-xlate').write_text('authored translator placeholder\n')
            fixture = root / 'fixture'
            fixture.write_text('authored fixture placeholder\n')
            with patch.dict(os.environ, {'RETAIL_FIRMWARE': str(firmware),
                                         'OP_TITLE_APP': str(app)}, clear=True), \
                    patch.object(build, 'llvm_bin', return_value='/test/llvm'), \
                    patch.object(build, 'build_orbsdk_image', return_value=str(fixture)) as mocked, \
                    patch.object(probe.fixtures, 'stage_fixtures') as preflight:
                probe.stage(out)
            preflight.assert_called_once_with(list(probe.fixtures.PREFLIGHT),
                                              out / 'extra/root/orbis', out / 'fixture-obj')
            guest = (out / 'extra/etc/rc.local').read_text()
            self.assertIn('xlate_rfork_mem', guest)
            self.assertIn('xlate_sig_wait', guest)
            self.assertLess(guest.index('A1_FIXTURES'), guest.index('while read -r name'))
            subprocess.run(['sh', '-n'], input=guest, text=True, check=True)
            self.assertEqual(mocked.call_count, 1)
            self.assertEqual(mocked.call_args.args[-2:], ('xlate_lk_empty.c', 'xlate_lk_empty'))
            self.assertEqual(json.loads((out / 'boot-probe-cases.json').read_text()),
                             ['xlate_lk_empty', 'mini-syscore'])
            self.assertEqual((out / 'extra/data/opexp.cfg').read_text(), 'hello601\n')
            self.assertIn('jexec sony /bin/sh', guest)
            self.assertIn('cd /root/orbis', probe.LAUNCH)
            for name in ('eboot.bin', 'sce_module/libSceFios2.prx', 'sce_module/nested/own.prx'):
                staged = out / 'extra/app0' / name
                self.assertEqual(staged.read_text(), 'authored app placeholder\n')
                self.assertNotEqual(staged.stat().st_ino, (app / name).stat().st_ino)
                staged.write_text('changed private app\n')
                self.assertEqual((app / name).read_text(), 'authored app placeholder\n')
            private = out / 'extra/system/common/lib/libkernel.sprx'
            self.assertNotEqual(private.stat().st_ino,
                                (firmware / 'system/common/lib/libkernel.sprx').stat().st_ino)
            private.write_text('changed private staging\n')
            self.assertEqual((firmware / 'system/common/lib/libkernel.sprx').read_text(),
                             'authored placeholder\n')
            for source in ('retail-storage-guest.sh', 'orbis-identity.sh'):
                installed = 'retail-storage.sh' if source.startswith('retail') else 'identity.sh'
                self.assertEqual((out / 'extra/root/orbis' / installed).read_bytes(),
                                 (ROOT / 'tools/build' / source).read_bytes())

    def test_results_frames_use_virtio_console(self):
        self.assertIn('exec 3> /dev/ttyV0.1', probe.GUEST)
        for line in probe.GUEST.splitlines():
            if line.strip().startswith(('echo "A1BP-BEGIN', 'echo "A1BP-END',
                                        'echo "A1BP-SECTION', 'echo A1BP-JOB-DONE',
                                        'sed "s/^/A1BP-DATA')):
                self.assertTrue(line.endswith('>&3'), line)

    def test_guest_and_runner_shell_syntax(self):
        for script in (probe.GUEST, probe.LAUNCH, probe.WATCHDOG):
            subprocess.run(['sh', '-n'], input=script, text=True, check=True)
        for script in ('tools/s32/a1-hvf-run.sh', 'tools/build/mkimage.sh'):
            subprocess.run(['sh', '-n', str(ROOT / script)], check=True)

    def test_arm64_retail_image_has_amd64_jail_and_underlay_with_efi_console(self):
        # Reuse the existing dispatcher: every compiler/image tool is a Python
        # mock operating on authored text. No real firmware or build is used.
        spec = importlib.util.spec_from_file_location('arm64_tooling_mock',
            ROOT / 'tests/tools/test_arm64_tooling.py')
        tooling = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(tooling)
        helper = tooling.ToolingTests()
        helper.setUp()
        self.addCleanup(helper.doCleanups)
        helper.run_script('tools/build/mkimage.sh', RETAIL_FIRMWARE='/authored-double')
        amd64 = helper.root / 'obj/image/stage'
        helper.run_script('tools/build/mkimage.sh', '--arch', 'arm64',
                          RETAIL_FIRMWARE='/authored-double')
        arm64 = helper.root / 'obj/image-arm64/stage'
        for name in ('etc/jail.conf', 'etc/rc.conf', 'etc/devfs.rules', 'etc/orbis-jail',
                     'etc/orbis-console', 'etc/identity.sh', 'etc/rc.conf.d/devd'):
            self.assertEqual((arm64 / name).read_bytes(), (amd64 / name).read_bytes())
        self.assertTrue((arm64 / 'jails/sony').is_dir())
        self.assertEqual((arm64 / 'system').stat().st_mode & 0o777, 0o777)
        loader = (arm64 / 'boot/loader.conf').read_text()
        self.assertIn('orbis_load="YES"', loader)
        self.assertNotIn('comconsole', loader)
        retail_calls = [c for c in helper.calls_to('python3')
                        if c['args'][0].endswith('retail-storage.py')]
        self.assertEqual(len(retail_calls), 1)
        self.assertEqual(retail_calls[0]['args'][1], '/authored-double')


if __name__ == '__main__':
    unittest.main()
