"""Authored host fixtures for the optional S24 userspace observer."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest
from unittest.mock import patch

import pad_native_trace as native
import pad_trace
import syscore_explore as s24
import syscore_trace


class NativeTrace(unittest.TestCase):
    def resolve(self, rows, pids='101\n102\n'):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp)
            (p/'pids').write_text(pids)
            (p/'maps').write_text(rows)
            return subprocess.run(['awk', native.resolver(), str(p/'pids'), str(p/'maps')],
                                  text=True, capture_output=True)

    def maps(self, pid=101):
        return (f'{pid} 1 0x100000 0x100000 0x110000 0x20000 /alias/common/lib/libScePad.sprx\n'
                f'{pid} 2 0x200000 0x200000 0x400000 0x400000 /alias/common/lib/libScePsm.sprx\n'
                f'{pid} 3 0x800000 0x800000 0x1000000 0x1000000 /app0/psm/Application/app.exe.sprx\n')

    def test_resolver_uses_same_exact_jail_process_not_first_eboot_or_alias(self):
        other = '102 1 0x550000 0x550000 0x800000 0x400000 /other/common/lib/libScePsm.sprx\n'
        result = self.resolve(other + self.maps())
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.splitlines(), ['101',
            'pad 0x100000 0x100000 0x110000 0x20000',
            'psm 0x200000 0x200000 0x400000 0x400000',
            'app 0x800000 0x800000 0x1000000 0x1000000'])
        self.assertNotEqual(self.resolve(self.maps(), '102\n').returncode, 0)

    def test_resolver_refuses_missing_ambiguous_and_malformed_maps(self):
        for text in ('', self.maps()+self.maps(102),
                     self.maps().replace('0x100000', '0x100000;touch'),
                     self.maps().splitlines()[0]+'\n',
                     self.maps()+'101 8 0x990000 0x990000 0x999999 0x10000 /different/libScePad.sprx\n'):
            with self.subTest(text=text):
                self.assertNotEqual(self.resolve(text).returncode, 0)

    def test_module_fingerprints_gate_private_template_staging(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp)
            fw = p/'fw'; out = p/'out'; fw.mkdir(); out.mkdir()
            (fw/'authored').write_bytes(b'authored image fixture')
            import hashlib
            expected = hashlib.sha256((fw/'authored').read_bytes()).hexdigest()
            with patch.dict(native.IMAGES, {'pad': ('authored', expected)}, clear=True):
                native.write(out, fw)
                self.assertTrue((out/'pad-native-template.d').is_file())
                (fw/'authored').write_bytes(b'wrong image')
                with self.assertRaises(ValueError): native.verify(fw)

    @unittest.skipUnless(shutil.which('hdiutil'), 'S24 uses macOS hdiutil')
    def test_template_survives_production_iso9660_packaging(self):
        # The old two-dot name became PAD-NATIVED.IN. Directory-only staging
        # tests and the hand-staged guest fixture did not exercise this boundary.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp); staged = root/'staged'; staged.mkdir()
            (staged/'pad-native-template.d').write_text(native.template())
            image = root/'guest.iso'
            subprocess.run(['hdiutil', 'makehybrid', '-quiet', '-iso', '-o',
                            str(image), str(staged)], check=True, capture_output=True)
            names = subprocess.check_output(['tar', '-tf', str(image)], text=True).splitlines()
            self.assertIn('pad-native-template.d', [name.lower() for name in names])
            content = subprocess.check_output(['tar', '-xOf', str(image),
                                               'PAD-NATIVE-TEMPLATE.D'], text=True)
            self.assertEqual(content, native.template())

    def test_generated_probes_are_bounded_change_records_with_no_symbol_lookup(self):
        script = native.template()
        self.assertEqual(syscore_trace.pointer_type_errors(script), [])
        self.assertIn('pidPN_PID*:s27-pad:public-result:0', script)
        self.assertIn('pid == PN_PID && curthread->td_ucred->cr_prison->pr_id == $1', script)
        self.assertIn('self->pn_changed', script)
        self.assertNotIn('this->pn_', script)
        self.assertIn('pn_used["page-check", cpu] < 256', script)
        self.assertIn('@pn_hits["managed-result"] = count()', script)
        self.assertIn('uregs[R_R15] + 0x4c', script)
        self.assertIn('uregs[R_RBP] - 0x34', script)
        self.assertIn('PN_PHYSICAL', script)
        for forbidden in ('tracemem', 'ustack', 'user_id %', 'address %', 'handle %'):
            self.assertNotIn(forbidden, script)
        worker = Path(s24.HERE, 'pad_native_guest.sh').read_text()
        self.assertNotRegex(worker, r'dtrace[^\n]* -p ')
        self.assertIn('pad-native-resolve.awk', worker)
        self.assertIn('image-mismatch', worker)
        self.assertIn('"$address" -ge "$((low))"', worker)
        for path in ('pad_native_guest.sh', 'syscore_guest.sh'):
            subprocess.run(['sh', '-n', str(Path(s24.HERE, path))], check=True)

    def test_summary_clock_conversion_content_and_identity_redaction(self):
        text = ('pad-native-target pid 101\npad-native-ready version 1 uptime_ms 2000\n'
                'pad-native-event uptime_ms 2200 stage public-result slot 0 status 0 '
                'buttons 65536 connected 1 sample_us 300000\n'
                'pad-native-event uptime_ms 2300 stage managed-result slot 0 status 0 valid 1 '
                'connected 1 type 1 remote 0 connection_type 0 user_unassigned 1 system_word 1 buttons 65536\n'
                ' 75 101 eboot.bin pad-native-privilege selector 3 level 1 result 0 errno 0\n'
                ' 76 102 eboot.bin pad-native-privilege selector 3 level 0 result 0 errno 0\n'
                'pad-native-count stage public-result hits 6000\n'
                'pad-native-budget stage public-result changes 2\n'
                'pad-native-budget stage public-result admitted 2\npad-native-end\n')
        result = native.summarize(text, 'S24-PAD-CLOCK uptime_ms 1000\n')
        self.assertEqual(result['armed_trace_ms'], 1000)
        self.assertEqual([r['trace_ms'] for r in result['events']], [1200,1300])
        self.assertEqual(result['events'][1]['system_word'], 1)
        self.assertEqual(result['events'][1]['ps'], 1)
        self.assertNotIn('ps_bit', result['events'][1])  # Core Enter bit is not system PS.
        self.assertEqual(result['privilege_updates'], [dict(trace_ms=75,selector=3,level=1,result=0,errno=0)])
        self.assertEqual(result['counts']['public-result'], 6000)
        self.assertEqual(result['diagnostics'], {})
        self.assertNotIn('pid', json.dumps(result).replace('pid probes', 'probes'))

    def test_summary_refuses_arbitrary_fields_and_marks_missing_clock_faults_caps(self):
        text = ('pad-native-ready version 1 uptime_ms 2000\n'
                'pad-native-event uptime_ms 2200 stage public-result slot 0 status 0 '
                'buttons 0 connected 1 sample_us 1 user_id 123\n'
                'pad-native-budget stage public-result changes 300\n'
                'pad-native-budget stage public-result admitted 256\n'
                'dtrace: error on enabled probe: invalid address\n'
                'pad-native-unavailable observer-exited\n')
        result = native.summarize(text)
        self.assertEqual(result['events'], [])
        self.assertFalse(result['clock_origin_available'])
        self.assertEqual(result['saturated'], ['public-result'])
        self.assertEqual(result['diagnostics'], dict(malformed_records=1,dtrace_diagnostics=1,
                                                    worker_unavailable=1,missing_end=1))

    def test_privilege_capture_is_optional_and_independent_of_general_caps(self):
        self.assertNotIn('pad-native-privilege selector', pad_trace.script())
        script = pad_trace.script(native_controls=True)
        self.assertIn('pad-native-privilege selector', script)
        self.assertIn('pad_native_level = ((uint32_t *)self->pad_copy_kernel)[1]', script)
        self.assertNotIn('pad_raw', pad_trace.native_privilege_copies()+pad_trace.native_privilege_returns())
        self.assertEqual(syscore_trace.pointer_type_errors(script), [])

    def test_cli_opt_in_and_export_after_both_observers_stop(self):
        with patch.object(s24.sys, 'argv', ['syscore_explore.py', '--out', '/tmp/authored',
              'run', '--label', 'fixture', '--pad-native-trace']), patch.object(s24, 'run', return_value=0) as run:
            self.assertEqual(s24.main(), 0)
            self.assertTrue(run.call_args.args[0].pad_native_trace)
        script = Path(s24.HERE, 'syscore_guest.sh').read_text()
        self.assertLess(script.index('    pad_native_cleanup\nfi\n', script.index('waited=$t')),
                        script.index('cat "$R/pad-native-dt.txt" >> "$R/dt.txt"'))
        self.assertIn("echo '=== pad-native ==='", script)
        self.assertIn('pad-native', s24.SECTIONS)

    def test_worker_shell_enables_and_stops_or_reports_registration_failure(self):
        # Execute the production worker with authored command substitutes.
        # The guest test exercises real fasttrap/DTrace separately.
        import hashlib
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp); iso=p/'iso'; root=p/'root'; bins=p/'bin'; results=p/'results'
            for d in (iso,root,bins,results): d.mkdir()
            (root/'image').write_bytes(b'authored')
            digest=hashlib.sha256(b'authored').hexdigest()
            (iso/'pad-native-fingerprints.txt').write_text(digest+' /image\n')
            (iso/'pad-native-resolve.awk').write_text(native.resolver())
            (iso/'pad-native-offsets.txt').write_text(native.manifest())
            (iso/'pad-native-template.d').write_text(native.template())
            (p/'maps').write_text(self.maps(os.getpid()))
            def executable(path, body):
                path.write_text('#!/bin/sh\n'+body); path.chmod(0o755)
            executable(bins/'kldload', 'exit "${LOAD_STATUS:-0}"\n')
            executable(bins/'ps', 'echo "7 $TARGET_PID eboot.bin"\n')
            executable(bins/'sysctl', f'cat "{p}/maps"\n')
            executable(bins/'timeout', 'shift 3\nexec "$@"\n')
            executable(bins/'sha256', f'echo {digest}\n')
            executable(iso/'pad-native-register',
                       'if [ "${FAIL_STAGE:-}" = "$3" ]; then exit 17; fi\n')
            executable(bins/'dtrace', '''while [ "$#" -gt 0 ]; do
 case "$1" in -o) dest=$2; shift 2 ;; *) shift ;; esac
done
trap 'echo pad-native-end >> "$dest"; exit 0' TERM
echo 'pad-native-ready version 1 uptime_ms 1000' > "$dest"
while :; do sleep 0.1; done
''')
            worker=Path(s24.HERE,'pad_native_guest.sh').read_text().replace('/mnt/',str(iso)+'/').replace('/jails/sony',str(root))
            (p/'worker.sh').write_text(worker)
            env=dict(os.environ,PATH=str(bins)+os.pathsep+os.environ['PATH'])
            for case, fail, expected, reason in (
                    ('registration', 'public-result', 17, 'register-public-result'),
                    ('missing-template', '', 1, 'missing-pad-native-template.d'),
                    ('load', '', 23, 'unexpected-fasttrap'),
                    ('target-exit', '', 1, 'target-exited'),
                    ('success', '', 0, None)):
                with self.subTest(case=case):
                    target = subprocess.Popen(['sleep', '30']) if case == 'target-exit' else None
                    target_pid = target.pid if target else os.getpid()
                    (p/'maps').write_text(self.maps(target_pid))
                    template = iso/'pad-native-template.d'
                    template.write_text(native.template())
                    if case == 'missing-template': template.unlink()
                    stop=results/'pad-native.stop'; stop.unlink(missing_ok=True)
                    (results/'pad-native-dt.txt').unlink(missing_ok=True)
                    proc=subprocess.Popen(['sh',str(p/'worker.sh'),'7',str(results)],
                        env=dict(env, FAIL_STAGE=fail, TARGET_PID=str(target_pid),
                                 LOAD_STATUS='23' if case=='load' else '0'),
                        stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
                    try:
                        if not expected or target:
                            deadline=time.monotonic()+5
                            while not (results/'pad-native-dt.txt').exists() and time.monotonic()<deadline:
                                time.sleep(0.02)
                            self.assertTrue((results/'pad-native-dt.txt').exists())
                            if target:
                                target.terminate(); target.wait(timeout=5)
                            else:
                                stop.touch()
                        out,err=proc.communicate(timeout=10)
                        self.assertEqual(proc.returncode, expected, out+err)
                        self.assertIn(f'pad-native-worker-status {expected} phase ', out)
                        summary = native.summarize(out)
                        self.assertEqual(summary['worker_complete'], not expected)
                        self.assertEqual(summary['worker_status']['status'], expected)
                        self.assertEqual(summary['worker_failures'], [reason] if reason else [])
                        if case == 'registration':
                            self.assertIn('pad-native-register-result stage public-result status 17', out)
                        elif case == 'success':
                            self.assertEqual(summary['registered'], len(native.POINTS))
                    finally:
                        if target and target.poll() is None:
                            target.terminate(); target.wait(timeout=5)
                        if proc.poll() is None:
                            stop.touch(); proc.kill(); proc.communicate(timeout=5)


if __name__ == '__main__': unittest.main()
