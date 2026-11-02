"""Local temporary locks only: never inspect or modify the shared obj lock."""
import argparse
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import syscore_explore as s24
import syscore_dev as dev


class ImageLocks(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.obj = self.root / 'obj'
        self.obj.mkdir()
        self.lock = self.obj / 'image.lock'
        for name, value in (('OBJ', str(self.obj)), ('LOCK', str(self.lock)), ('PRIVATE_LOCK', False)):
            replacement = patch.object(s24, name, value)
            replacement.start()
            self.addCleanup(replacement.stop)

    def test_plain_and_private_runs_never_acquire_a_lifetime_lock(self):
        args = argparse.Namespace(out=str(self.root), dev_worker=False)
        for private in (False, True):
            with self.subTest(private=private), patch.object(s24, 'PRIVATE_LOCK', private), \
                    patch.object(s24, 'Lock', side_effect=AssertionError('run acquired Lock')), \
                    patch.object(s24, '_run', return_value=17):
                # Holding the private flock must not block a plain private run.
                with (self.obj / 'image.flock').open('a') as held:
                    s24.fcntl.flock(held, s24.fcntl.LOCK_EX | s24.fcntl.LOCK_NB)
                    self.assertEqual(s24.run(args), 17)
                self.assertFalse(self.lock.exists())

    def test_plain_run_with_missing_obj_does_not_create_it(self):
        missing = self.root / 'unmounted-obj'
        with patch.object(s24, 'OBJ', str(missing)), patch.object(s24, 'LOCK', str(missing / 'image.lock')), \
                patch.object(s24, '_run', return_value=0), patch.object(s24, 'Lock') as lock:
            self.assertEqual(s24.run(argparse.Namespace(out=str(self.root))), 0)
        lock.assert_not_called()
        self.assertFalse(missing.exists())

    def test_killed_dev_owner_lock_is_recovered_automatically(self):
        with patch.object(s24, 'lstart', return_value='start'):
            held = s24.Lock(dev=True)
            held.__enter__()  # Model SIGKILL: __exit__ never ran.
            owner = os.readlink(self.lock)
            self.assertEqual(s24.dev_lock_marker(owner).read_text(), owner)
            with patch.object(s24, 'owner_alive', return_value=False):
                s24.wait_free('boot')
            self.assertFalse(self.lock.is_symlink())
            self.assertFalse(s24.dev_lock_marker(owner).exists())
            with s24.Lock(dev=True):
                self.assertTrue(self.lock.is_symlink())
            self.assertFalse(self.lock.is_symlink())

    def test_legacy_dev_state_recovers_its_dead_worker_lock(self):
        control = self.root / 'dev'
        control.mkdir()
        (control / 'state.json').write_text(json.dumps(dict(version=2, owner='123 dead')))
        self.lock.symlink_to('123 dead')
        with patch.object(s24, 'owner_alive', return_value=False), patch.object(s24, '_run', return_value=0):
            self.assertEqual(s24.run(argparse.Namespace(out=str(self.root))), 0)
        self.assertFalse(self.lock.is_symlink())

    def test_unmarked_stale_gate_lock_keeps_main_behavior(self):
        self.lock.symlink_to('123 gate')
        with patch.object(s24, 'owner_alive', return_value=False):
            with self.assertRaisesRegex(SystemExit, 'stale lock'):
                s24.wait_free('boot')
        self.assertTrue(self.lock.is_symlink())

    def test_live_dev_lock_is_not_recovered(self):
        self.lock.symlink_to('123 live')
        s24.dev_lock_marker('123 live').write_text('123 live')
        with patch.object(s24, 'owner_alive', return_value=True), \
                patch.object(s24.time, 'monotonic', side_effect=[0, 14401]):
            with self.assertRaisesRegex(SystemExit, '4 h'):
                s24.wait_free('boot')
        self.assertEqual(os.readlink(self.lock), '123 live')

    def test_cancelled_dev_lock_wait_preserves_the_other_owner_lock(self):
        self.lock.symlink_to('123 gate')
        with patch.object(s24, 'wait_free', side_effect=dev.DevStopRequested('cancelled')), \
                patch.object(s24, 'lstart', return_value='start'):
            held = s24.Lock(dev=True)
            with self.assertRaises(dev.DevStopRequested):
                held.__enter__()
        self.assertEqual(os.readlink(self.lock), '123 gate')
        self.assertFalse(held.marker.exists())

    def test_process_identity_rejects_zombie_without_waiting_for_parent_reap(self):
        start = 'Mon Nov  2 12:00:00 2026'
        for state, expected in (('S', True), ('Z', False), ('Z+', False), ('R', True)):
            with self.subTest(state=state), patch.object(s24.os, 'kill') as kill, \
                    patch.object(s24.subprocess, 'run') as ps:
                ps.return_value.stdout = start + ' ' + state + '\n'
                self.assertEqual(s24.owner_alive('123 ' + start), expected)
                kill.assert_called_once_with(123, 0)  # Zombies still pass this check.
        with patch.object(s24.os, 'kill'), patch.object(s24.subprocess, 'run') as ps:
            ps.return_value.stdout = 'Mon Nov  2 12:00:01 2026 S\n'
            self.assertFalse(s24.owner_alive('123 ' + start))
