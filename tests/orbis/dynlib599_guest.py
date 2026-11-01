#!/usr/bin/env python3
"""Focused loader ABI calibration, direct jexec; not firmware title acceptance."""
import argparse
import hashlib
import importlib.util
import json
from pathlib import Path

import np_startup_guest
import title_guest

REPO = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("dyn599_summary", REPO / "tests/experiments/dynlib599/summary.py")
summary = importlib.util.module_from_spec(spec)
spec.loader.exec_module(summary)

def validate(app):
    meta = json.loads((app / "dynlib599.json").read_text())
    if (meta.get("schema") != 1 or meta.get("experiment") != "t2_dynlib599" or
            meta.get("title_id") != "TMPS10056" or meta.get("capture") != "main-entry-slots" or
            meta.get("phases") != ["main", "before", "after"]):
        raise ValueError("dynlib599 main-entry slot manifest required")
    mods = meta.get("modules_sha256", {})
    if set(mods) != {"libc.prx", "libSceFios2.prx"}:
        raise ValueError("unexpected SDK modules")
    files = {p.relative_to(app).as_posix() for p in app.rglob("*") if p.is_file()}
    required = {"eboot.bin", "dynlib599.json", "sce_module/libc.prx", "sce_module/libSceFios2.prx"}
    if not required <= files or files - required - {"sce_sys/param.sfo", "sce_sys/icon0.png", "pkg.gp4", "pkg-build.log"}:
        raise ValueError("unexpected staged file (only kit packaging metadata may accompany the payload)")
    for rel, expected in {"eboot.bin": meta.get("eboot_sha256"),
                          **{"sce_module/" + n: h for n, h in mods.items()}}.items():
        if hashlib.sha256((app / rel).read_bytes()).hexdigest() != expected:
            raise ValueError("staged identity mismatch: " + rel)
    return meta

def completed(lines):
    return (summary.completed(lines) and lines.count(title_guest.end_line("t2_dynlib599")) == 1 and
            lines.count(title_guest.DONE) == 1)

def main():
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("app", "image", "out"):
        p.add_argument("--" + name, type=Path, required=True)
    a = p.parse_args()
    if a.out.resolve().is_relative_to(REPO):
        p.error("keep private artifacts outside the repository")
    return np_startup_guest.run(a, validate(a.app), experiment="t2_dynlib599",
                                extract=summary.extract, complete=completed, label="Dynlib599")

if __name__ == "__main__":
    raise SystemExit(main())
