"""Offline ADR-015 title installs and baseline lifecycle; no S24/firmware boots."""
import argparse
import base64
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import syscore_explore as s24


spec = importlib.util.spec_from_file_location(
    'menu_title_package_adapter', Path(__file__).resolve().parents[1] / 'titles/menu_title/package_adapter.py')
adapter = importlib.util.module_from_spec(spec)
spec.loader.exec_module(adapter)
KEYSTONE = adapter.generate_keystone('0123456789abcdef' * 2)


def sfo(title='TMPS10054'):
    # Authored PSF fixture: an unrelated integer precedes TITLE_ID in the index.
    keys = b'ATTRIBUTE\0TITLE_ID\0'
    values = struct.pack('<I', 0) + title.encode() + b'\0'
    return (struct.pack('<4s4I', b'\0PSF', 0x101, 52, 52 + len(keys), 2) +
            struct.pack('<HHIII', 0, 0x404, 4, 4, 0) +
            struct.pack('<HHIII', 10, 0x204, 10, 10, 4) + keys + values)


def package(root, title='TMPS10054'):
    (root / 'sce_sys').mkdir(parents=True)
    (root / 'sce_sys/param.sfo').write_bytes(sfo(title))
    (root / 'sce_sys/icon0.png').write_bytes(b'authored icon fixture')
    (root / 'eboot.bin').write_bytes(b'authored application fixture')
    (root / 'sce_module/nested').mkdir(parents=True)
    (root / 'sce_module/nested/own.prx').write_bytes(b'authored module fixture')
    (root / 'sce_sys/extra').write_text('excluded')
    (root / 'app.pkg').write_text('excluded')
    (root / 'pkg.gp4').write_text('excluded')
    return root


def args(root, **kwargs):
    return argparse.Namespace(**(dict(out=str(root), label='test', launch='mini',
                                      baseline=None, save_baseline=None,
                                      title_app=None, baseline_marker=None) | kwargs))


def providers(root):
    root.mkdir()
    records = []
    for name in s24.RETAIL_NAMES:
        path = root / (name + '.img')
        with path.open('wb') as stream:
            stream.truncate(1024 * 1024)
        records.append(dict(name=name, file=path.name, serial='op-' + name, bytes=path.stat().st_size))
    (root / 'manifest.json').write_text(json.dumps(records))


class TitleApps(unittest.TestCase):
    @unittest.skipUnless(shutil.which('hdiutil'), 'macOS ISO builder unavailable')
    def test_guest_iso_preserves_package_case_and_contents(self):
        # Read the actual Joliet directory records, independently of the host
        # filesystem's case sensitivity. Plain ISO9660 (the kick2 regression)
        # has no supplementary descriptor and loses mixed-case PRX names.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app = package(root / 'app')
            payload = b'authored mixed-case module fixture'
            (app / 'sce_module/libSceFios2.prx').write_bytes(payload)
            (app / 'sce_module/libc.prx').write_bytes(b'authored libc fixture')
            (app / 'sce_sys/keystone').write_bytes(KEYSTONE)
            titles = s24.title_apps([app])
            staged = root / 'iso'
            s24.stage_title_apps(titles, staged)
            image = root / 'guest.iso'
            s24.make_guest_iso(staged, image)
            data = image.read_bytes()
            descriptors = [data[i:i+2048] for i in range(16*2048, len(data), 2048)]
            joliet = next((d for d in descriptors if d[:7] == b'\x02CD001\x01'
                           and d[88:91] in (b'%/@', b'%/C', b'%/E')), None)
            self.assertIsNotNone(joliet, 'guest cd9660 requires case-preserving Joliet')

            def extent(record):
                start, size = struct.unpack_from('<I', record, 2)[0], struct.unpack_from('<I', record, 10)[0]
                return data[start*2048:start*2048+size]

            files = {}

            def walk(record, prefix=''):
                directory, pos = extent(record), 0
                while pos < len(directory):
                    size = directory[pos]
                    if not size:
                        pos = (pos // 2048 + 1) * 2048
                        continue
                    entry = directory[pos:pos+size]
                    pos += size
                    name = entry[33:33+entry[32]]
                    if name in (b'\0', b'\x01'):
                        continue
                    path = prefix + name.decode('utf-16-be')
                    if entry[25] & 2:
                        walk(entry, path + '/')
                    else:
                        files[path] = extent(entry)

            walk(joliet[156:156+joliet[156]])
            expected = {p.relative_to(staged).as_posix(): p.read_bytes()
                        for p in staged.rglob('*') if p.is_file()}
            self.assertEqual(files, expected)
            self.assertEqual(files['title-apps/TMPS10054/sce_module/libSceFios2.prx'], payload)
            self.assertEqual(files['title-apps/TMPS10054/sce_sys/keystone'], KEYSTONE)

    def test_sfo_identity_and_only_package_files_are_staged(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app = package(root / 'wrong-directory-name')
            (app / 'sce_sys/keystone').write_bytes(KEYSTONE)
            app2 = package(root / 'other', 'TMPS10055')
            titles = s24.storage_config(args(root, title_app=[app, app2]))
            iso = root / 'iso'
            self.assertEqual(s24.stage_title_apps(titles, iso), 'TMPS10054 TMPS10055')
            payload = iso / 'title-apps/TMPS10054'
            self.assertEqual({p.relative_to(payload).as_posix() for p in payload.rglob('*') if p.is_file()},
                             {'eboot.bin', 'sce_module/nested/own.prx',
                              'sce_sys/param.sfo', 'sce_sys/icon0.png', 'sce_sys/keystone'})
            self.assertFalse((iso / 'title-apps/TMPS10055/sce_sys/keystone').exists())
            for path in payload.rglob('*'):
                if path.is_file():
                    self.assertEqual(path.read_bytes(), (app / path.relative_to(payload)).read_bytes())
            with self.assertRaisesRegex(ValueError, 'duplicate'):
                s24.title_apps([app, app])

    def test_missing_metadata_and_unsafe_nodes_are_refused(self):
        for name in ('sce_sys/param.sfo', 'sce_sys/icon0.png', 'eboot.bin'):
            with tempfile.TemporaryDirectory() as tmp:
                app = package(Path(tmp))
                (app / name).unlink()
                with self.assertRaisesRegex(ValueError, re.escape(name)):
                    s24.title_apps([app])
        for name in ('sce_sys', 'sce_module', 'sce_module/nested/own.prx', 'eboot.bin', 'sce_sys/keystone'):
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                app = package(root / 'app')
                (app / 'sce_sys/keystone').write_bytes(KEYSTONE)
                path = app / name
                moved = root / 'external'
                path.rename(moved)
                path.symlink_to(moved)
                with self.assertRaises(ValueError):
                    s24.title_apps([app])

    def test_keystone_directory_and_dangling_link_are_refused(self):
        for kind in ('directory','dangling_link','fifo'):
            with self.subTest(kind=kind), tempfile.TemporaryDirectory() as tmp:
                app = package(Path(tmp))
                path = app / 'sce_sys/keystone'
                if kind == 'directory':
                    path.mkdir()
                elif kind == 'dangling_link':
                    path.symlink_to(app / 'missing')
                else:
                    os.mkfifo(path)
                with self.assertRaisesRegex(ValueError, 'keystone'):
                    s24.title_apps([app])

    def test_malformed_sfo_tables_and_title_are_refused(self):
        valid = sfo()
        variants = [b'', valid[:19], b'BAD!' + valid[4:], sfo('../badxxx'),
                    valid[:12] + struct.pack('<I', len(valid) + 1) + valid[16:],
                    valid[:16] + struct.pack('<I', 10000) + valid[20:],
                    valid[:36] + struct.pack('<H', 0xffff) + valid[38:],
                    valid[:38] + struct.pack('<H', 0x404) + valid[40:],
                    valid[:44] + struct.pack('<I', 0xffffffff) + valid[48:],
                    valid.replace(b'TITLE_ID', b'OTHER_ID')]
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp, 'param.sfo')
            for data in variants:
                with self.subTest(data=data):
                    path.write_bytes(data)
                    with self.assertRaisesRegex(ValueError, 'param.sfo'):
                        s24.sfo_title_id(path)

    def test_guest_mount_copy_modes_and_unmount_on_error(self):
        script = Path(s24.REPO, 'tools/build/retail-storage-guest.sh').read_text()
        block = script[script.index('# ADR-015 amendment 2026-10-31:'):script.index('devfs rule -s 100 add path iccnvs4')]
        prelude = r'''
set -eu
mktemp() { mkdir "$TITLE_MOUNT"; echo "$TITLE_MOUNT"; }
mount() { echo "MOUNT $*"; }
umount() {
    echo "UMOUNT $*"
    if [ -d "$1/app" ]; then command cp -Rf "$1/app" "$SAVED"; rm -rf "$1/app"; fi
}
'''
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app = package(root / 'title-apps/TMPS10054')
            (app / 'sce_sys/keystone').write_bytes(KEYSTONE)
            # Execute the exact prison0 block with filesystem mounts simulated.
            hook = root / 'retail-storage.sh'
            hook.write_text(prelude + block)
            for missing in (False, True):
                if missing:
                    (root / 'title-apps/TMPS10054/sce_sys/icon0.png').unlink()
                saved = root / ('saved-error' if missing else 'saved')
                result = subprocess.run(['sh', str(hook)], capture_output=True, text=True,
                                        env=dict(os.environ, TITLE_APPS='TMPS10054',
                                                 TITLE_MOUNT=str(root / 'mount'), SAVED=str(saved)))
                self.assertEqual(result.returncode == 0, not missing, result.stderr)
                self.assertIn('MOUNT -t ufs -o rw /dev/label/da0x5.crypt', result.stdout)
                self.assertEqual(result.stdout.count('UMOUNT '), 1)
                self.assertFalse((root / 'mount').exists())
                if missing:
                    self.assertIn('missing title TMPS10054/sce_sys/icon0.png', result.stderr)
                else:
                    self.assertEqual((saved / 'TMPS10054/eboot.bin').stat().st_mode & 0o777, 0o755)
                    self.assertEqual((saved / 'TMPS10054/sce_sys/param.sfo').read_bytes(), sfo())
                    self.assertEqual((saved / 'TMPS10054/sce_sys/keystone').read_bytes(), KEYSTONE)
        guest = Path(s24.HERE, 'syscore_guest.sh').read_text()
        self.assertLess(guest.index('sh /mnt/retail-storage.sh'), guest.index('jexec -d $W sony $PROG'))

    def test_shared_mountpoint_preparation_copies_no_app_files(self):
        script = Path(s24.REPO, 'tools/build/retail-storage-guest.sh').read_text()
        block = script[script.index('# ADR-015 amendment 2026-10-31:'):script.index('devfs rule -s 100 add path iccnvs4')]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            mount = root / 'mount'
            mount.mkdir()
            hook = root / 'retail-storage.sh'
            hook.write_text('''set -eu
mktemp() { echo "$TITLE_MOUNT"; }
mount() { echo "MOUNT $*"; }
umount() { echo "UMOUNT $*"; }
rmdir() { :; }
cp() { echo 'unexpected copy' >&2; exit 99; }
chmod() { echo 'unexpected chmod' >&2; exit 99; }
''' + block)
            env = dict(os.environ, TITLE_APPS='', DEV_TITLE_DIRS='CUSA11302', TITLE_MOUNT=str(mount))
            result = subprocess.run(['sh', str(hook)], capture_output=True, text=True, env=env)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(list((mount / 'app/CUSA11302').iterdir()), [])
            self.assertIn('empty dev mountpoint', result.stdout)
            self.assertEqual(result.stdout.count('UMOUNT '), 1)
            # Reusing an existing provider ID must never hide firmware.
            result = subprocess.run(['sh', str(hook)], capture_output=True, text=True, env=env)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('firmware apps must not be overwritten', result.stderr)

    def test_binary_database_transport_and_full_listings(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            data = b'authored database fixture\0\xff\r\n' * 100
            text = ('=== app_db_base64 ===\n' + base64.encodebytes(data).decode() +
                    '=== app_db_journal_base64 ===\n' + base64.encodebytes(data[::-1]).decode())
            sections = s24.result_sections(text)
            s24.export_app_databases(sections, directory)
            self.assertEqual((directory / 'app.db').read_bytes(), data)
            self.assertEqual((directory / 'app.db-journal').read_bytes(), data[::-1])
            self.assertFalse(sections)
            s24.export_app_databases({}, directory)  # Missing DB/journal are normal on early runs.
            with self.assertRaisesRegex(ValueError, 'app.db export'):
                s24.export_app_databases({'app_db_base64': 'invalid?'}, directory)
        guest = Path(s24.HERE, 'syscore_guest.sh').read_text()
        export = guest[guest.index('# Export stable directory-install evidence'):guest.index('# Export only after cleanup')]
        self.assertNotIn('head -40', export)
        for path in ('/system_ex/app', '/user/app', '/user/appmeta', '/system_data/priv/mms'):
            self.assertIn(path, export)
        self.assertLess(guest.index('# End bounded teardown.'), guest.index('# Export stable directory-install evidence'))
        self.assertIn('find "$J$d" -ls 2>&1 | head -40', guest)

    def test_guest_refuses_existing_firmware_title_and_dangling_link(self):
        script = Path(s24.REPO, 'tools/build/retail-storage-guest.sh').read_text()
        block = script[script.index('# ADR-015 amendment 2026-10-31:'):script.index('devfs rule -s 100 add path iccnvs4')]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            package(root / 'title-apps/NPXS20001', 'NPXS20001')
            hook = root / 'retail-storage.sh'
            hook.write_text('''set -eu
mktemp() { echo "$TITLE_MOUNT"; }
mount() { echo "MOUNT $*"; }
umount() { echo "UMOUNT $*"; }
rmdir() { :; }
''' + block)
            mount = root / 'mount'
            (mount / 'app/NPXS20001').mkdir(parents=True)
            firmware = mount / 'app/NPXS20001/eboot.bin'
            firmware.write_bytes(b'authored firmware app')
            for dangling in (False, True):
                if dangling:
                    shutil.rmtree(firmware.parent)
                    firmware.parent.symlink_to(mount / 'absent')
                result = subprocess.run(['sh', str(hook)], capture_output=True, text=True,
                                        env=dict(os.environ, TITLE_APPS='NPXS20001', TITLE_MOUNT=str(mount)))
                self.assertNotEqual(result.returncode, 0)
                self.assertIn('firmware apps must not be overwritten', result.stderr)
                self.assertEqual(result.stdout.count('UMOUNT '), 1)
                if not dangling:
                    self.assertEqual(firmware.read_bytes(), b'authored firmware app')

    def test_guest_exports_all_entries_and_optional_binary_journal(self):
        guest = Path(s24.HERE, 'syscore_guest.sh').read_text()
        block = guest[guest.index('# Export stable directory-install evidence'):guest.index('# Export only after cleanup')]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ('system_ex/app', 'user/app', 'user/appmeta', 'system_data/priv/mms'):
                directory = root / name
                directory.mkdir(parents=True)
                for index in range(60):
                    (directory / f'entry-{index:03}').touch()
            db = root / 'system_data/priv/mms/app.db'
            db.write_bytes(b'authored db\0\xff\r\n')
            journal = db.with_name('app.db-journal')
            journal.write_bytes(b'authored journal\0\xff')
            # Emulate only FreeBSD's encoder on hosts without b64encode.
            prelude = 'DEV=0; dev_failed=0\nb64encode() { "' + s24.sys.executable + '" -c "import base64,sys; sys.stdout.buffer.write(base64.encodebytes(sys.stdin.buffer.read()))"; }\n'
            for present in (True, False):
                if not present:
                    journal.unlink()
                result = subprocess.run(['sh', '-c', prelude + block], capture_output=True, text=True,
                                        env=dict(os.environ, J=str(root)), check=True)
                sections = s24.result_sections(result.stdout)
                for name in ('system-ex-app', 'user-app', 'user-appmeta', 'mms'):
                    self.assertIn('entry-059', sections[name])
                    self.assertEqual(sections[name].count('entry-'), 60)
                saved = root / ('with-journal' if present else 'without-journal')
                saved.mkdir()
                s24.export_app_databases(sections, saved)
                self.assertEqual((saved / 'app.db').read_bytes(), db.read_bytes())
                self.assertEqual((saved / 'app.db-journal').exists(), present)


class BaselineOptions(unittest.TestCase):
    def test_refusals_and_defaults(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self.assertEqual(s24.storage_config(args(root)), {})
            bad = [dict(launch='direct', title_app=[root]),
                   dict(launch='direct', baseline=root),
                   dict(launch='direct', save_baseline=root / 'new'),
                   dict(save_baseline=root), dict(baseline_marker='home'),
                   dict(save_baseline=root / 'new', baseline_marker=''),
                   dict(save_baseline=root / 'new', baseline_marker='a\nb'),
                   dict(save_baseline=root / 'runs/test/child'),
                   dict(baseline=root / 'runs/test')]
            for values in bad:
                with self.subTest(values=values), self.assertRaises(ValueError):
                    s24.storage_config(args(root, **values))
            app = package(root / 'app')
            self.assertIn('TMPS10054', s24.storage_config(args(root, baseline=root / 'baseline', title_app=[app])))

    def test_cli_options_and_refusals(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app = package(root / 'app')
            app2 = package(root / 'second', 'TMPS10055')
            argv = ['syscore_explore.py', '--out', tmp, 'run', '--label', 'test',
                    '--title-app', str(app), '--title-app', str(app2),
                    '--save-baseline', str(root / 'baseline'), '--baseline-marker', 'chosen home marker']
            with patch.object(s24.sys, 'argv', argv), patch.object(s24, 'run', return_value=0) as run:
                self.assertEqual(s24.main(), 0)
                parsed = run.call_args.args[0]
                self.assertEqual(parsed.title_app, [app, app2])
                self.assertEqual(parsed.save_baseline, root / 'baseline')
                self.assertEqual(parsed.baseline_marker, 'chosen home marker')
            with patch.object(s24.sys, 'argv', argv + ['--baseline', str(root / 'baseline')]), \
                    patch.object(s24, 'run', return_value=0) as run:
                self.assertEqual(s24.main(), 0)
                self.assertEqual(run.call_args.args[0].title_app, [app, app2])
            plain = ['syscore_explore.py', '--out', tmp, 'run', '--label', 'test']
            for flags in ([], ['--baseline', str(root / 'baseline')]):
                with patch.object(s24.sys, 'argv', plain + flags), patch.object(s24, 'run', return_value=0) as run:
                    self.assertEqual(s24.main(), 0)
                    parsed = run.call_args.args[0]
                    self.assertIsNone(parsed.title_app)
                    self.assertIsNone(parsed.save_baseline)
                    self.assertIsNone(parsed.baseline_marker)
                    self.assertEqual(parsed.baseline, root / 'baseline' if flags else None)


@unittest.skipUnless(shutil.which('qemu-img') and shutil.which('qemu-io'), 'qemu-img/qemu-io unavailable')
class BaselineImages(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name).resolve()
        self.retail = self.root / 'retail'
        providers(self.retail)
        self.run = self.root / 'runs/source'
        self.run.mkdir(parents=True)
        self.image = self.root / 'image/root.qcow2'
        self.image.parent.mkdir()
        (self.image.parent / 'source.txt').write_text('authored-source-id\n')
        (self.run / 'terminal.txt').write_text('[] W/PSM.UI : ** NOTICE: ' + s24.HOME_MARKER + '\n')
        self.destination = self.root / 'baseline'

    def save(self, **kwargs):
        s24.save_baseline(self.destination, self.run, self.image, self.root / 'firmware',
                          kwargs.pop('marker', s24.HOME_MARKER),
                          **(dict(status='ok', shutdown=True) | kwargs))

    def test_complete_overlay_save_restore_lifecycle_and_immutable_inputs(self):
        clean = s24.retail_drives(self.retail)
        self.assertEqual(sum('snapshot=on' in arg for arg in clean), 10)
        before = {p.name: hashlib.sha256(p.read_bytes()).digest() for p in self.retail.glob('*.img')}
        drives = s24.retail_drives(self.retail, overlays=self.run / 'retail-overlays')
        self.assertEqual(sum('snapshot=off' in arg for arg in drives), len(s24.WRITABLE_NAMES))
        self.assertEqual(sum('snapshot=on' in arg for arg in drives), 3)
        state = {'da0x9.crypt.qcow2': '0x39', 'da0x13.crypt.qcow2': '0x42'}
        for name, pattern in state.items():
            subprocess.run(['qemu-io', '-f', 'qcow2', '-c', f'write -P {pattern} 0 512',
                            str(self.run / 'retail-overlays' / name)], check=True, capture_output=True)
        user = self.run / 'retail-overlays/da0x13.crypt.qcow2'
        self.save()
        manifest = json.loads((self.destination / 'manifest.json').read_text())
        self.assertEqual(manifest['source_run'], str(self.run))
        self.assertEqual(manifest['image_source'], 'authored-source-id\n')
        self.assertEqual(manifest['firmware'], str(self.root / 'firmware'))
        self.assertTrue(manifest['date'])
        baseline = s24.load_baseline(self.destination)
        self.assertNotIn('da0x5.crypt', baseline)
        self.assertFalse((self.destination / 'da0x5.crypt.qcow2').exists())
        with self.assertRaisesRegex(ValueError, 'excluding system_ex'):
            s24.retail_drives(self.retail, overlays=self.root / 'invalid-overlays',
                              baseline=baseline | {'da0x5.crypt': (self.retail / 'da0x5.crypt.img', 1024 * 1024)})
        self.assertFalse((self.root / 'invalid-overlays').exists())
        hashes = {path: hashlib.sha256(path.read_bytes()).digest() for path, _ in baseline.values()}
        with self.assertRaisesRegex(ValueError, 'requires private'):
            s24.retail_drives(self.retail, baseline=baseline)
        with self.assertRaisesRegex(ValueError, 'overlay already exists'):
            s24.retail_drives(self.retail, overlays=self.destination, baseline=baseline)
        alias = self.root / 'baseline-alias'
        alias.symlink_to(self.destination, target_is_directory=True)
        with self.assertRaisesRegex(ValueError, 'overlay already exists'):
            s24.retail_drives(self.retail, overlays=alias, baseline=baseline)
        overlays = self.root / 'second-run'
        s24.retail_drives(self.retail, overlays=overlays, baseline=baseline)
        self.assertFalse((overlays / 'da0x5.crypt.qcow2').exists())
        for name, pattern in state.items():
            restored = overlays / name
            info = json.loads(subprocess.run(['qemu-img', 'info', '--output=json', str(restored)],
                                            check=True, capture_output=True, text=True).stdout)
            self.assertEqual(Path(info['full-backing-filename']), baseline[name[:-6]][0])
            subprocess.run(['qemu-io', '-f', 'qcow2', '-c', f'read -P {pattern} 0 512', str(restored)],
                           check=True, capture_output=True)
            subprocess.run(['qemu-io', '-f', 'qcow2', '-c', 'write -P 0x55 0 512', str(restored)],
                           check=True, capture_output=True)
        for path, digest in hashes.items():
            self.assertEqual(hashlib.sha256(path.read_bytes()).digest(), digest)
        for name, digest in before.items():
            self.assertEqual(hashlib.sha256((self.retail / name).read_bytes()).digest(), digest)
        # Resumption needs no fresh empty writable providers.
        for name in s24.WRITABLE_NAMES:
            (self.retail / (name + '.img')).unlink()
        s24.retail_drives(self.retail, overlays=self.root / 'third-run', baseline=baseline)
        for name, pattern in state.items():
            subprocess.run(['qemu-io', '-f', 'qcow2', '-c', f'read -P {pattern} 0 512',
                            str(self.root / 'third-run' / name)], check=True, capture_output=True)
        # Saved images are independent of source run overlays and empty providers.
        shutil.rmtree(self.run / 'retail-overlays')
        shutil.rmtree(self.retail)
        subprocess.run(['qemu-io', '-f', 'qcow2', '-c', 'read -P 0x42 0 512',
                        str(self.destination / user.name)], check=True, capture_output=True)

    def test_run_wires_titles_exports_baseline_and_shutdown_refusal_without_booting(self):
        firmware = self.root / 'firmware'
        firmware.mkdir()
        for name in ('mini-syscore.elf', 'SceSysAvControl.elf'):
            (firmware / name).write_bytes(b'authored launch fixture')
        self.image.touch()
        app = package(self.root / 'package')
        real_run = subprocess.run
        transcript = ('=== terminal ===\n' + s24.HOME_MARKER + '\n'
                      '=== teardown ===\nteardown-left=0\nteardown-status=0\n'
                      '=== app_db_base64 ===\n' + base64.b64encode(b'authored db').decode() +
                      '\n=== trace ===\n=== end ===\n')

        def offline_command(command, **kwargs):
            if command[0] in ('hdiutil', 'xorriso'):
                return subprocess.CompletedProcess(command, 0)
            self.assertEqual(command[0], 'qemu-img')
            return real_run(command, **kwargs)

        cases = [('seed', ['--title-app', str(app), '--save-baseline', str(self.destination)], True),
                 ('resume', ['--baseline', str(self.destination), '--title-app', str(app)], True),
                 ('unclean', ['--save-baseline', str(self.root / 'rejected')], False),
                 ('default', [], True)]
        for label, options, shutdown in cases:
            argv = ['syscore_explore.py', '--out', str(self.root), 'run', '--label', label,
                    '--firmware', str(firmware), '--image', str(self.image),
                    '--retail-dir', str(self.retail)] + options
            with patch.object(s24.sys, 'argv', argv), patch.object(s24, 'run', return_value=0) as run:
                s24.main()
                parsed = run.call_args.args[0]
            with patch.object(s24, 'Console') as console, patch.object(s24, 'Channel') as channel, \
                    patch.object(s24, 'Lock'), patch.object(s24, 'wait_free'), \
                    patch.object(s24.subprocess, 'run', side_effect=offline_command), \
                    patch('builtins.print'):
                channel.return_value.buf = transcript.encode()
                console.return_value.expect.return_value = re.search(rb'S24-GUEST-EXIT=(\d+)', b'S24-GUEST-EXIT=0')
                console.return_value.elapsed.return_value = 1
                if not shutdown:
                    console.return_value.wait_exit.side_effect = TimeoutError('simulated shutdown timeout')
                self.assertEqual(s24.run(parsed), 0 if shutdown else 1)
                self.assertEqual(console.call_args.kwargs['env']['PERSIST'], '0')
                command = console.call_args.args[0]
                self.assertEqual(sum('snapshot=off' in arg for arg in command),
                                 len(s24.WRITABLE_NAMES) if options else 0)
            run_dir = self.root / 'runs' / label
            self.assertEqual((run_dir / 'app.db').read_bytes(), b'authored db')
            config = (run_dir / 'iso/s24.conf').read_text()
            if label in ('seed', 'resume'):
                self.assertIn('TITLE_APPS=TMPS10054', config)
                self.assertTrue((run_dir / 'iso/title-apps/TMPS10054/eboot.bin').exists())
                self.assertTrue(self.destination.is_dir())
            else:
                self.assertNotIn('TITLE_APPS=', config)
            if not shutdown:
                self.assertFalse((self.root / 'rejected').exists())
                self.assertIn('clean guest shutdown', (run_dir / 'status.txt').read_text())

    def test_refuse_missing_marker_failed_run_unclean_shutdown_and_existing_destination(self):
        (self.run / 'terminal.txt').unlink()
        with self.assertRaisesRegex(ValueError, 'marker'):
            self.save()
        (self.run / 'terminal.txt').write_text(s24.HOME_MARKER)
        for kwargs in (dict(marker='never seen'), dict(status='failed'), dict(shutdown=False)):
            with self.subTest(kwargs=kwargs), self.assertRaisesRegex(ValueError, 'refused'):
                self.save(**kwargs)
            self.assertFalse(self.destination.exists())
        (self.run / 'terminal.txt').write_text('LoadSync : TopMenuBG : Scene\n')
        with self.assertRaisesRegex(ValueError, 'marker'):
            self.save()
        (self.run / 'terminal.txt').write_text('custom home\n')
        s24.retail_drives(self.retail, overlays=self.run / 'retail-overlays')
        self.save(marker='custom home')
        with self.assertRaisesRegex(ValueError, 'existing'):
            self.save(marker='custom home')

    def test_partial_or_invalid_baselines_never_publish(self):
        with self.assertRaises(subprocess.CalledProcessError):
            self.save()  # No provider overlays were created.
        self.assertFalse(self.destination.exists())
        s24.retail_drives(self.retail, overlays=self.run / 'retail-overlays')
        self.save()
        path = self.destination / 'manifest.json'
        manifest = json.loads(path.read_text())
        original = path.read_text()
        bad = json.loads(original)
        bad['providers']['da0x5.crypt'] = {}
        path.write_text(json.dumps(bad))
        with self.assertRaisesRegex(ValueError, 'system_ex'):
            s24.load_baseline(self.destination)
        path.write_text(original)
        for field in ('source_run', 'image_source', 'firmware', 'date', 'marker'):
            bad = dict(manifest)
            del bad[field]
            path.write_text(json.dumps(bad))
            with self.assertRaisesRegex(ValueError, 'manifest'):
                s24.load_baseline(self.destination)
        manifest['providers'].pop('da0x9.crypt')
        path.write_text(json.dumps(manifest))
        with self.assertRaisesRegex(ValueError, 'manifest'):
            s24.load_baseline(self.destination)
        path.write_text(original)
        # A chained image is not a portable saved baseline.
        provider = self.destination / 'da0x13.crypt.qcow2'
        provider.unlink()
        subprocess.run(['qemu-img', 'create', '-f', 'qcow2', '-F', 'raw', '-b',
                        str(self.retail / 'da0x13.crypt.img'), str(provider)], check=True, capture_output=True)
        with self.assertRaisesRegex(ValueError, 'standalone'):
            s24.load_baseline(self.destination)


if __name__ == '__main__':
    unittest.main()
