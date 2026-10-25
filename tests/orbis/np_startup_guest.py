#!/usr/bin/env python3
"""Focused NP title run in a snapshot of an existing Sony-userspace VM image.

Uses title_guest's exact run/cleanup/log collection, with the firmware already
at /system. No kernel build, image mutation or console connection. Artifacts
are private; the extracted summary contains only npstart_summary records.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile

import title_guest
REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "tools/qemu"))
from smoke import Console, Channel
sys.path.insert(0, str(REPO / "tests/experiments/np-startup"))
from summary import extract as extract_summary

def validate(app):
    meta = json.loads((app / "np-startup.json").read_text())
    if (meta.get("schema") != 2 or meta.get("experiment") != "t2_np_startup" or
            meta.get("capture") != "main-entry" or meta.get("phases") != [2,4,3]):
        raise ValueError("main-entry title manifest required (obsolete observer design refused)")
    if any(app.rglob("libOpNpObserver.*")):
        raise ValueError("obsolete observer remains in staged title")
    mods = meta.get("modules_sha256", {})
    if set(mods) != {"libc.prx", "libSceFios2.prx"}: raise ValueError("SDK module manifest mismatch")
    files = {"eboot.bin": meta.get("eboot_sha256"),
             **{"sce_module/" + name: h for name, h in mods.items()}}
    for rel, expected in files.items():
        if hashlib.sha256((app / rel).read_bytes()).hexdigest() != expected:
            raise ValueError("staged binary does not match manifest: " + rel)
    return meta

def completed(lines):
    summary = extract_summary(lines)
    return (lines.count(title_guest.end_line("t2_np_startup")) == 1 and
            lines.count(title_guest.DONE) == 1 and
            summary.count("<118>sce.npstart_summary capture main_entry; phases main_before_after") == 1 and
            all(summary.count(f"<118>sce.npstart_summary phase {p} capture complete") == 1 for p in (2,4,3)) and
            summary.count("<118>sce.npstart_summary completed; no queried address called") == 1)

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--app", type=Path, required=True, help="NP title pkg-stage")
    p.add_argument("--image", type=Path, required=True, help="existing image with Sony /system and jail")
    p.add_argument("--out", type=Path, required=True)
    a = p.parse_args()
    if a.out.resolve().is_relative_to(REPO): p.error("keep private artifacts outside the repository")
    meta = validate(a.app)
    return run(a, meta)

def run(a, meta, *, experiment="t2_np_startup", extract=extract_summary, complete=completed, label="NP", guest_command=None):
    """Shared focused snapshot transport/cleanup for own main-entry titles."""
    a.out.mkdir(parents=True, exist_ok=False)
    iso = a.out / "iso"; iso.mkdir()
    # ISO9660 folds mixed-case SDK module names. A tar keeps their exact case.
    with tarfile.open(iso / "title.tar", "w") as archive:
        for child in a.app.iterdir(): archive.add(child, arcname=child.name)
    script = ('#!/bin/sh\nset -u\necho "=== setup ==="\n'
              'uname -v\njls -n -j sony vnet\n'
              'kldload -n systrace_orbis sdt dtraceall || exit 1\n'
              'mkdir -p /app0 /data\ntar -xpf /mnt/title.tar -C /app0 || exit 1\nchmod 755 /app0/eboot.bin\n'
              'ls -l /app0/sce_module\nsha256 /app0/eboot.bin /app0/sce_module/libc.prx /app0/sce_module/libSceFios2.prx\n'
              'echo "=== capture ==="\n' +
              (guest_command if guest_command is not None else
               title_guest.command("jexec -d /app0 sony", experiment, system_ready=True)) +
              '\necho "=== end ==="\n')
    (iso / "guest.sh").write_text(script)
    subprocess.run(["hdiutil", "makehybrid", "-quiet", "-iso", "-o", str(a.out / "guest.iso"), str(iso)], check=True)
    (a.out / "identity.json").write_text(json.dumps(meta, indent=2) + "\n")
    env = dict(os.environ, IMAGE=str(a.image.resolve()), RESULTS=str(a.out / "serial.log"), SMP="8", MEM="4G")
    status = "incomplete"
    with (a.out / "console.log").open("wb") as log:
        c = Console([str(REPO / "tools/qemu/run.sh"), "-drive",
                     f"file={a.out}/guest.iso,format=raw,if=virtio,readonly=on"], log, env=env)
        ch = Channel(str(a.out / "serial.log"), c)
        try:
            c.expect(r"login: ", 600); c.send("root\r"); c.expect(r"root@[^ ]+:~ # ", 60)
            c.send("mount -t cd9660 -o ro /dev/vtbd1 /mnt && sh /mnt/guest.sh > /dev/cuau1 2>&1; echo NP-TITLE-EXIT=$?\r")
            exit_match = c.expect(r"NP-TITLE-EXIT=(\d+)", 660)
            ch.expect("=== end ===", 30)
            c.send("poweroff\r"); c.expect(r"Uptime|Powering off|halted", 120); c.wait_exit(60)
            status = "guest-exit=" + exit_match[1].decode()
        except Exception as e:
            status = repr(e)
        finally:
            c.quit(); ch._read(); ch.close()
            (a.out / "status.txt").write_text(status + "\n")
    data = ch.buf.decode(errors="replace").replace("\r", "")
    lines = title_guest.lines(data, "log")
    (a.out / "opexp.log").write_text("\n".join(lines) + "\n")
    summary = extract(lines)
    (a.out / "summary.txt").write_text("\n".join(summary) + "\n")
    ok = (status == "guest-exit=0" and "title-done=1" in data and "title-left=0" in data and complete(lines))
    print(label + " title observation:", "COMPLETE" if ok else "INCOMPLETE", a.out)
    return 0 if ok else 1

if __name__ == "__main__":
    raise SystemExit(main())
