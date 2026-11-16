"""SPDX-License-Identifier: BSD-2-Clause -- synthetic own metadata only."""
import copy
import hashlib
import json
import struct
import unittest
import sys
import tempfile
from pathlib import Path
from unittest.mock import patch
sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tests/orbis"))
import build
import c1_fixtures

import prepare


class Reference:
    @staticmethod
    def source_contract():
        return {"schema": "invented-test-only", "version": 1}

    @staticmethod
    def fixture_spec(workload, iterations, warmup):
        if workload != "empty" or type(iterations) is not int or iterations < 1 or type(warmup) is not int:
            raise ValueError("invalid source contract")
        return dict(workload="empty", workload_id=6, iterations=iterations, warmup=warmup,
                    mode="warm" if warmup else "cold", expected_checksum=0x12345678,
                    work_items=0, payload_guest_instructions=2)


class PrepareTests(unittest.TestCase):
    def setUp(self):
        self.image = bytearray(121)
        self.image[:7] = b"\x7fELF\x02\x01\x01"
        struct.pack_into("<QQ", self.image, 24, 0x10000, 64)
        struct.pack_into("<HH", self.image, 54, 56, 1)
        struct.pack_into("<IIQQQQQQ", self.image, 64, 1, 5, 120, 0x10000, 0, 1, 4096, 1)
        self.spec = Reference.fixture_spec("empty", 3, 0)
        self.spec["images"] = {"static": {"sha256": hashlib.sha256(self.image).hexdigest()}}
        self.manifest = dict(Reference.source_contract(), fixtures=[self.spec])

    def convert(self, manifest=None, image=None):
        return prepare.prepare(json.dumps(self.manifest if manifest is None else manifest).encode(),
                               self.image if image is None else image, "empty", "cold", Reference)

    def test_empty_control_preserves_zero_work_and_exact_load_whitelist(self):
        text = self.convert()
        self.assertIn("expected_work=0\n", text)
        self.assertIn("payload_instructions=2\n", text)
        self.assertIn("load=120,65536,1,4096,5\n", text)
        self.assertIn("protocol=c1-f1\n", text)

    def test_mutated_work_checksum_contract_or_hash_fails(self):
        for key, value in (("work_items", 1), ("expected_checksum", 0), ("iterations", True), ("warmup", True)):
            manifest = copy.deepcopy(self.manifest)
            manifest["fixtures"][0][key] = value
            with self.assertRaises(ValueError):
                self.convert(manifest)
        with self.assertRaises(ValueError):
            self.convert(image=bytes(self.image[:-1]))
        with self.assertRaises(ValueError):
            self.convert(dict(self.manifest, version=2))

    def test_ambiguous_or_missing_cells_and_duplicate_json(self):
        with self.assertRaises(ValueError):
            self.convert(dict(self.manifest, fixtures=[self.spec, self.spec]))
        with self.assertRaises(ValueError):
            self.convert(dict(self.manifest, fixtures=[]))
        with self.assertRaises(ValueError):
            prepare.prepare(b'{"version":1,"version":1}', self.image, "empty", "cold", Reference)

    def test_real_builder_manifest_cli_and_every_recorded_source_hash(self):
        scratch = Path("/private/tmp/m2t2/V3FIX")
        scratch.mkdir(parents=True, exist_ok=True)
        for workload in ("empty", "contention"):
            with tempfile.TemporaryDirectory(dir=scratch) as tmp:
                def static(cc, lld, name, sources, out, defines):
                    path = Path(out, name)
                    path.write_bytes(self.image)
                    return str(path)
                def dynamic(cc, lld, sdk, out, source, output, *args, **kwargs):
                    path = Path(out, output)
                    path.write_bytes(b"owned mocked dynamic fixture")
                    return str(path)
                # Exercise the real builder/manifest serializer, mocking only compilers.
                with patch.object(build, "build_image", side_effect=static), \
                        patch.object(build, "build_orbsdk_image", side_effect=dynamic):
                    manifest = build.build_c1("cc", "lld", "sdk", tmp, [workload], 3, ("cold",))
                self.assertEqual(set(manifest["contract_sources"]), prepare.CONTRACT_SOURCES)
                raw = Path(tmp, "c1-fixtures.json").read_bytes()
                image = Path(tmp, manifest["fixtures"][0]["images"]["static"]["path"])
                output = Path(tmp, "runner.plan")
                argv = ["prepare.py", "--fixtures", str(Path(tmp, "c1-fixtures.json")),
                        "--elf", str(image), "--workload", workload, "--temperature", "cold", "--out", str(output)]
                with patch.object(sys, "argv", argv):
                    prepare.main()
                    with self.assertRaises(FileExistsError):
                        prepare.main()
                self.assertIn("fixture_manifest_sha256=" + hashlib.sha256(raw).hexdigest(), output.read_text())
                self.assertIn("protocol=" + ("c1-f2" if workload == "contention" else "c1-f1"), output.read_text())
                for group in ("sources", "contract_sources"):
                    for name in manifest[group]:
                        changed = copy.deepcopy(manifest)
                        changed[group][name] = "0" * 64
                        with self.subTest(group=group, name=name), self.assertRaisesRegex(ValueError, "source hash mismatch"):
                            prepare.validate_sources(changed, c1_fixtures)
                        changed = copy.deepcopy(manifest)
                        del changed[group][name]
                        with self.assertRaises(ValueError):
                            prepare.validate_sources(changed, c1_fixtures)
                    changed = copy.deepcopy(manifest)
                    changed[group]["../unapproved"] = "0" * 64
                    with self.assertRaises(ValueError):
                        prepare.validate_sources(changed, c1_fixtures)


if __name__ == "__main__":
    unittest.main()
