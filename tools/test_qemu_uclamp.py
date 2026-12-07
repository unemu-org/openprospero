#!/usr/bin/env python3
"""Synthetic proc/cgroup and launcher tests; run on macOS, no QEMU or SSH."""
import io
from pathlib import Path
import subprocess
import tempfile
import threading
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import qemu_uclamp as clamp


class Settings(unittest.TestCase):
    def test_default_opt_out_range_and_invalid_fallback(self):
        log = io.StringIO()
        self.assertEqual(clamp.minimum({}, log), 1024)
        for value in ('0', '1', '512', '1024', '0001'):
            self.assertEqual(clamp.minimum({'OP_QEMU_UCLAMP_MIN': value}, log), int(value))
        for value in ('', 'off', '-1', '+1', ' 1', '1\n', '1025', '１', '9'*100):
            self.assertEqual(clamp.minimum({'OP_QEMU_UCLAMP_MIN': value}, log), 1024)
        self.assertIn('invalid-default-1024', log.getvalue())

    def test_other_hosts_and_non_kvm_do_no_io_or_read_setting(self):
        for platform, env in (('darwin', None), ('linux', {'ACCEL': 'tcg'})):
            with self.subTest(platform=platform), patch.object(clamp.sys, 'platform', platform), \
                 patch.object(Path, 'read_text', side_effect=AssertionError('proc read')), \
                 patch.object(clamp, 'minimum', side_effect=AssertionError('env read')), \
                 patch.object(clamp.subprocess, 'run', side_effect=AssertionError('process')):
                with clamp.watch(env, 'op-gate-test.service'):
                    pass

    def test_opt_out_and_missing_tool_are_logged_and_never_fatal(self):
        for value, tool, expected in (('0', '/bin/uclampset', 'disabled'),
                                      ('1024', None, 'uclampset missing')):
            log = io.StringIO()
            with patch.object(clamp.sys, 'platform', 'linux'), \
                 patch.object(clamp.shutil, 'which', return_value=tool), \
                 patch.object(Path, 'read_text', side_effect=AssertionError('proc read')):
                with clamp.watch({'ACCEL': 'kvm', 'OP_QEMU_UCLAMP_MIN': value},
                                 'op-gate-test.service', log):
                    pass
            self.assertIn(expected, log.getvalue())


class Discovery(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name).resolve()
        self.proc = self.root/'proc'
        self.proc.mkdir()
        self.qemu = self.root/'qemu-system-x86_64'
        self.qemu.touch()
        self.unit = 'op-gate-test.service'
        self.group = self.root/'cgroup/user.slice'/self.unit
        self.group.mkdir(parents=True)
        self.members = self.group/'cgroup.procs'
        self.members.write_text('100\n')
        (self.proc/'self').mkdir()
        (self.proc/'self/cgroup').write_text(f'0::/user.slice/{self.unit}\n')
        self.log = io.StringIO()
        self.worker = clamp.Watcher(self.members, self.qemu, '/bin/uclampset', 1024, self.log)
        self.env = {'ACCEL': 'kvm', 'QEMU': str(self.qemu)}
        patches = (patch.object(clamp, 'PROC', self.proc),
                   patch.object(clamp, 'CGROUP_ROOT', self.root/'cgroup'),
                   patch.object(clamp.sys, 'platform', 'linux'),
                   patch.object(clamp.shutil, 'which', side_effect=lambda name, **_: (
                       '/bin/uclampset' if name == 'uclampset' else name)))
        for p in patches:
            p.start()
            self.addCleanup(p.stop)
        self.process(100)

    def stat(self, path, start):
        # Include ')' in comm to exercise parsing Linux stat field 22.
        (path/'stat').write_text('100 (CPU 0) /KVM) S ' + '0 '*18 + str(start))

    def process(self, pid, *, executable=None, start=1):
        proc = self.proc/str(pid)
        proc.mkdir(exist_ok=True)
        (proc/'task').mkdir(exist_ok=True)
        (proc/'exe').symlink_to(self.qemu if executable is None else executable)
        self.stat(proc, start)
        return proc

    def task(self, pid, tid, name, start=1):
        task = self.proc/str(pid)/'task'/str(tid)
        task.mkdir(exist_ok=True)
        (task/'comm').write_text(name + '\n')
        self.stat(task, start)
        return task

    def test_only_job_qemu_kvm_vcpus_including_late_threads_and_successive_vms(self):
        # QEMU appears before it has made/named its CPU threads.
        with patch.object(clamp.subprocess, 'run', return_value=SimpleNamespace(
                returncode=0, stdout='', stderr='')) as run:
            self.worker.scan()
            run.assert_not_called()
            self.task(100, 101, 'CPU 0/KVM')
            self.task(100, 102, 'qemu-system-x86')
            self.task(100, 103, 'IO iothread1')
            self.task(100, 104, 'CPU 1/TCG')
            self.process(200, executable=Path(__file__).resolve())
            self.task(200, 201, 'CPU 0/KVM')
            self.process(300)  # Correct executable but another job: never touch.
            self.task(300, 301, 'CPU 0/KVM')
            self.members.write_text('100\n200\n999\n')  # 999 already exited.
            self.worker.scan()
            run.assert_called_once_with(['/bin/uclampset', '-m', '1024', '-p', '101'],
                stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=2)
            self.task(100, 105, 'CPU 1/KVM')
            self.worker.scan()
            self.worker.scan()
            self.assertEqual(run.call_count, 2)
            # A reused TID, then a successive QEMU (same PID, different start).
            self.task(100, 105, 'CPU 1/KVM', start=2)
            self.worker.scan()
            self.assertEqual(run.call_count, 3)
            self.stat(self.proc/'100', 3)
            self.worker.scan()
            self.assertEqual(run.call_count, 5)
        self.assertIn("thread='CPU 0/KVM' uclamp_min=1024 result=ok", self.log.getvalue())

    def test_denial_unsupported_exit_and_timeout_do_not_block_other_vcpus_or_retry(self):
        for tid in (101, 102, 103, 104):
            self.task(100, tid, f'CPU {tid-101}/KVM')
        with patch.object(clamp.subprocess, 'run', side_effect=[
                SimpleNamespace(returncode=1, stderr='Operation not permitted', stdout=''),
                OSError('unsupported'), subprocess.TimeoutExpired('uclampset', 2),
                SimpleNamespace(returncode=0, stderr='', stdout='')]) as run:
            self.worker.scan()
            self.worker.scan()
        self.assertEqual(run.call_count, 4)
        for text in ('exit:1', 'Operation not permitted', 'unsupported', 'TimeoutExpired', 'result=ok'):
            self.assertIn(text, self.log.getvalue())

    def test_target_changes_after_discovery_are_skipped_before_setter(self):
        proc = self.proc/'100'
        for change in ('comm', 'tid-reuse', 'pid-reuse', 'exe', 'cgroup', 'exit'):
            with self.subTest(change=change):
                self.worker.seen.clear()
                self.members.write_text('100\n')
                self.stat(proc, 1)
                (proc/'exe').unlink()
                (proc/'exe').symlink_to(self.qemu)
                task = self.task(100, 101, 'CPU 0/KVM')
                original_start_time = clamp.start_time
                changed = False

                def start_time(path):
                    nonlocal changed
                    value = original_start_time(path)
                    if path == task and not changed:
                        changed = True
                        # Mutate after discovery has captured the old identity.
                        if change == 'comm':
                            (task/'comm').write_text('unrelated\n')
                        elif change == 'tid-reuse':
                            self.stat(task, 2)  # Same comm, different thread.
                        elif change == 'pid-reuse':
                            self.stat(proc, 2)
                        elif change == 'exe':
                            (proc/'exe').unlink()
                            (proc/'exe').symlink_to(Path(__file__).resolve())
                        elif change == 'cgroup':
                            self.members.write_text('')
                        else:
                            (task/'stat').unlink()
                    return value

                with patch.object(clamp, 'start_time', side_effect=start_time), \
                     patch.object(clamp.subprocess, 'run') as run:
                    self.worker.scan()
                self.assertTrue(changed)
                run.assert_not_called()

                # Skipped identities must not suppress a later valid vCPU.
                self.members.write_text('100\n')
                self.stat(proc, 1)
                (proc/'exe').unlink()
                (proc/'exe').symlink_to(self.qemu)
                self.task(100, 101, 'CPU 0/KVM')
                with patch.object(clamp.subprocess, 'run', return_value=SimpleNamespace(
                        returncode=0, stderr='', stdout='')) as run:
                    self.worker.scan()
                run.assert_called_once()

    def test_context_actually_watches_and_stops_without_swallowing_launch_error(self):
        self.task(100, 101, 'CPU 0/KVM')
        applied = threading.Event()
        def apply(*args, **kwargs):
            applied.set()
            return SimpleNamespace(returncode=0, stderr='', stdout='')
        with patch.object(clamp.subprocess, 'run', side_effect=apply) as run:
            with self.assertRaisesRegex(ValueError, 'launch failed'):
                with clamp.watch(self.env, self.unit, self.log):
                    self.assertTrue(applied.wait(2), self.log.getvalue())
                    raise ValueError('launch failed')
            self.assertEqual(run.call_count, 1)
        self.assertFalse(any(t.name == 'qemu-uclamp' for t in threading.enumerate()))

    def test_custom_minimum_reaches_util_linux(self):
        self.task(100, 101, 'CPU 0/KVM')
        applied = threading.Event()
        def apply(*args, **kwargs):
            applied.set()
            return SimpleNamespace(returncode=0, stderr='', stdout='')
        with patch.object(clamp.subprocess, 'run', side_effect=apply) as run:
            with clamp.watch(dict(self.env, OP_QEMU_UCLAMP_MIN='512'), self.unit, self.log):
                self.assertTrue(applied.wait(2), self.log.getvalue())
            self.assertEqual(run.call_args.args[0], ['/bin/uclampset', '-m', '512', '-p', '101'])

    def test_wrong_job_v1_missing_proc_and_thread_start_failure_are_skipped(self):
        for contents in ('0::/user.slice/other.service\n', '1:cpu:/old-v1\n', ''):
            (self.proc/'self/cgroup').write_text(contents)
            with clamp.watch(self.env, self.unit, self.log):
                pass
        (self.proc/'self/cgroup').unlink()
        with clamp.watch(self.env, self.unit, self.log):
            pass
        (self.proc/'self/cgroup').write_text(f'0::/user.slice/{self.unit}\n')
        with patch.object(clamp.threading.Thread, 'start', side_effect=RuntimeError('no thread')):
            with clamp.watch(self.env, self.unit, self.log):
                pass
        self.assertEqual(self.log.getvalue().count('result=skipped'), 5)

    def test_discovery_failure_is_logged_instead_of_escaping_thread(self):
        self.members.unlink()
        self.worker.run()
        self.assertIn('result=watch-stopped', self.log.getvalue())


if __name__ == '__main__':
    unittest.main()
