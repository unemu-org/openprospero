"""Title package requirements; authored fixtures contain no SDK material."""
import importlib.util
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


VERIFY = Path(__file__).resolve().parents[1] / 'titles/menu_title/verify.py'
spec = importlib.util.spec_from_file_location('menu_title_verify', VERIFY)
verify = importlib.util.module_from_spec(spec)
spec.loader.exec_module(verify)
adapter = sys.modules['package_adapter']
PASSCODE = '0123456789abcdef' * 2


class Keystone(unittest.TestCase):
    adapter = adapter
    verify = verify
    stage_env = 'S28_STAGE_ONLY'

    def test_generator_is_deterministic_and_passcode_dependent(self):
        generated = self.adapter.generate_keystone(PASSCODE)
        self.assertEqual(len(generated), 96)
        self.assertEqual(generated[:32], b'keystone\x02\x00\x01\x00' + bytes(20))
        self.assertEqual(generated[32:].hex(),
                         '49b884a5aef486b19d18e58e173524fa6e4c9db54f7ad3ad4f3c7b9387ee7b3d'
                         '4a725e773b7c75c65d08fbd3cabbd981efd6a68db76f1c5fbd5fe4d292f249af')
        self.assertEqual(generated, self.adapter.generate_keystone(PASSCODE))
        changed = self.adapter.generate_keystone('A' + PASSCODE[1:])
        self.assertNotEqual(generated[32:64], changed[32:64])
        self.assertNotEqual(generated[64:], changed[64:])

    def test_invalid_passcodes_are_refused(self):
        for passcode in ('', 'a' * 31, 'a' * 33, '\u00e9' * 32):
            with self.subTest(passcode=passcode), self.assertRaises(ValueError):
                self.adapter.generate_keystone(passcode)

    def test_title_requires_exactly_0x60_regular_bytes(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'keystone'
            with self.assertRaisesRegex(ValueError, 'keystone'):
                self.verify.check_keystone(path, PASSCODE)
            for size in (0, 0x5f, 0x61):
                path.write_bytes(bytes(range(size)))
                with self.assertRaisesRegex(ValueError, '0x60'):
                    self.verify.check_keystone(path, PASSCODE)
            path.unlink()
            path.mkdir()
            with self.assertRaisesRegex(ValueError, 'regular'):
                self.verify.check_keystone(path, PASSCODE)
            path.rmdir()
            target = Path(tmp) / 'target'
            path.symlink_to(target)
            for exists in (False, True):
                if exists:
                    target.write_bytes(self.adapter.generate_keystone(PASSCODE))
                with self.assertRaisesRegex(ValueError, 'regular'):
                    self.verify.check_keystone(path, PASSCODE)

    def test_verifier_rejects_other_96_byte_keystones_and_wrong_passcodes(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'keystone'
            generated = self.adapter.generate_keystone(PASSCODE)
            path.write_bytes(generated)
            self.verify.check_keystone(path, PASSCODE)
            with self.assertRaisesRegex(ValueError, 'OpenProspero'):
                self.verify.check_keystone(path, 'A' * 32)
            # Arbitrary and modified files stand in for foreign generators;
            # no external keystone or secret is used in these fixtures.
            for data in (bytes(range(96)), generated[:32] + bytes(64),
                         generated[:-1] + bytes([generated[-1] ^ 1])):
                path.write_bytes(data)
                with self.assertRaisesRegex(ValueError, 'OpenProspero'):
                    self.verify.check_keystone(path, PASSCODE)

    def test_gp4_must_supply_the_passcode(self):
        with tempfile.TemporaryDirectory() as tmp:
            gp4 = Path(tmp) / 'pkg.gp4'
            for xml in ('<psproject/>', '<psproject><volume><package/></volume></psproject>'):
                gp4.write_text(xml)
                with self.assertRaisesRegex(ValueError, 'passcode'):
                    self.adapter.read_gp4_passcode(gp4)

    def test_adapted_recipe_only_stages_even_without_stage_only_flag(self):
        # The upstream tail is discarded, so no flag can enable signing.
        with tempfile.TemporaryDirectory(prefix='menu stage ') as tmp:
            root = Path(tmp)
            kit = root / 'kit/scripts/ps4'
            kit.mkdir(parents=True)
            (kit / 'make-pkg.sh').write_text('''#!/usr/bin/env bash
set -euo pipefail
mkdir -p "$STAGE/sce_sys"
echo authored-eboot > "$STAGE/eboot.bin"
sfo_set() { echo "$*" >> "$STAGE/sfo-calls"; }
gp4_patch_rootdir() { :; }
GP4_FILES=(eboot.bin sce_sys/param.sfo)
EXTRA_DIRS=()
# create-gp4 records orig_path verbatim, so it must run with the stage as cwd.
echo signing-tail-must-never-run >&2
exit 99
''')
            create_gp4 = root / 'create-gp4'
            create_gp4.write_text('''#!/bin/sh
set -eu
printf '<psproject><volume><package passcode="%s"/></volume><files img_no="0"/></psproject>\\n' "$TEST_PASSCODE" > pkg.gp4
''')
            create_gp4.chmod(0o755)
            out = root / 'adapted tools'
            subprocess.run([sys.executable, '-B', self.adapter.__file__, '--kit',
                            str(root / 'kit'), '--out', str(out)], check=True)
            script = out / 'make-pkg.sh'
            recipe = script.read_text()
            self.assertNotIn('signing-tail-must-never-run', recipe)
            self.assertIn('sfo_set DISP_LOCATION_1 Integer 4 0', recipe)
            bash = shutil.which('bash')
            for passcode in (PASSCODE, 'A' * 32):
                for stage_only in ('1', '0', None):
                    with self.subTest(passcode=passcode, stage_only=stage_only):
                        stage = root / (passcode + str(stage_only))
                        env = dict(os.environ, STAGE=str(stage), CREATE_GP4=str(create_gp4),
                                   CONTENT_ID='authored', TEST_PASSCODE=passcode)
                        env.pop(self.stage_env, None)
                        if stage_only is not None:
                            env[self.stage_env] = stage_only
                        subprocess.run([bash, str(script)], check=True, capture_output=True, env=env)
                        staged_passcode = self.adapter.read_gp4_passcode(stage / 'pkg.gp4')
                        self.assertEqual(staged_passcode, passcode)
                        files = self.adapter.ET.parse(stage / 'pkg.gp4').find('./files')
                        self.assertEqual(files.attrib, {'img_no': '0'})
                        self.assertEqual(list(files), [])
                        self.verify.check_keystone(stage / 'sce_sys/keystone', staged_passcode)
                        self.assertTrue(os.access(stage / 'eboot.bin', os.X_OK))
                        self.assertEqual((stage / 'sfo-calls').read_text(),
                                         'DISP_LOCATION_1 Integer 4 0\nDISP_LOCATION_2 Integer 4 0\n')
                        self.assertEqual(list(stage.rglob('*.pkg')), [])

    def test_upstream_boundary_change_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            kit = Path(tmp) / 'kit/scripts/ps4'
            kit.mkdir(parents=True)
            anchor = '# create-gp4 records orig_path verbatim, so it must run with the stage as cwd.'
            for recipe in ('#!/bin/sh\nexit 99\n', anchor * 2):
                (kit / 'make-pkg.sh').write_text(recipe)
                with self.assertRaisesRegex(ValueError, 'ADR-016'):
                    self.adapter.stage_recipe(Path(tmp) / 'kit')
