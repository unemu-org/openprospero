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
    def __init__(self, cmd, log, env=None, pass_fds=()):
        self.p = subprocess.Popen(cmd, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE,
                                  stderr=subprocess.STDOUT, bufsize=0, env=env, pass_fds=pass_fds)
        os.set_blocking(self.p.stdin.fileno(), False)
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
            self.pump(min(left, 1.0), pattern)

    def pump(self, timeout, what="console"):
        """Append what the console sends within timeout to buf and the log. Keep calling it while
        waiting on another channel: a QEMU whose stdout pipe is full stops the guest's UART."""
        r, _, _ = select.select([self.p.stdout], [], [], timeout)
        if not r:
            return False
        data = os.read(self.p.stdout.fileno(), 65536)
        if not data:
            rc = self.p.poll()
            status = f" (status {rc})" if rc is not None else ""
            raise EOFError(f"QEMU console closed{status} while waiting for {what}\n"
                           + self.output_tail())
        self.buf += data
        self._stamp(data)
        self.log.write(data)
        self.log.flush()
        return True

    def output_tail(self):
        return "QEMU output (last 8192 bytes):\n" + (
            self.buf[-8192:].decode(errors="replace") or "<no output>")

    def wait_exit(self, timeout):
        """Log the console until QEMU exits (EOF on its stdout); TimeoutError if it does not,
        RuntimeError if it exits with a nonzero status or by a signal."""
        deadline = time.monotonic() + timeout
        while True:
            left = deadline - time.monotonic()
            if left <= 0:
                raise TimeoutError("QEMU exit")
            try:
                self.pump(min(left, 1.0), "QEMU exit")
            except EOFError:
                rc = self.p.wait(timeout=max(1, left))
                if rc != 0:
                    raise RuntimeError(f"QEMU exited with status {rc}\n{self.output_tail()}")
                return

    def send(self, s, timeout=60):
        # Slow typing: the emulated UART has a small FIFO. Neither a full pipe
        # nor UART pacing may keep recovery/teardown past the caller's budget.
        deadline = time.monotonic() + timeout
        fd = self.p.stdin.fileno()
        for ch in s.encode():
            while True:
                left = deadline - time.monotonic()
                if left <= 0:
                    raise TimeoutError("console write deadline")
                _, ready, _ = select.select([], [fd], [], left)
                if not ready:
                    raise TimeoutError("console write deadline")
                try:
                    os.write(fd, bytes([ch]))
                    break
                except BlockingIOError:
                    continue
            time.sleep(min(0.01, max(0, deadline - time.monotonic())))

    def quit(self, timeout=10):
        deadline = time.monotonic() + timeout
        try:
            self.send("\x01x", timeout=min(1, timeout))  # QEMU mux: C-a x
            self.p.wait(timeout=max(0, deadline - time.monotonic()))
        except (TimeoutError, OSError, subprocess.TimeoutExpired):
            # run.sh execs QEMU, so this also works when its stdin is wedged.
            self.p.kill()
            try:
                self.p.wait(timeout=1)
            except subprocess.TimeoutExpired:
                print("WARN  QEMU did not exit after kill", file=sys.stderr)
        finally:
            self.p.stdin.close()
            self.p.stdout.close()


class Channel:
    """The guest's results port (amd64 COM2 /dev/cuau1; arm64 virtio /dev/ttyV0.1),
    which tools/qemu/run.sh writes to the host
    file $RESULTS. Only what the guest writes to that port arrives here: kernel printf, syslog and
    DDB stay on the console. While waiting, the console is drained, and a kernel panic on it ends
    the wait at once instead of after the timeout. The match is not anchored to a line start:
    vpanic() prints no leading newline, so its text can follow a partial console line."""

    PANIC = re.compile(rb"panic: |Fatal trap ")

    def __init__(self, path, console):
        self.path = path
        self.console = console
        self.f = None
        self.buf = b""
        self.pos = 0
        self.receipts = []  # (ending byte offset, monotonic receipt time) for step profiling
        self.cpos = len(console.buf) if console else 0  # console scanned for a panic up to here

    def _read(self):
        if self.f is None:
            try:
                self.f = open(self.path, "rb")
            except FileNotFoundError:  # QEMU creates it when it starts
                return
        data = self.f.read()
        if data:
            self.buf += data
            self.receipts.append((len(self.buf), time.monotonic()))

    def check_panic(self, what="the result channel"):
        """Drain what the console has already sent; raise if a kernel panic is on it."""
        if self.console is None:
            return
        try:
            while self.console.pump(0, what):
                pass
        except EOFError:  # QEMU has exited; everything it sent is in buf
            pass
        # Rescan the last partial line too: "panic: " may have arrived in two pieces.
        start = max(0, min(self.cpos, len(self.console.buf) - 16))
        if self.PANIC.search(self.console.buf, start):
            raise RuntimeError(f"guest panic on the console while waiting for {what}")
        self.cpos = len(self.console.buf)

    def expect(self, pattern, timeout):
        rx = re.compile(pattern.encode())
        deadline = time.monotonic() + timeout
        while True:
            self._read()
            m = rx.search(self.buf, self.pos)
            # A result counts only if the console, drained first, shows no panic.
            self.check_panic(pattern)
            if m:
                self.pos = m.end()
                return m
            left = deadline - time.monotonic()
            if left <= 0:
                raise TimeoutError(pattern)
            if self.console is not None:
                self.console.pump(min(left, 0.05), pattern)
            else:
                time.sleep(min(left, 0.05))

    def close(self):
        if self.f is not None:
            self.f.close()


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
        except (TimeoutError, EOFError, OSError) as e:
            message = f"\nSMOKE FAIL after {c.elapsed():.1f}s: {type(e).__name__}: {e}"
            print(message, file=sys.stderr)
            log.write((message + "\n").encode())
            log.flush()
            print(res)
            return 1
        finally:
            c.quit()
    print()
    for k, v in res.items():
        print(f"SMOKE {k}: {v:.1f}s" if isinstance(v, float) else f"SMOKE {k}: {v}")
    return 0 if res.get("backtrace") else 1


if __name__ == "__main__":
    sys.exit(main())
