#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Refuse Sony key material and key-bearing package tooling in tracked code (ADR-016, decision 1).

Scans tracked code and build files for the identifiers of the leaked Sony secrets in LibOrbisPkg
and for the PkgTool steps that use them. Documentation may name them, since it records what the
project avoids. The key bytes themselves are never listed here: that would put them in the tree.
"""
import re
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]

# LibOrbisPkg Keys.cs and the calls that use its secrets: keystone HMAC keys, the fake RSA keyset,
# the package signing key, and the PkgTool commands that build signed packages or keystones.
FORBIDDEN = (
    "PkgSignKey",
    "FakeKeyset",
    "keystone_hmac_key",
    "keystone_mac_data",
    "Keys.cs",
    "CreateKeystone",
    "RSA2048EncryptKey",
    "pkg_build",
    "pfs_buildinner",
)
PATTERN = re.compile("|".join(re.escape(name) for name in FORBIDDEN))

CODE_SUFFIXES = {
    ".c", ".h", ".s", ".S", ".py", ".sh", ".cmake", ".d", ".toml", ".json", ".cs", ".mk",
    ".lua", ".ld", ".in",
}
CODE_NAMES = {"CMakeLists.txt", "Makefile", "GNUmakefile"}
# This guard and its test must spell the names they look for.
EXEMPT = {"tools/no_sony_keys.py", "tools/test_no_sony_keys.py"}


def is_code(path):
    p = Path(path)
    return p.name in CODE_NAMES or p.suffix in CODE_SUFFIXES


def scan(files, read):
    """Return (path, line number, line) for every forbidden name in the given code files."""
    hits = []
    for path in files:
        if path in EXEMPT or not is_code(path):
            continue
        try:
            text = read(path)
        except (OSError, UnicodeDecodeError):
            continue
        for number, line in enumerate(text.splitlines(), 1):
            if PATTERN.search(line):
                hits.append((path, number, line.strip()))
    return hits


def main():
    files = subprocess.run(["git", "-C", str(REPO), "ls-files", "-z"], check=True,
                           capture_output=True).stdout.decode().split("\0")
    hits = scan([f for f in files if f], lambda p: (REPO / p).read_text())
    for path, number, line in hits:
        print(f"{path}:{number}: forbidden Sony key name or key-bearing package step: {line[:120]}")
    if hits:
        print(f"no_sony_keys: {len(hits)} hit(s); ADR-016 decision 1 forbids Sony key material "
              "and package signing in the repository", file=sys.stderr)
        return 1
    print(f"no_sony_keys: {len([f for f in files if f and is_code(f)])} code files clean")
    return 0


if __name__ == "__main__":
    sys.exit(main())
