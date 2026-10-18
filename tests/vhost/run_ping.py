#!/usr/bin/env python3
"""op-5ry.33: empty-request round trip through the opgpu virtqueue.

Boots the OPENPROSPERO image with vhost-user-test-device-pci,virtio-id=6 served by
`opgpu-vhost --opgpu` (graphics/transport/vhost), loads opgpu.ko (kernel/sys/dev/virtio/opgpu)
from a second raw virtio disk, and runs N pings per configuration:

  EVENT_IDX on/off (hw.opgpu.event_idx, re-read on kldload)  x  guest wait intr/poll (dev.opgpu.0.wait)

once per back-end mode (kick-driven, and --poll), one boot per back-end mode.

  tests/vhost/run_ping.py --qemu QEMU --backend OPGPU_VHOST [--ko opgpu.ko] [-n 10000] [--out DIR]
Stdlib only. Environment goes to tools/qemu/run.sh (ACCEL, CPU, IMAGE, ...). Keep --out short:
the vhost-user socket lives there and UNIX socket paths are limited to 104 bytes on macOS.
"""
import argparse
import glob
import json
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

OBJ = os.environ.get("MAKEOBJDIRPREFIX", os.path.expanduser("~/src/orbkit-dev/obj"))
OPGPU_ID = 6  # kernel/sys/dev/virtio/opgpu/opgpu.c explains the choice


def find_ko():
    hits = sorted(glob.glob(os.path.join(OBJ, "**", "modules", "**", "opgpu", "opgpu.ko"), recursive=True,
                                    include_hidden=True),
                  key=os.path.getmtime)
    if not hits:
        sys.exit("run_ping: opgpu.ko not found; run tools/build/build.sh kernel (LOCAL_MODULES has opgpu)")
    return hits[-1]


def boot(a, ko, poll, out):
    tag = "poll" if poll else "kick"
    data = open(ko, "rb").read()
    disk = os.path.join(out, "ko.img")
    with open(disk, "wb") as f:
        f.write(data)
        f.truncate((len(data) + 511) // 512 * 512)
    sock = os.path.join(out, "v.sock")
    if os.path.exists(sock):
        os.unlink(sock)  # a stale socket would look ready before the back end binds it
    blog = open(os.path.join(out, f"backend-{tag}.log"), "w")
    be = subprocess.Popen([a.backend, "--socket", sock, "--opgpu"] + (["--poll"] if poll else []),
                          stdout=blog, stderr=subprocess.STDOUT)
    for _ in range(50):
        if os.path.exists(sock):
            break
        time.sleep(0.1)
    os.environ.update(QEMU=a.qemu, MEM=a.mem)
    extra = [
        "-object", f"memory-backend-shm,id=mem0,size={a.mem},share=on",
        "-machine", "memory-backend=mem0",
        "-chardev", f"socket,id=vhu0,path={sock}",
        "-device", f"vhost-user-test-device-pci,chardev=vhu0,virtio-id={OPGPU_ID},num_vqs=1,config_size=8",
        "-drive", f"file={disk},format=raw,if=none,id=ko,readonly=on",
        "-device", "virtio-blk-pci,drive=ko",
    ]
    c = Console([os.path.join(REPO, "tools", "qemu", "run.sh")] + extra,
                open(os.path.join(out, f"console-{tag}.log"), "wb"))
    n = [0]

    def sh(cmd, timeout=900):
        mark = f"PING-STEP-{n[0]}-DONE"
        n[0] += 1
        start = len(c.buf)
        c.send(cmd + f"; echo {mark}\r")
        c.expect(rf"\n{mark}", timeout)
        return c.buf[start:].decode("utf-8", "replace").replace("\r", "")

    rows = []
    try:
        c.expect(r"login: ", 900)
        c.send("root\r")
        c.expect(r"root@[^ ]+:~ # ", 120)
        blocks = (len(data) + 511) // 512
        sh(f"dev=$(ls /dev/vtbd* | grep -v p | tail -1); dd if=$dev of=/tmp/opgpu.ko bs=512 count={blocks} "
           f"2>/dev/null; truncate -s {len(data)} /tmp/opgpu.ko")
        for ev in (1, 0):
            o = sh(f"kldunload opgpu 2>/dev/null; kenv hw.opgpu.event_idx={ev} >/dev/null; kldload /tmp/opgpu.ko; "
                   "sleep 1; dmesg | grep opgpu | tail -2; sysctl -n dev.opgpu.0.event_idx")
            print(o.strip())
            for wait in (0, 1):
                sh(f"sysctl dev.opgpu.0.wait={wait} >/dev/null; sysctl dev.opgpu.0.ping={a.warmup} >/dev/null")
                o = sh(f"sysctl dev.opgpu.0.ping={a.n} >/dev/null; sysctl -n dev.opgpu.0.result dev.opgpu.0.intrs")
                m = re.search(r"n=(\d+) err=(\d+) (?:timeouts=\d+ stale=\d+ )?min=(\d+) median=(\d+) p99=(\d+) max=(\d+) mean=(\d+) ns "
                              r"wait=(\w+) event_idx=(\d)", o)
                row = {"backend": tag, "event_idx": ev, "wait": "poll" if wait else "intr", "raw": o.strip()}
                if m:
                    row.update(n=int(m[1]), err=int(m[2]), min_us=int(m[3]) / 1e3, median_us=int(m[4]) / 1e3,
                               p99_us=int(m[5]) / 1e3, max_us=int(m[6]) / 1e3, mean_us=int(m[7]) / 1e3,
                               negotiated_event_idx=int(m[9]))
                print(json.dumps(row))
                rows.append(row)
        sh("kldunload opgpu")
        c.send("poweroff\r")
        c.expect(r"Uptime|Powering off|halted", 300)
    except (TimeoutError, EOFError) as e:
        print(f"run_ping: FAIL ({tag}) waiting for {e!r} after {c.elapsed():.1f}s", file=sys.stderr)
    finally:
        c.quit()
        time.sleep(1)
        be.terminate()
        blog.close()
    print(open(os.path.join(out, f"backend-{tag}.log")).read())
    return rows


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--qemu", required=True)
    ap.add_argument("--backend", required=True)
    ap.add_argument("--ko")
    ap.add_argument("-n", type=int, default=10000)
    ap.add_argument("--warmup", type=int, default=1000)
    ap.add_argument("--mem", default="4G")
    ap.add_argument("--modes", default="kick,poll")
    ap.add_argument("--out", default=os.path.join(OBJ, "png"))
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    ko = a.ko or find_ko()
    rows = []
    for mode in a.modes.split(","):
        rows += boot(a, ko, mode == "poll", a.out)
    with open(os.path.join(a.out, "results.json"), "w") as f:
        json.dump(rows, f, indent=1)
    print(f"{'backend':8} {'evidx':5} {'wait':5} {'n':>6} {'err':>4} {'median µs':>10} {'p99 µs':>8} {'min':>7} {'max':>9}")
    for r in rows:
        if "n" in r:
            print(f"{r['backend']:8} {r['event_idx']:5} {r['wait']:5} {r['n']:6} {r['err']:4} "
                  f"{r['median_us']:10.1f} {r['p99_us']:8.1f} {r['min_us']:7.1f} {r['max_us']:9.1f}")
    ok = rows and all(r.get("n", 0) == a.n and r.get("err", 1) == 0 for r in rows)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
