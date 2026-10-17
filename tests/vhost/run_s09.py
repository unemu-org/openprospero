#!/usr/bin/env python3
"""S09: boot the OPENPROSPERO image in QEMU TCG with guest RAM in memory-backend-shm (share=on)
and a vhost-user virtio-blk device served by graphics/transport/vhost (opgpu-vhost), then do I/O
through it from FreeBSD's stock vtblk(4) and measure.

  tests/vhost/run_s09.py --qemu <qemu with --enable-vhost-user> --backend <opgpu-vhost> [--out DIR]
Stdlib only. Writes console.log and backend.log into --out.
"""
import argparse
import os
import re
import subprocess
import sys
import time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
sys.path.insert(0, os.path.join(REPO, "tools", "qemu"))
from smoke import Console  # noqa: E402

MAGIC = b"OPGPU-S09-DISK-MAGIC"
GUEST_MAGIC = "OPGPU-S09-GUEST-PAGE-MARKER"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--qemu", required=True)
    ap.add_argument("--backend", required=True)
    ap.add_argument("--out", default=os.path.expanduser("~/src/orbkit-dev/obj/s09"))
    ap.add_argument("--mem", default="4G")
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    disk = os.path.join(a.out, "vhost-disk.img")
    with open(disk, "wb") as f:
        f.write(MAGIC.ljust(512, b"\0"))
        f.truncate(64 * 1024 * 1024)
    sock = os.path.join(a.out, "vhost.sock")
    blog = open(os.path.join(a.out, "backend.log"), "w")
    be = subprocess.Popen([a.backend, "--socket", sock, "--disk", disk, "--bench", "--scan", GUEST_MAGIC],
                          stdout=blog, stderr=subprocess.STDOUT)
    for _ in range(50):
        if os.path.exists(sock):
            break
        time.sleep(0.1)

    env = dict(os.environ, QEMU=a.qemu, MEM=a.mem)
    extra = [
        "-object", f"memory-backend-shm,id=mem0,size={a.mem},share=on",
        "-machine", "memory-backend=mem0",
        "-chardev", f"socket,id=vhu0,path={sock}",
        "-device", "vhost-user-test-device-pci,chardev=vhu0,virtio-id=2,num_vqs=1,config_size=60",
    ]
    log = open(os.path.join(a.out, "console.log"), "wb")
    os.environ.update(env)
    c = Console([os.path.join(REPO, "tools", "qemu", "run.sh")] + extra, log)
    res = {}
    n = [0]

    def sh(cmd, timeout=600):
        tag = f"S09-STEP-{n[0]}-DONE"
        n[0] += 1
        start = len(c.buf)
        c.send(cmd + f"; echo {tag}\r")
        c.expect(rf"\n{tag}", timeout)
        return c.buf[start:].decode("utf-8", "replace").replace("\r", "")

    try:
        c.expect(r"login: ", 900)
        c.send("root\r")
        c.expect(r"root@[^ ]+:~ # ", 120)
        o = sh("dmesg | grep -E 'vtbd1|virtio_pci.*0x2|vtblk' ; ls /dev/vtbd*")
        res["attach"] = "vtbd1" in o
        print(o)
        o = sh("dd if=/dev/vtbd1 bs=512 count=1 2>/dev/null | head -c 20; echo")
        res["read_magic"] = MAGIC.decode() in o
        print(o)
        o = sh("printf 'written-by-guest-%s' $(sysctl -n kern.hostname) | dd of=/dev/vtbd1 bs=512 seek=1 conv=sync 2>/dev/null; sync; echo wrote")
        # Latency: one outstanding 512-byte read at a time, O_DIRECT-ish via the raw device.
        o = sh("/usr/bin/time -p dd if=/dev/vtbd1 of=/dev/null bs=512 count=20000 2>&1 | tail -4")
        m = re.search(r"real\s+([\d.]+)", o)
        res["lat_us_per_512B_read"] = round(float(m.group(1)) * 1e6 / 20000, 1) if m else None
        print(o)
        o = sh("/usr/bin/time -p dd if=/dev/vtbd1 of=/dev/null bs=1m count=64 2>&1 | tail -4")
        m = re.search(r"real\s+([\d.]+)", o)
        res["seq_read_MBps"] = round(64 / float(m.group(1)), 1) if m else None
        print(o)
        # A known guest page for the back end's RAM scan: keep a marker resident for a while.
        o = sh(f"(printf '%s' '{GUEST_MAGIC}' > /tmp/marker; cat /tmp/marker > /dev/null; sleep 6) ; echo marked")
        c.send("poweroff\r")
        c.expect(r"Uptime|Powering off|halted", 300)
    except (TimeoutError, EOFError) as e:
        print(f"S09 FAIL waiting for {e!r} after {c.elapsed():.1f}s", file=sys.stderr)
    finally:
        c.quit()
        time.sleep(1)
        be.terminate()
        blog.close()
    with open(disk, "rb") as f:
        f.seek(512)
        res["host_sees_guest_write"] = f.read(64).startswith(b"written-by-guest-")
    print(res)
    print(open(os.path.join(a.out, "backend.log")).read())
    return 0 if res.get("attach") and res.get("read_magic") and res.get("host_sees_guest_write") else 1


if __name__ == "__main__":
    sys.exit(main())
