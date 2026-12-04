#!/usr/bin/env python3
"""Per-host pins and registered Linux build fixes, using only synthetic trees."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[1]
PINS = REPO/'tools/pins'
PATCHES = REPO/'tools/build/patches'


def shell(body, *args, env=None):
    return subprocess.run(['sh', '-c', '. "$1"; shift\n' + body, 'sh', str(PINS), *map(str, args)],
                          env=env, text=True, capture_output=True)


def before_patch(text):
    """Minimal synthetic old files with the actual hunk contexts; no external source."""
    result = {}
    target = None
    for line in text.splitlines(keepends=True):
        if line.startswith('--- a/'):
            target = line[len('--- a/'):].strip()
            result[target] = ''
        elif line.startswith((' ', '-')) and not line.startswith('---') and target:
            result[target] += line[1:]
    return result


class QemuPins(unittest.TestCase):
    def test_release_depends_on_host_and_builders_keep_macos_source_pin(self):
        for host, version in (('Darwin', 'v11.1.2'), ('Linux', 'v11.1.4')):
            result = shell('uname() { echo "$1_HOST"; }\nqemu_tag'.replace('$1_HOST', host))
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout.strip(), version)
        for name in ('build-qemu-macos.sh', 'build-qemu-aarch64.sh'):
            text = (REPO/'tools/qemu'/name).read_text()
            self.assertIn('"$QEMU_COMMIT"', text)
            self.assertIn('--branch "$QEMU_TAG"', text)

    def test_registered_host_fixes_apply_on_every_host(self):
        for host in ('Darwin', 'Linux'):
            result = shell('uname() { echo ' + host + '; }; freebsd_patches')
            self.assertIn('mtree-specspec-stat', result.stdout.splitlines())
            self.assertIn('newvers-gnu-date', result.stdout.splitlines())
            self.assertEqual('macos-libsysdecode-mktables' in result.stdout, host == 'Darwin')
        result = shell('patch_dir_check "$1" $FREEBSD_PATCHES', PATCHES)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_native_gate_checks_selected_release(self):
        # Execute the real pins() step with fake FreeBSD and QEMU, on either host.
        text = (REPO/'tools/check.sh').read_text()
        pins = text[text.index('pins() {'):text.index('\nrun pins pins')]
        with tempfile.TemporaryDirectory() as tmp:
            qemu = Path(tmp)/'qemu'
            qemu.write_text('#!/bin/sh\necho "QEMU emulator version $FIXTURE_QEMU"\n')
            qemu.chmod(0o755)
            for host, version, ok in (('Darwin', '11.1.2', True), ('Linux', '11.1.4', True),
                                      ('Darwin', '11.1.4', False), ('Linux', '11.1.2', False)):
                result = shell('uname() { echo ' + host + '; }\n'
                    'freebsd_prepare() { return 0; }\nwhat=all\nFREEBSD_SRC=/fixture\nREPO=/fixture\n'
                    + pins + '\npins', env=dict(os.environ, QEMU=str(qemu), FIXTURE_QEMU=version,
                                                OP_PIN_OVERRIDE='0'))
                self.assertEqual(result.returncode == 0, ok, result.stdout + result.stderr)


class HostPatches(unittest.TestCase):
    def test_patches_apply_idempotently_and_tree_check_rejects_extra_bytes(self):
        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp)/'source'
            src.mkdir()
            for name in ('mtree-specspec-stat', 'newvers-gnu-date'):
                for path, content in before_patch((PATCHES/(name + '.patch')).read_text()).items():
                    target = src/path
                    target.parent.mkdir(parents=True, exist_ok=True)
                    target.write_text(content)
            subprocess.run(['git', 'init', '-q', str(src)], check=True)
            subprocess.run(['git', '-C', str(src), 'add', '.'], check=True)
            # A tree object is enough for pin/tree checks. No commit is created.
            tree = subprocess.check_output(['git', '-C', str(src), 'write-tree'], text=True).strip()
            (src/'.git/HEAD').write_text(tree + '\n')
            setup = 'FREEBSD_COMMIT=' + tree + '\nFREEBSD_PATCHES="mtree-specspec-stat newvers-gnu-date"\n'
            # Registry checks use an isolated patch directory containing just these two.
            pd = Path(tmp)/'patches'
            pd.mkdir()
            for name in ('mtree-specspec-stat', 'newvers-gnu-date'):
                (pd/(name + '.patch')).write_text((PATCHES/(name + '.patch')).read_text())
            for _ in range(2):
                result = shell(setup + 'freebsd_prepare "$1" "$2"', src, pd)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            mtree = (src/'contrib/mtree/specspec.c').read_text()
            self.assertIn('#include <sys/stat.h>', mtree)
            (src/'unregistered').write_text('extra')
            result = shell(setup + 'freebsd_prepare "$1" "$2"', src, pd,
                           env=dict(os.environ, OP_PIN_OVERRIDE='0'))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('outside the patches', result.stderr)

    def test_newvers_bsd_first_gnu_fallback_and_invalid_epoch(self):
        patch = (PATCHES/'newvers-gnu-date.patch').read_text()
        files = before_patch(patch)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name, old in files.items():
                path = root/name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(old)
            subprocess.run(['git', '-C', str(root), 'apply', str(PATCHES/'newvers-gnu-date.patch')], check=True)
            for name in files:
                text = (root/name).read_text()
                start = text.index('if [ -n "$SOURCE_DATE_EPOCH" ]; then')
                conditional = text[start:text.index('\n\tfi', start) + len('\n\tfi')] + '\nfi\necho "$t"'
                for mode in ('bsd', 'gnu', 'invalid'):
                    date = root/'date'
                    date.write_text('''#!/bin/sh
printf '%s\n' "$*" >> "$DATE_CALLS"
case "$DATE_MODE:$1:$2" in
bsd:-ur:0|gnu:-u:-d) echo 'Thu Jan  1 00:00:00 UTC 1970'; exit 0 ;;
esac
exit 1
''')
                    date.chmod(0o755)
                    calls = root/'calls'
                    calls.unlink(missing_ok=True)
                    result = subprocess.run(['sh', '-c', conditional], text=True, capture_output=True,
                        env=dict(os.environ, PATH=str(root) + os.pathsep + os.environ['PATH'],
                                 SOURCE_DATE_EPOCH='0', DATE_MODE=mode, DATE_CALLS=str(calls)))
                    self.assertEqual(result.returncode == 0, mode != 'invalid', result.stderr)
                    self.assertEqual(len(calls.read_text().splitlines()), 1 if mode == 'bsd' else 2)
                    if mode != 'invalid':
                        self.assertEqual(result.stdout.strip(), 'Thu Jan  1 00:00:00 UTC 1970')
                    else:
                        self.assertIn('Invalid SOURCE_DATE_EPOCH', result.stderr)


if __name__ == '__main__':
    unittest.main()
