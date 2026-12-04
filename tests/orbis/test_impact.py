"""Synthetic path selection and stubbed gate execution; no build or VM."""
from contextlib import redirect_stdout
import io
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import impact
import run


class Rules(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rules = impact.load_rules()
        cls.plan = run.make_plan({'self': {'refused': {}}})

    def select(self, *paths):
        return impact.select_paths(paths, self.rules, self.plan)

    def assert_consumers(self, paths, consumers):
        """Check each changed path independently against live runner fixtures."""
        for path in paths:
            with self.subTest(path=path):
                result = self.select(path)
                self.assertFalse(result.full)
                command = impact.gate_command(result)
                selected = run.select_groups(command[4::2], self.plan, [])
                for group, image in consumers.items():
                    with self.subTest(group=group, image=image):
                        self.assertIn(group, self.plan.images[image])
                        self.assertIn(group, selected)

    def test_socket_changes_keep_codec_peer_credentials(self):
        self.assert_consumers(
            ['kernel/sys/compat/sce/sce_socket.c', 'kernel/sys/compat/sce/sce_net.h'],
            {'codec_boot': 'tests/orbis/images/codec_boot.c'})

    def test_dce_changes_keep_codec_scanin(self):
        self.assert_consumers(
            ['kernel/sys/compat/orbis/dev/dce/dce.c',
             'kernel/sys/compat/orbis/dev/dce/dce_exec.c',
             'kernel/sys/compat/orbis/dev/gc/graphics.c',
             'kernel/sys/compat/orbis/dev/gc/graphics.h'],
            {'codec_boot': 'tests/orbis/images/codec_boot.c',
             'gc_boot': 'tests/orbis/images/gc_boot.c'})

    def test_shm_changes_keep_live_syscall_and_page_tail_tests(self):
        self.assert_consumers(
            ['kernel/sys/compat/sce/sce_shm.c'],
            {'freebsd': 'tests/orbis/images/freebsd_files.c',
             'start_syscalls': 'tests/orbis/images/start_syscalls.c',
             'ajm_boot': 'tests/orbis/images/shm_pages.h'})

    def test_registry_changes_keep_startup_errors(self):
        self.assert_consumers(
            ['kernel/sys/compat/sce/sce_regmgr.c', 'kernel/sys/compat/sce/sce_regmgr.h',
             'kernel/sys/compat/sce/sce_regmgr_store.c',
             'kernel/sys/compat/sce/sce_regmgr_policy.h', 'runtime/policies/regmgr.toml'],
            {'start_stubs': 'tests/orbis/images/start_stubs.c'})

    def test_vm_changes_keep_naming_and_mapping_consumers(self):
        self.assert_consumers(
            ['kernel/sys/compat/sce/sce_vm.c', 'kernel/sys/compat/sce/sce_vm_query.c',
             'kernel/sys/compat/sce/sce_vm_query.h'],
            {group: 'tests/orbis/images/' + image + '.c' for group, image in (
                ('mname', 'mname'), ('service_syscalls', 'service_syscalls'),
                ('budget', 'budget'), ('sysctl', 'sysctl_sony'), ('umtx', 'umtx'),
                ('thread_suspend', 'thread_suspend'), ('process_suspend', 'process_suspend'),
                ('freebsd', 'freebsd_files'), ('netcheck', 'netcheck'),
                ('av_devices', 'av_devices'), ('hmd', 'hmd'), ('sshot', 'sshot'),
                ('npdrm', 'npdrm'), ('mbus', 'mbus'), ('hid', 'hid'),
                ('ajm_boot', 'ajm_boot'), ('codec_boot', 'codec_boot'),
                ('devact', 'devact'), ('icc', 'icc'), ('scanin', 'scanin'))})

    def test_dmem_changes_keep_ioctl_dispatch_and_backing_consumers(self):
        self.assert_consumers(
            ['kernel/sys/compat/sce/sce_dmem.c', 'kernel/sys/compat/sce/sce_dmem.h',
             'kernel/sys/compat/sce/sce_dmem_batch.c'],
            {group: 'tests/orbis/images/' + image + '.c' for group, image in (
                ('codec_boot', 'codec_boot'), ('scanin', 'scanin'),
                ('service_syscalls', 'service_syscalls'), ('budget', 'budget'),
                ('sysctl', 'sysctl_sony'), ('netcheck', 'netcheck'), ('net_init', 'net_init'),
                ('av_devices', 'av_devices'), ('devctl', 'devctl'), ('hmd', 'hmd'),
                ('sshot', 'sshot'), ('npdrm', 'npdrm'), ('mbus', 'mbus'), ('hid', 'hid'),
                ('ajm_boot', 'ajm_boot'), ('file_allocate', 'file_allocate'),
                ('audio', 'audio_sink'), ('rng', 'rng'), ('sbl_srv', 'sbl_srv'),
                ('mkfs', 'mkfs'), ('lvd', 'lvd'), ('devact', 'devact'),
                ('icc', 'icc'), ('metadbg', 'metadbg'), ('nmount', 'nmount'), ('vnet', 'vnet'),
                ('modules', 'netcheck_lifetime_native'))})

    def test_event_changes_keep_wait_readiness_and_completion_consumers(self):
        self.assert_consumers(
            ['kernel/sys/compat/sce/sce_event.c', 'kernel/sys/compat/sce/sce_event.h',
             'kernel/sys/compat/sce/sce_evf.c', 'kernel/sys/compat/sce/sce_sema.c'],
            {group: 'tests/orbis/images/' + image + '.c' for group, image in (
                ('thread_suspend', 'thread_suspend'), ('process_suspend', 'process_suspend'),
                ('netcheck', 'netcheck'), ('net_init', 'net_init'),
                ('av_devices', 'av_devices'), ('mbus', 'mbus'),
                ('codec_boot', 'codec_boot'), ('gc_boot', 'gc_boot'))})

    def test_ipmi_changes_keep_suspended_wait_lifecycle(self):
        self.assert_consumers(
            ['kernel/sys/compat/sce/sce_ipmi.c', 'kernel/sys/compat/sce/sce_ipmi.h'],
            {'thread_suspend': 'tests/orbis/images/thread_suspend.c'})

    def test_authinfo_changes_keep_type_flags_and_file_authorization_consumers(self):
        self.assert_consumers(
            ['kernel/sys/compat/sce/sce_authinfo.c', 'kernel/sys/compat/sce/sce_authinfo.h',
             'runtime/policies/authinfo.toml'],
            {group: 'tests/orbis/images/' + image + '.c' for group, image in (
                ('budget', 'budget'), ('launch', 'launch'), ('dmem_share', 'dmem_share'),
                ('process_suspend', 'process_suspend'), ('sysctl', 'sysctl_sony'),
                ('regmgr', 'regmgr'), ('fs_sandbox_type', 'fs_sandbox_type'),
                ('nmount', 'nmount'), ('start_stubs', 'start_stubs'),
                ('dynlib_substitute', 'trophy_substitute'), ('memory', 'pages'),
                ('pages', 'boundaries'), ('dmem', 'dmem'), ('mempool', 'mempool'),
                ('service_syscalls', 'service_syscalls'), ('gc_boot', 'gc_boot'),
                ('codec_boot', 'codec_boot'), ('scanin', 'scanin'), ('hid', 'hid_pad'),
                ('mbus', 'mbus'))} |
            {'dynlib': 'tests/orbis/dynlib/kernel_profile.c'})

    def test_loader_changes_keep_public_library_sandbox_and_lifecycle_consumers(self):
        self.assert_consumers(
            ['kernel/sys/compat/sce/sce_dynlib.c', 'kernel/sys/compat/sce/sce_dynlib_sys.c',
             'kernel/sys/compat/sce/sce_image.c', 'kernel/sys/compat/sce/imgact_sce.c'],
            {'ipmi': 'tests/orbis/images/ipmi_step3.c',
             'app_sandbox': 'tests/orbis/images/app_sandbox.c',
             'dynlib_substitute': 'tests/orbis/images/trophy_substitute.c'} |
            {group: 'tests/orbis/images/' + image + '.c' for group, image in (
                ('dmem', 'dmem'), ('dmem_share', 'dmem_share'), ('budget', 'budget'),
                ('launch', 'launch'), ('evf', 'evf'), ('sema', 'sema'), ('namedobj', 'namedobj'),
                ('thread_suspend', 'thread_suspend'), ('process_suspend', 'process_suspend'),
                ('hid', 'hid_pad'), ('mbus', 'mbus'), ('codec_boot', 'codec_boot'),
                ('gc_boot', 'gc_boot'), ('scanin', 'scanin'))})

    def test_every_rule_and_canary_group_exists(self):
        impact.validate_rules(self.rules, self.plan)
        for rule in self.rules['rule']:
            for group in rule.get('groups', []):
                self.assertIn(group, self.plan.groups, rule['name'])
        for canary in self.rules['guest_canary']:
            for group in canary['when']:
                self.assertIn(group, self.plan.groups, canary['name'])
            self.assertTrue(run.select_groups(canary['selectors'], self.plan, []))
        # Also validate every configured host module/class without running it.
        hosts = {host for section in ('rule', 'host_canary') for row in self.rules[section]
                 for host in row.get('hosts', [])}
        loader = unittest.TestLoader()
        for host in hosts:
            if host.startswith('test_'):
                self.assertGreater(loader.loadTestsFromName(host).countTestCases(), 0, host)
        self.assertEqual(loader.errors, [])

    def test_docs_only_and_empty_diff_do_not_run_a_guest(self):
        for paths in ((), ('README.md',), ('docs/architecture/12-tests.md', 'docs/diagram.svg'),
                      ('graphics/pm4/README.md', 'kernel/NOTES.md')):
            with self.subTest(paths=paths):
                result = self.select(*paths)
                self.assertFalse(result.full)
                self.assertEqual(result.groups, set())
                self.assertIsNone(impact.gate_command(result))
                self.assertNotIn('graphics', result.hosts)

    def test_tests_markdown_is_not_treated_as_docs_only(self):
        self.assertTrue(self.select('tests/orbis/README.md').full)

    def test_unknown_path_selects_full_even_with_known_paths(self):
        for unknown in ('new/file.c', 'tools/check.sh', 'kernel/sys/compat/sce/sce.h',
                        'runtime/new-service/main.c', 'tests/orbis/impact.toml'):
            with self.subTest(unknown=unknown):
                result = self.select('docs/note.md', 'graphics/pm4/src/lib.rs', unknown)
                self.assertTrue(result.full)
                self.assertEqual(result.groups, self.plan.groups)
                self.assertEqual(impact.gate_command(result)[-1], 'all')
                self.assertTrue(any(repr(unknown) in r and 'UNKNOWN' in r for r in result.reasons))

    def test_graphics_selects_boot_guest_groups_and_graphics_host_checks(self):
        for path in ('graphics/gcn/src/lib.rs', 'graphics/runtime/src/main.rs',
                     'kernel/sys/dev/virtio/opgpu/opgpu.c',
                     'kernel/sys/compat/orbis/dev/gc/gc_exec.c'):
            with self.subTest(path=path):
                result = self.select(path)
                self.assertFalse(result.full)
                self.assertEqual(result.groups, {'setup', 'gc_boot', 'codec_boot'})
                self.assertIn('graphics', result.hosts)
                self.assertIn('test_opgpu_events', result.hosts)
                self.assertNotIn('orbis', result.hosts)

    def test_subsystems_and_multiple_paths_are_unioned(self):
        result = self.select('kernel/sys/compat/sce/sce_rng.c', 'runtime/policies/regmgr.toml')
        self.assertEqual(result.groups, {'setup', 'rng', 'regmgr', 'start_stubs'})
        self.assertIn('orbis', result.hosts)
        self.assertEqual(len([r for r in result.reasons if ' -> ' in r]), 2)

    def test_canaries_are_always_added_and_deduplicated(self):
        expected = {h for row in self.rules['host_canary'] for h in row['hosts']}
        for paths in ((), ('docs/note.md',), ('graphics/pm4/src/lib.rs',), ('unknown',)):
            self.assertTrue(expected <= self.select(*paths).hosts)
        result = self.select('runtime/policies/dynlib-substitute.def')
        self.assertIn('experiments', result.groups)
        self.assertTrue(any('guest canary loader baseline' in r for r in result.reasons))
        self.assertEqual(self.select('graphics/x', 'graphics/x').groups,
                         {'setup', 'gc_boot', 'codec_boot'})

    def test_quick_rules_and_canaries_exclude_translation_checks(self):
        forbidden = {'xlate', 'm3t2', 'm3t3'}
        for rule in self.rules['rule']:
            self.assertFalse(forbidden.intersection(rule.get('groups', [])), rule['name'])
            # Check dependency closure too, using a representative matching path.
            if rule.get('groups'):
                selected = run.select_groups(rule['groups'], self.plan, [])
                self.assertFalse(forbidden.intersection(selected), rule['name'])
        for canary in self.rules['guest_canary']:
            self.assertFalse(forbidden.intersection(canary['when']), canary['name'])
            selected = run.select_groups(canary['selectors'], self.plan, [])
            self.assertFalse(forbidden.intersection(selected), canary['name'])

    def test_translation_changes_run_host_checks_without_full_fallback(self):
        for path in ('runtime/orbis-xlate/xlate/src/lib.rs',
                     'kernel/sys/compat/sce/sce_xi.c',
                     'kernel/sys/compat/sce/sce_xi.h'):
            with self.subTest(path=path):
                result = self.select(path)
                self.assertFalse(result.full)
                self.assertEqual(result.groups, set())
                self.assertIsNone(impact.gate_command(result))
                self.assertIn('orbis', result.hosts)
                commands = impact.host_commands(result.hosts)
                self.assertTrue(any('-m' in cmd and 'discover' in cmd
                                    for _, cmd in commands))
        mixed = self.select('runtime/orbis-xlate/xlate/src/lib.rs',
                            'kernel/sys/compat/sce/sce_rng.c')
        self.assertEqual(mixed.groups, {'setup', 'rng'})
        self.assertTrue(self.select('runtime/orbis-xlate/xlate/src/lib.rs', 'unknown').full)

    def test_translation_notice_printed_once_even_for_mixed_or_full_changes(self):
        notice = 'quick: translator differential checks run only in the full gate'
        for extra in ([], ['kernel/sys/compat/sce/sce_rng.c'], ['unknown']):
            for paths in (['runtime/orbis-xlate/xlate/src/lib.rs'],
                          ['kernel/sys/compat/sce/sce_xi.c'],
                          ['runtime/orbis-xlate/README.md', 'kernel/sys/compat/sce/sce_xi.h']):
                with self.subTest(paths=paths, extra=extra):
                    output = io.StringIO()
                    with patch.object(impact, 'changed_paths', return_value=paths + extra), \
                            patch.object(impact, 'execute') as execute, redirect_stdout(output):
                        self.assertEqual(impact.main(['--dry-run']), 0)
                    execute.assert_not_called()
                    self.assertEqual(output.getvalue().splitlines().count(notice), 1)

    def test_trace_canary_keeps_existing_selector_dependency_closure(self):
        net = self.select('kernel/sys/compat/sce/sce_net.c')
        chosen = run.select_groups(sorted(net.groups), self.plan, [])
        self.assertTrue({'setup', 'netcheck', 'modules', 'syscalls'} <= chosen)

    def test_matching_is_case_sensitive_first_match_with_exclusion(self):
        self.assertTrue(self.select('Graphics/a.rs').full)
        self.assertEqual(self.select('graphics/README.md').groups, set())
        self.assertTrue(self.select('tests/a.md').full)

    def test_git_collects_branch_staged_unstaged_and_untracked_paths_without_renames(self):
        outputs = [b'abc123\n', b'old/name.c\0graphics/new name.rs\0',
                   b'old/name.c\0docs/staged.md\0', b'docs/unstaged.md\0', b'new\nfile\0']
        with patch.object(impact.subprocess, 'check_output', side_effect=outputs) as git:
            self.assertEqual(impact.changed_paths(Path('/repo'), 'base'),
                             ['docs/staged.md', 'docs/unstaged.md', 'graphics/new name.rs',
                              'new\nfile', 'old/name.c'])
        args = [call.args[0] for call in git.call_args_list]
        self.assertIn('base^{commit}', args[0])
        self.assertIn('abc123...HEAD', args[1])
        self.assertIn('HEAD', args[2])
        self.assertIn('--cached', args[2])
        self.assertNotIn('--cached', args[3])
        self.assertTrue(all('--no-renames' in args[n] and '-z' in args[n] for n in (1, 2, 3)))
        self.assertIn('--exclude-standard', args[4])

    def test_stale_rules_fail_before_execution(self):
        rules = dict(self.rules, rule=[dict(name='stale', paths=['*'], groups=['gone'])])
        with self.assertRaisesRegex(ValueError, 'unknown groups'):
            impact.validate_rules(rules, self.plan)

    def test_bad_base_stops_before_any_checks(self):
        with patch.object(impact.subprocess, 'check_output',
                          side_effect=subprocess.CalledProcessError(128, ['git'])), \
                patch.object(impact, 'execute') as execute, redirect_stdout(io.StringIO()), \
                patch('sys.stderr', new_callable=io.StringIO), self.assertRaises(SystemExit) as error:
            impact.main(['--base', 'missing'])
        self.assertEqual(error.exception.code, 2)
        execute.assert_not_called()

    def test_dry_run_explains_selection_without_executing_checks(self):
        output = io.StringIO()
        with patch.object(impact, 'changed_paths', return_value=['graphics/pm4/src/lib.rs']), \
                patch.object(impact, 'execute') as execute, redirect_stdout(output):
            self.assertEqual(impact.main(['--dry-run']), 0)
        execute.assert_not_called()
        self.assertIn('graphics and opgpu', output.getvalue())
        self.assertIn('codec_boot, gc_boot, setup', output.getvalue())
        self.assertIn('tools/check.sh all remains the merge gate', output.getvalue())

    def test_host_commands_use_host_suites_and_skip_replay_prototype(self):
        commands = impact.host_commands(self.select('graphics/pm4/src/lib.rs').hosts)
        cargo = [(str(d), c) for d, c in commands if c[0] == 'cargo']
        self.assertIn(str(impact.REPO / 'graphics/runtime'), {d for d, _ in cargo})
        self.assertIn(str(impact.REPO / 'graphics/transport/vhost'), {d for d, _ in cargo})
        self.assertTrue(all('tools/replay' not in d and '--offline' in c for d, c in cargo))
        self.assertFalse(any('build.sh' in ' '.join(c) for _, c in commands))


class Execution(unittest.TestCase):
    def test_shell_dispatch_forwards_args_before_pins_locks_or_builds(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            (repo / 'tools').mkdir()
            (repo / 'tests/orbis').mkdir(parents=True)
            shell = repo / 'tools/check.sh'
            shell.write_text((impact.REPO / 'tools/check.sh').read_text())
            # There are deliberately no pins or build scripts in the fixture.
            (repo / 'tests/orbis/impact.py').write_text(
                'import sys\nprint(repr(sys.argv[1:]))\nsys.exit(5)\n')
            result = subprocess.run(['sh', str(shell), 'quick', '--base', 'a branch', '--dry-run'],
                                    capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 5, result.stdout + result.stderr)
            self.assertIn(repr(['--base', 'a branch', '--dry-run']), result.stdout)

    def test_docs_success_is_partial_and_host_failure_stops_gate(self):
        result = impact.Impact(False, set(), set(), [])
        for override, status in (('0', 5), ('1', 4)):
            with self.subTest(override=override), \
                    patch.object(impact.subprocess, 'run', return_value=subprocess.CompletedProcess([], 0)), \
                    patch.dict('os.environ', {'OP_PIN_OVERRIDE': override}), redirect_stdout(io.StringIO()):
                self.assertEqual(impact.execute(result, [(Path('/repo'), ['host'])], None), status)
        with patch.object(impact.subprocess, 'run', return_value=subprocess.CompletedProcess([], 1)), \
                patch.object(impact.os, 'execvpe') as gate:
            self.assertEqual(impact.execute(result, [(Path('/repo'), ['host'])], ['all']), 1)
        gate.assert_not_called()

    def test_full_and_partial_commands_delegate_with_original_arguments(self):
        for full in (False, True):
            result = impact.Impact(full, {'setup', 'rng'}, set(), [])
            command = impact.gate_command(result)
            with patch.object(impact.os, 'chdir'), patch.object(impact.os, 'execvpe') as gate, \
                    redirect_stdout(io.StringIO()):
                impact.execute(result, [], command)
            self.assertEqual(gate.call_args.args[1], command)
            self.assertEqual(command[2], 'all' if full else 'orbis')
            if not full:
                self.assertEqual(command[3:], ['--only', 'rng', '--only', 'setup'])


if __name__ == '__main__':
    unittest.main()
