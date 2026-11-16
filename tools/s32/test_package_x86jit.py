# SPDX-License-Identifier: BSD-2-Clause
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tarfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("package_x86jit", Path(__file__).with_name("package-x86jit.py"))
packager = importlib.util.module_from_spec(spec)
spec.loader.exec_module(packager)


class PackageTests(unittest.TestCase):
    def test_guest_archive_has_vectors_without_macos_metadata_or_cargo_target(self):
        script = Path(__file__).with_name("bundle-arm64-guest.sh")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "s32-arm64-xlate").mkdir()
            suite = root / "s32-arm64-x86jit-ready"
            vectors = suite / "source/x86jit-tests/vectors/flags"
            vectors.mkdir(parents=True)
            vector = vectors / "add.ron"
            vector.write_bytes(b"fixture")
            if sys.platform == "darwin":
                subprocess.run(["xattr", "-w", "org.openprospero.test", "test metadata", str(vector)],
                               check=True)
            (vectors / "._add.ron").write_bytes(b"AppleDouble")
            (suite / "target").mkdir()
            (suite / "target/unused").write_bytes(b"cargo cache")
            bundle = root / "guest.tar.gz"
            subprocess.run(["sh", str(script), str(root), str(bundle)], check=True)
            with tarfile.open(bundle) as archive:
                members = archive.getmembers()
                self.assertFalse(any(Path(m.name).name.startswith("._") for m in members))
                self.assertFalse(any("target" in Path(m.name).parts for m in members))
                self.assertFalse(any("xattr" in key.lower() for m in members for key in m.pax_headers))
                self.assertEqual(archive.extractfile(str(vector.relative_to(root))).read(), b"fixture")

    def prepare(self, root):
        out = root / "bundle with spaces"
        out.mkdir()
        bench = out / "target/aarch64-unknown-freebsd/release/x86jit-bench"
        bench.parent.mkdir(parents=True)
        bench.write_text("#!/bin/sh\nexit 0\n")
        bench.chmod(0o755)
        test = root / "suite-test"
        test.write_text("#!/bin/sh\ntest \"$1\" = --test-threads=1\n")
        test.chmod(0o755)
        messages = [
            {"reason": "build-script-executed"},
            {"reason": "compiler-artifact", "profile": {"test": False}, "executable": str(bench)},
            {"reason": "compiler-artifact", "profile": {"test": True}, "executable": None},
            {"reason": "compiler-artifact", "profile": {"test": True}, "executable": str(test)},
        ]
        (out / "test-artifacts.jsonl").write_text("\n".join(map(json.dumps, messages)))
        return out, root / "original source's path"

    def package(self, out, source, fixtures=True):
        data = io.BytesIO()
        with tarfile.open(fileobj=data, mode="w") as fixture_archive:
            if fixtures:
                fixture = tarfile.TarInfo("x86jit-tests/vectors/flags/add.ron")
                fixture.size = 7
                fixture_archive.addfile(fixture, io.BytesIO(b"fixture"))
        with patch.object(packager.subprocess, "check_output", return_value=data.getvalue()) as archive:
            packager.package(out, source)
        archive.assert_called_once_with(["git", "-C", str(source), "archive", "HEAD"])

    def test_filters_artifacts_and_preserves_executable_mode(self):
        with tempfile.TemporaryDirectory() as directory:
            out, source = self.prepare(Path(directory))
            self.package(out, source)
            self.assertEqual([p.name for p in (out / "tests").iterdir()], ["suite-test"])
            self.assertTrue((out / "tests/suite-test").stat().st_mode & 0o111)
            self.assertTrue((out / "x86jit-bench").exists())
            self.assertEqual((out / "source/x86jit-tests/vectors/flags/add.ron").read_bytes(), b"fixture")

    def test_missing_vectors_fail_packaging(self):
        with tempfile.TemporaryDirectory() as directory:
            out, source = self.prepare(Path(directory))
            with self.assertRaisesRegex(AssertionError, "bundle lacks.*vectors"):
                self.package(out, source, fixtures=False)

    def test_runners_relocate_fixtures_and_propagate_failures(self):
        with tempfile.TemporaryDirectory() as directory:
            out, source = self.prepare(Path(directory))
            self.package(out, source)
            # Sidecars must never be executed as test programs.
            (out / "tests/suite-test.readelf").write_text("ELF Header")
            subprocess.run([str(out / "run-suite.sh")], check=True, capture_output=True)
            self.assertEqual(source.resolve(), (out / "source").resolve())
            (out / "tests/suite-test").write_text("#!/bin/sh\nexit 7\n")
            result = subprocess.run([str(out / "run-suite.sh")], capture_output=True)
            self.assertEqual(result.returncode, 1)
            subprocess.run([str(out / "run-bench.sh"), "experiment"], check=True, capture_output=True)
            (out / "source/x86jit-tests/vectors/flags/add.ron").unlink()
            result = subprocess.run([str(out / "run-suite.sh")], capture_output=True)
            self.assertEqual(result.returncode, 1)
            self.assertIn(b"missing x86jit-tests/vectors fixtures", result.stderr)

    def test_runner_refuses_existing_upstream_tree(self):
        with tempfile.TemporaryDirectory() as directory:
            out, source = self.prepare(Path(directory))
            self.package(out, source)
            source.mkdir()
            result = subprocess.run([str(out / "run-bench.sh")], capture_output=True)
            self.assertEqual(result.returncode, 1)
            self.assertIn(b"refusing to run", result.stderr)

    def test_build_refuses_output_inside_upstream_before_writing(self):
        script = Path(__file__).with_name("build-x86jit-arm64.sh").resolve()
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / "upstream"
            source.mkdir()
            alias = Path(directory) / "alias"
            alias.symlink_to(source, target_is_directory=True)
            for output in [source / "target", alias / "target"]:
                result = subprocess.run([str(script), str(output)], capture_output=True,
                                        env={**os.environ, "X86JIT_DIR": str(source)})
                self.assertEqual(result.returncode, 1)
                self.assertIn(b"output must be outside x86jit", result.stderr)
                self.assertFalse(output.exists())


if __name__ == "__main__":
    unittest.main()
