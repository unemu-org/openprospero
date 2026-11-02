"""Loop title: reuse menu package checks and verify the headless import policy."""
import importlib.util
from pathlib import Path
import struct
import sys
import tempfile
from unittest.mock import patch

import test_menu_title_package as menu

HERE = Path(__file__).resolve().parents[1] / 'titles/loop_title'

def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module

adapter = load('loop_package_adapter', HERE / 'package_adapter.py')
with patch.dict(sys.modules, {'package_adapter': adapter}):
    verify = load('loop_verify', HERE / 'verify.py')


class Keystone(menu.Keystone):
    adapter = adapter
    verify = verify
    stage_env = 'LOOP_STAGE_ONLY'

    def test_identity_and_sfo_types(self):
        def sfo(overrides):
            fields = verify.SFO | overrides
            keys, values, entries = bytearray(), bytearray(), bytearray()
            for key, value in fields.items():
                raw = struct.pack('<I', value) if isinstance(value, int) else value.encode() + b'\0'
                entries += struct.pack('<HHIII', len(keys), 0x404 if isinstance(value, int) else 0x204,
                                       len(raw), len(raw), len(values))
                keys += key.encode() + b'\0'
                values += raw
            start = 20 + len(entries)
            return struct.pack('<4s4I', b'\0PSF', 0x101, start, start + len(keys), len(fields)) + entries + keys + values
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'param.sfo'
            path.write_bytes(sfo({}))
            verify.check_sfo(path)
            for override in ({'TITLE_ID': 'TMPS10070'}, {'APP_TYPE': '1'},
                             {'CONTENT_ID': 'wrong'}, {'DISP_LOCATION_1': '0'}):
                path.write_bytes(sfo(override))
                with self.subTest(override=override), self.assertRaises(ValueError):
                    verify.check_sfo(path)

    def test_import_policy_rejects_video_network_and_missing_calls(self):
        class Image:
            def __init__(self):
                self.tags, self.strings, self.syms, self.d = [], {}, [], b'authored fixture'
                for i, (module, names) in enumerate(verify.CALLS.items(), 1):
                    self.strings[2 * i] = module
                    self.strings[2 * i + 1] = module + '.prx'
                    self.tags += [(1, 2 * i + 1), (0x6100000f, (i << 48) | (2 * i))]
                    self.syms += [(verify.nid(n) + '#A#' + verify.NID_ALPHA[i], 0, 0) for n in names]
            def cstr(self, index):
                return self.strings[index]
        image = Image()
        with patch.object(verify, 'Image', return_value=image):
            verify.check_imports('authored')
            image.syms.pop()
            with self.assertRaisesRegex(ValueError, 'inventory'):
                verify.check_imports('authored')
        for name in ('sceVideoOutOpen', 'sceNetSocket'):
            image = Image()
            image.syms.append((verify.nid(name) + '#A#B', 0, 0))
            with patch.object(verify, 'Image', return_value=image), self.assertRaisesRegex(ValueError, 'unreviewed'):
                verify.check_imports('authored')
