"""Host-only regression checks for console result parsing; never start a guest."""
from pathlib import Path
import re
import unittest

import run


class Results(unittest.TestCase):
    def test_namedobj_expected_markers_match_guest_checks(self):
        source = Path(run.HERE, "images/namedobj.c").read_text()
        names = re.findall(r'^\s*check\([^;]*,\s*"([^"]+)"\);', source, re.M)
        self.assertEqual(len(names), len(set(names)))
        self.assertEqual(set(names), run.NAMEDOBJ_CHECKS)

    def test_namedobj_requires_every_marker_in_each_run(self):
        markers = sorted(run.NAMEDOBJ_CHECKS)
        complete = "".join(f"ok   {name}\n" for name in markers) + "rc=0\n"
        self.assertTrue(run.namedobj_image_ok(complete))
        self.assertFalse(run.namedobj_image_ok("rc=0\n"))
        self.assertFalse(run.namedobj_image_ok(complete.replace("rc=0\n", "rc=1\n")))
        self.assertFalse(run.namedobj_image_ok(complete.replace("rc=0\n", "")))
        self.assertFalse(run.namedobj_image_ok(complete + "FAIL unexpected\n"))
        recorder = run.Run(None)
        recorder.image("tests/orbis/images/namedobj.c", complete)
        for name in markers:
            with self.subTest(missing=name):
                partial = complete.replace(f"ok   {name}\n", "")
                # A complete earlier run, echoed commands and duplicate markers cannot fill a gap.
                recorder.image("tests/orbis/images/namedobj.c", partial)
                self.assertFalse(run.namedobj_image_ok(partial))
                self.assertFalse(run.namedobj_image_ok(partial + f"root@guest # echo ok   {name}\n"))
                other = next(marker for marker in markers if marker != name)
                self.assertFalse(run.namedobj_image_ok(partial + f"ok   {other}\n"))

    def test_mmap_requires_every_guest_check(self):
        names = set()
        for name in ("mmap_bits.c", "mmap_bits_native.c"):
            path = Path(run.HERE, "images", name)
            names.update(run.contracts.check_names(str(path), path.read_text()))
        complete = "".join(f"ok   {name}\n" for name in names) + "mmap-rc=0\nnative-mmap-rc=0\n"
        self.assertTrue(run.mmap_bits_ok(complete))
        self.assertFalse(run.mmap_bits_ok("mmap-rc=0\nnative-mmap-rc=0\n"))
        for name in names:
            with self.subTest(missing=name):
                self.assertFalse(run.mmap_bits_ok(complete.replace(f"ok   {name}\n", "")))
        self.assertFalse(run.mmap_bits_ok(complete.replace("native-mmap-rc=0", "native-mmap-rc=1")))
        self.assertFalse(run.mmap_bits_ok(complete + "FAIL extra\n"))

    def test_status_requires_own_line(self):
        echo = 'root@guest # echo rc=0; echo leak=12; echo reloc-log=1\n'
        self.assertEqual(run.rc_of(echo), {})
        self.assertEqual(run.rc_of(echo + 'rc=126\nleak=0\n'), {'rc': 126, 'leak': 0})
        self.assertEqual(run.rc_of('rc=01 trailing\nleak=\n'), {})

    def test_mname_requires_every_guest_check_and_both_exit_codes(self):
        names = set()
        for name in ("mname.c", "mname_native.c"):
            path = Path(run.HERE, "images", name)
            names.update(run.contracts.check_names(str(path), path.read_text()))
        self.assertGreater(len(names), 10)
        complete = "".join(f"ok   {name}\n" for name in names) + "mname-rc=0\nnative-mname-rc=0\n"
        self.assertTrue(run.mname_ok(complete))
        self.assertFalse(run.mname_ok("mname-rc=0\nnative-mname-rc=0\n"))
        for line in complete.splitlines():
            self.assertFalse(run.mname_ok(complete.replace(line+"\n", "")))
        self.assertFalse(run.mname_ok(complete.replace("native-mname-rc=0", "native-mname-rc=1")))
        self.assertFalse(run.mname_ok(complete+"FAIL extra\n"))

    def test_text_result_requires_own_line(self):
        self.assertEqual(run.result_of('root@guest # echo self-fatal=success\n'), {})
        self.assertEqual(run.result_of('self-fatal=success\n'), {'self-fatal': 'success'})

    def test_program_and_trace_lines_exclude_echo(self):
        text = '[123 dynlib_test] dynlib: ok   check'
        self.assertEqual(run.dynlib_checks('root@guest # echo ' + text, 'dynlib_test'), [])
        self.assertEqual(run.dynlib_checks(text + '\n', 'dynlib_test'), ['check'])
        self.assertFalse(run.klog_in('root@guest # echo [123 main] <118>run.end hello',
                                     '<118>run.end hello'))
        self.assertTrue(run.klog_in('[123 main] <118>run.end hello\n', '<118>run.end hello'))
        self.assertFalse(run.line_in('root@guest # echo DT partial 599 = -1 errno 8',
                                    'DT partial 599 = -1 errno 8'))

    def test_refusals_belong_to_every_current_child(self):
        path, why = '/app/fail-after-exec', 'a table outside PT_SCE_DYNLIBDATA'
        children = ''.join(f'self-fatal-child={pid}\n' for pid in range(100, 116))
        summary = 'self-fatal=16 SIGABRT, no sce_dynlib leak, native parent alive\n'
        reasons = [f'sce: pid {pid} (exec_errno_native): dynlib: refused {path}: {why}\n'
                   for pid in range(100, 116)]
        out = children + summary + ''.join(reasons)
        self.assertTrue(run.fatal_refused(out, path, why))
        self.assertFalse(run.fatal_refused(out, 'dynlib/fail-after-exec', why))
        self.assertFalse(run.fatal_refused(children + summary + ''.join(reasons[:-1]), path, why))
        self.assertFalse(run.fatal_refused(out.replace('self-fatal-child=115',
                                                       'self-fatal-child=99'), path, why))
        self.assertFalse(run.fatal_refused(children + summary + 'root@guest # echo '
                                          + reasons[0], path, why))
        self.assertTrue(run.fatal_refused(children + summary + ''.join(
            'Oct 19 19:43:54 guest kernel: ' + line for line in reasons), path, why))

    def test_kernel_reason_excludes_command_echo(self):
        reason = 'sce: pid 42 (sh): dynlib: refused ELF: entry is outside the text segment'
        self.assertEqual(run.refusal_pids('root@guest # echo ' + reason, 'ELF',
                                         'entry is outside the text segment'), set())
        self.assertEqual(run.refusal_pids(reason + '\n', 'ELF',
                                         'entry is outside the text segment'), {'42'})
        self.assertEqual(run.refusal_pids('root@guest # echo Oct 19 19:43:54 guest kernel: '
                                         + reason, 'ELF', 'entry is outside the text segment'), set())
        self.assertFalse(run.kernel_in('root@guest # echo sce: pid 42 (sh): unsupported mmap',
                                       'unsupported mmap'))


if __name__ == '__main__':
    unittest.main()
