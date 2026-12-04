"""Execute build.sh and its real state driver using authored tool/build stubs.

Run: python3 -B tests/tools/test_world_state.py
No board access, firmware, real FreeBSD build/source write or repository Git write.
"""
import fcntl
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

import test_arm64_tooling as legacy


REPO = Path(__file__).resolve().parents[2]
MAKE = r'''
import json, os, signal, sys
from pathlib import Path
args = dict(x.split('=', 1) for x in sys.argv[1:] if '=' in x and not x.startswith('--'))
options = ['INIT_ALL=' + os.getenv('INIT_ALL', 'none'),
           'TARGET=' + args['TARGET'], 'TARGET_ARCH=' + args['TARGET_ARCH'],
           'WITH_CCACHE_BUILD=1' if '-DWITH_CCACHE_BUILD' in sys.argv else 'WITHOUT_CCACHE_BUILD=1',
           'WITH_REPRODUCIBLE_BUILD=1' if '-DWITH_REPRODUCIBLE_BUILD' in sys.argv else 'WITHOUT_REPRODUCIBLE_BUILD=1',
           'WITH_MAN=1' if os.getenv('MOCK_MAN') else 'WITHOUT_MAN=1']
if os.getenv('WITH_DEBUG_FILES'):
    options.append('WITH_DEBUG_FILES=1')
if os.getenv('WITHOUT_DEPEND_CLEANUP'):
    options.append('WITHOUT_DEPEND_CLEANUP=1')
options.sort()
if '-V' in sys.argv:
    print('\n'.join('OP_SRC_OPT=' + row for row in options))
    print('OP_MK_CLEAN=' + ('yes' if '--clean' in sys.argv and not os.getenv('WITHOUT_CLEAN') else 'no'))
    print('OP_MK_DEPEND_CLEANUP=' + ('no' if os.getenv('WITHOUT_DEPEND_CLEANUP') else 'yes'))
    sys.exit(0)
target = sys.argv[-1]
with open(os.environ['CALLS'], 'a') as log:
    log.write(json.dumps({'target': target, 'args': sys.argv[1:],
        'cache': {k: os.getenv(k) for k in ('CCACHE_DIR', 'CCACHE_BASEDIR', 'CCACHE_COMPILERCHECK')}}) + '\n')
if os.getenv('FAIL_TARGET') == target:
    sys.exit(7)
if os.getenv('INTERRUPT_TARGET') == target:
    os.kill(os.getpid(), signal.SIGTERM)
if target == 'buildworld' and not os.getenv('NO_ARTIFACTS'):
    obj = Path(os.environ['MAKEOBJDIRPREFIX'] + str(Path(__file__).resolve().parents[2])) / (args['TARGET'] + '.' + args['TARGET_ARCH'])
    for name in ('lib/libc/libc.a', 'tmp/legacy/usr/sbin/makefs'):
        path = obj/name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text('authored artifact')
    (obj/'.clean_build_epoch').write_bytes((Path(__file__).resolve().parents[2]/'.clean_build_epoch').read_bytes())
    (obj/'.src_opts').write_text('\n'.join(options) + '\n')
'''


class WorldState(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix='op-world-test-')
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name).resolve()
        self.repo = self.root/'repo'
        for name in ('tools/build/build.sh', 'tools/build/world-state.py', 'tools/build/build_inputs.py'):
            path = self.repo/name
            path.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(REPO/name, path)
        contracts = self.repo/'tools/contracts'
        contracts.mkdir()
        (contracts/'regmgr.py').write_text('pass\n')
        (self.repo/'tools/pins').write_text('''FREEBSD_COMMIT=mock
pin_check() { return 0; }
source_date_epoch() { export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-123}; }
freebsd_prepare() { return 0; }
freebsd_patches() { echo one; }
module_check() { return 0; }
''')
        self.patch = self.repo/'tools/build/patches/one.patch'
        self.patch.parent.mkdir()
        self.patch.write_text('authored patch v1')
        self.src = self.root/'src'
        self.make = self.src/'tools/build/make.py'
        self.make.parent.mkdir(parents=True)
        self.make.write_text(MAKE)
        cleanup_fixture = Path(os.environ.get('OP_TEST_DEPEND_CLEANUP',
                                              REPO/'tests/tools/fixtures/depend-cleanup.sh'))
        shutil.copyfile(cleanup_fixture,
                        self.src/'tools/build/depend-cleanup.sh')
        (self.src/'.clean_build_epoch').write_text('# authored epoch\n123\n')
        self.bin = self.root/'bin'
        self.bin.mkdir()
        scripts = {'git': '#!/bin/sh\ncase "$*" in *rev-parse*) echo "${MOCK_COMMIT:-abc}";; *diff*) printf %s "${MOCK_DIFF:-}";; esac\n',
                   'uname': '#!/bin/sh\necho Linux\n',
                   'nproc': '#!/bin/sh\necho 12\n',
                   'cc': '#!/bin/sh\necho "host compiler v1"\n',
                   'clang': '#!/bin/sh\necho "clang v1"\n',
                   'clang++': '#!/bin/sh\necho "clang++ v1"\n',
                   'clang-cpp': '#!/bin/sh\necho "clang-cpp v1"\n',
                   'ld.lld': '#!/bin/sh\necho "lld v1"\n'}
        for name, content in scripts.items():
            self.executable(name, content)
        (self.bin/'python3').symlink_to(sys.executable)
        self.calls = self.root/'calls'
        self.env = dict(PATH=str(self.bin) + ':/usr/bin:/bin', HOME=str(self.root),
                        FREEBSD_SRC=str(self.src), MAKEOBJDIRPREFIX=str(self.root/'obj'),
                        LLVM_BINDIR=str(self.bin), CALLS=str(self.calls),
                        CC=str(self.bin/'cc'), CXX=str(self.bin/'cc'), CPP=str(self.bin/'cc'),
                        SRCCONF='/dev/null', __MAKE_CONF='/dev/null', SRC_ENV_CONF='/dev/null')

    def executable(self, name, content):
        path = self.bin/name
        path.write_text(content)
        path.chmod(0o755)

    def objtop(self, arch='amd64'):
        return Path(self.env['MAKEOBJDIRPREFIX'] + self.env['FREEBSD_SRC']) / (
            'arm64.aarch64' if arch == 'arm64' else 'amd64.amd64')

    def stamp(self, arch='amd64'):
        return self.objtop(arch)/'.op-world.json'

    def build(self, target='all', arch='amd64', ok=True, allow_cold=False, **env):
        self.calls.write_text('')
        result = subprocess.run(['sh', str(self.repo/'tools/build/build.sh'), '--arch', arch, target,
                                 *(['--allow-cold'] if allow_cold else [])],
                                env=self.env | env, text=True, capture_output=True, timeout=15)
        if ok:
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        else:
            self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        self.steps = [json.loads(row) for row in self.calls.read_text().splitlines()]
        return result.stdout + result.stderr

    def targets(self):
        return [s['target'] for s in self.steps]

    def seed(self, **env):
        self.build(OP_ALLOW_COLD='1', **env)
        self.assertTrue(self.stamp(env.get('arch', 'amd64')).is_file())

    def test_cold_refuses_with_name_cost_and_exact_obj_path(self):
        text = self.build(ok=False)
        for value in ('OP_COLD_WORLD', '75 minutes', str(self.src), str(self.objtop()), 'OP_ALLOW_COLD=1'):
            self.assertIn(value, text)
        self.assertEqual(self.targets(), [])
        self.assertFalse(self.stamp().exists())

    def test_successful_world_is_skipped_but_incremental_kernel_runs(self):
        self.seed()
        before = self.stamp().stat().st_mtime_ns
        self.assertEqual(self.targets(), ['buildworld', 'buildkernel'])
        text = self.build()
        self.assertIn('skip buildworld', text)
        self.assertEqual(self.targets(), ['buildkernel'])
        self.assertEqual(self.stamp().stat().st_mtime_ns, before)
        self.build('world')
        self.assertEqual(self.targets(), [])

    def test_preflight_has_no_build_side_effects_and_requires_consent(self):
        self.build('preflight', ok=False)
        self.build('preflight', OP_ALLOW_COLD='1')
        self.assertFalse(self.stamp().exists())
        self.assertFalse(self.objtop().exists())
        self.assertEqual(self.targets(), [])
        self.seed()
        self.build('preflight')
        self.assertEqual(self.targets(), [])

    def test_graphics_module_and_kernel_sources_do_not_invalidate_world(self):
        self.seed()
        for name in ('graphics/runtime/main.rs', 'kernel/sys/compat/orbis/orbis_misc.c',
                     'kernel/sys/compat/sce/sce_vm.c', 'kernel/sys/compat/prospero/prospero_sysvec.c',
                     'kernel/conf/OPENPROSPERO'):
            path = self.repo/name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text('authored source change')
        self.build(JOBS='2', LOCAL_MODULES='orbis')
        self.assertEqual(self.targets(), ['buildkernel'])

    def test_commit_or_patch_change_runs_incrementally_without_consent(self):
        self.seed()
        self.assertIn('world preflight: incremental', self.build('preflight', MOCK_COMMIT='def'))
        self.build(MOCK_COMMIT='def')
        self.assertEqual(self.targets(), ['buildworld', 'buildkernel'])
        self.patch.write_text('same name, changed content')
        self.build(MOCK_COMMIT='def')
        self.assertEqual(self.targets(), ['buildworld', 'buildkernel'])

    def test_stamp_has_only_commit_patch_hashes_options_and_completion(self):
        self.seed()
        stamp = json.loads(self.stamp().read_text())
        self.assertEqual(set(stamp), {'inputs', 'complete'})
        self.assertIs(stamp['complete'], True)
        self.assertEqual(set(stamp['inputs']), {'commit', 'patches', 'options'})
        # Driver/formula/compiler/host changes cannot turn an existing world cold.
        for name in ('build.sh', 'world-state.py', 'build_inputs.py'):
            with (self.repo/'tools/build'/name).open('a') as stream:
                stream.write('\n# changed formula\n')
        self.executable('clang', '#!/bin/sh\necho "clang v2"\n')
        self.build()
        self.assertEqual(self.targets(), ['buildkernel'])

    def test_added_option_is_cold_and_names_exact_freebsd_reason_and_option(self):
        self.seed()
        text = self.build('preflight', ok=False, WITH_DEBUG_FILES='yes')
        self.assertIn('cold: Cleaning - build options have changed', text)
        self.assertIn('+WITH_DEBUG_FILES=1', text)
        self.assertEqual(self.targets(), [])
        self.build(WITH_DEBUG_FILES='yes', allow_cold=True)
        self.assertEqual(self.targets(), ['buildworld', 'buildkernel'])

    def test_ignored_option_change_is_incremental_then_reusable(self):
        self.seed()
        self.assertIn('world preflight: incremental', self.build('preflight', MOCK_MAN='1'))
        self.assertEqual(self.targets(), [])
        self.build(MOCK_MAN='1')
        self.assertEqual(self.targets(), ['buildworld', 'buildkernel'])
        self.assertIn('world preflight: reuse', self.build('preflight', MOCK_MAN='1'))
        # Filter the cached list as well: filter updates alone must not clean.
        with (self.objtop()/'.src_opts').open('a') as stream:
            stream.write('WITH_LLVM_BINUTILS=1\nWITH_STAGING_TEST=1\n')
        self.assertIn('world preflight: reuse', self.build('preflight', MOCK_MAN='1'))

    def test_missing_corrupt_or_uncompleted_stamp_or_artifact_is_incremental(self):
        for mode in ('missing', 'corrupt', 'incomplete', 'artifact'):
            self.seed()
            if mode == 'missing':
                self.stamp().unlink()
            elif mode == 'corrupt':
                self.stamp().write_text('{')
            elif mode == 'incomplete':
                data = json.loads(self.stamp().read_text())
                data['complete'] = False
                self.stamp().write_text(json.dumps(data))
            else:
                (self.objtop()/'lib/libc/libc.a').unlink()
            text = self.build('preflight')
            self.assertIn('world preflight: incremental', text)
            self.assertNotIn('OP_COLD_WORLD', text)
            self.assertEqual(self.targets(), [])
            self.build()
            self.assertEqual(self.targets(), ['buildworld', 'buildkernel'])

    def test_old_format_stamps_are_readable_or_incremental_never_cold(self):
        for schema in (1, 2):
            self.seed()
            data = json.loads(self.stamp().read_text())
            data.pop('complete')
            data['inputs'].update(schema=schema, helper='old-formula', tools={'XCC': 'old'})
            data['cleanup'] = {'old': 'cleanup hashes'}
            self.stamp().write_text(json.dumps(data))
            self.assertIn('world preflight: reuse', self.build('preflight'))
            # Old inputs that differ, or pre-option-list stamps, need only an
            # incremental world when FreeBSD's saved markers still match.
            for key, value in (('commit', 'older'), ('options', None)):
                changed = json.loads(json.dumps(data))
                changed['inputs'][key] = value
                self.stamp().write_text(json.dumps(changed))
                self.assertIn('world preflight: incremental', self.build('preflight'))

    def test_failed_or_interrupted_world_invalidates_old_stamp_then_incremental(self):
        for env in ({'FAIL_TARGET': 'buildworld'}, {'INTERRUPT_TARGET': 'buildworld'}):
            self.seed()
            self.build(ok=False, MOCK_COMMIT='def', **env)
            self.assertFalse(self.stamp().exists())
            self.assertEqual(self.targets(), ['buildworld'])
            self.build(MOCK_COMMIT='def')
            self.assertEqual(self.targets(), ['buildworld', 'buildkernel'])

    def test_success_without_artifacts_and_input_changed_during_build_do_not_stamp(self):
        self.assertIn('OP_WORLD_INCOMPLETE', self.build(ok=False, OP_ALLOW_COLD='1', NO_ARTIFACTS='1'))
        self.assertFalse(self.stamp().exists())
        self.make.write_text(MAKE + '\nPath(os.environ["MUTATE_PATCH"]).write_text("changed during build")\n')
        self.assertIn('OP_WORLD_INPUT_CHANGED', self.build(ok=False, OP_ALLOW_COLD='1', MUTATE_PATCH=str(self.patch)))
        self.assertFalse(self.stamp().exists())

    def test_explicit_clean_needs_consent_but_pin_override_alone_does_not(self):
        self.seed()
        self.assertIn('OP_COLD_WORLD', self.build(ok=False, CLEAN='1'))
        self.assertEqual(self.targets(), [])
        self.build(OP_PIN_OVERRIDE='1', MOCK_DIFF='unverified edit')
        self.assertEqual(self.targets(), ['buildworld', 'buildkernel'])
        self.assertFalse(self.stamp().exists())
        self.assertIn('world preflight: incremental', self.build('preflight'))

    def test_evaluated_cleanup_controls_match_makefile_branches(self):
        self.seed()
        (self.objtop()/'.src_opts').unlink()
        text = self.build('preflight', WITHOUT_DEPEND_CLEANUP='yes')
        self.assertIn('world preflight: incremental', text)
        self.assertEqual(self.targets(), [])
        self.seed()
        # --clean does not override an explicit WITHOUT_CLEAN in make's inputs.
        self.assertIn('world preflight: reuse', self.build('preflight', CLEAN='1', WITHOUT_CLEAN='yes'))

    def test_only_function_block_is_evaluated(self):
        self.seed()
        path = self.src/'tools/build/depend-cleanup.sh'
        path.write_text('echo untrusted-preamble; exit 99\n' + path.read_text() +
                        '\necho untrusted-tail; exit 99\n')
        text = self.build('preflight')
        self.assertIn('world preflight: reuse', text)
        self.assertNotIn('untrusted-', text)

    def test_source_path_and_architecture_never_borrow_another_world(self):
        self.seed()
        self.build(arch='arm64', ok=False)
        self.assertEqual(self.targets(), [])
        self.build(arch='arm64', OP_ALLOW_COLD='1')
        self.assertTrue(self.stamp('arm64').exists())
        self.build(arch='arm64')
        self.assertEqual(self.targets(), ['buildkernel'])
        relocated = self.root/'src-relocated'
        shutil.copytree(self.src, relocated)
        self.env['FREEBSD_SRC'] = str(relocated)
        self.assertIn('OP_COLD_WORLD', self.build(ok=False))
        self.assertEqual(self.targets(), [])

    def test_kernel_only_uses_native_dependencies_and_toolchain_invalidates_world(self):
        self.build('kernel')
        self.assertEqual(self.targets(), ['buildkernel'])
        self.seed()
        self.build('kernel-toolchain')
        self.assertEqual(self.targets(), ['kernel-toolchain'])
        self.assertFalse(self.stamp().exists())

    def test_concurrent_build_fails_immediately(self):
        self.seed()
        for path in (self.objtop().parent/'.op-build-amd64.amd64.lock',
                     self.objtop()/'.op-build.lock'):
            with path.open('a') as lock:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                self.assertIn('OP_BUILD_BUSY', self.build(ok=False))
            self.assertEqual(self.targets(), [])

    def test_ccache_opt_in_persistent_dir_and_base_dir_passed_to_make(self):
        self.seed()
        self.assertIn('-DWITHOUT_CCACHE_BUILD', self.steps[0]['args'])
        self.executable('ccache', '#!/bin/sh\necho "ccache mock"\n')
        self.assertIn('OP_COLD_WORLD', self.build(ok=False, OP_CCACHE='1'))
        self.assertEqual(self.targets(), [])
        self.build(OP_CCACHE='1', OP_ALLOW_COLD='1')
        self.assertEqual(self.targets(), ['buildworld', 'buildkernel'])
        step = self.steps[0]
        self.assertIn('-DWITH_CCACHE_BUILD', step['args'])
        self.assertIn('CCACHE_BIN=' + str(self.bin/'ccache'), step['args'])
        self.assertEqual(step['cache']['CCACHE_DIR'], str(self.root/'.cache/openprospero/ccache'))
        self.assertEqual(step['cache']['CCACHE_BASEDIR'], str(self.src.parent))
        self.assertEqual(step['cache']['CCACHE_COMPILERCHECK'], 'content')
        self.build(OP_CCACHE='1')
        self.assertEqual(self.targets(), ['buildkernel'])
        self.assertIn('OP_COLD_WORLD', self.build(ok=False))
        self.assertEqual(self.targets(), [])
        self.assertIn('outside MAKEOBJDIRPREFIX', self.build(ok=False, OP_CCACHE='1', CCACHE_DIR=str(self.root/'obj/cache')))
        (self.bin/'ccache').unlink()
        self.assertIn('OP_CCACHE_MISSING', self.build(ok=False, OP_CCACHE='1'))

    def test_group_option_and_epoch_checks_follow_freebsd(self):
        self.seed()
        self.assertIn('Cleaning - build options have changed', self.build(ok=False, INIT_ALL='zero'))
        self.assertEqual(self.targets(), [])
        self.build(OP_ALLOW_COLD='1', INIT_ALL='zero')
        self.build(INIT_ALL='zero')
        self.assertEqual(self.targets(), ['buildkernel'])
        (self.src/'.clean_build_epoch').write_text('100\n# comment\n456\n# trailing comment\n')
        text = self.build('preflight', ok=False, INIT_ALL='zero')
        self.assertIn('cold: Cleaning - src epoch: 456, objdir epoch: 123', text)
        self.assertEqual(self.targets(), [])
        # Hash/format changes alone do not matter; FreeBSD uses the last positive integer.
        (self.src/'.clean_build_epoch').write_text('100\n123\n0\n# comment\n')
        self.assertIn('world preflight: reuse', self.build('preflight', INIT_ALL='zero'))

    def test_missing_saved_options_or_epoch_is_cold_without_mutating_markers(self):
        for name, reason in (('.src_opts', 'Cleaning - build options have changed'),
                             ('.clean_build_epoch', 'Cleaning - src epoch: 123, objdir epoch: unknown')):
            self.seed()
            (self.objtop()/name).unlink()
            before = {p.name: p.read_bytes() for p in self.objtop().iterdir() if p.is_file()}
            text = self.build('preflight', ok=False)
            self.assertIn('cold: ' + reason, text)
            if name == '.src_opts':
                self.assertIn('# ' + str(self.objtop()/name), text)
            self.build('preflight', allow_cold=True)
            after = {p.name: p.read_bytes() for p in self.objtop().iterdir() if p.is_file()}
            self.assertEqual(before, after)
            self.assertEqual(self.targets(), [])

    def test_malformed_source_epoch_fails_closed_even_with_permission(self):
        self.seed()
        (self.src/'.clean_build_epoch').write_text('# no positive epoch\n')
        text = self.build(ok=False, OP_ALLOW_COLD='1')
        self.assertIn('Malformed .clean_build_epoch', text)
        self.assertEqual(self.targets(), [])

    def test_upstream_structure_change_fails_closed(self):
        self.seed()
        (self.src/'tools/build/depend-cleanup.sh').write_text('echo should-not-run\n')
        self.build(ok=False, OP_ALLOW_COLD='1')
        self.assertEqual(self.targets(), [])

    def test_option_query_failure_never_authorizes_a_build(self):
        self.seed()
        self.make.write_text("import sys\nif '-V' in sys.argv: sys.exit(1)\n" + MAKE)
        self.build(ok=False)
        self.assertEqual(self.targets(), [])

    def test_relocated_source_keeps_compiler_cache_but_requires_world_consent(self):
        self.executable('ccache', '#!/bin/sh\necho "ccache mock"\n')
        self.seed(OP_CCACHE='1')
        cache = self.steps[0]['cache']
        relocated = self.root/'src-relocated'
        shutil.copytree(self.src, relocated)
        self.env['FREEBSD_SRC'] = str(relocated)
        self.assertIn('OP_COLD_WORLD', self.build(ok=False, OP_CCACHE='1'))
        self.build(OP_ALLOW_COLD='1', OP_CCACHE='1')
        self.assertEqual(self.targets(), ['buildworld', 'buildkernel'])
        self.assertEqual(self.steps[0]['cache'], cache)

    def test_macos_finds_homebrew_lld_in_separate_package(self):
        llvm, lld = self.root/'llvm/bin', self.root/'lld/bin'
        llvm.mkdir(parents=True)
        lld.mkdir(parents=True)
        for name in ('clang', 'clang++', 'clang-cpp'):
            (llvm/name).symlink_to(self.bin/name)
        (lld/'ld.lld').symlink_to(self.bin/'ld.lld')
        self.executable('uname', '#!/bin/sh\necho Darwin\n')
        self.executable('sysctl', '#!/bin/sh\necho 12\n')
        self.executable('brew', '#!/bin/sh\ncase "$2" in llvm@21) echo "$HOME/llvm";; lld@21) echo "$HOME/lld";; *) exit 1;; esac\n')
        self.seed()
        self.build()
        self.assertEqual(self.targets(), ['buildkernel'])


@unittest.skipUnless(shutil.which('bmake'), 'bmake is not installed')
class MakeOptionQuery(unittest.TestCase):
    def test_query_matches_freebsd_extract_src_opts_variable_expression(self):
        spec = importlib.util.spec_from_file_location('build_inputs', REPO/'tools/build/build_inputs.py')
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        with tempfile.TemporaryDirectory(prefix='op-options-test-') as name:
            src = Path(name)
            (src/'Makefile.inc1').write_text(
                # FreeBSD share/mk/sys.mk enables expansion for bare -V expressions.
                '.MAKE.EXPAND_VARIABLES = yes\n'
                'SRC_OPT_LIST = WITH_MAN=1 WITHOUT_CCACHE_BUILD=1 INIT_ALL=none TARGET=amd64\n'
                'MK_CLEAN = no\nMK_DEPEND_CLEANUP = yes\n')
            bmake = shutil.which('bmake')
            options, controls = module.source_options(src, 'amd64', [bmake, '-r'], cleanup=True)
            expected = subprocess.check_output(
                [bmake, '-r', '-C', str(src), '-f', str(src/'Makefile.inc1'),
                 '-V', 'SRC_OPT_LIST:O:ts\n'], text=True).splitlines()
            self.assertEqual(options, expected)
            self.assertEqual(controls, {'CLEAN': 'no', 'DEPEND_CLEANUP': 'yes'})


class ImageTimings(unittest.TestCase):
    def setUp(self):
        # Reuse the legacy authored filesystem/tool stubs, with the real image
        # script, without inheriting its historical architecture assertions.
        self.fixture = legacy.ToolingTests()
        self.fixture.setUp()
        self.addCleanup(self.fixture.doCleanups)

    def test_reports_install_assembly_and_conversion_phases_on_both_arches(self):
        for arch in ('amd64', 'arm64'):
            with self.subTest(arch=arch):
                result = self.fixture.run_script(legacy.SCRIPTS[1], '--arch', arch)
                for phase in ('installworld', 'installkernel', 'distribution',
                              'configuration/extra', 'makefs', 'mkimg', 'qcow2-convert'):
                    self.assertIn(f'==> image {phase} done in ', result.stdout)
                if arch == 'arm64':
                    self.assertIn('==> image efi-makefs done in ', result.stdout)

    def test_failed_image_phase_never_reports_success_or_runs_later_phases(self):
        result = self.fixture.run_script(legacy.SCRIPTS[1], ok=False, MOCK_IMAGE_FAIL='1')
        self.assertNotIn('image makefs done', result.stdout)
        self.assertNotIn('image done in', result.stdout)
        self.assertEqual(self.fixture.calls_to('mkimg'), [])
        self.assertEqual(self.fixture.calls_to('qemu-img'), [])


if __name__ == '__main__':
    unittest.main()
