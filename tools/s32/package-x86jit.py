#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Package Cargo's executable test artifacts and their compile-time source fixtures."""
import json
from pathlib import Path
import shlex
import shutil
import subprocess
import sys


def package(out, source):
    tests = out / "tests"
    tests.mkdir()
    for line in (out / "test-artifacts.jsonl").read_text().splitlines():
        artifact = json.loads(line)
        if (artifact.get("reason") == "compiler-artifact"
                and artifact.get("profile", {}).get("test") and artifact.get("executable")):
            binary = Path(artifact["executable"])
            shutil.copy2(binary, tests / binary.name)
    assert list(tests.iterdir()), "cargo emitted no test executables"
    shutil.copy2(out / "target/aarch64-unknown-freebsd/release/x86jit-bench", out / "x86jit-bench")
    # READ: corpus.rs:29, boundary.rs:44 and bench/report.rs:176 use absolute
    # CARGO_MANIFEST_DIR paths. Bundle the pinned tracked source and fixtures;
    # guest runners create a symlink at that path if the bundle has moved.
    (out / "source").mkdir()
    archive = subprocess.check_output(["git", "-C", str(source), "archive", "HEAD"])
    subprocess.run(["tar", "-xf", "-", "-C", str(out / "source")], input=archive, check=True)
    # READ: corpus.rs:29-40 and jit.rs:1662-1668 open these at runtime.
    vectors = out / "source/x86jit-tests/vectors"
    assert any(vectors.rglob("*.ron")), "bundle lacks x86jit-tests/vectors fixtures"
    preamble = f'''#!/bin/sh
set -eu
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)
SOURCE={shlex.quote(str(source))}
if [ ! -e "$SOURCE" ]; then
    mkdir -p "$(dirname -- "$SOURCE")"
    ln -s "$HERE/source" "$SOURCE"
fi
if [ "$(CDPATH= cd -- "$SOURCE" && pwd -P)" != "$HERE/source" ]; then
    echo "refusing to run against an existing source tree at $SOURCE" >&2
    exit 1
fi
if [ ! -d "$SOURCE/x86jit-tests/vectors" ] ||
    [ -z "$(find "$SOURCE/x86jit-tests/vectors" -name '*.ron' -type f -print)" ]; then
    echo "missing x86jit-tests/vectors fixtures at $SOURCE" >&2
    exit 1
fi
cd "$SOURCE"
'''
    scripts = {
        "run-suite.sh": '''status=0
for binary in "$HERE"/tests/*; do
    case "$binary" in *.readelf|*.undefined) continue ;; esac
    echo "=== $(basename -- "$binary") ==="
    "$binary" --test-threads=1 "$@" || status=1
done
exit "$status"
''',
        "run-bench.sh": 'exec "$HERE/x86jit-bench" "$@"\n',
    }
    for name, body in scripts.items():
        script = out / name
        script.write_text(preamble + body)
        script.chmod(0o755)


if __name__ == "__main__":
    package(Path(sys.argv[1]), Path(sys.argv[2]))
