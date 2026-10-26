"""Persistent first-boot identity, production ABI and read-only probe build."""
import os
import re
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
SCRIPT = REPO / 'tools/build/orbis-identity.sh'


class InstallationIdentity(unittest.TestCase):
    def test_first_boot_reboot_and_independent_installations(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bindir = root / 'bin'
            bindir.mkdir()
            ctl = bindir / 'sysctl'
            ctl.write_text('#!/bin/sh\nprintf "%s\\n" "$2" >> "$IDENTITY_TEST_LOG"\n')
            ctl.chmod(0o755)
            env = dict(os.environ, PATH=str(bindir)+':'+os.environ['PATH'],
                       IDENTITY_TEST_LOG=str(root/'handoffs'))
            first, second = root/'installation1', root/'installation2'
            first.mkdir(); second.mkdir()
            def boot(data):
                return subprocess.run(['sh',str(SCRIPT),str(data)],env=env,
                                      capture_output=True,text=True)
            self.assertEqual(boot(first).returncode,0)
            file = first/'.openprospero/openpsid'
            original = file.read_bytes()
            inode = file.stat().st_ino
            self.assertRegex(original,rb'^[0-9a-f]{32}\n$')
            self.assertEqual(file.stat().st_mode & 0o777,0o600)
            self.assertEqual(file.parent.stat().st_mode & 0o777,0o700)
            self.assertEqual(boot(first).returncode,0)
            self.assertEqual((file.read_bytes(),file.stat().st_ino),(original,inode))
            self.assertEqual(boot(second).returncode,0)
            self.assertNotEqual((second/'.openprospero/openpsid').read_bytes(),original)
            self.assertEqual(len((root/'handoffs').read_text().splitlines()),3)
            file.write_bytes(b'corrupt\n')
            self.assertNotEqual(boot(first).returncode,0)
            self.assertEqual(file.read_bytes(),b'corrupt\n')
            self.assertEqual(len((root/'handoffs').read_text().splitlines()),3)
            file.unlink(); file.symlink_to(root/'handoffs')
            self.assertNotEqual(boot(first).returncode,0)
            self.assertTrue(file.is_symlink())

    def test_probe_all_selections_compile_without_writable_data(self):
        cc = shutil.which('clang')
        abi = Path(os.environ.get('PS4ABI_CONSOLE_RUN',
            '~/src/orbis-ports/ps4-abi-console-run')).expanduser()/'abi-core/runtime'
        if not cc or not (abi/'ps4abi.h').exists():
            self.skipTest('probe compiler/runtime unavailable')
        inspector = Path('/opt/homebrew/opt/llvm@21/bin/llvm-readelf')
        with tempfile.TemporaryDirectory() as tmp:
            for selection in range(4):
                subprocess.run([cc,'-target','x86_64-unknown-freebsd15','-ffreestanding',
                    '-fPIC','-Wall','-Wextra','-Werror',f'-DT2_OPENPSID_VALUES={selection}',
                    '-I',str(abi),'-c',str(REPO/'tests/experiments/t2_openpsid_readonly.c'),
                    '-o',str(Path(tmp,f'probe-{selection}.o'))],check=True,capture_output=True)
                if inspector.exists():
                    sections = subprocess.check_output([str(inspector),'-SW',
                        str(Path(tmp,f'probe-{selection}.o'))],text=True)
                    for name, size in re.findall(r'\] (\.(?:data|bss)\S*)\s+\w+\s+\w+\s+\w+\s+(\w+)',sections):
                        self.assertEqual(int(size,16),0,f'writable {name} in selection {selection}')
        subprocess.run(['sh','-n',str(SCRIPT)],check=True)


if __name__ == '__main__':
    unittest.main()
