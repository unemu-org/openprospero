"""Host-only M3t-3 gate preparation: authored artifacts, no image build or VM."""
import contextlib
import hashlib
import io
import json
import os
import shutil
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import m3t3_observer as obs
import run


def stage(out):
    guest = out / 'extra/root/orbis'
    guest.mkdir(parents=True)
    for name, data in {'xlate_fork_exact': b'authored fixture',
                       'm3t3_reaper': b'authored owner',
                       'orbis-xlate': b'authored runtime'}.items():
        (guest / name).write_bytes(data)
    for name in ('observer.d', 'run.sh'):
        (guest / ('m3t3-' + name)).write_bytes(Path(run.HERE, 'm3t3', name).read_bytes())
    fixtures = dict(xi_version=5, observer_sha256=obs.bundle_hash(), destinations={
        'xlate_fork_exact': {'sha256': hashlib.sha256(b'authored fixture').hexdigest()}})
    (guest / 'm3t3-fixtures.json').write_text(json.dumps(fixtures))
    (out / 'payloads.json').write_text(json.dumps({'m3t3_fixtures': fixtures, 'self': {'refused': {}}}))
    return guest


def binding_source(test, root):
    """Model a separate source/output layout even with TMPDIR in the checkout."""
    source = root / 'source'
    actual = Path(run.REPO)
    for name in ('tools/pins', 'contracts/orbis/syscalls.toml'):
        target = source / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(actual / name, target)
    (source/'tests/orbis').mkdir(parents=True)
    for name in ('m3t3_observer.py', 'm3t3_fixtures.py', 'm3t3_orbdata.py', 'build.py', 'run.py'):
        shutil.copyfile(Path(run.HERE, name), source/'tests/orbis'/name)
    shutil.copytree(Path(run.HERE, 'm3t3'), source/'tests/orbis/m3t3')
    for path in Path(run.HERE).iterdir():
        target = source/'tests/orbis'/path.name
        if not target.exists():
            target.symlink_to(path, target_is_directory=path.is_dir())
    (source/'tests/experiments').symlink_to(actual/'tests/experiments', target_is_directory=True)
    test.enterContext(patch.object(obs, '__file__', str(source/'tests/orbis/m3t3_observer.py')))
    test.enterContext(patch.object(obs, 'source_hash', return_value='a'*64))
    return source


class M3t3Gate(unittest.TestCase):
    def setUp(self):
        tmp = self.enterContext(tempfile.TemporaryDirectory(prefix='m3t3-source-'))
        source = binding_source(self, Path(tmp))
        self.enterContext(patch.object(run, 'REPO', str(source)))

    def test_full_and_selected_gates_bind_before_packing_and_image_build(self):
        for selected in (None, {'m3t3'}):
            with self.subTest(selected=selected), tempfile.TemporaryDirectory() as tmp:
                out = Path(tmp)
                stage(out)
                events = []

                class Plan:
                    def __init__(self, manifest):
                        self.bound = 'm3t3_evidence' in manifest
                        events.append(('plan', self.bound))

                    def bind(self, other):
                        self_outer.assertTrue(self.bound and other.bound)

                    def pack(self, extra):
                        self_outer.assertTrue(self.bound)
                        events.append(('pack', self.bound))

                self_outer = self
                argv = ['run.py', '--no-build', '--prepare-only', '--out', tmp]
                if selected:
                    argv += ['--only', 'm3t3']
                with patch.object(run.sys, 'argv', argv), \
                        patch.dict(os.environ, ORBDATA=str(out/'missing'), OP_TITLE_REQUIRED='0'), \
                        patch.object(run, 'make_plan', side_effect=lambda manifest, *a: Plan(manifest)), \
                        patch.object(obs, 'source_hash', return_value='a'*64), \
                        patch.object(run, 'select_groups', return_value=selected), \
                        patch.object(run.subprocess, 'run', side_effect=lambda *a, **kw: events.append(('image', True))) as build, \
                        patch.object(run, 'Console') as console:
                    self.assertEqual(run.main(), 0)
                    console.assert_not_called()
                    self.assertEqual(build.call_count, 1)
                    self.assertTrue(build.call_args.args[0][0].endswith('mkimage.sh'))
                self.assertEqual(events, [('plan', False), ('plan', True), ('plan', True),
                                          ('pack', True), ('image', True)])
                evidence = json.loads((out/'m3t3-evidence.json').read_text())
                self.assertEqual(evidence['public_plan'], '0'*64)
                # Even without public inputs, raw commands are real bound legs.
                command = obs.command('xlate_fork_exact', 'native', evidence)
                self.assertIn('m3_main xlate_fork_exact native', command)
                # Also exercise real planning: automatic evidence yields actual
                # M3t-3 commands in the exact full plan packed by check.sh.
                manifest = json.loads((out/'payloads.json').read_text())
                manifest.update(m3t3_evidence=evidence, title={'staged': False})
                packed = run.make_plan(manifest)
                self.assertTrue(any('m3_main xlate_fork_exact native' in row[0]
                                    for row in packed.packed_commands))

    def test_public_plan_is_generated_then_bound_and_kept_private(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            guest = stage(out)
            library = out/'extra/root/title/system/common/lib/libkernel.sprx'
            library.parent.mkdir(parents=True)
            library.write_bytes(b'authored library identity stand-in')
            orbdata = out/'facts'
            orbdata.mkdir()
            plan = dict(route='RAW_LIBKERNEL_STUB_NO_PUBLIC_FORK', fork_delta=17,
                        library_sha256=hashlib.sha256(library.read_bytes()).hexdigest())
            with patch.dict(os.environ, ORBDATA=str(orbdata)), \
                    patch.object(run.m3t3_orbdata, 'public_plan', return_value=plan) as facts:
                evidence = run.bind_m3t3(out)
                facts.assert_called_once_with(orbdata)
            self.assertEqual((guest/'m3t3-public.delta').read_text(), '17\n')
            self.assertNotEqual(evidence['public_plan'], '0'*64)
            for path in (out/'m3t3-public-plan.json', out/'m3t3-evidence.json', guest/'m3t3-public.delta'):
                self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            (guest/'m3t3-public.delta').write_text('18\n')
            with self.assertRaisesRegex(ValueError, 'stale private public delta'):
                run.bind_m3t3(out, reuse_image=True)

    def test_missing_title_library_keeps_raw_binding_without_public_metadata(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            stage(out)
            orbdata = out/'facts'
            orbdata.mkdir()
            with patch.dict(os.environ, ORBDATA=str(orbdata)), \
                    patch.object(run.m3t3_orbdata, 'public_plan') as facts:
                evidence = run.bind_m3t3(out)
                facts.assert_not_called()
                self.assertEqual(evidence['public_plan'], '0'*64)
                self.assertFalse((out/'m3t3-public-plan.json').exists())

    def test_image_reuse_validates_cached_binding_without_regeneration(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            guest = stage(out)
            with patch.dict(os.environ, ORBDATA=str(out/'missing')):
                expected = run.bind_m3t3(out)
            with patch.object(obs, 'prepare') as prepare, \
                    patch.object(run.m3t3_orbdata, 'public_plan') as facts:
                self.assertEqual(run.bind_m3t3(out, reuse_image=True), expected)
                prepare.assert_not_called()
                facts.assert_not_called()
            for name in ('xlate_fork_exact', 'm3t3-run.sh', 'm3t3-fixtures.json'):
                path = guest/name
                original = path.read_bytes()
                path.write_bytes(b'stale authored artifact')
                with self.subTest(name=name), self.assertRaisesRegex(ValueError, 'stale'):
                    run.bind_m3t3(out, reuse_image=True)
                path.write_bytes(original)
            with patch.object(obs, 'source_hash', return_value='f'*64):
                with self.assertRaisesRegex(ValueError, 'stale M3t-3 observer/source'):
                    run.bind_m3t3(out, reuse_image=True)
            (out/'m3t3-evidence.json').unlink()
            with self.assertRaises(FileNotFoundError):
                run.bind_m3t3(out, reuse_image=True)

    def test_preparation_errors_stop_before_pack_build_or_vm(self):
        with tempfile.TemporaryDirectory() as tmp:
            stage(Path(tmp))
            argv = ['run.py', '--no-build', '--prepare-only', '--out', tmp, '--only', 'm3t3']
            with patch.object(run.sys, 'argv', argv), \
                    patch.object(run, 'bind_m3t3', side_effect=ValueError('stale fixture artifact')), \
                    patch.object(run.subprocess, 'run') as build, \
                    patch.object(run, 'Console') as console, \
                    patch.object(run.Plan, 'pack') as pack, \
                    contextlib.redirect_stderr(io.StringIO()) as errors:
                with self.assertRaises(SystemExit) as error:
                    run.main()
                self.assertEqual(error.exception.code, 2)
                self.assertIn('stale fixture artifact', errors.getvalue())
                pack.assert_not_called()
                build.assert_not_called()
                console.assert_not_called()

    def test_reuse_rejects_replaced_runtime_or_staged_library(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            guest = stage(out)
            library = out/'extra/root/title/system/common/lib/libkernel.sprx'
            library.parent.mkdir(parents=True)
            library.write_bytes(b'authored library')
            with patch.dict(os.environ, ORBDATA=str(out/'missing')):
                bound = run.bind_m3t3(out)
            self.assertEqual(set(bound['binaries']), {'runtime', 'libkernel'})
            for path in (guest/'orbis-xlate', library):
                original = path.read_bytes()
                path.write_bytes(b'replacement authored binary')
                with self.subTest(binary=path.name), self.assertRaisesRegex(ValueError, 'stale runtime/libkernel'):
                    run.bind_m3t3(out, reuse_image=True)
                path.write_bytes(original)
            library.unlink()
            with self.assertRaisesRegex(ValueError, 'stale runtime/libkernel'):
                run.bind_m3t3(out, reuse_image=True)

    def check_prepared_image_reuse(self, prepare_group, reuse_group, bound):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            stage(out)
            plans = []
            make_plan = run.make_plan

            def capture(*args):
                plan = make_plan(*args)
                plans.append(plan)
                return plan

            def stop_before_vm(argv, log, **kwargs):
                log.close()
                raise RuntimeError('host stop before VM')

            base = ['run.py', '--out', tmp, '--no-build']
            prepare_argv = base + ['--prepare-only']
            if prepare_group is not None:
                prepare_argv += ['--only', prepare_group]
            with patch.object(run.sys, 'argv', prepare_argv), \
                    patch.dict(os.environ, M3T3_MANIFEST='', OP_TITLE_REQUIRED='0',
                               ORBDATA=str(out/'missing')), \
                    patch.object(run, 'make_plan', side_effect=capture), \
                    patch.object(run.subprocess, 'run') as build, \
                    patch.object(run, 'Console') as console:
                self.assertEqual(run.main(), 0)
                build.assert_called_once()
                console.assert_not_called()
            master = plans[-1].master
            steps = out/'extra/root/orbis/f3-steps'
            packed = steps.read_text()
            self.assertIn(f'F3-@NONCE@-PLAN-{master.digest}', packed)
            self.assertEqual(any(row[3] == 'm3t3' for row in master.packed_commands), bound)
            evidence_path = out/'m3t3-evidence.json'
            self.assertEqual(evidence_path.exists(), bound)

            argv = base + ['--no-image', '--only', reuse_group]
            with patch.object(run.sys, 'argv', argv), \
                    patch.dict(os.environ, M3T3_MANIFEST='', OP_TITLE_REQUIRED='0'), \
                    patch.object(run, 'make_plan', side_effect=capture), \
                    patch.object(run.Plan, 'pack') as pack, \
                    patch.object(run.subprocess, 'run') as build, \
                    patch.object(obs, 'prepare') as prepare, \
                    patch.object(obs, 'validate_binding', wraps=obs.validate_binding) as validate, \
                    patch.object(run, 'Console', side_effect=stop_before_vm):
                for stale_cache in ((False,) if bound else (False, True)):
                    if stale_cache:
                        # Leftover evidence cannot change the packed plan's binding.
                        evidence_path.write_text('{}')
                    with self.subTest(stale_cache=stale_cache), \
                            self.assertRaisesRegex(RuntimeError, 'host stop before VM'):
                        run.main()
                pack.assert_not_called()
                build.assert_not_called()
                prepare.assert_not_called()
                self.assertEqual(validate.call_count, int(bound))
            self.assertEqual(plans[-1].digest, master.digest)
            self.assertEqual(plans[-1].master.packed_commands, master.packed_commands)
            self.assertTrue(plans[-1].commands)
            self.assertEqual(steps.read_text(), packed)

            if bound:
                failures = ('missing binding', 'stale runtime', 'different plan')
            else:
                failures = ('m3t3 requested', 'missing plan', 'ambiguous plan')
            for failure in failures:
                with self.subTest(failure=failure):
                    evidence = evidence_path.read_bytes()
                    runtime = out/'extra/root/orbis/orbis-xlate'
                    original = runtime.read_bytes()
                    failed_argv = argv
                    expected = 'M3t-3 preparation failed'
                    if failure == 'missing binding':
                        evidence_path.unlink()
                    elif failure == 'stale runtime':
                        runtime.write_bytes(b'replacement authored runtime')
                        expected = 'stale runtime/libkernel'
                    elif failure == 'different plan':
                        steps.write_text(packed.replace(master.digest, 'f'*24))
                        expected = 'recorded packed plan differs'
                    elif failure == 'm3t3 requested':
                        failed_argv = base + ['--no-image', '--only', 'm3t3']
                        expected = 'packed plan has no M3t-3 binding'
                    elif failure == 'missing plan':
                        steps.unlink()
                        expected = 'cannot reuse recorded packed plan'
                    elif failure == 'ambiguous plan':
                        steps.write_text(packed + packed)
                        expected = 'ambiguous packed plan digest'
                    with patch.object(run.sys, 'argv', failed_argv), \
                            patch.dict(os.environ, M3T3_MANIFEST='', OP_TITLE_REQUIRED='0'), \
                            patch.object(run.subprocess, 'run') as build, \
                            patch.object(obs, 'prepare') as prepare, \
                            patch.object(run, 'Console') as console, \
                            contextlib.redirect_stderr(io.StringIO()) as errors:
                        with self.assertRaises(SystemExit) as error:
                            run.main()
                        self.assertEqual(error.exception.code, 2)
                        self.assertIn(expected, errors.getvalue())
                        build.assert_not_called()
                        prepare.assert_not_called()
                        console.assert_not_called()
                    evidence_path.write_bytes(evidence)
                    runtime.write_bytes(original)
                    steps.write_text(packed)

    def test_subset_without_m3t3_prepare_then_reuse_needs_no_binding(self):
        self.check_prepared_image_reuse('events', 'events', bound=False)

    def test_subset_with_m3t3_prepare_then_reuse_validates_binding(self):
        self.check_prepared_image_reuse('m3t3', 'm3t3', bound=True)

    def test_subset_reuses_bound_full_image_master_digest(self):
        self.check_prepared_image_reuse(None, 'events', bound=True)

    def test_external_manifest_validates_and_stages_delta_before_packing(self):
        for tamper in (False, True):
            with self.subTest(tamper=tamper), tempfile.TemporaryDirectory() as tmp:
                source, target = Path(tmp)/'prepared', Path(tmp)/'fresh'
                source_guest = stage(source)
                target_guest = stage(target)
                for out in (source, target):
                    library = out/'extra/root/title/system/common/lib/libkernel.sprx'
                    library.parent.mkdir(parents=True)
                    library.write_bytes(b'authored library stand-in')
                plan = source/'public-plan.json'
                plan.write_text(json.dumps(dict(route='RAW_LIBKERNEL_STUB_NO_PUBLIC_FORK',
                    fork_delta=17, library_sha256=hashlib.sha256(library.read_bytes()).hexdigest())))
                binding = obs.prepare(source, plan)
                if tamper:
                    (source_guest/'m3t3-public.delta').write_text('18\n')
                self.assertFalse((target_guest/'m3t3-public.delta').exists())

                def pack(extra):
                    self.assertEqual((target_guest/'m3t3-public.delta').read_text(), '17\n')
                    self.assertEqual((target_guest/'m3t3-public.delta').stat().st_mode & 0o777, 0o600)
                    obs.validate_binding(target, json.loads(binding.read_text()))

                argv = ['run.py', '--out', str(target), '--no-build', '--prepare-only']
                with patch.object(run.sys, 'argv', argv), \
                        patch.dict(os.environ, M3T3_MANIFEST=str(binding), OP_TITLE_REQUIRED='0'), \
                        patch.object(run.Plan, 'pack', side_effect=pack) as packed, \
                        patch.object(run.subprocess, 'run') as build, \
                        patch.object(run, 'Console') as console, \
                        contextlib.redirect_stderr(io.StringIO()) as errors:
                    if tamper:
                        with self.assertRaises(SystemExit):
                            run.main()
                        self.assertIn('stale private public delta', errors.getvalue())
                        self.assertFalse((target_guest/'m3t3-public.delta').exists())
                        packed.assert_not_called()
                        build.assert_not_called()
                    else:
                        self.assertEqual(run.main(), 0)
                        packed.assert_called_once()
                        build.assert_called_once()
                        self.assertEqual(json.loads((target/'m3t3-evidence.json').read_text()),
                                         json.loads(binding.read_text()))
                    console.assert_not_called()

    def test_private_binding_rejects_repository_before_reading_facts(self):
        with patch.object(run.m3t3_orbdata, 'public_plan') as facts:
            with self.assertRaisesRegex(ValueError, 'outside the repository'):
                run.bind_m3t3(Path(run.REPO)/'private-output')
            facts.assert_not_called()


if __name__ == '__main__':
    unittest.main()
