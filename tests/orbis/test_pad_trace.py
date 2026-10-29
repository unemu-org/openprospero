"""Offline S24 observer regressions. All records are authored VM fixtures."""
import json
import fnmatch
import os
import re
import subprocess
import tempfile
import unittest

import pad_trace
import syscore_trace


CONFIG = 'pad-config operations 4096 copies-per-operation 16 jail 7 cpus 8 payload none\n'
END = 'pad-observation-end\n'


def line(event, fields, *, pid=10, tid=20, call=100):
    return f'     1 {pid} SceSysCore.elf pad-{event} tid {tid} call {call} {fields}\n'


def enter(dev='hid', op='ioctl', command='0x80184808', **kw):
    return line('enter', f'dev {dev} op {op} command {command} size 24 pc 0xfeedface', **kw)


def returned(dev='hid', op='ioctl', result=0, error=0, copies=0, **kw):
    return line('return', f'dev {dev} op {op} result {result} errno {error} '
                f'copies {copies} undecoded 0', **kw)


class Summary(unittest.TestCase):
    def test_authored_samples_survive_general_budget_and_buffer_reordering(self):
        # No general pad-enter/return reservation, and cross-CPU buffers can
        # place a terminal record before its completed copyout record.
        terminal = ('result 1 errno 0 copied 1 requested 1 flags 0 key_valid 1 key 2 '
                    'conversion_valid 1 conversion 1 pc 0x1000 thread "ScePsP:InputCtrl"')
        header = 'index 0 w0 00000064 w1 00000001 w2 00000000 w3 00010000 w4 80808080 w5 00000000'
        summary = pad_trace.summarize(CONFIG + line('sample-return', terminal) +
                                      line('sample-copy', header) + END)
        record, = summary['authored_samples']
        self.assertEqual((record['device_key'], record['conversion']), (2, 1))
        self.assertEqual(record['headers'], [dict(index=0,
            bytes_0_23='640000000100000000000000000001008080808000000000',
            timestamp_us=0x100000064, word_8='0x0', buttons='0x10000')])
        self.assertEqual(summary['pending_calls'], 0)
        self.assertEqual(summary['diagnostics'], {})
        self.assertEqual(record['caller'], 'unavailable')

    def test_authored_copy_fault_missing_scalar_and_missing_header_are_explicit(self):
        header = 'index 0 w0 00000064 w1 00000000 w2 00000000 w3 00010000 w4 80808080 w5 00000000'
        terminal = ('result -1 errno 14 copied 1 requested 1 flags 0 key_valid 1 key 2 '
                    'conversion_valid 0 conversion 0 pc 0x1000 thread "worker"')
        summary = pad_trace.summarize(CONFIG + line('sample-copy', header) +
                                      line('sample-return', terminal) + END)
        self.assertEqual(summary['authored_samples'], [])
        self.assertEqual(summary['diagnostics'], {'sample_failed_returns': 1})
        summary = pad_trace.summarize(CONFIG + line('sample-return',
                                      terminal.replace('result -1 errno 14', 'result 1 errno 0')) + END)
        self.assertEqual(summary['authored_samples'][0]['headers'], [])
        self.assertIsNone(summary['authored_samples'][0]['conversion'])
        self.assertEqual(summary['diagnostics'], {'incomplete_sample_returns': 1})
        summary = pad_trace.summarize(CONFIG + line('sample-copy', header) + END)
        self.assertEqual(summary['diagnostics'], {'sample_copies_without_return': 1})

    def test_authored_batch_release_and_empty_scalar_changes(self):
        text = CONFIG
        for index, buttons in enumerate(('00010000', '00000000')):
            text += line('sample-copy', f'index {index} w0 0000000{index+1} w1 00000000 '
                         f'w2 00000000 w3 {buttons} w4 80808080 w5 00000000')
        text += line('sample-return', 'result 2 errno 0 copied 2 requested 64 flags 4 '
                     'key_valid 1 key 2 conversion_valid 1 conversion 1 pc 0x1000 thread "worker"')
        text += line('sample-return', 'result 0 errno 0 copied 0 requested 1 flags 0 '
                     'key_valid 1 key 0 conversion_valid 1 conversion 1 pc 0x1000 thread "worker"', call=101)
        text += ('pad-sample-budget class positive-copy cpu 0 seen 260\n'
                 'pad-sample-budget class positive-copy cpu 0 admitted 256\n')
        summary = pad_trace.summarize(text + END)
        self.assertEqual([h['buttons'] for h in summary['authored_samples'][0]['headers']], ['0x10000', '0x0'])
        self.assertEqual(summary['authored_samples'][1]['device_key'], 0)
        self.assertEqual(summary['authored_samples'][1]['headers'], [])
        self.assertEqual(summary['authored_sample_budgets'], {'positive-copy': dict(seen=260, admitted=256)})
        self.assertEqual(summary['diagnostics'], {})

    def test_authored_capture_rejects_unbounded_indices_and_malformed_words(self):
        text = CONFIG
        for index, word in ((64, '00000000'), (0, '0x000000')):
            text += line('sample-copy', f'index {index} w0 {word} w1 00000000 '
                         'w2 00000000 w3 00010000 w4 80808080 w5 00000000')
        summary = pad_trace.summarize(text + END)
        self.assertEqual(summary['authored_samples'], [])
        self.assertEqual(summary['diagnostics'], {'malformed_records': 2})

    def test_mbus_info_bus_selector_errors_and_missing_scalars(self):
        text = (CONFIG + enter(dev='mbus', command='0xc0288c01') +
                line('bus', 'bus 1') + line('selector', 'selector 0') +
                returned(dev='mbus', copies=2) +
                enter(dev='mbus', command='0xc0288c01', call=101) +
                returned(dev='mbus', result=-1, error=14, call=101) + END)
        summary = pad_trace.summarize(text)
        self.assertEqual(summary['mbus_controls'], {
            'mbus cmd 0xc0288c01 bus 1 selector 0 result 0 errno 0': 1,
            'mbus cmd 0xc0288c01 bus unavailable selector unavailable result -1 errno 14': 1})
        self.assertEqual(summary['hid_controls'], {})
        self.assertEqual(summary['diagnostics'], {})

    def test_focus_selectors_and_signed_counts_distinguish_review_reproduction(self):
        summaries = []
        for selector, count in ((3, 1), (2, -1)):
            summary = pad_trace.summarize(CONFIG + enter() +
                line('selector', f'selector {selector}') + line('count', f'count {count}') +
                returned() + END)
            self.assertEqual(summary['hid_controls'], {
                f'hid cmd 0x80184808 selector {selector} count {count} result 0 errno 0': 1})
            self.assertEqual(summary['diagnostics'], {})
            summaries.append(summary)
        self.assertNotEqual(*summaries)

    def test_interleaved_idle_and_privilege_keep_scalars_keyed_by_command(self):
        text = (CONFIG + enter(command='0x8010480f') +
                enter(command='0x80084809', tid=21, call=101) +
                line('selector', 'selector 3') +
                line('selector', 'selector 1', tid=21, call=101) +
                line('level', 'level 255', tid=21, call=101) +
                line('count', 'count 18446744073709551615') +
                returned(result=-1, error=22, tid=21, call=101) + returned() + END)
        summary = pad_trace.summarize(text)
        self.assertEqual(summary['hid_controls'], {
            'hid cmd 0x8010480f selector 3 count 18446744073709551615 result 0 errno 0': 1,
            'hid cmd 0x80084809 selector 1 level 255 result -1 errno 22': 1})
        self.assertEqual(summary['diagnostics'], {})

    def test_control_copy_failure_and_unobserved_fields_do_not_invent_scalars(self):
        text = (CONFIG + enter(command='0x8010480f') +
                line('selector', 'selector 3') +
                line('copy', 'direction copyout outer 0 bytes 8 error 14') +
                returned(result=-1, error=14, copies=2) +
                enter(command='0x80084809', call=101) + returned(call=101) +
                line('selector', 'selector 1', call=102) +
                line('level', 'level bad', call=102) + END)
        summary = pad_trace.summarize(text)
        self.assertEqual(summary['hid_controls'], {
            'hid cmd 0x8010480f selector 3 count unavailable result -1 errno 14': 1,
            'hid cmd 0x80084809 selector unavailable level unavailable result 0 errno 0': 1})
        self.assertEqual(summary['diagnostics'], {'orphan_controls': 1, 'malformed_records': 1})

    def test_copy_widths_distinguish_equal_byte_totals_in_completed_aggregations(self):
        def summary(widths):
            text = CONFIG.replace('operations 4096', 'aggregates uncapped operations 4096')
            for width in widths:
                text += (f'pad-copy-attempt-count dev hid command 0x8010480f direction copyout '
                         f'outer 0 bytes {width} count 1\n'
                         f'pad-copy-count dev hid command 0x8010480f direction copyout '
                         f'outer 0 bytes {width} error 0 count 1\n')
            return pad_trace.summarize(text + END)
        good, bad = summary((8, 8)), summary((4, 12))
        self.assertEqual(good['copies'], bad['copies'])
        self.assertEqual(good['copy_completions'], bad['copy_completions'])
        self.assertTrue(good['aggregation_tail_complete'] and bad['aggregation_tail_complete'])
        self.assertEqual(good['copy_counts'], {
            'hid cmd 0x8010480f direction copyout class nested bytes 8 error 0': 2})
        self.assertEqual(bad['copy_counts'], {
            'hid cmd 0x8010480f direction copyout class nested bytes 4 error 0': 1,
            'hid cmd 0x8010480f direction copyout class nested bytes 12 error 0': 1})
        self.assertNotEqual(good['copy_attempt_counts'], bad['copy_attempt_counts'])

    def test_copy_detail_preserves_every_dimension_and_prefers_aggregates(self):
        text = CONFIG + enter(command='0x8010480f')
        text += line('copy', 'direction copyout outer 0 bytes 8 error 0')
        text += returned(copies=1)
        raw = pad_trace.summarize(text + END)
        self.assertEqual(raw['copy_counts'], {
            'hid cmd 0x8010480f direction copyout class nested bytes 8 error 0': 1})
        dimensions = [('hid', '0x8010480f', 'copyout', 0, 8, 0),
                      ('mbus', '0x8010480f', 'copyout', 0, 8, 0),
                      ('hid', '0x80084809', 'copyout', 0, 8, 0),
                      ('hid', '0x8010480f', 'copyin', 0, 8, 0),
                      ('hid', '0x8010480f', 'copyout', 1, 8, 0),
                      ('hid', '0x8010480f', 'copyout', 0, 4, 0),
                      ('hid', '0x8010480f', 'copyout', 0, 8, 14)]
        for dev, command, direction, outer, size, error in dimensions:
            text += (f'pad-copy-count dev {dev} command {command} direction {direction} '
                     f'outer {outer} bytes {size} error {error} count 10\n')
        summary = pad_trace.summarize(text + END)
        self.assertEqual(len(summary['copy_counts']), len(dimensions))
        self.assertEqual(set(summary['copy_counts'].values()), {10})
        self.assertEqual(summary['diagnostics'], {})

    def test_copy_details_reject_invalid_classification_and_negative_sizes(self):
        text = (CONFIG + enter() + line('copy', 'direction copyin outer 2 bytes 24 error 0') +
                line('copy', 'direction copyin outer 1 bytes -1 error 0') + returned() + END)
        summary = pad_trace.summarize(text)
        self.assertEqual(summary['copy_counts'], {})
        self.assertEqual(summary['diagnostics'], {'malformed_records': 2})

    def test_success_failure_zero_and_positive_read_results_are_distinct(self):
        text = CONFIG
        cases = [('hid', 'open', 0, 0), ('hid', 'ioctl', 0, 0),
                 ('mbus', 'read', 0, 0), ('mbus', 'read', 32, 0),
                 ('hid', 'ioctl', -1, 1)]
        for call, (dev, op, result, error) in enumerate(cases):
            text += enter(dev, op, call=call) + returned(dev, op, result, error, call=call)
        summary = pad_trace.summarize(text + END)
        self.assertEqual(len(summary['operations']), 5)
        self.assertEqual(next(n for key, n in summary['operations'].items()
                              if key.startswith('mbus read ') and 'result 32 errno 0' in key), 1)
        self.assertEqual(summary['diagnostics'], {})
        self.assertEqual(summary['pending_calls'], 0)
        self.assertFalse(summary['absence_claims_supported'])

    def test_interleaved_calls_and_reused_thread_do_not_join_by_adjacency(self):
        text = (CONFIG + enter(call=100) + enter(tid=21, call=101) +
                returned(tid=21, call=101) + returned(call=100) +
                enter(call=102) + returned(call=102) + END)
        summary = pad_trace.summarize(text)
        self.assertEqual(summary['pending_calls'], 0)
        self.assertEqual(summary['diagnostics'], {})
        self.assertEqual(sum(summary['operations'].values()), 3)

    def test_ioctl_command_thread_and_relative_caller_survive_raw_join(self):
        text = ('1 10 loader map handle 3 /fixture/own.sprx base 0x8000 text 0x8000-0x9000\n' +
                CONFIG + line('enter', 'dev hid op ioctl command 0x80044811 size 4 '
                              'pc 0x8123 thread "pad worker"') + returned(error=25, result=-1) +
                line('enter', 'dev hid op ioctl command 0x8010480c size 16 '
                     'pc 0x8123 thread "pad worker"', call=101) +
                returned(error=25, result=-1, call=101) + END)
        operations = pad_trace.summarize(text)['operations']
        self.assertEqual(operations, {
            'hid ioctl cmd 0x80044811 proc SceSysCore.elf thread pad worker caller own.sprx+0x123 result -1 errno 25': 1,
            'hid ioctl cmd 0x8010480c proc SceSysCore.elf thread pad worker caller own.sprx+0x123 result -1 errno 25': 1})
        self.assertNotIn('0x8123', json.dumps(operations))

    def test_return_metadata_preserves_command_even_when_entry_was_dropped(self):
        text = (CONFIG + line('return', 'dev hid op ioctl command 0x80184808 '
                'thread "worker" pc 0x1000 result 0 errno 0 copies 2 undecoded 0') + END)
        summary = pad_trace.summarize(text)
        self.assertIn('cmd 0x80184808', next(iter(summary['operations'])))
        self.assertEqual(summary['diagnostics'], {'orphan_returns': 1})

    def test_device_count_aggregation_survives_raw_saturation_without_double_counting(self):
        text = (CONFIG.replace('operations 4096', 'aggregates uncapped operations 4096') +
                enter() + returned() + END +
                'pad-device-count pid 10 dev hid op ioctl command 0x80184808 proc SceSysCore.elf '
                'thread "worker" pc 0x8123 result 0 errno 0 count 6000\n'
                'pad-device-count pid 10 dev mbus op ioctl command 0x80044801 proc SceSysCore.elf '
                'thread "worker" pc 0x8123 result -1 errno 25 count 3\n'
                'pad-budget class device cpu 0 seen 6003\n'
                'pad-budget class device cpu 0 admitted 1\n')
        summary = pad_trace.summarize(text)
        self.assertEqual(summary['operations_source'], 'dtrace-aggregations')
        self.assertEqual(sum(summary['operations'].values()), 6003)
        self.assertEqual(summary['suppressed'], 6002)
        self.assertEqual(summary['diagnostics'], {})

    def test_copy_counts_include_unsampled_calls_without_adding_raw_records(self):
        text = (CONFIG + enter() + line('copy', 'direction copyin outer 1 bytes 24 error 0') +
                returned(copies=1) + END +
                'pad-copy-count dev hid command 0x80184808 direction copyin outer 1 bytes 24 error 0 count 1000\n'
                'pad-copy-count dev hid command 0x80184808 direction copyout outer 0 bytes 20 error 14 count 2\n')
        summary = pad_trace.summarize(text)
        self.assertEqual(summary['copies_source'], 'dtrace-aggregations')
        self.assertEqual(summary['copies'], {'copyin_attempted_bytes': 24000,
                         'copyout_attempted_bytes': 40, 'failed_attempts': 2})

    def test_copy_attempts_with_shared_fault_exit_remain_visible(self):
        text = (CONFIG + END +
                'pad-copy-attempt-count dev hid command 0x80184808 direction copyin outer 0 bytes 20 count 3\n'
                'pad-copy-count dev hid command 0x80184808 direction copyin outer 0 bytes 20 error 0 count 2\n')
        summary = pad_trace.summarize(text)
        self.assertEqual(summary['copies'], {'copyin_attempted_bytes': 60})
        self.assertEqual(summary['copy_completions'], {'attempts': 3, 'returns': 2, 'uncompleted': 1})

    def test_unmapped_and_ambiguous_callers_do_not_export_absolute_addresses(self):
        text = ('1 10 loader map handle 3 /fixture/a.sprx base 0x8000 text 0x8000-0x9000\n'
                '1 10 loader map handle 4 /fixture/b.sprx base 0x8000 text 0x8000-0x9000\n' +
                CONFIG + line('enter', 'dev hid op ioctl command 0x80184808 size 24 pc 0x8123') +
                returned() + enter(call=101) + returned(call=101) + END)
        rendered = json.dumps(pad_trace.summarize(text)['operations'])
        self.assertIn('caller ambiguous', rendered)
        self.assertIn('caller unavailable', rendered)
        self.assertNotIn('0x8123', rendered)
        self.assertNotIn('feedface', rendered)

    def test_request_correlates_method_to_origin_and_reply_without_copy_records(self):
        text = (CONFIG + line('ipmi-enter', 'op 0x320 pc 0x1000') +
                line('ipmi-request', 'seq 5 endpoint SceMbusIpc kind 0x8041 method_valid 1 method 0x42 bytes 24') +
                line('ipmi-enter', 'op 0x232 pc 0x2000', pid=11, call=200) +
                line('ipmi-finish', 'seq 5 endpoint SceMbusIpc error 0 method_result -7 terminal_before 0',
                     pid=11, call=200) +
                line('ipmi-return', 'op 0x232 endpoint SceMbusIpc result 0 errno 0 result32_valid 0',
                     pid=11, call=200) +
                line('ipmi-return', 'op 0x320 endpoint unknown result 0 errno 0 result32_valid 0') + END)
        summary = pad_trace.summarize(text)
        self.assertEqual(summary['pending_requests'], 0)
        for op in ('0x320', '0x232'):
            self.assertEqual(summary['ipmi_calls'][f'SceMbusIpc op {op} method 0x42 errno 0 '
                             'result32 unavailable method_result -7'], 1)

    def test_nonmethod_operations_are_not_mislabeled_missing_method(self):
        text = (CONFIG + line('ipmi-enter', 'op 0x252 pc 0x1000') +
                line('ipmi-return', 'op 0x252 endpoint unknown result -1 errno 35 result32_valid 0') + END)
        self.assertIn('method not-applicable', next(iter(pad_trace.summarize(text)['ipmi_calls'])))

    def test_ipmi_aggregations_continue_after_raw_request_and_call_limits(self):
        text = (CONFIG + END +
                'pad-ipmi-request-count endpoint SceMbusIpc kind 0x8041 method_valid 1 method 0x42 count 9000\n'
                'pad-ipmi-finish-count endpoint SceMbusIpc kind 0x8041 method_valid 1 method 0x42 error 0 method_result -7 count 8998\n'
                'pad-ipmi-syscall-count op 0x320 errno 0 count 8998\n')
        summary = pad_trace.summarize(text)
        self.assertEqual(summary['ipmi']['SceMbusIpc kind 0x8041 method 0x42'], 9000)
        self.assertEqual(summary['ipmi']['SceMbusIpc method 0x42 error 0 result -7'], 8998)
        self.assertEqual(summary['ipmi_syscalls'], {'op 0x320 errno 0': 8998})

    def test_request_sequence_correlates_out_of_order_server_results(self):
        text = CONFIG
        for seq, method in ((1, '0x10'), (2, '0x20')):
            text += line('ipmi-request', f'seq {seq} endpoint SceMbusIpc kind 0x8051 '
                         f'method_valid 1 method {method} bytes 24', call=100+seq)
        text += line('ipmi-finish', 'seq 2 endpoint SceMbusIpc error 0 '
                     'method_result -5 terminal_before 0', pid=11, tid=22, call=200)
        text += line('ipmi-finish', 'seq 1 endpoint SceMbusIpc error 4 '
                     'method_result 0 terminal_before 0', pid=11, tid=23, call=201)
        # An idempotent finish attempt must not consume or count a second result.
        text += line('ipmi-finish', 'seq 1 endpoint SceMbusIpc error 0 '
                     'method_result 0 terminal_before 1', pid=11, call=202)
        summary = pad_trace.summarize(text + END)
        self.assertEqual(summary['pending_requests'], 0)
        self.assertEqual(summary['ipmi']['SceMbusIpc method 0x20 error 0 result -5'], 1)
        self.assertEqual(summary['ipmi']['SceMbusIpc method 0x10 error 4 result 0'], 1)
        self.assertEqual(summary['diagnostics'], {})

    def test_disconnected_method_and_partial_copyout_keep_channels_separate(self):
        text = CONFIG
        for call, error in ((100, 0), (101, 57)):
            text += line('ipmi-enter', 'op 0x320 pc 0xfeedface', call=call)
            text += line('ipmi-method', 'method 0x12 inputs 1 outputs 1 mode 0', call=call)
            if not error:
                text += line('ipmi-write', 'method 1 value -7 error 0', call=call)
                text += line('ipmi-write', 'method 0 value 0 error 0', call=call)
            else:
                text += line('ipmi-write', 'method 1 value 123 error 14', call=call)
            text += line('ipmi-return', f'op 0x320 endpoint SceMbusIpc result 0 '
                         f'errno {error} result32_valid {int(not error)}', call=call)
        summary = pad_trace.summarize(text + END)
        self.assertEqual(summary['ipmi_calls'], {
            'SceMbusIpc op 0x320 method 0x12 errno 0 result32 0 method_result -7': 1,
            'SceMbusIpc op 0x320 method 0x12 errno 57 result32 unavailable method_result unavailable': 1})

    def test_queue_and_copy_extents_do_not_imply_successful_payloads(self):
        text = (CONFIG + enter() +
                line('copy', 'direction copyin outer 1 bytes 24 error 0') +
                line('copy', 'direction copyout outer 0 bytes 20 error 14') +
                returned(copies=17) +
                line('ipmi-queue', 'index 1 bytes 64') + END)
        summary = pad_trace.summarize(text)
        self.assertEqual(summary['copies'], {'copyin_attempted_bytes': 24,
                         'copyout_attempted_bytes': 20, 'failed_attempts': 1})
        self.assertEqual(summary['diagnostics']['copy_limit_operations'], 1)
        self.assertEqual(summary['ipmi_queues'], {'index 1 bytes 64': 1})

    def test_ipmi_result_write_saturation_is_reported(self):
        text = (CONFIG + line('ipmi-enter', 'op 0x320 pc 0xfeedface') +
                line('ipmi-return', 'op 0x320 endpoint SceMbusIpc result 0 errno 0 '
                     'result32_valid 0 writes 17') + END)
        summary = pad_trace.summarize(text)
        self.assertEqual(summary['diagnostics'], {'ipmi_write_limit_operations': 1})
        self.assertIn('self->pad_ipmi_writes <= 16', pad_trace.script())

    def test_drops_budgets_orphans_and_pending_operations_remain_visible(self):
        text = (CONFIG + enter() + returned(call=101) +
                line('ipmi-request', 'seq 7 endpoint SceMbusIpc kind 0xb0 '
                     'method_valid 0 method 0x0 bytes 0') +
                line('ipmi-finish', 'seq 8 endpoint SceMbusIpc error 0 '
                     'method_result 0 terminal_before 0') +
                'pad-budget class device cpu 0 seen 800\n'
                'pad-budget class device cpu 0 admitted 512\n'
                'pad-budget class device cpu 1 seen 4\n'
                'pad-budget class device cpu 1 admitted 4\n'
                'dtrace: 2 drops on CPU 0; private diagnostic omitted\n')
        summary = pad_trace.summarize(text)
        self.assertEqual(summary['suppressed'], 288)
        self.assertEqual(summary['pending_calls'], 1)
        self.assertEqual(summary['pending_requests'], 1)
        self.assertEqual(summary['diagnostics'], {'orphan_returns': 1, 'orphan_finishes': 1,
                         'dtrace_diagnostics': 1, 'missing_end': 1})

    def test_summary_withholds_tokens_pcs_names_and_raw_diagnostics(self):
        text = (CONFIG + enter() + returned() +
                line('ipmi-request', 'seq 99 endpoint private-name kind 0x43 '
                     'method_valid 1 method 0x42 bytes 24') +
                line('ipmi-enter', 'op 0x2 pc 0xfeedface', call=200) +
                line('ipmi-write', 'method 0 value 123456789 error 0 redacted 1', call=200) +
                line('ipmi-return', 'op 0x2 endpoint unknown result 0 errno 0 '
                     'result32_valid 1 writes 1', call=200) +
                'dtrace: fault at private-address\n' + END)
        rendered = json.dumps(pad_trace.summarize(text))
        for value in ('feedface', 'private-name', 'private-address', '123456789', 'seq', 'tid', 'pc'):
            self.assertNotIn(value, rendered)
        self.assertIn('other kind 0x43 method 0x42', rendered)

    def test_malformed_duplicate_fields_and_truncation_are_diagnostics(self):
        text = (CONFIG + line('return', 'dev hid op ioctl result bad errno 0 copies 0') +
                line('copy', 'direction copyin bytes 20 dangling') +
                line('copy', 'direction copyin bytes 20 bytes 40 error 0') + END)
        self.assertEqual(pad_trace.summarize(text)['diagnostics']['malformed_records'], 3)
        self.assertEqual(pad_trace.summarize('')['diagnostics'], {'missing_config': 1, 'missing_end': 1})


class Composition(unittest.TestCase):
    def test_authored_header_capture_has_its_own_budget_and_exact_copy_extents(self):
        copies, returns = pad_trace.sample_copies(), pad_trace.sample_returns()
        self.assertNotIn('self->pad_raw', copies + returns)
        self.assertNotIn('self->pad_copies <=', copies + returns)
        for guard in ('self->pad_command == 0x8030482e', 'self->pad_copy_size == 48',
                      'self->pad_copy_size <= 10752', 'self->pad_copy_size % 168 == 0',
                      'self->pad_copy_size == self->pad_sample_copied * 168'):
            self.assertIn(guard, copies)
        self.assertEqual(len(re.findall(r'printf\(".*pad-sample-copy', copies)), 64)
        self.assertIn('pad-sample-copy tid %d call %d index 63 ', copies)
        self.assertIn('self->pad_copy_kernel + 10584', copies)
        self.assertIn('@pad_sample_seen["positive-copy", cpu]', copies)
        self.assertIn('@pad_sample_seen["empty-change", cpu]', returns)
        # Returns inspect saved scalars only; the copyout heap was freed.
        self.assertNotIn('pad_copy_kernel', returns)
        self.assertNotIn('pad_sample_ptr[', returns)
        self.assertIn('self->pad_sample_last_key != self->pad_sample_key', returns)
        self.assertIn('self->pad_sample_key_valid = 0;', returns)

    def test_idle_and_privilege_decode_sourced_scalars_only_after_completed_copies(self):
        script = pad_trace.script()
        for command, size, snippets in (
                ('0x8010480f', 16, ('((uint64_t *)self->pad_copy_kernel)[0]',
                                   '((uint32_t *)self->pad_copy_kernel)[2]')),
                ('0x80084809', 8, ('*(uint32_t *)self->pad_copy_kernel',
                                  '((uint8_t *)self->pad_copy_kernel)[4]'))):
            clause = next(c for c in script.split('\n}')
                          if f'self->pad_command == {command}' in c)
            self.assertIn('fbt:kernel:copyin_*smap_*:return', clause)
            for guard in ('arg1 == 0', 'self->pad_raw', 'self->pad_copies <= 16',
                          'self->pad_dev == "hid"', 'self->pad_copy_user == self->pad_outer',
                          f'self->pad_copy_size == {size}'):
                self.assertIn(guard, clause)
            for snippet in snippets:
                self.assertIn(snippet, clause)
        idle_result = next(c for c in script.split('\n}') if 'self->pad_copy_user == self->pad_idle' in c)
        for required in ('fbt:kernel:copyout_*smap_*:return', 'arg1 == 0',
                         'self->pad_copy_size == 8', '*(uint64_t *)self->pad_copy_kernel'):
            self.assertIn(required, idle_result)
        self.assertIn('self->pad_copy_kernel = self->pad_copy_in ? arg1 : arg0;', script)
        self.assertEqual(script.count('self->pad_idle = 0;'), 2)

    def test_copy_probes_target_all_ifunc_implementations_not_the_resolvers(self):
        script = pad_trace.script()
        for direction in ('copyin', 'copyout'):
            pattern = direction + '_*smap_*'
            for mode in ('nosmap', 'smap'):
                for impl in ('std', 'erms'):
                    self.assertTrue(fnmatch.fnmatchcase(f'{direction}_{mode}_{impl}', pattern))
            self.assertFalse(fnmatch.fnmatchcase(direction + '_resolver', pattern))
            self.assertFalse(fnmatch.fnmatchcase(direction + '_nofault', pattern))
            self.assertIn(f'fbt:kernel:{pattern}:entry', script)
            self.assertIn(f'fbt:kernel:{pattern}:return', script)
            self.assertNotIn(f'fbt::{direction}:', script)

    def test_aggregations_and_completion_reservations_are_outside_raw_caps(self):
        script = pad_trace.script()
        for name in ('pad_device_counts', 'pad_copy_attempts', 'pad_copy_counts', 'pad_ipmi_requests',
                     'pad_ipmi_finishes', 'pad_ipmi_syscalls'):
            # None of the aggregate update clauses may depend on raw caps.
            before = script.index('@' + name + '[')
            body_start = script.rfind('{', 0, before)
            clause = script[script.rfind('\n}', 0, body_start)+2:before]
            self.assertNotIn('4096', clause, name)
            self.assertNotIn('pad_raw', clause, name)
        self.assertIn('pad_device_key_used[cpu, self->pad_dev, probefunc, self->pad_command] < 16', script)
        finish = script.split('pad_request_traced[self->pad_finish_seq]/ {', 1)[1].split('\n}', 1)[0]
        self.assertIn('pad_request_traced[self->pad_finish_seq] = 0', finish)
        self.assertNotIn('4096', finish)

    def test_generated_fragment_scope_privacy_and_reservations(self):
        script = pad_trace.script()
        self.assertNotIn('SCOPE', script)
        self.assertNotIn('ENDPOINT', script)
        self.assertNotIn('pad-budget-unused', script)
        self.assertIn('pr_id == $2', script)
        self.assertIn('pad_used[cpu] < 4096 / $1', script)
        self.assertIn('self->pad_copies <= 16', script)
        for prohibited in ('tracemem(', 'ustack(', 'copyin(self->pad_ipmi_result', 'kid %', 'address %'):
            self.assertNotIn(prohibited, script)
        # A CPU change cannot strand a reserved return behind a new CPU's cap.
        tail = script.split('/self->pad_active/ {', 1)[1].split('\n}', 1)[0]
        self.assertNotIn('cpu', tail)
        self.assertIn('errno', tail)
        self.assertEqual(syscore_trace.pointer_type_errors(script), [])

    def test_each_missing_required_probe_stops_before_launch(self):
        guest = (syscore_trace.HERE / 'syscore_guest.sh').read_text()
        start = guest.index('for pad_probe in ')
        block = guest[start:guest.index('\ndone', start) + len('\ndone')]
        probes = block.split('\ndo\n', 1)[0].replace('\\\n', ' ').split()[3:]
        # The real guest dtrace returns success for some unmatched listings.
        # Exercise both a nonzero exit and an empty/header-only successful one.
        stub = '''dtrace() {
 echo 'ID PROVIDER MODULE FUNCTION NAME'
 if [ "$3" = "$MISSING" ]; then
   echo "dtrace: failed to match $3" >&2
   return "$MISSING_RC"
 fi
 echo '1 syscall orbis fixture entry'
}
'''
        with tempfile.TemporaryDirectory() as tmp:
            for missing in ['', *probes]:
                for rc in ('0', '1'):
                    with self.subTest(missing=missing, rc=rc):
                        result = subprocess.run(['sh', '-u'], input=stub + block + '\necho LAUNCH\n',
                                                text=True, capture_output=True, timeout=5,
                                                env=dict(os.environ, R=tmp, MISSING=missing, MISSING_RC=rc))
                        self.assertEqual(result.returncode == 0, not missing, result.stderr)
                        self.assertEqual('LAUNCH' in result.stdout, not missing)

    def test_pad_string_variables_never_receive_integer_initializers_or_resets(self):
        # D infers int from a first '= 0'; a later string assignment is an
        # error even if the two assignments are in the same probe clause.
        # Check the actual composed script, not a separately rebuilt fixture.
        for payload, snapshot, tails in ((False, False, False), (True, True, True)):
            script = syscore_trace.compose(payload, snapshot, tails)
            for var in ('self->pad_dev', 'self->pad_ipmi_endpoint',
                        'this->pad_name', 'this->pad_endpoint'):
                initializers = re.findall(re.escape(var) + r'\s*=(?!=)\s*([^;]+);', script)
                self.assertTrue(initializers, var)
                for initializer in initializers:
                    self.assertNotRegex(initializer.strip(), r'^(?:0|NULL)$', var)
                self.assertRegex(initializers[0], r'^(?:"|stringof\()')

    def test_required_probes_use_the_recorded_module_inventory_and_syscall_name(self):
        # The obs1 listing from the 0ad5057 module confirms these two entry
        # probes. ipmi_find was inlined; ipmi_enqueue has no return probe.
        expected_ipmi = {'fbt:orbis:ipmi_enqueue:entry', 'fbt:orbis:ipmi_finish:entry'}
        script = pad_trace.script()
        actual = set(re.findall(r'^fbt:[^\s/]+:ipmi_\w+:\w+', script, re.M))
        self.assertEqual(actual, expected_ipmi)
        self.assertNotIn('syscall:orbis:ioctl:', script)
        self.assertIn('syscall:orbis:orbis_ioctl:entry', script)
        self.assertIn('syscall:orbis:orbis_ioctl:return', script)
        guest = (syscore_trace.HERE / 'syscore_guest.sh').read_text()
        start = guest.index('for pad_probe in ')
        probes = set(guest[start:guest.index('\ndo\n', start)].replace('\\\n', ' ').split()[3:])
        self.assertEqual({p for p in probes if 'ipmi_' in p}, expected_ipmi)
        self.assertIn('syscall:orbis:orbis_ioctl:entry', probes)
        self.assertIn('syscall:orbis:orbis_ioctl:return', probes)
        # All unconditional pad probe descriptions must be checked at startup.
        described = set(re.findall(r'\b(?:syscall|fbt):[^\s,;/]+', script))
        self.assertEqual(described, probes)

    def test_exact_jail_argument_reaches_both_guest_drivers(self):
        guest = (syscore_trace.HERE / 'syscore_guest.sh').read_text()
        self.assertIn('"$ncpu" "$JID" 2> $R/dt.err', guest)
        fixture = (syscore_trace.HERE / 'gpu_capture_probe.py').read_text()
        self.assertEqual(fixture.count('"$ncpu" "$(jls -j sony jid)"'), 2)


if __name__ == '__main__':
    unittest.main()
