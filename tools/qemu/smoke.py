#!/usr/bin/env python3
"""Boot smoke test for the OpenProspero image over the serial console.

Boots tools/qemu/run.sh, logs in as root, prints basic system facts,
triggers a panic with `sysctl debug.kdb.panic=1` and checks that a
backtrace appears on the console. Writes the full console log to --log.
Stdlib only, so it runs the same on macOS and Linux.

Exit code 0 = shell reached and panic backtrace seen.
"""
import argparse
import datetime
import os
import re
import select
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))


class Console:
    def __init__(self, cmd, log):
        self.p = subprocess.Popen(cmd, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE,
                                  stderr=subprocess.STDOUT, bufsize=0)
        self.buf = b""
        self.pos = 0
        self.log = log
        self.t0 = time.monotonic()
        # Complete lines with the host's UTC time of receipt, HH:MM:SS.mmm, the
        # way ps4-abi record stamps the console's klog (hardware-schema.md).
        self.lines = []
        self._partial = b""

    def _stamp(self, data):
        self._partial += data
        *done, self._partial = self._partial.split(b"\n")
        now = datetime.datetime.now(datetime.timezone.utc)
        stamp = now.strftime("%H:%M:%S.") + f"{now.microsecond // 1000:03d}"
        for line in done:
            self.lines.append((stamp, line.rstrip(b"\r")))

    def elapsed(self):
        return time.monotonic() - self.t0

    def expect(self, pattern, timeout):
        rx = re.compile(pattern.encode())
        deadline = time.monotonic() + timeout
        while True:
            m = rx.search(self.buf, self.pos)
            if m:
                self.pos = m.end()
                return m
            left = deadline - time.monotonic()
            if left <= 0:
                raise TimeoutError(pattern)
            r, _, _ = select.select([self.p.stdout], [], [], min(left, 1.0))
            if r:
                data = os.read(self.p.stdout.fileno(), 65536)
                if not data:
                    raise EOFError(pattern)
                self.buf += data
                self._stamp(data)
                self.log.write(data)
                self.log.flush()

    def send(self, s):
        # Slow typing: the emulated UART has a small FIFO.
        for ch in s.encode():
            self.p.stdin.write(bytes([ch]))
            self.p.stdin.flush()
            time.sleep(0.01)

    def quit(self):
        try:
            self.p.stdin.write(b"\x01x")  # QEMU monitor escape: C-a x
            self.p.stdin.flush()
            self.p.wait(10)
        except Exception:
            self.p.kill()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--log", default="smoke-console.log")
    ap.add_argument("--boot-timeout", type=float, default=900)
    ap.add_argument("qemu_args", nargs="*")
    a = ap.parse_args()

    cmd = [os.path.join(HERE, "run.sh")] + a.qemu_args
    with open(a.log, "wb") as log:
        c = Console(cmd, log)
        res = {}
        try:
            c.expect(r"Booting \[|Loading kernel|/boot/kernel/kernel", a.boot_timeout)
            res["loader"] = c.elapsed()
            c.expect(r"login: ", a.boot_timeout)
            res["login_prompt"] = c.elapsed()
            c.send("root\r")
            c.expect(r"# $|# \Z|root@[^ ]+:~ # ", 120)
            res["shell"] = c.elapsed()
            c.send("uname -a; sysctl hw.model hw.ncpu kern.osreldate; "
                   "sysctl debug.kdb.available debug.kdb.current; "
                   "grep -E 'Features|AMD Features|Structured|XSAVE|TSC:' /var/run/dmesg.boot; "
                   "echo SMOKE-INFO-DONE\r")
            c.expect(r"\nSMOKE-INFO-DONE", 120)
            c.send("sysctl debug.kdb.panic=1\r")
            c.expect(r"panic: ", 120)
            res["panic"] = c.elapsed()
            m = c.expect(r"db> ", 120)
            tail = c.buf[-8192:].decode(errors="replace")
            res["backtrace"] = ("KDB: stack backtrace" in tail
                                or "Tracing pid" in tail)
            c.send("bt\r")
            c.expect(r"db> ", 60)
        except (TimeoutError, EOFError) as e:
            print(f"\nSMOKE FAIL waiting for {e!r} after {c.elapsed():.1f}s",
                  file=sys.stderr)
            c.quit()
            print(res)
            return 1
        c.quit()
    print()
    for k, v in res.items():
        print(f"SMOKE {k}: {v:.1f}s" if isinstance(v, float) else f"SMOKE {k}: {v}")
    return 0 if res.get("backtrace") else 1


if __name__ == "__main__":
    sys.exit(main())
