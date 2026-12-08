#!/usr/bin/env python3
"""Host-only dev transport tests. Synthetic inputs; no SSH, Cargo or VM runs."""
import contextlib
import io
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import dev_remote as dev
import gate_remote as gate


def prepared_image(build, key=None, *, board=False):
    payload = ({name: build/name for name in (*dev.IMAGE_ARTIFACTS, 'retail')}
               if board else dev.image_payload(build))
    for name in dev.IMAGE_ARTIFACTS:
        path = payload[name]
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b'synthetic')
    retail = payload['retail']
    retail.mkdir(parents=True, exist_ok=True)
    (retail/'da0x4.img').write_bytes(b'test')
    (retail/'manifest.json').write_text(json.dumps([{'file': 'da0x4.img', 'bytes': 4}]))
    if key:
        (build/'image-key').write_text(key + '\n')


class RunValidity(unittest.TestCase):
    @staticmethod
    def flip(ctx, timestamp):
        return f'opgpu: phase=flip ctx={ctx} port=0 t_us={timestamp} result=ok\n'

    def classify(self, results, flips):
        return dev.run_invalid_reasons(results.splitlines(), flips, 100, 200)

    def test_mode_a_heartbeat_kill_after_launch(self):
        reasons = self.classify('dev-launched CUSA11302\nKilling Shell UI since HP3D has timed out.\n',
                                [self.flip(3, 150)])
        self.assertEqual(len(reasons), 1)
        self.assertIn('Killing Shell UI after dev-launched', reasons[0])

    def test_mode_a_ctx2_flips_after_title_started(self):
        # Also catch mode A that began before the steady-state window.
        for first_title in (90, 100, 150):
            with self.subTest(first_title=first_title):
                reasons = self.classify('dev-launched CUSA11302',
                    [self.flip(2, 80), self.flip(3, first_title), self.flip(2, 200)])
                self.assertEqual(len(reasons), 1)
                self.assertIn('phase=flip ctx=2', reasons[0])

    def test_mode_b_clean_ignores_boot_kill_home_flips_and_other_contexts(self):
        self.assertEqual(self.classify('Killing Shell UI\ndev-launched CUSA11302\n'
                                       'No heart beat of Shell UI has been observed for 1013 msec.',
            [self.flip(2, 100), self.flip(3, 110), self.flip(20, 120),
             self.flip(30, 130), self.flip(3, 180)]), [])

    def test_ctx2_outside_window_or_without_title_flips_is_ignored(self):
        self.assertEqual(self.classify('dev-launched CUSA11302',
            [self.flip(3, 50), self.flip(2, 99), self.flip(3, 150), self.flip(2, 201)]), [])
        self.assertEqual(self.classify('dev-launched CUSA11302', [self.flip(2, 150)]), [])

    def test_both_failure_reasons_are_retained(self):
        self.assertEqual(len(self.classify('dev-launched CUSA11302\nKilling Shell UI',
            [self.flip(3, 100), self.flip(2, 101)])), 2)

    def test_missing_launch_marker_cannot_validate(self):
        self.assertIn('missing dev-launched', self.classify('', [self.flip(3, 100)])[0])

    def test_board_fps_rejects_invalid_and_persists_reason_without_reporting_fps(self):
        for cause in ('heartbeat', 'ctx2', 'missing-results'):
            with self.subTest(cause=cause), tempfile.TemporaryDirectory() as tmp:
                run = Path(tmp)/'dev-test'
                run.mkdir()
                lock = run.parent/'vm.lock'
                lock.mkdir()
                (lock/'owner').write_text(run.name)
                (lock/'kind').write_text('dev test')
                if cause != 'missing-results':
                    (run/'results.log').write_text('dev-launched CUSA11302\n' +
                        ('Killing Shell UI\n' if cause == 'heartbeat' else ''))
                log = run/'opgpu-backend.log'
                log.write_text(self.flip(3, 100) + (self.flip(2, 150) if cause == 'ctx2' else ''))
                output = io.StringIO()
                with patch.object(dev, 'paths', return_value=(run, dev.REPO, run/'session')), \
                     patch.object(dev, 'environment', return_value={}), \
                     patch.object(dev, 'wait_draws', return_value=(log, 100, 200)), \
                     patch.object(dev.subprocess, 'run') as command, contextlib.redirect_stdout(output):
                    self.assertEqual(dev.board(SimpleNamespace(run=run, board='fps', seconds=1)), 1)
                command.assert_not_called()
                self.assertIn('*** RUN INVALID ***', output.getvalue())
                status = json.loads((run/'fps-validity.json').read_text())
                self.assertEqual(status['validity'], 'INVALID')
                self.assertTrue(status['reasons'])
                self.assertEqual((status['from_us'], status['to_us']), (100, 200))


class MemoryPreflight(unittest.TestCase):
    GIB = 1024**3

    def test_decision_requires_guest_plus_backend_in_free_and_available(self):
        for free, available, reclaimed, expected in (
                (11, 12, False, 'ready'), (11, 11, True, 'ready'),
                (10, 14, False, 'reclaim'), (10, 14, True, 'refuse'),
                (1, 2, False, 'reclaim'), (1, 2, True, 'refuse'),
                (12, 10, True, 'refuse')):
            with self.subTest(free=free, available=available, reclaimed=reclaimed):
                self.assertEqual(dev.memory_preflight_decision(free*self.GIB, available*self.GIB,
                                 8*self.GIB, reclaimed=reclaimed), expected)
        self.assertEqual(dev.memory_preflight_decision(11*self.GIB-1, 12*self.GIB,
                         8*self.GIB), 'reclaim')
        self.assertEqual(dev.memory_preflight_decision(14*self.GIB, 16*self.GIB,
                         12*self.GIB), 'reclaim')

    def test_meminfo_units_and_conservative_fallback(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)/'meminfo'
            path.write_text('MemTotal: 16000000 kB\nMemFree:   12000000 kB\nMemAvailable: 14000000 kB\n')
            self.assertEqual(dev.read_memory(path), (12000000*1024, 14000000*1024))
            path.write_text('MemFree: 42 kB\n')
            self.assertEqual(dev.read_memory(path), (42*1024, 42*1024))
            path.write_text('MemAvailable: 12000000 kB\n')
            with self.assertRaisesRegex(RuntimeError, 'refusing VM start'):
                dev.read_memory(path)

    def test_preflight_has_no_privileged_commands_when_ram_is_sufficient(self):
        with patch.object(dev, 'read_memory', return_value=(16*self.GIB, 16*self.GIB)), \
             patch.object(dev.subprocess, 'run') as command, contextlib.redirect_stdout(io.StringIO()):
            dev.memory_preflight(dev.REPO, {'MEM': '12G'})
        command.assert_not_called()

    def test_preflight_drops_only_page_cache_once_and_rechecks(self):
        for after, succeeds in ((12, True), (10, False)):
            with self.subTest(after=after), \
                 patch.object(dev, 'read_memory', side_effect=[(2*self.GIB, 14*self.GIB),
                                                              (after*self.GIB, 14*self.GIB)]) as read, \
                 patch.object(dev.subprocess, 'run') as command, contextlib.redirect_stdout(io.StringIO()):
                if succeeds:
                    dev.memory_preflight(dev.REPO, {})  # Same 8G default as the dev VM.
                else:
                    with self.assertRaisesRegex(RuntimeError, 'refusing VM start after page-cache reclaim'):
                        dev.memory_preflight(dev.REPO, {})
                self.assertEqual(read.call_count, 2)
                self.assertEqual([call.args[0] for call in command.call_args_list], [
                    ['sudo', '-n', 'sync'], ['sudo', '-n', 'sh', '-c',
                                           'echo 1 > /proc/sys/vm/drop_caches']])
                self.assertTrue(all(call.kwargs == {'check': True, 'timeout': 30}
                                    for call in command.call_args_list))

    def test_reclaim_failure_refuses_without_fallback(self):
        for error in (OSError('no sudo'), subprocess.CalledProcessError(1, 'sudo'),
                      subprocess.TimeoutExpired('sync', 30)):
            with self.subTest(error=error), \
                 patch.object(dev, 'read_memory', return_value=(2*self.GIB, 14*self.GIB)), \
                 patch.object(dev.subprocess, 'run', side_effect=error) as command, \
                 contextlib.redirect_stdout(io.StringIO()):
                with self.assertRaisesRegex(RuntimeError, 'non-interactive page-cache reclaim'):
                    dev.memory_preflight(dev.REPO, {})
                command.assert_called_once()


class ImageKey(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name).resolve()
        self.repo, self.fw = self.root/'repo', self.root/'firmware'
        self.repo.mkdir()
        self.fw.mkdir()
        build = self.repo/'tools/build'
        build.mkdir(parents=True)
        shutil.copyfile(dev.REPO/'tools/build/build_inputs.py', build/'build_inputs.py')
        self.src = self.root/'freebsd'
        make = self.src/'tools/build/make.py'
        make.parent.mkdir(parents=True)
        make.write_text("import os\nprint('OP_SRC_OPT=TARGET=amd64')\n"
                        "print('OP_SRC_OPT=INIT_ALL=' + os.getenv('INIT_ALL', 'none'))\n")
        (self.src/'.clean_build_epoch').write_text('123\n')
        self.bin = self.root/'bin'
        self.bin.mkdir()
        for name in ('clang', 'clang++', 'clang-cpp', 'ld.lld', 'cc', 'ccache'):
            path = self.bin/name
            path.write_text('#!/bin/sh\necho authored-compiler-v1\n')
            path.chmod(0o755)
        self.env = dict(FREEBSD_SRC=str(self.src), LLVM_BINDIR=str(self.bin), PATH=str(self.bin) + os.pathsep + os.defpath,
                        XCC=str(self.bin/'clang'), XCXX=str(self.bin/'clang++'),
                        XCPP=str(self.bin/'clang-cpp'), XLD=str(self.bin/'ld.lld'),
                        CC=str(self.bin/'cc'), CXX=str(self.bin/'cc'), CPP=str(self.bin/'cc'),
                        SRCCONF='/dev/null', __MAKE_CONF='/dev/null', SRC_ENV_CONF='/dev/null')
        (self.fw/'sample').write_text('synthetic firmware')
        self.git('init', '-q')
        for name in ('kernel/abi.c', 'runtime/lib.c', 'tests/orbis/images/a.c',
                     'graphics/main.rs', 'tools/dev_remote.py', 'tools/build/mkimage.sh',
                     'tools/pins', 'config/devfs.rules', 'contracts/orbsdk.lock'):
            path = self.repo/name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text('initial\n')
        self.snapshot()

    def git(self, *args):
        return subprocess.check_output(['git', '-C', str(self.repo), *args]).strip()

    def snapshot(self):
        # HEAD may name a tree for the read-only commands under test. No commits,
        # hooks, user configuration or writes to the actual checkout are needed.
        self.git('add', '.')
        (self.repo/'.git/HEAD').write_bytes(self.git('write-tree') + b'\n')

    def key(self, env=None):
        return dev.image_key(self.repo, self.fw, self.env | (env or {}))

    def test_graphics_and_host_changes_keep_key_across_trees(self):
        key = self.key()
        for name in ('graphics/main.rs', 'tools/dev_remote.py', 'tests/host_test.py'):
            path = self.repo/name
            path.parent.mkdir(exist_ok=True)
            path.write_text('backend-only change\n')
        self.assertEqual(self.key(), key)
        self.snapshot()
        self.assertEqual(self.key(), key)

    def test_dirty_staged_and_committed_kernel_content_changes_key(self):
        key = self.key()
        source = self.repo/'kernel/abi.c'
        source.write_text('new kernel\n')
        dirty = self.key()
        self.assertNotEqual(dirty, key)
        self.git('add', 'kernel/abi.c')
        self.assertEqual(self.key(), dirty)
        source.write_text('new kernel again\n')
        self.assertNotEqual(self.key(), dirty)
        self.snapshot()
        self.assertNotEqual(self.key(), key)

    def test_deletion_untracked_mode_and_recipe_changes(self):
        key = self.key()
        path = self.repo/'kernel/new.c'
        path.write_text('new')
        self.assertNotEqual(self.key(), key)
        path.unlink()
        self.assertEqual(self.key(), key)
        source = self.repo/'kernel/abi.c'
        source.chmod(0o755)
        self.assertNotEqual(self.key(), key)
        source.chmod(0o644)
        self.assertEqual(self.key(), key)
        source.unlink()
        self.assertNotEqual(self.key(), key)
        source.write_text('initial\n')
        for name in ('tools/pins', 'tools/build/mkimage.sh', 'runtime/lib.c',
                     'tests/orbis/images/a.c', 'config/devfs.rules', 'contracts/orbsdk.lock'):
            path = self.repo/name
            path.write_text('changed')
            self.assertNotEqual(self.key(), key, name)
            path.write_text('initial\n')
            self.assertEqual(self.key(), key)

    def test_firmware_identity_and_toolchain_overrides(self):
        key = self.key()
        self.assertNotEqual(self.key({'LLVM_VERSION': '99'}), key)
        self.assertNotEqual(self.key({'RETAIL_SIZE_DA0X4': '20g'}), key)
        self.assertEqual(self.key({'OPGPU_DRAWS': '1', 'JOBS': '2'}), key)
        os.link(self.fw/'sample', self.root/'staging-hardlink')
        self.assertEqual(self.key(), key)
        info = (self.fw/'sample').stat()
        os.utime(self.fw/'sample', ns=(info.st_atime_ns, info.st_mtime_ns + 1_000_000))
        self.assertNotEqual(self.key(), key)
        self.assertNotEqual(dev.image_key(self.repo, self.root/'other-firmware', self.env), key)

    def test_build_configuration_and_compiler_identities_change_image_key(self):
        key = self.key()
        for env in ({'CFLAGS': '-O1'}, {'WITH_DEBUG_FILES': 'yes'},
                    {'WITHOUT_TESTS': 'yes'}, {'MK_DEBUG_FILES': 'no'},
                    {'OP_CCACHE': '1'}, {'INIT_ALL': 'zero'}):
            with self.subTest(env=env):
                self.assertNotEqual(self.key(env), key)
        for name in ('cc', 'clang', 'clang++', 'clang-cpp', 'ld.lld'):
            path = self.bin/name
            old = self.key()
            path.write_text('#!/bin/sh\necho authored-compiler-v2\n')
            self.assertNotEqual(self.key(), old, name)

    def test_configuration_paths_contents_and_default_src_conf_change_key(self):
        key = self.key()
        for name in ('SRCCONF', '__MAKE_CONF', 'SRC_ENV_CONF'):
            conf = self.src/(name + '.conf')
            conf.write_text('CFLAGS=-O1\n')
            env = {name: conf.name}
            first = self.key(env)
            self.assertNotEqual(first, key)
            conf.write_text('CFLAGS=-O2\n')
            self.assertNotEqual(self.key(env), first)
        del self.env['SRCCONF']
        key = self.key()
        (self.src/'src.conf').write_text('WITH_DEBUG_FILES=yes\n')
        self.assertNotEqual(self.key(), key)

    def test_untracked_config_dependencies_refuse_even_a_populated_cache(self):
        conf = self.src/'src.conf'
        a = dev.parser().parse_args(['up'])
        root = self.root/'cache'
        for text in ('.include "other.conf"\n', 'CFLAGS=${EXTRA_FLAGS}\n',
                     'CFLAGS!=echo -O1\n', 'CFLAGS=-O1\\\n -g\n',
                     'XCC=/untracked/compiler\n'):
            with self.subTest(text=text):
                conf.write_text('CFLAGS=-O1\n')
                with patch.dict(os.environ, self.env | {'SRCCONF': str(conf), 'OP_PS4_FW': str(self.fw)}, clear=True):
                    key = dev.image_key(self.repo, self.fw)
                    prepared_image(root/key, key)
                    conf.write_text(text)
                    with self.assertRaisesRegex(ValueError, 'untracked dependencies'):
                        dev.select_image(a, root, repo=self.repo)


class ImageCache(unittest.TestCase):
    def test_pruning_keeps_current_and_latest_other_on_mac_and_board(self):
        for prefix in ('image-', ''):
            with self.subTest(prefix=prefix), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                entries = [root/(prefix + str(n)*64) for n in range(4)]
                for n, directory in enumerate(entries):
                    directory.mkdir()
                    (directory/'payload').write_text('synthetic')
                    os.utime(directory, ns=(n + 1, n + 1))
                unrelated = root/'dev-evidence'
                unrelated.mkdir()
                dev.prune_images(root, entries[0], prefix=prefix)
                self.assertEqual(set(root.iterdir()), {entries[0], entries[3], unrelated})

    def test_reuse_pointer_and_rebuild_failure_preserve_last_good(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            key = 'a'*64
            build = root/key
            prepared_image(build, key)
            a = dev.parser().parse_args(['up'])
            with patch.object(dev, 'image_key', return_value=key):
                self.assertEqual(dev.select_image(a, root), (key, build, True))
                with patch.object(dev, 'execute', side_effect=AssertionError('unexpected build')), \
                     contextlib.redirect_stdout(io.StringIO()) as output:
                    dev.prepare_image(a, root, key, build, True)
                self.assertIn('image: reused ' + key, output.getvalue())
                self.assertEqual((root/'last-good').resolve(), build.resolve())
                a.rebuild_image = True
                self.assertFalse(dev.select_image(a, root)[2])
                with patch.object(dev, 'execute', side_effect=RuntimeError('build failed')):
                    with self.assertRaisesRegex(RuntimeError, 'build failed'):
                        dev.prepare_image(a, root, key, build, False)
            self.assertTrue(dev.cached_image(build, key))
            self.assertEqual((root/'last-good').resolve(), build.resolve())
            self.assertEqual(set(root.iterdir()), {build, root/'last-good'})

    def test_successful_build_is_published_and_pruned(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for n in range(3):
                prepared_image(root/(str(n)*64), str(n)*64)
            key = 'a'*64
            build = root/key
            def execute(cmd):
                prepared_image(Path(cmd[cmd.index('--out') + 1]))
            with patch.object(dev, 'execute', side_effect=execute) as command, \
                 patch.object(dev, 'image_key', return_value=key), \
                 contextlib.redirect_stdout(io.StringIO()) as output:
                dev.prepare_image(dev.parser().parse_args(['up']), root, key, build, False)
            self.assertEqual(command.call_count, 1)
            self.assertIn('--build-all', command.call_args.args[0])
            self.assertIn('image: built ' + key, output.getvalue())
            self.assertTrue(dev.cached_image(build, key))
            self.assertEqual((root/'last-good').resolve(), build.resolve())
            self.assertEqual(len([p for p in root.iterdir() if p.is_dir() and not p.is_symlink()]), 2)

    def test_changed_inputs_and_incomplete_builds_are_never_published(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            key = 'a'*64
            build = root/key
            def execute(cmd):
                prepared_image(Path(cmd[cmd.index('--out') + 1]))
            with patch.object(dev, 'execute', side_effect=execute), \
                 patch.object(dev, 'image_key', return_value='b'*64):
                with self.assertRaisesRegex(RuntimeError, 'inputs changed'):
                    dev.prepare_image(dev.parser().parse_args(['up']), root, key, build, False)
            self.assertEqual(list(root.iterdir()), [])
            prepared_image(build)
            self.assertFalse(dev.cached_image(build, key))
            (build/'image-key').write_text(key)
            (build/'image/retail/da0x4.img').write_bytes(b'')
            self.assertFalse(dev.cached_image(build, key))

    def test_prepared_build_uses_recorded_key_or_artifact_identity_without_writes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            prepared_image(root)
            a = dev.parser().parse_args(['up', '--image-dir', str(root)])
            with patch.object(Path, 'write_text', side_effect=AssertionError('write')), \
                 patch.object(dev, 'image_key', side_effect=AssertionError('current sources')):
                key, build, reused = dev.select_image(a, root/'cache')
                self.assertTrue(reused)
                self.assertEqual(build, root.resolve())
                with patch.object(dev, 'execute', side_effect=AssertionError('build')), \
                     contextlib.redirect_stdout(io.StringIO()):
                    dev.prepare_image(a, root/'cache', key, build, reused)
            (root/'image/openprospero.qcow2').write_bytes(b'other prepared image')
            self.assertNotEqual(dev.select_image(a, root/'cache')[0], key)
            (root/'image-key').write_text('c'*64)
            a.image_dir = root/'image'
            self.assertEqual(dev.select_image(a, root/'cache')[0], 'c'*64)

    def test_board_probe_publish_and_cached_inputs_survive_down(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(Path, 'home', return_value=Path(tmp)):
            root = Path(tmp)
            run = root/'op-gate/dev-test'
            run.mkdir(parents=True)
            key = 'a'*64
            with contextlib.redirect_stdout(io.StringIO()) as output:
                dev.board_image(run, key)
            self.assertEqual(output.getvalue(), 'OPIMAGE: missing\n')
            prepared_image(run/'inputs/image', board=True)
            for n in range(3):
                prepared_image(run.parent/'images'/(str(n)*64), str(n)*64)
            dev.board_image(run, key, store=True)
            cached = run.parent/'images'/key
            self.assertTrue(dev.cached_image(cached, key))
            self.assertFalse((run/'inputs/image').exists())
            self.assertEqual(len([p for p in cached.parent.iterdir() if p.is_dir() and not p.is_symlink()]), 2)
            with contextlib.redirect_stdout(io.StringIO()) as output:
                dev.board_image(run, key)
                dev.board_image(run, key, replace=True)
            self.assertEqual(output.getvalue(), 'OPIMAGE: present\nOPIMAGE: missing\n')
            args = list(map(str, dev.up_args(run, {'image_key': key, 'window': False}, 'test', env={'CARGO_TARGET_DIR':'/target','OP_PS4_FW':'/fw'})))
            self.assertIn(str(cached/'image/openprospero.qcow2'), args)
            self.assertIn(str(cached/'image/stage/boot/kernel/opgpu.ko'), args)
            lock = run.parent/'vm.lock'
            lock.mkdir()
            (lock/'owner').write_text(run.name)
            (lock/'kind').write_text('dev test')
            with contextlib.redirect_stdout(io.StringIO()):
                dev.cleanup(run, root/'repo', run/'session')
            self.assertTrue(dev.cached_image(cached, key))

    def test_incomplete_board_upload_cannot_replace_successful_entry(self):
        with tempfile.TemporaryDirectory() as tmp:
            run = Path(tmp)/'dev-test'
            key = 'a'*64
            cached = run.parent/'images'/key
            prepared_image(cached, key)
            prepared_image(run/'inputs/image', board=True)
            (run/'inputs/image/s24_pad_test.ko').unlink()
            with self.assertRaisesRegex(ValueError, 'missing prepared image artifact'):
                dev.board_image(run, key, store=True)
            self.assertTrue(dev.cached_image(cached, key))
            self.assertFalse((run/'inputs/image/image-key').exists())
            with self.assertRaisesRegex(ValueError, 'invalid image key'):
                dev.board_image(run, '../escape')


class Commands(unittest.TestCase):
    def test_stack_controls_and_saved_watchdog_budget(self):
        a = dev.parser().parse_args(['up', '--game', 'CUSA05952', '--stacks-after', '45'])
        ready = shlex.split(dev.commands(a, Path('/tmp/build'), 'dev-test', 'session')['ready'][-1])[2]
        self.assertIn('"stacks_after": 45', ready)
        self.assertIn('"celeste": true', ready)
        self.assertIn('"game": "CUSA05952"', ready)
        argv = dev.up_args(Path('/tmp/run'), dict(window=False, game='CUSA05952', stacks_after=45), 'test',
                           private=Path('/private'), env=dict(CARGO_TARGET_DIR='/target', OP_PS4_FW='/fw'))
        self.assertEqual(argv[argv.index('--stacks-after') + 1], '45')
        self.assertEqual(argv[argv.index('--share-app') + 1], Path('/private/games/CUSA05952'))
        output = io.StringIO()
        with patch.object(dev, 'execute') as execute, contextlib.redirect_stdout(output):
            self.assertEqual(dev.client(dev.parser().parse_args(['stacks'])), 0)
        scripts = [shlex.split(c.args[0][-1])[2] for c in execute.call_args_list]
        self.assertEqual(len(scripts), 3)
        self.assertIn('--board stacks', scripts[1])
        self.assertIn('rmdir "$lock/command"', scripts[2])

    def test_options_and_gate_dispatch(self):
        a = dev.parser().parse_args(['--host', 'other', 'up', '--celeste', '--window', '--label', 'test'])
        self.assertEqual((a.host, a.celeste, a.window, a.label), ('other', True, True, 'test'))
        self.assertEqual((dev.deploys(a), dev.game_of(a)), (True, 'CUSA11302'))
        g = dev.parser().parse_args(['up', '--game', 'CUSA05952'])
        self.assertEqual((dev.deploys(g), dev.game_of(g)), (True, 'CUSA05952'))
        self.assertFalse(dev.deploys(dev.parser().parse_args(['up'])))
        with self.assertRaises(SystemExit), patch('sys.stderr'):
            dev.parser().parse_args(['up', '--game', '../x'])
        self.assertEqual(dev.parser().parse_args(['fps', '--host', 'board']).host, 'board')
        self.assertEqual(dev.parser().parse_args(['fps']).seconds, 120)
        with patch.object(dev, 'main', return_value=7) as main:
            self.assertEqual(gate.main(['dev', 'down']), 7)
            main.assert_called_once_with(['down'])
        with contextlib.redirect_stderr(io.StringIO()):
            for args in (['up', '--label', '../escape'], ['fps', '--seconds', '0'],
                         ['fps', '--seconds', '-1'], ['up', '--host', 'bad;host'],
                         ['up', '--rebuild-image', '--image-dir', '/tmp/build'],
                         ['reload-kernel']):
                with self.subTest(args=args), self.assertRaises(SystemExit):
                    dev.parser().parse_args(args)

    def test_all_dry_runs_are_side_effect_free(self):
        with patch.object(subprocess, 'run', side_effect=AssertionError('subprocess')), \
             patch.object(subprocess, 'check_output', side_effect=AssertionError('subprocess')), \
             patch.object(dev, 'image_key', return_value='a'*64), \
             patch.object(Path, 'write_text', side_effect=AssertionError('write')), \
             patch.object(Path, 'mkdir', side_effect=AssertionError('mkdir')):
            for args in (['up', '--celeste', '--window'], ['up', '--game', 'CUSA05952'],
                         ['backend'], ['fps'], ['stacks'],
                         ['reload-kernel', '/tmp/orbis.ko'], ['down']):
                output = io.StringIO()
                with contextlib.redirect_stdout(output):
                    self.assertEqual(dev.main([*args, '--dry-run']), 0)
                self.assertIn('DRY RUN', output.getvalue())
                self.assertIn('bash -c', output.getvalue())
                if args[0] == 'up':
                    self.assertIn('--build-all', output.getvalue())
                    self.assertIn('KillMode=control-group', output.getvalue())
                    self.assertIn('RemainAfterExit=yes', output.getvalue())
                    self.assertIn('--working-directory=', output.getvalue())
                    self.assertIn('ExecStopPost=', output.getvalue())
                    self.assertNotIn('smoke.py', output.getvalue())
                    self.assertIn('BOARD: reuse last-good image', output.getvalue())
                    self.assertNotIn('REMOTE image:', output.getvalue())
                    if '--game' in args:
                        self.assertIn('--share-app "$HOME/op-private/games/CUSA05952"', output.getvalue())
                        self.assertIn('dev deploy "$HOME/op-private/games/CUSA05952"', output.getvalue())
                        self.assertIn('report title running, no draw yet', output.getvalue())
                        self.assertNotIn('wait ctx3 draw_batch', output.getvalue())

    def test_generated_shell_and_systemd_properties(self):
        for args in (['up', '--window', '--celeste'], ['backend'], ['fps'],
                     ['reload-kernel', '/tmp/space dir/orbis.ko'], ['down']):
            a = dev.parser().parse_args(args)
            cmds = dev.commands(a, Path('/tmp/space dir'), 'dev-test', 'job-test')
            for name, command in cmds.items():
                if command[0] == 'ssh':
                    shell, flag, script = shlex.split(command[-1])
                    self.assertEqual((shell, flag), ('bash', '-c'))
                    subprocess.run(['bash', '-n'], input=script, text=True, check=True)
                else:
                    self.assertEqual(command[0], 'rsync')
            if 'start' in cmds:
                script = shlex.split(cmds['start'][-1])[2]
                self.assertIn('--job ' + ('session' if args[0] == 'up' else 'job-test'), script)
                # Verify the systemd property is a single argv value and does
                # not leave literal shell quotes in ExecStopPost's command.
                tokens = shlex.split(script.split('systemd-run', 1)[1])
                if args[0] == 'up':
                    prop = next(t for t in tokens if t.startswith('ExecStopPost='))
                    self.assertIn('--board down --run $r', prop)
            if 'module' in cmds:
                receiver = next(c.split('=', 1)[1] for c in cmds['module'] if c.startswith('--rsync-path='))
                shell, flag, script, arg0 = shlex.split(receiver)
                self.assertEqual((shell, flag, arg0), ('bash', '-c', 'bash'))
                self.assertIn('cd "$r/inputs"', script)
                self.assertEqual(script.splitlines()[-1], 'exec rsync "$@"')



class Status(unittest.TestCase):
    def test_game_client_returns_without_draw_or_cancellation(self):
        a = dev.parser().parse_args(['up', '--game', 'CUSA05952', '--stacks-after', '37'])
        scripts = []
        def execute(command, *, capture=False):
            if command[0] != 'ssh':
                return
            script = shlex.split(command[-1])[2]
            scripts.append(script)
            if '--board status' in script:
                return 'OPDEV: ' + json.dumps(dict(state='ready', run='/run', ctx3_batches=0,
                                                  title_status='title running, no draw yet'))
        with tempfile.TemporaryDirectory() as tmp, patch.dict(os.environ, MAKEOBJDIRPREFIX=tmp), \
             patch.object(gate, 'source_commit', return_value='a'*40), \
             patch.object(gate, 'write_bundle'), patch.object(dev, 'execute', side_effect=execute), \
             patch.object(dev.time, 'sleep', side_effect=AssertionError('unexpected draw wait')), \
             contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(dev.client(a), 0)
        self.assertIn('title running, no draw yet', output.getvalue())
        self.assertFalse(any('systemctl --user stop' in script for script in scripts))

    def test_ready_title_without_draw_does_not_wait_or_cancel(self):
        state = dict(state='ready', run='/run', ctx3_batches=0, title_status='title running, no draw yet')
        with patch.object(dev, 'execute', return_value='OPDEV: ' + json.dumps(state)), \
             patch.object(dev.time, 'sleep', side_effect=AssertionError('unexpected draw wait')):
            self.assertEqual(dev.wait_status([], 60), state)

    def test_strict_status_parser(self):
        ready = {'state': 'ready', 'run': '/private/run', 'ctx3_batches': 12}
        self.assertEqual(dev.parse_status('noise\nOPDEV: ' + json.dumps(ready)), ready)
        for text in ('', 'dev ready: old', 'OPDEV: {}', 'OPDEV: null',
                     'OPDEV: {"state":"ready"}',
                     'OPDEV: {"state":"ready","run":"r","ctx3_batches":-1}',
                     'OPDEV: {"state":"down"}\nOPDEV: {"state":"ready"}'):
            with self.subTest(text=text), self.assertRaises(ValueError):
                dev.parse_status(text)

    def test_poll_waits_for_draws_and_rejects_failure(self):
        states = [{'state': 'starting'}, {'state': 'ready', 'run': 'r', 'ctx3_batches': 0},
                  {'state': 'ready', 'run': 'r', 'ctx3_batches': 1}]
        with patch.object(dev, 'execute', side_effect=['OPDEV: ' + json.dumps(s) for s in states]), \
             patch.object(dev.time, 'sleep'):
            self.assertEqual(dev.wait_status([], 60, True)['ctx3_batches'], 1)
        with patch.object(dev, 'execute', return_value='OPDEV: {"state":"failed","error":"boom"}'):
            with self.assertRaisesRegex(RuntimeError, 'boom'):
                dev.wait_status([], 60)

    def test_log_cursor_and_measure_next_window(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            log = out/'opgpu-backend.log'
            log.write_bytes(b'opgpu: phase=draw_batch ctx=30\nopgpu: phase=draw_batch ctx=3\n'
                            b'opgpu: phase=flip ctx=3 t_us=123 result=ok\npartial')
            offset, batches, latest = dev.log_progress(log)
            self.assertEqual((batches, latest), (1, 123))
            self.assertEqual(dev.log_progress(log, offset, batches, latest), (offset, 1, 123))
            with log.open('ab') as stream:
                stream.write(b'\nopgpu: phase=draw_batch ctx=3\n')
            self.assertEqual(dev.log_progress(log, offset, batches, latest)[1:], (2, 123))
            progress = [(1, 2999, 100), (2, 3000, 1000), (3, 3001, 1_000_999), (4, 3002, 1_001_000)]
            with patch.object(dev, 'current', return_value={'run_dir': tmp}), \
                 patch.object(dev, 'log_progress', side_effect=progress), patch.object(dev.time, 'sleep'):
                self.assertEqual(dev.wait_draws(None, out, steady=True, seconds=1), (log, 1000, 1_001_000))


class Lifecycle(unittest.TestCase):
    def test_down_accepts_hook_cleanup_falls_back_and_preserves_successor(self):
        # Execute generated Bash locally with an authored systemctl/helper.
        # No SSH, systemd service, board, VM or real home directory is touched.
        for mode in ('hook', 'fallback', 'successor', 'replacement', 'failed'):
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp).resolve()
                run = root/'op-gate/dev-live'
                lock = root/'op-gate/vm.lock'
                (run/'helper').mkdir(parents=True)
                lock.mkdir()
                (lock/'owner').write_text('dev-live\n')
                (lock/'kind').write_text('dev test\n')
                helper = run/'helper/dev_remote.py'
                helper.write_text('''import os, shutil
from pathlib import Path
root = Path(os.environ['HOME'])
run = root/'op-gate/dev-live'
with (root/'helper-calls').open('a') as log: log.write('down\\n')
archive = root/'op-private/runs/dev-live'
archive.parent.mkdir(parents=True)
run.rename(archive)
shutil.rmtree(root/'op-gate/vm.lock')
''')
                bin = root/'bin'
                bin.mkdir()
                systemctl = bin/'systemctl'
                systemctl.write_text(f'#!{sys.executable}\n' + '''import os, subprocess, sys
from pathlib import Path
root = Path(os.environ['HOME'])
mode = os.environ['STOP_MODE']
if mode == 'failed': sys.exit(7)
if mode != 'fallback' and mode != 'replacement':
    subprocess.run([sys.executable, str(root/'op-gate/dev-live/helper/dev_remote.py')], check=True)
if mode in ('successor', 'replacement'):
    lock = root/'op-gate/vm.lock'
    lock.mkdir(exist_ok=True)
    (lock/'owner').write_text('gate-next')
    (lock/'kind').write_text('gate')
    (lock/'command-token').write_text('next-token')
    (lock/'command').mkdir(exist_ok=True)
''')
                systemctl.chmod(0o755)
                env = dict(os.environ, HOME=str(root), PATH=str(bin) + os.pathsep + os.environ['PATH'], STOP_MODE=mode)
                def execute(command):
                    script = shlex.split(command[-1])[2]
                    subprocess.run(['bash', '-c', script], env=env, check=True, capture_output=True)
                with patch.object(dev, 'execute', side_effect=execute), patch.object(dev, 'token', return_value='job-test'):
                    if mode == 'failed':
                        with self.assertRaises(subprocess.CalledProcessError):
                            dev.client(dev.parser().parse_args(['down']))
                    else:
                        self.assertEqual(dev.client(dev.parser().parse_args(['down'])), 0)
                # Finally/recovery release is idempotent after the hook removed
                # the lock, and must leave a successor's command token intact.
                release = dev.commands(dev.parser().parse_args(['down']), root, 'unused', 'job-test')['release']
                execute(release)
                if mode in ('successor', 'replacement'):
                    self.assertEqual((lock/'owner').read_text(), 'gate-next')
                    self.assertEqual((lock/'command-token').read_text(), 'next-token')
                    self.assertTrue((lock/'command').is_dir())
                elif mode == 'failed':
                    self.assertTrue(run.exists())
                    self.assertEqual((lock/'owner').read_text().strip(), 'dev-live')
                    self.assertFalse((lock/'command').exists())
                else:
                    self.assertFalse(lock.exists())
                calls = (root/'helper-calls').read_text() if (root/'helper-calls').exists() else ''
                self.assertEqual(calls, '' if mode in ('replacement', 'failed') else 'down\n')

    def test_board_launch_and_reload_use_recorded_options(self):
        for enabled in (False, True):
            self.check_board_launch_and_reload(enabled)

    def test_board_ready_without_a_first_draw_keeps_session_up(self):
        self.check_board_launch_and_reload(False, draws=False)

    def check_board_launch_and_reload(self, enabled, *, draws=True):
        with self.subTest(profile_sync=enabled), \
             patch.object(dev, 'memory_preflight'), \
             tempfile.TemporaryDirectory() as tmp, patch.object(Path, 'home', return_value=Path(tmp)), \
             patch.dict(os.environ), patch.object(gate, 'check_board'), patch.object(dev, 'environment', return_value={'ACCEL':'kvm','CARGO':'/usr/bin/cargo','OP_PS4_FW':'/synthetic/fw','CARGO_TARGET_DIR':'/synthetic/target'}), patch.object(dev, 'prepare_image'), patch.object(dev, 'image_key', return_value='a'*64):
            run = Path(tmp).resolve()/'op-gate/dev-test'
            run.mkdir(parents=True)
            lock = run.parent/'vm.lock'
            lock.mkdir()
            (lock/'owner').write_text('dev-test')
            (lock/'kind').write_text('dev test')
            (run/'inputs.ready').touch()
            (run/'options.json').write_text(json.dumps(dict(label='test', window=True,
                celeste=True, profile_sync=enabled)))
            backend = run/'session/runs/test'
            backend.mkdir(parents=True)
            (backend/'opgpu-backend.log').write_text(
                'opgpu: phase=draw_batch ctx=3\n'
                'opgpu: phase=submit ctx=3 submit=1 flip_token=0 t_us=1000 execute_us=25 result=ok\n' if draws else '')
            for action, job in (('up', 'session'), ('backend', 'update'), ('reload-kernel', 'reload')):
                a = SimpleNamespace(run=run, board=action, job=job)
                watching = False

                @contextlib.contextmanager
                def watch_launch(*args):
                    nonlocal watching
                    watching = True
                    try:
                        yield
                    finally:
                        watching = False

                def invoke(cmd, **kwargs):
                    if 'up' in cmd or 'reload-kernel' in cmd:
                        self.assertTrue(watching, f'{action} VM launch must be watched')

                with patch.object(dev.subprocess, 'run', side_effect=invoke) as command, \
                     patch.object(gate.qemu_uclamp, 'watch') as watch, \
                     patch.object(dev, 'current', return_value={'run_dir': str(backend)}), \
                     patch.object(dev.time, 'sleep', side_effect=AssertionError('ready log was ignored')):
                    watch.side_effect = watch_launch
                    self.assertEqual(dev.board(a), 0)
                    self.assertFalse(watching)
                calls = [[str(x) for x in c.args[0]] for c in command.call_args_list]
                launch = command.call_args_list[0 if action == 'reload-kernel' else 1]
                watch.assert_called_once_with(launch.kwargs['env'], f'op-dev-test-{job}.service')
                if action == 'reload-kernel':
                    self.assertIn('reload-kernel', calls[0])
                    self.assertEqual(calls[0][-1], str(run/'inputs/reload.ko'))
                else:
                    self.assertEqual(calls[0], ['/usr/bin/cargo', 'build', '--release'])
                    self.assertIn('--opgpu-window', calls[1])
                self.assertIn('deploy', calls[-1])
                status = json.loads((run/(job + '.status')).read_text())
                self.assertEqual(status['state'], 'ready')
                self.assertEqual(status['title_status'], 'title drawing' if draws else 'title running, no draw yet')
            self.assertEqual(json.loads((run/'options.json').read_text())['module'], str(run/'inputs/reload.ko'))

    def test_fps_releases_command_reservation_once(self):
        a = dev.parser().parse_args(['fps', '--seconds', '1'])
        with patch.object(dev, 'execute') as execute:
            self.assertEqual(dev.client(a), 0)
        self.assertEqual(execute.call_count, 3)

    def test_invalid_fps_releases_reservation_without_stopping_session(self):
        a = dev.parser().parse_args(['fps', '--seconds', '1'])
        with patch.object(dev, 'execute', side_effect=[None,
                subprocess.CalledProcessError(1, 'fps'), None]) as execute:
            with self.assertRaises(subprocess.CalledProcessError):
                dev.client(a)
        self.assertEqual(execute.call_count, 3)
        scripts = [shlex.split(call.args[0][-1])[2] for call in execute.call_args_list]
        self.assertIn('--board fps', scripts[1])
        self.assertIn('rmdir "$lock/command"', scripts[2])
        self.assertFalse(any('systemctl' in script or '--board down' in script for script in scripts))

    def test_failed_service_status_survives_archival(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(Path, 'home', return_value=Path(tmp)):
            run = Path(tmp)/'op-gate/dev-test'
            archive = Path(tmp)/'op-private/runs/dev-test'
            archive.mkdir(parents=True)
            (archive/'session.status').write_text('{"state":"failed","error":"cargo failed"}')
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                self.assertEqual(dev.board(SimpleNamespace(run=run, board='status', job='session')), 0)
            self.assertEqual(dev.parse_status(output.getvalue())['error'], 'cargo failed')

    def test_reservation_conflict_starts_no_build_or_transfer(self):
        a = dev.parser().parse_args(['up', '--out', '/tmp/does-not-exist-op49p10'])
        with patch.object(dev, 'execute', side_effect=subprocess.CalledProcessError(3, 'reserve')) as run, patch.object(gate, 'source_commit', return_value='a'*40):
            with self.assertRaises(subprocess.CalledProcessError):
                dev.client(a)
            self.assertEqual(run.call_count, 1)
            self.assertIn('mkdir "$lock"', shlex.split(run.call_args.args[0][-1])[2])

    def test_gate_and_dev_refuse_the_same_lock_and_name_its_holder(self):
        # Execute only each reserve script's refusal path in a synthetic local
        # home. Never execute SSH or reach the board prerequisite commands.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            lock = root/'op-gate/vm.lock'
            lock.mkdir(parents=True)
            scripts = [shlex.split(dev.commands(dev.parser().parse_args(['up']), root,
                        'dev-new', 'session')['reserve'][-1])[2],
                       shlex.split(gate.commands('board', 'gate-new', root,
                        'a'*40, '1', 60)['reserve'][-1])[2]]
            for kind, owner in (('gate', 'gate-live'), ('dev play', 'dev-live')):
                (lock/'owner').write_text(owner)
                (lock/'kind').write_text(kind)
                for script in scripts:
                    result = subprocess.run(['bash', '-c', script.replace('$HOME', str(root))],
                                            capture_output=True, text=True)
                    self.assertEqual(result.returncode, 3, result.stderr)
                    self.assertIn(kind + ' ' + owner, result.stderr)
                    self.assertEqual((lock/'owner').read_text(), owner)

    def test_backend_reboots_and_cancels_failed_rebuild(self):
        a = dev.parser().parse_args(['backend'])
        with tempfile.TemporaryDirectory() as tmp, patch.dict(os.environ, MAKEOBJDIRPREFIX=tmp):
            seen = []
            def execute(cmd, **kwargs):
                seen.append(shlex.split(cmd[-1])[2] if cmd[0] == 'ssh' else cmd[0])
                if cmd[0] == 'rsync':
                    raise subprocess.CalledProcessError(1, cmd)
            with patch.object(dev, 'execute', side_effect=execute), patch.object(gate, 'write_bundle'), patch.object(gate, 'source_commit', return_value='a'*40):
                with self.assertRaises(subprocess.CalledProcessError):
                    dev.client(a)
            self.assertIn('--board pause', seen[1])
            self.assertIn('systemctl --user stop', seen[-1])
            self.assertIn('--board down', seen[-1])

    def test_cleanup_removes_firmware_and_archives_evidence(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(Path, 'home', return_value=Path(tmp)):
            root = Path(tmp)
            run = root/'op-gate/dev-test'
            out = run/'session'
            for name in ('inputs/retail/fw.img', 'inputs/openprospero.qcow2',
                         'session/runs/a/iso/mini-syscore.elf', 'session/runs/a/guest.iso',
                         'session/runs/a/retail-overlays/writable.qcow2',
                         'session/runs/a/boot.qcow2', 'session/runs/a/opgpu-backend.log'):
                path = run/name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b'synthetic')
            lock = root/'op-gate/vm.lock'
            lock.mkdir()
            (lock/'owner').write_text('dev-test\n')
            (lock/'kind').write_text('dev test\n')
            (lock/'command').mkdir()
            with patch.object(dev.subprocess, 'run') as command, contextlib.redirect_stdout(io.StringIO()):
                dev.cleanup(run, root/'source', out)
            command.assert_not_called()
            archive = root/'op-private/runs/dev-test'
            self.assertTrue((archive/'session/runs/a/opgpu-backend.log').exists())
            self.assertFalse((archive/'inputs').exists())
            self.assertFalse((archive/'session/runs/a/iso').exists())
            self.assertEqual(list(archive.rglob('*.qcow2')), [])
            self.assertFalse(lock.exists())

    def test_failed_shutdown_preserves_inputs_and_reservation(self):
        with tempfile.TemporaryDirectory() as tmp:
            run = Path(tmp)
            (run/'session/dev').mkdir(parents=True)
            (run/'session/dev/state.json').write_text('{}')
            (run/'inputs').mkdir()
            with patch.object(dev.subprocess, 'run', side_effect=subprocess.CalledProcessError(1, 'down')):
                with self.assertRaises(subprocess.CalledProcessError):
                    dev.cleanup(run, run/'repo', run/'session')
            self.assertTrue((run/'inputs').exists())




class ProfileSync(unittest.TestCase):
    def test_cadence_log_supports_readiness_and_fps_in_both_modes(self):
        repo = Path(__file__).resolve().parents[1]
        real_run = subprocess.run
        for enabled in (False, True):
            with self.subTest(profile_sync=enabled), tempfile.TemporaryDirectory() as tmp, \
                 patch.object(Path, 'home', return_value=Path(tmp)), \
                 patch.object(gate, 'board_repo', return_value=repo), \
                 patch.object(gate, 'board_environment', return_value={}), patch.dict(os.environ):
                run = Path(tmp).resolve()/'op-gate/dev-test'
                run.mkdir(parents=True)
                lock = run.parent/'vm.lock'
                lock.mkdir()
                (lock/'owner').write_text(run.name)
                (lock/'kind').write_text('dev test')
                (run/'options.json').write_text(json.dumps({'profile_sync': enabled}))
                log = run/'opgpu-backend.log'
                (run/'results.log').write_text('dev-launched CUSA11302\n')
                # Both runtime modes emit this format. No GPU wait timings or
                # per-draw timestamps are needed for readiness or measurement.
                log.write_text('opgpu: phase=draw_batch ctx=3\n' * 3000 +
                    'opgpu: phase=submit ctx=3 submit=1 flip_token=0 '
                    't_us=1000 execute_us=25 result=ok\n')
                self.assertEqual(dev.log_progress(log)[1:], (3000, 1000))

                def append_window(_):
                    self.assertEqual(sleep.call_count, 1, 'measurement log was ignored')
                    with log.open('a') as stream:
                        for frame in range(1, 61):
                            timestamp = 1000 + frame * 1_000_000 // 60
                            stream.write(f'opgpu: phase=submit ctx=3 submit={frame} flip_token=0 '
                                         f't_us={timestamp} execute_us=25 result=ok\n')
                            stream.write(f'opgpu: phase=flip ctx=3 port=0 index=0 mode=1 '
                                         f'submit={frame} t_us={timestamp} flip_us=10 result=ok\n')
                        stream.write('opgpu: phase=flip ctx=30 port=0 index=0 mode=1 '
                                     'submit=0 t_us=9000000 flip_us=10 result=ok\n')

                reports = []

                def cadence_cli(command, **kwargs):
                    report = real_run([sys.executable, *command[1:]],
                                      capture_output=True, text=True, **kwargs)
                    reports.append(report.stdout)
                    return report

                with patch.object(dev, 'current', return_value={'run_dir': str(run)}), \
                     patch.object(dev.time, 'sleep', side_effect=append_window) as sleep, \
                     patch.object(dev.subprocess, 'run', side_effect=cadence_cli):
                    self.assertEqual(dev.wait_draws(repo, run/'session'), (log, 1000, 1000))
                    self.assertEqual(dev.board(SimpleNamespace(run=run, board='fps', seconds=1)), 0)
                sleep.assert_called_once()
                self.assertEqual(len(reports), 1)
                self.assertIn('ctx=3 from_us=1000 to_us=1001000 flips=60 flips_per_second=60.000',
                              reports[0])
                self.assertIn('median_execute_us=25', reports[0])
                self.assertIn('errors=0', reports[0])
                self.assertEqual('OPGPU_PROFILE_SYNC' in os.environ, enabled)

    def test_cli_mode_is_saved_in_remote_options(self):
        for enabled in (False, True):
            with self.subTest(enabled=enabled):
                a = dev.parser().parse_args(['up'] + (['--profile-sync'] if enabled else []))
                self.assertEqual(a.profile_sync, enabled)
                script = shlex.split(dev.commands(a, Path('/tmp/transport'), 'dev-test', 'session')['ready'][-1])[2]
                self.assertIn('"profile_sync": ' + str(enabled).lower(), script)

    def test_saved_mode_overrides_stale_environment_and_survives_archive(self):
        for enabled in (False, True):
            with self.subTest(enabled=enabled), tempfile.TemporaryDirectory() as tmp, \
                 patch.object(Path, 'home', return_value=Path(tmp)), \
                 patch.dict(os.environ, {'OPGPU_PROFILE_SYNC': '1'}):
                run = Path(tmp)/'op-gate/dev-test'
                run.mkdir(parents=True)
                (run/'options.json').write_text(json.dumps({'profile_sync': enabled}))
                with patch.object(gate, 'board_environment', return_value={'OPGPU_PROFILE_SYNC':'1'}):
                    env = dev.environment(run)
                self.assertEqual('OPGPU_PROFILE_SYNC' in env, enabled)
                if enabled:
                    self.assertEqual(env['OPGPU_PROFILE_SYNC'], '1')
                else:
                    self.assertNotIn('OPGPU_PROFILE_SYNC', os.environ)
                lock = run.parent/'vm.lock'
                lock.mkdir()
                (lock/'owner').write_text(run.name)
                dev.cleanup(run, Path('/repo'), run/'session')
                saved = json.loads((Path(tmp)/'op-private/runs/dev-test/options.json').read_text())
                self.assertEqual(saved['profile_sync'], enabled)


class DiagnosticEnvironment(unittest.TestCase):
    def test_caller_diagnostics_reach_saved_backend_environment(self):
        # Execute the generated options write locally, then load it just as the
        # board helper does before launching syscore and its runtime child.
        value = "board path with spaces/'quotes'; $(must_not_execute)\nsecond line"
        caller = {key: value for key in dev.OPGPU_DIAGNOSTIC_ENV}
        caller.update(OPGPU_FLOAT='fast', OPGPU_VULKAN_LIB='/host/lib',
                      OPGPU_UNKNOWN='secret', OPGPU_PROFILE_SYNC='1',
                      UNRELATED='secret')
        with tempfile.TemporaryDirectory() as tmp, patch.dict(os.environ, caller, clear=True):
            run = Path(tmp)/'op-gate/dev-test'
            run.mkdir(parents=True)
            lock = run.parent/'vm.lock'
            lock.mkdir()
            (lock/'owner').write_text('dev-test')
            (lock/'kind').write_text('dev test')
            (lock/'command-token').write_text('session')
            a = dev.parser().parse_args(['up'])
            command = dev.commands(a, Path('/tmp/transport'), 'dev-test', 'session')['ready']
            script = shlex.split(command[-1])[2]
            subprocess.run(['bash', '-c', script], env={'HOME': tmp, 'PATH': os.defpath}, check=True)
            saved = json.loads((run/'options.json').read_text())
            self.assertEqual(saved['diagnostics'], {key: value for key in dev.OPGPU_DIAGNOSTIC_ENV})
            # The capture context filter must reach the backend (ln14 captured only ctx2).
            self.assertIn('OPGPU_CAPTURE_IB_CTX', saved['diagnostics'])
            # Filtering is repeated on the board: even edited options cannot
            # inject settings outside the diagnostic allow-list.
            saved['diagnostics']['OPGPU_UNKNOWN'] = 'secret'
            (run/'options.json').write_text(json.dumps(saved))
            with patch.object(gate, 'board_environment', return_value={'BOARD_SETTING': 'kept'}):
                env = dev.environment(run)
            self.assertEqual(env, {'BOARD_SETTING': 'kept', **{key: value for key in dev.OPGPU_DIAGNOSTIC_ENV}})
            self.assertNotIn('OPGPU_PROFILE_SYNC', os.environ)

    def test_no_diagnostics_is_the_existing_default(self):
        with tempfile.TemporaryDirectory() as tmp, patch.dict(os.environ, {}, clear=True), \
             patch.object(gate, 'board_environment', return_value={'BOARD_SETTING': 'kept'}):
            self.assertEqual(dev.diagnostic_environment(os.environ), {})
            self.assertEqual(dev.environment(Path(tmp)), {'BOARD_SETTING': 'kept'})


class BoardBuilds(unittest.TestCase):
    def test_preflight_refusal_prevents_vm_launch_and_publishes_failure(self):
        with tempfile.TemporaryDirectory() as tmp:
            run = Path(tmp)/'dev-test'
            run.mkdir()
            lock = run.parent/'vm.lock'
            lock.mkdir()
            (lock/'owner').write_text(run.name)
            (lock/'kind').write_text('dev test')
            (run/'inputs.ready').touch()
            (run/'options.json').write_text(json.dumps(dict(label='test', window=False,
                celeste=True, image_key='a'*64)))
            with patch.object(dev, 'paths', return_value=(run, dev.REPO, run/'session')), \
                 patch.object(dev, 'environment', return_value={'CARGO': '/board/cargo'}), \
                 patch.object(gate, 'check_board'), \
                 patch.object(dev, 'memory_preflight', side_effect=RuntimeError('insufficient free RAM')), \
                 patch.object(dev.subprocess, 'run') as command:
                with self.assertRaisesRegex(RuntimeError, 'insufficient free RAM'):
                    dev.board(SimpleNamespace(run=run, board='up'))
            command.assert_called_once()
            self.assertEqual(command.call_args.args[0], ['/board/cargo', 'build', '--release'])
            status = json.loads((run/'session.status').read_text())
            self.assertEqual(status['state'], 'failed')
            self.assertEqual(status['error'], 'insufficient free RAM')

    def test_normal_client_only_transfers_source_and_polls(self):
        with tempfile.TemporaryDirectory() as tmp:
            a = dev.parser().parse_args(['up', '--out', str(Path(tmp)/'transport')])
            commands = []
            with patch.object(gate, 'source_commit', return_value='a'*40), \
                 patch.object(gate, 'write_bundle') as bundle, \
                 patch.object(dev, 'prepare_image', side_effect=AssertionError('local build')), \
                 patch.object(dev, 'select_image', side_effect=AssertionError('local cache')), \
                 patch.object(dev, 'execute', side_effect=lambda c: commands.append(c)), \
                 patch.object(dev, 'wait_status', return_value={'run':'board-run','ctx3_batches':1}), \
                 contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(dev.client(a), 0)
            bundle.assert_called_once()
            self.assertEqual(sum(c[0] == 'rsync' for c in commands), 1)
            self.assertTrue(all(c[0] in ('ssh', 'rsync') for c in commands))
            checkout = next(shlex.split(c[-1])[2] for c in commands if c[0] == 'ssh' and 'checkout --detach' in c[-1])
            self.assertIn('op-gate/src', checkout)
            self.assertIn('a'*40, checkout)

    def test_backend_checkout_refuses_a_replaced_command_reservation(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp).resolve()
            lock = home/'op-gate/vm.lock'
            lock.mkdir(parents=True)
            (lock/'owner').write_text('dev-new')
            (lock/'kind').write_text('dev new')
            (lock/'command-token').write_text('new-job')
            a = dev.parser().parse_args(['backend'])
            cmds = dev.commands(a, home/'transport', 'dev-old', 'old-job')
            for name in ('pause', 'checkout', 'start', 'release', 'cancel'):
                script = shlex.split(cmds[name][-1])[2]
                result = subprocess.run(['bash', '-c', script], env=dict(os.environ, HOME=str(home)),
                                        text=True, capture_output=True)
                self.assertEqual(result.returncode, 3, result.stderr)
                self.assertIn('command reservation changed', result.stderr)
            self.assertEqual((lock/'owner').read_text(), 'dev-new')
            self.assertEqual((lock/'command-token').read_text(), 'new-job')
            self.assertFalse((home/'op-gate/src').exists())

    def test_native_board_up_computes_cache_key_and_builds_before_backend(self):
        for warm, force in ((False, False), (True, False), (True, True)):
            with self.subTest(warm=warm, force=force), tempfile.TemporaryDirectory() as tmp, \
                 patch.object(Path, 'home', return_value=Path(tmp)), patch.dict(os.environ):
                run = Path(tmp).resolve()/'op-gate/dev-native'
                run.mkdir(parents=True)
                lock = run.parent/'vm.lock'
                lock.mkdir()
                (lock/'owner').write_text(run.name)
                (lock/'kind').write_text('dev native')
                (run/'inputs.ready').touch()
                (run/'options.json').write_text(json.dumps(dict(label='test', window=False,
                    celeste=False, rebuild_image=force, image_key=None, profile_sync=force)))
                env = {'ACCEL':'kvm', 'CARGO':'/board/cargo', 'OP_PS4_FW':'/board/obj/ps4fw-11.00/11.00',
                       'MAKEOBJDIRPREFIX':'/board/obj','CARGO_TARGET_DIR':'/board/target'}
                with patch.object(dev, 'environment', return_value=env), \
                     patch.object(dev, 'memory_preflight') as preflight, \
                     patch.object(gate, 'check_board'), \
                     patch.object(dev, 'image_key', return_value='a'*64) as key, \
                     patch.object(dev, 'cached_image', return_value=warm), \
                     patch.object(dev, 'prepare_image') as prepare, \
                     patch.object(dev.subprocess, 'run') as command, \
                     patch.object(dev, 'current', return_value={'run_dir':'board-run'}):
                    self.assertEqual(dev.board(SimpleNamespace(run=run, board='up')), 0)
                self.assertEqual(key.call_args.args, (gate.board_repo(), Path(env['OP_PS4_FW'])))
                preflight.assert_called_once_with(gate.board_repo(), env)
                self.assertEqual(prepare.call_args.args[4], warm and not force)
                self.assertEqual(prepare.call_args.kwargs['repo'], gate.board_repo())
                self.assertEqual(command.call_args_list[0].args[0], ['/board/cargo', 'build', '--release'])
                launch = list(map(str, command.call_args_list[1].args[0]))
                cache = run.parent/'images'/('a'*64)
                self.assertIn(str(cache/'image/openprospero.qcow2'), launch)
                self.assertIn(str(cache/'image/stage/boot/kernel/opgpu.ko'), launch)
                self.assertIn(env['OP_PS4_FW'], launch)
                self.assertEqual(command.call_args_list[0].kwargs['env']['MAKEOBJDIRPREFIX'], '/board/obj')
                status = json.loads((run/'session.status').read_text())
                self.assertEqual(status['image_reused'], warm and not force)
                self.assertEqual(status['image_key'], 'a'*64)
                self.assertEqual(status['profile_sync'], force)

    def test_dirty_source_is_refused_before_reserving_board(self):
        with patch.object(gate, 'source_commit', side_effect=ValueError('dirty source tree')), \
             patch.object(dev, 'execute') as transport:
            with self.assertRaisesRegex(ValueError, 'dirty'):
                dev.client(dev.parser().parse_args(['up']))
            transport.assert_not_called()

    def test_source_transfer_failure_aborts_reservation_without_local_build(self):
        with tempfile.TemporaryDirectory() as tmp:
            a = dev.parser().parse_args(['up', '--out', str(Path(tmp)/'transport')])
            seen = []
            def execute(cmd):
                seen.append(cmd)
                if cmd[0] == 'rsync':
                    raise subprocess.CalledProcessError(1, cmd)
            with patch.object(gate, 'source_commit', return_value='a'*40), \
                 patch.object(gate, 'write_bundle'), patch.object(dev, 'execute', side_effect=execute):
                with self.assertRaises(subprocess.CalledProcessError):
                    dev.client(a)
            self.assertIn('rmdir "$lock"', shlex.split(seen[-1][-1])[2])
            self.assertFalse(any(c[0] == 'env' for c in seen))


class GpuInventoryTests(unittest.TestCase):
    def test_inventory_option_is_saved_and_overrides_stale_environment(self):
        for enabled in (False, True):
            args = dev.parser().parse_args(['up'] + (['--gpu-inventory'] if enabled else []))
            self.assertEqual(args.gpu_inventory, enabled)
            script = shlex.split(dev.commands(args, Path('/tmp/transport'), 'dev-test', 'session')['ready'][-1])[2]
            self.assertIn('"gpu_inventory": ' + str(enabled).lower(), script)
            with tempfile.TemporaryDirectory() as tmp, patch.dict(os.environ, {'OPGPU_INVENTORY': '/stale.json'}):
                run = Path(tmp)
                (run/'options.json').write_text(json.dumps({'gpu_inventory': enabled}))
                with patch.object(gate, 'board_environment', return_value={'OPGPU_INVENTORY': '/stale.json'}):
                    env = dev.environment(run)
                self.assertEqual(env.get('OPGPU_INVENTORY'), 'run' if enabled else None)
                if not enabled:
                    self.assertNotIn('OPGPU_INVENTORY', os.environ)

    def test_discovery_is_saved_and_restores_both_runtime_environment_values(self):
        for enabled in (False, True):
            args = dev.parser().parse_args(['up'] + (['--discovery'] if enabled else []))
            self.assertEqual(args.discovery, enabled)
            script = shlex.split(dev.commands(args, Path('/tmp/transport'), 'dev-test', 'session')['ready'][-1])[2]
            self.assertIn('"discovery": ' + str(enabled).lower(), script)
            with tempfile.TemporaryDirectory() as tmp, patch.dict(os.environ, {'OPGPU_DISCOVERY': '1', 'OPGPU_INVENTORY': '/stale.json'}):
                run = Path(tmp)
                (run/'options.json').write_text(json.dumps({'discovery': enabled}))
                with patch.object(gate, 'board_environment', return_value={'OPGPU_DISCOVERY': '1', 'OPGPU_INVENTORY': '/stale.json'}):
                    env = dev.environment(run)
                self.assertEqual(env.get('OPGPU_DISCOVERY'), '1' if enabled else None)
                self.assertEqual(env.get('OPGPU_INVENTORY'), 'run' if enabled else None)
                if not enabled:
                    self.assertNotIn('OPGPU_DISCOVERY', os.environ)


if __name__ == '__main__':
    unittest.main()
