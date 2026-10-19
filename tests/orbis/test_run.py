"""Host-only regression checks for console result parsing; never start a guest."""
import unittest

import run


class Results(unittest.TestCase):
    def test_status_requires_own_line(self):
        echo = 'root@guest # echo rc=0; echo leak=12; echo reloc-log=1\n'
        self.assertEqual(run.rc_of(echo), {})
        self.assertEqual(run.rc_of(echo + 'rc=126\nleak=0\n'), {'rc': 126, 'leak': 0})
        self.assertEqual(run.rc_of('rc=01 trailing\nleak=\n'), {})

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
