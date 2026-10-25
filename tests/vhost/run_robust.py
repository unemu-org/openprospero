#!/usr/bin/env python3
"""op-5ry.34: opgpu-vhost robustness and the BAR 4 shared-memory region.

Scenarios (one boot each; --scenarios picks):

  shm        back end with --shmem; the guest maps BAR 4, writes N MB into it and has the back end
             sum it (SUM_SHM), and the same through a guest-RAM buffer by address (SUM_RAM)
  restart    fault injection on the QEMU from tools/qemu/build-qemu-macos.sh (default patches):
             kill the back end during a ping run, start a new one, see what the guest gets
  restart-rc the same on a QEMU with tools/qemu/patches/vhost-user-base-reconnect.patch and a
             reconnecting chardev (reconnect-ms=500)
  fds        10 driver reload cycles (device reset, new kick and call fds each time): the back end
             logs its open fds at every ring start; the count must not grow
  harden     op-bmr.25 checks with PASS/FAIL (exit 1 on a failure): timeout_ms bounds, kldunload
             during a ping run, the SPEC v1 dead-transport rule, and with --recover (and --qemu-rc)
             recovery by reset

  tests/vhost/run_robust.py --qemu Q [--qemu-rc Q2] --backend B [--ko opgpu.ko] [--out DIR]
Stdlib only; env goes to tools/qemu/run.sh. --out must be short (UNIX socket path limit).
Writes <out>/<scenario>/{console.log,backend-*.log} and prints one summary block per scenario.
"""
import argparse
import glob
import os
import re
import signal
import socket
import subprocess
import sys
import time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
sys.path.insert(0, os.path.join(REPO, "tools", "qemu"))
from smoke import Console  # noqa: E402

OBJ = os.environ.get("MAKEOBJDIRPREFIX", os.path.expanduser("~/src/orbkit-dev/obj"))
OPGPU_ID = 6


def find_ko():
    hits = sorted(glob.glob(os.path.join(OBJ, "**", "modules", "**", "opgpu", "opgpu.ko"), recursive=True,
                            include_hidden=True), key=os.path.getmtime)
    if not hits:
        sys.exit("run_robust: opgpu.ko not found; run tools/build/build.sh kernel")
    return hits[-1]


class Boot:
    def __init__(self, a, out, qemu, chardev_extra="", backend_args=()):
        self.a, self.out = a, out
        os.makedirs(out, exist_ok=True)
        self.sock = os.path.join(out, "v.sock")
        self.backend_args = list(backend_args)
        self.pair = socket.socketpair() if a.socketpair else None
        self.nbe = 0
        self.be = self.start_backend()
        data = open(a.ko, "rb").read()
        self.kolen = len(data)
        disk = os.path.join(out, "ko.img")
        with open(disk, "wb") as f:
            f.write(data)
            f.truncate((len(data) + 511) // 512 * 512)
        os.environ.update(QEMU=qemu, MEM=a.mem)
        extra = [
            "-object", (f"memory-backend-file,id=mem0,size={a.mem},mem-path={out}/ram,share=on" if self.pair
                        else f"memory-backend-shm,id=mem0,size={a.mem},share=on"),
            "-machine", "memory-backend=mem0",
            "-chardev", (f"socket,id=vhu0,fd={self.pair[1].fileno()}" if self.pair
                          else f"socket,id=vhu0,path={self.sock}{chardev_extra}"),
            "-device", f"vhost-user-test-device-pci,chardev=vhu0,virtio-id={OPGPU_ID},num_vqs=1,config_size=8",
            "-drive", f"file={disk},format=raw,if=none,id=ko,readonly=on",
            "-device", "virtio-blk-pci,drive=ko",
        ]
        self.c = Console([os.path.join(REPO, "tools", "qemu", "run.sh")] + extra,
                         open(os.path.join(out, "console.log"), "wb"),
                         pass_fds=(self.pair[1].fileno(),) if self.pair else ())
        if self.pair:
            self.pair[0].close()
            self.pair[1].close()
        self.n = 0

    def start_backend(self):
        self.nbe += 1
        if os.path.exists(self.sock):
            os.unlink(self.sock)
        log = open(os.path.join(self.out, f"backend-{self.nbe}.log"), "w")
        endpoint = ["--fd", str(self.pair[0].fileno())] if self.pair else ["--socket", self.sock]
        p = subprocess.Popen([self.a.backend, *endpoint, "--opgpu"] + self.backend_args,
                             stdout=log, stderr=subprocess.STDOUT,
                             pass_fds=(self.pair[0].fileno(),) if self.pair else ())
        if self.pair:
            return p
        for _ in range(50):
            if os.path.exists(self.sock):
                break
            time.sleep(0.1)
        return p

    def sh(self, cmd, timeout=900):
        tag = f"RB-{self.n}-DONE"
        self.n += 1
        start = len(self.c.buf)
        self.c.send(cmd + f"; echo {tag}\r")
        self.c.expect(rf"\n{tag}", timeout)
        out = self.c.buf[start:].decode("utf-8", "replace").replace("\r", "")
        return out.split("\n", 1)[1].rsplit(tag, 1)[0].strip() if "\n" in out else out

    def login_and_load(self):
        self.c.expect(r"login: ", 900)
        self.c.send("root\r")
        self.c.expect(r"root@[^ ]+:~ # ", 120)
        blocks = (self.kolen + 511) // 512
        return self.sh(f"dev=$(ls /dev/vtbd* | grep -v p | tail -1); dd if=$dev of=/tmp/opgpu.ko bs=512 "
                       f"count={blocks} 2>/dev/null; truncate -s {self.kolen} /tmp/opgpu.ko; "
                       "kldload /tmp/opgpu.ko; sleep 1; dmesg | grep opgpu0")

    def close(self):
        try:
            self.c.send("poweroff\r")
            self.c.expect(r"Uptime|Powering off|halted", 120)
        except (TimeoutError, EOFError, OSError):
            pass
        try:
            self.c.quit()
        except OSError:
            pass  # QEMU already gone (it can abort after a back-end death)
        time.sleep(1)
        self.be.kill()

    def qemu_errors(self):
        log = open(os.path.join(self.out, "console.log"), "rb").read().decode("utf-8", "replace")
        return [l for l in log.splitlines() if l.startswith("qemu-system") and "TCG doesn't support" not in l]


def scenario_shm(a):
    b = Boot(a, os.path.join(a.out, "shm"), a.qemu, backend_args=["--shmem", str(a.shmem)])
    res = {}
    try:
        res["attach"] = b.login_and_load()
        res["shm_size"] = b.sh("sysctl -n dev.opgpu.0.shm_size")
        for wait in (0, 1):
            b.sh(f"sysctl dev.opgpu.0.wait={wait} >/dev/null")
            for kind in ("shm", "ram"):
                for mb in (16, 64, min(256, a.shmem)):
                    key = f"{kind} {mb}MB wait={'poll' if wait else 'intr'}"
                    b.sh(f"sysctl dev.opgpu.0.{kind}_bench={mb} >/dev/null")  # warm-up
                    res[key] = b.sh(f"sysctl dev.opgpu.0.{kind}_bench={mb} >/dev/null; "
                                    "sysctl -n dev.opgpu.0.bench_result")
        res["ping"] = b.sh("sysctl dev.opgpu.0.wait=0 >/dev/null; sysctl dev.opgpu.0.ping=2000 >/dev/null; "
                           "sysctl -n dev.opgpu.0.result")
    except (TimeoutError, EOFError) as e:
        res["FAIL"] = repr(e)
    finally:
        b.close()
    res["qemu"] = b.qemu_errors()
    res["backend"] = open(os.path.join(b.out, "backend-1.log")).read().strip().splitlines()[-3:]
    return res


def scenario_restart(a, name, qemu, chardev_extra):
    b = Boot(a, os.path.join(a.out, name), qemu, chardev_extra=chardev_extra)
    res = {}
    try:
        res["attach"] = b.login_and_load()
        res["before"] = b.sh("sysctl dev.opgpu.0.ping=1000 >/dev/null; sysctl -n dev.opgpu.0.result")
        # A long run; the back end dies 3 s in and a new one starts 1 s later. A 5 s timeout lets
        # a request ride out the gap if the transport survives.
        b.sh("sysctl dev.opgpu.0.timeout_ms=5000 >/dev/null")
        tag = "RB-LONG-DONE"
        start = len(b.c.buf)
        b.c.send(f"sysctl dev.opgpu.0.ping=150000 >/dev/null; sysctl -n dev.opgpu.0.result; echo {tag}\r")
        time.sleep(3)
        b.be.kill()
        b.be.wait()
        t_kill = time.time()
        time.sleep(1)
        b.be = b.start_backend()
        res["gap_s"] = round(time.time() - t_kill, 2)
        b.c.expect(rf"\n{tag}", 900)
        res["during"] = b.c.buf[start:].decode("utf-8", "replace").replace("\r", "").split("\n")[-2].strip()
        res["after"] = b.sh("sysctl dev.opgpu.0.timeout_ms=1000 >/dev/null; sysctl dev.opgpu.0.ping=500 "
                            ">/dev/null; sysctl -n dev.opgpu.0.result")
        res["reset"] = b.sh("sysctl dev.opgpu.0.reset=1 2>&1; sysctl -n dev.opgpu.0.resets")
        res["after_reset"] = b.sh("sysctl dev.opgpu.0.ping=500 >/dev/null; sysctl -n dev.opgpu.0.result")
    except (TimeoutError, EOFError) as e:
        res["FAIL"] = repr(e)
    finally:
        b.close()
    res["qemu"] = b.qemu_errors()
    res["backends"] = {os.path.basename(p): open(p).read().strip().splitlines()[-2:]
                       for p in sorted(glob.glob(os.path.join(b.out, "backend-*.log")))}
    return res


def scenario_fds(a):
    b = Boot(a, os.path.join(a.out, "fds"), a.qemu)
    res = {}
    try:
        res["attach"] = b.login_and_load()
        for i in range(10):
            res[f"cycle {i}"] = b.sh("kldunload opgpu; kldload /tmp/opgpu.ko; sysctl dev.opgpu.0.ping=200 "
                                     ">/dev/null; sysctl -n dev.opgpu.0.result | cut -d' ' -f1-3")
    except (TimeoutError, EOFError) as e:
        res["FAIL"] = repr(e)
    finally:
        b.close()
    log = open(os.path.join(b.out, "backend-1.log")).read()
    res["fds at ring starts"] = re.findall(r"(\d+) fds open", log)
    return res


def scenario_harden(a, qemu, chardev_extra):
    """op-bmr.25: timeout validation, unload during a run, the dead-transport rule of SPEC v1 and
    (on the reconnecting QEMU) recovery by reset. Returns (results, failures)."""
    b = Boot(a, os.path.join(a.out, "harden"), qemu, chardev_extra=chardev_extra)
    res, fails = {}, []

    def check(name, ok, detail=""):
        res[name] = ("PASS " if ok else "FAIL ") + str(detail)[:300]
        if not ok:
            fails.append(name)
    try:
        res["attach"] = b.login_and_load()
        o = b.sh("sysctl dev.opgpu.0.timeout_ms=0 2>&1; sysctl dev.opgpu.0.timeout_ms=-5 2>&1;"
                 " sysctl dev.opgpu.0.timeout_ms=70000 2>&1; sysctl -n dev.opgpu.0.timeout_ms")
        check("timeout_ms 0, -5 and 70000 refused", o.count("Invalid argument") == 3
              and o.strip().endswith("1000"), o)
        o = b.sh("sysctl dev.opgpu.0.ping=500 >/dev/null; sysctl -n dev.opgpu.0.result")
        check("ping 500", o.startswith("n=500 err=0"), o)
        o = b.sh("(sysctl dev.opgpu.0.ping=300000 >/dev/null 2>&1 &); sleep 2; t0=$(date +%s); kldunload opgpu;"
                 " echo unload-rc=$?; t1=$(date +%s); echo unload-took=$((t1 - t0)); echo alive")
        check("kldunload opgpu during a ping run", "unload-rc=0" in o and "alive" in o, o)
        m = re.search(r"unload-took=(\d+)", o)
        check("kldunload stops the run instead of waiting for it (<= 3 s)",
              m is not None and int(m.group(1)) <= 3, o)
        o = b.sh("kldload /tmp/opgpu.ko; sleep 1; sysctl dev.opgpu.0.ping=200 >/dev/null;"
                 " sysctl -n dev.opgpu.0.result")
        check("reload after the unload", "n=200 err=0" in o, o)
        o = b.sh("sysctl dev.opgpu.0.ram_bench=65 2>&1; sysctl dev.opgpu.0.ram_bench=64 >/dev/null;"
                 " sysctl -n dev.opgpu.0.bench_result")
        check("ram_bench: 65 MB refused, 64 MB sums right", "Invalid argument" in o and "sum_ok=1" in o, o)
        b.sh("sysctl dev.opgpu.0.timeout_ms=200 >/dev/null")
        # A stopped back end: the SUM_RAM times out with the buffer still in the ring.
        b.be.send_signal(signal.SIGSTOP)
        o = b.sh("sysctl dev.opgpu.0.ram_bench=1 >/dev/null; sysctl -n dev.opgpu.0.bench_result;"
                 " sysctl -n dev.opgpu.0.bench_leaked")
        b.be.send_signal(signal.SIGCONT)
        check("a timed-out ram_bench leaves its buffer to the back end", "error=60" in o
              and o.strip().endswith("1"), o)
        o = b.sh("sleep 1; sysctl dev.opgpu.0.ping=100 >/dev/null; sysctl -n dev.opgpu.0.result")
        check("the late SUM_RAM reply is reaped as stale, pings go on", "n=100 err=0" in o
              and "stale=0 " not in o, o)
        b.be.kill()
        b.be.wait()
        o = b.sh("sysctl dev.opgpu.0.ping=40 2>&1; sysctl -n dev.opgpu.0.dead; sysctl -n dev.opgpu.0.result")
        check("all slots timed out: transport dead", o.split("\n")[-2].strip() == "1"
              if "\n" in o else False, o)
        o = b.sh("t0=$(date +%s); sysctl dev.opgpu.0.ping=1000 2>&1; t1=$(date +%s);"
                 " echo took=$((t1 - t0)); dmesg | grep -c 'transport dead'")
        m = re.search(r"took=(\d+)", o)
        check("a dead transport fails at once and logs once", m is not None and int(m.group(1)) <= 1
              and o.strip().endswith("1"), o)
        # Recovery needs a QEMU that survives a guest reset after a back-end death; QEMU 11.1.2 on
        # macOS aborts there (docs/research/opgpu-vhost-robust.md), so it is opt-in (Legion).
        if a.recover:
            b.be = b.start_backend()
            time.sleep(3)
            o = b.sh("sysctl dev.opgpu.0.reset=1 2>&1; sysctl -n dev.opgpu.0.dead;"
                     " sysctl dev.opgpu.0.timeout_ms=1000 >/dev/null; sysctl dev.opgpu.0.ping=200 >/dev/null;"
                     " sysctl -n dev.opgpu.0.result")
            check("reset after reconnect clears the dead state", "\n0\n" in "\n" + o + "\n"
                  and "n=200" in o, o)
    except (TimeoutError, EOFError) as e:
        res["FAIL"] = repr(e)
        fails.append("session")
    finally:
        b.close()
    res["qemu"] = b.qemu_errors()
    return res, fails


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--qemu", required=True)
    ap.add_argument("--qemu-rc", help="QEMU with vhost-user-base-reconnect.patch")
    ap.add_argument("--backend", required=True)
    ap.add_argument("--ko")
    ap.add_argument("--mem", default="4G")
    ap.add_argument("--shmem", type=int, default=256, help="BAR 4 region in MB (power of two)")
    ap.add_argument("--scenarios", default="shm,restart,restart-rc")
    ap.add_argument("--recover", action="store_true",
                    help="harden: also restart the back end and reset (QEMU must survive it)")
    ap.add_argument("--out", default=os.path.join(OBJ, "rb"))
    ap.add_argument("--socketpair", action="store_true", help="inherited connected sockets; shm/fds/harden only")
    a = ap.parse_args()
    if a.socketpair and (a.recover or any(s not in ('shm','fds','harden') for s in a.scenarios.split(','))):
        ap.error("--socketpair supports shm,fds,harden without reconnect")
    a.ko = a.ko or find_ko()
    os.makedirs(a.out, exist_ok=True)
    failed = []
    for sc in a.scenarios.split(","):
        if sc == "harden":
            q, extra = (a.qemu_rc, ",reconnect-ms=500") if a.qemu_rc and a.recover else (a.qemu, "")
            res, f = scenario_harden(a, q, extra)
            failed += f
        elif sc == "shm":
            res = scenario_shm(a)
        elif sc == "fds":
            res = scenario_fds(a)
        elif sc == "restart":
            res = scenario_restart(a, "restart", a.qemu, "")
        elif sc == "restart-rc":
            if not a.qemu_rc:
                print("restart-rc: skipped (no --qemu-rc)")
                continue
            res = scenario_restart(a, "restart-rc", a.qemu_rc, ",reconnect-ms=500")
        else:
            sys.exit(f"unknown scenario {sc}")
        print(f"===== {sc}")
        for k, v in res.items():
            print(f"{k}: {v}")
        sys.stdout.flush()
    if failed:
        print("FAILED: " + ", ".join(failed))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
