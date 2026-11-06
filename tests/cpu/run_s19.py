#!/usr/bin/env python3
"""S19 (op-5ry.24): build tests/cpu/sse4a.c for FreeBSD, boot the OPENPROSPERO image, run it in
the guest and save its output, so TCG (Mac) and KVM (Legion) runs can be diffed.

  tests/cpu/run_s19.py [--out DIR] [--sysroot STAGE] [--cc CLANG]
Environment is passed to tools/qemu/run.sh (QEMU, ACCEL, CPU, IMAGE, ...). Stdlib only.
The binary goes in through a second raw virtio disk, so the image does not need a rebuild.
Writes <out>/sse4a-<accel>-<cpu>.txt and console-<accel>-<cpu>.log.
"""
import argparse
import os
from pathlib import Path
import platform
import subprocess
import sys

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
sys.path.insert(0, os.path.join(REPO, "tools", "qemu"))
from smoke import Console  # noqa: E402

OBJ = os.environ.get("MAKEOBJDIRPREFIX", os.path.expanduser("~/src/orbkit-dev/obj"))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=os.path.join(OBJ, "s19"))
    ap.add_argument("--sysroot", default=os.path.join(OBJ, "image", "stage"))
    ap.add_argument("--cc", default="/opt/homebrew/opt/llvm/bin/clang" if platform.system() == "Darwin" else "clang")
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    binp = os.path.join(a.out, "sse4a")
    subprocess.run([a.cc, "--target=x86_64-unknown-freebsd15", f"--sysroot={a.sysroot}", "-fuse-ld=lld",
                    "-static", "-O1", "-Wall", "-Wextra", "-Werror", "-o", binp,
                    os.path.join(HERE, "sse4a.c")], check=True)
    data = open(binp, "rb").read()
    disk = os.path.join(a.out, "sse4a-disk.img")
    with open(disk, "wb") as f:
        f.write(data)
        f.truncate((len(data) + 511) // 512 * 512 + 512)

    accel = os.environ.get("ACCEL") or ("kvm" if os.access("/dev/kvm", os.W_OK) else "tcg")
    cpu = os.environ.get("CPU") or Path(REPO, "tools/qemu/amd64-cpu.txt").read_text().strip()
    tag = f"{accel}-{cpu}"
    log = open(os.path.join(a.out, f"console-{tag}.log"), "wb")
    c = Console([os.path.join(REPO, "tools", "qemu", "run.sh"),
                 "-drive", f"file={disk},format=raw,if=none,id=t,readonly=on",
                 "-device", "virtio-blk-pci,drive=t"], log)
    n = [0]

    def sh(cmd, timeout=600):
        mark = f"S19-STEP-{n[0]}-DONE"
        n[0] += 1
        start = len(c.buf)
        c.send(cmd + f"; echo {mark}\r")
        c.expect(rf"\n{mark}", timeout)
        out = c.buf[start:].decode("utf-8", "replace").replace("\r", "")
        return out.split("\n", 1)[1].rsplit(mark, 1)[0] if "\n" in out else out

    rc = 1
    try:
        c.expect(r"login: ", 900)
        c.send("root\r")
        c.expect(r"root@[^ ]+:~ # ", 120)
        info = sh("sysctl -n hw.model; dmesg | grep -E 'XSAVE|AMD Features2|Structured Extended' ; "
                  "sysctl hw.instruction_sse machdep.use_xsave hw.use_xsave 2>/dev/null")
        out = sh(f"dd if=/dev/vtbd1 of=/tmp/sse4a bs=512 count={(len(data) + 511) // 512} 2>/dev/null && "
                 f"truncate -s {len(data)} /tmp/sse4a && chmod +x /tmp/sse4a && /tmp/sse4a; echo rc=$?")
        with open(os.path.join(a.out, f"sse4a-{tag}.txt"), "w") as f:
            f.write(f"# accel={accel} cpu={cpu}\n# guest:\n")
            f.write("".join("# " + l + "\n" for l in info.strip().splitlines()))
            f.write(out)
        print(info)
        print(out)
        rc = 0 if "SUMMARY" in out and "fail=0" in out else 1
        c.send("poweroff\r")
        c.expect(r"Uptime|Powering off|halted", 300)
    except (TimeoutError, EOFError) as e:
        print(f"S19 FAIL waiting for {e!r} after {c.elapsed():.1f}s", file=sys.stderr)
    finally:
        c.quit()
    return rc


if __name__ == "__main__":
    sys.exit(main())
