#!/usr/bin/env python3
"""S17 scenario on the serial console: load the Orbis personality and its
systrace provider, run the test image, trace it with DTrace.

Usage: tests/orbis/s17/run_s17.py --log console.log
Uses tools/qemu/smoke.py's Console; image needs IMAGE_EXTRA with root/s17/.
"""
import argparse
import os
import sys

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "..", "..", "tools", "qemu"))
from smoke import Console  # noqa: E402

STEPS = [
    # Without the module the image must not run (no ELF brand accepts it).
    "cd /root/s17; ./systrace_test; echo rc=$?",
    "kldload orbis && kldstat | grep orbis",
    "./systrace_test; echo rc=$?",
    "dmesg | grep 'orbis:'",
    # The provider. systrace_orbis pulls in dtrace and the native systrace.
    "kldload systrace_orbis && kldstat | grep -E 'systrace|dtrace'",
    "dtrace -l -n 'syscall:orbis::' | head -5; dtrace -l -n 'syscall:orbis::' | wc -l",
    "dtrace -lv -n 'syscall:orbis:orbis_test:entry' | sed -n '1,30p'",
    "dtrace -lv -n 'syscall:orbis:orbis_test:return' | sed -n '/Argument Types/,$p'",
    "dtrace -l -n 'systrace_orbis:::entry'; echo rc=$?",
    # Arguments, result and errno. dtrace -c cannot control the image
    # (libproc), so dtrace runs in the background and filters on execname.
    "dtrace -q -n 'syscall:orbis:orbis_test:entry "
    "{ printf(\"entry a=%d s=%s c=%d\\n\", arg0, copyinstr(arg1), arg2); }' "
    "-n 'syscall:orbis:orbis_test:return "
    "{ printf(\"return %d errno %d\\n\", (int)arg0, errno); }' -o /tmp/t1.out & "
    "sleep 8; ./systrace_test; echo rc=$?; sleep 2; kill %1; wait; cat /tmp/t1.out",
    "kldload sdt; dtrace -l -P orbis; "
    "dtrace -q -s ./orbis-syscalls.d -o /tmp/t2.out & "
    "sleep 8; ./systrace_test; sleep 2; kill %1; wait; cat /tmp/t2.out",
    # The native provider does not see Orbis calls.
    "dtrace -q -n 'syscall:freebsd:write:entry /execname == \"systrace_test\"/ "
    "{ printf(\"native write seen\\n\"); }' "
    "-n 'syscall:orbis:write:entry /execname == \"systrace_test\"/ "
    "{ printf(\"orbis write fd=%d len=%d\\n\", arg0, arg2); }' -o /tmp/t3.out & "
    "sleep 8; ./systrace_test >/dev/null; sleep 2; kill %1; wait; cat /tmp/t3.out",
    # libproc-based tools on the Sony-typed image.
    "dtrace -c ./systrace_test -n 'syscall:orbis::entry' 2>&1 | tail -2; "
    "truss ./systrace_test 2>&1 | tail -4",
    # Rate limit of the unknown-syscall line: 40 runs = 80 unknown calls.
    "dmesg -c >/dev/null; for i in $(jot 40); do ./systrace_test >/dev/null; done; "
    "dmesg | grep -c 'unknown syscall'",
]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--log", default="s17-console.log")
    ap.add_argument("--cmd", action="append",
                    help="run these commands instead of the scenario")
    a = ap.parse_args()
    steps = a.cmd or STEPS
    with open(a.log, "wb") as log:
        c = Console([os.path.join(HERE, "..", "..", "..", "tools", "qemu", "run.sh")], log)
        try:
            c.expect(r"login: ", 900)
            c.send("root\r")
            c.expect(r"root@[^ ]+:~ # ", 120)
            for i, cmd in enumerate(steps):
                c.send(cmd + f"; echo S17-STEP-{i}-DONE\r")
                c.expect(rf"\nS17-STEP-{i}-DONE", 600)
            c.send("poweroff\r")
            c.expect(r"Uptime|Powering off|The operating system has halted", 300)
        except (TimeoutError, EOFError) as e:
            print(f"S17 FAIL waiting for {e!r} after {c.elapsed():.1f}s", file=sys.stderr)
            c.quit()
            return 1
        c.quit()
    print("S17 scenario done")
    return 0


if __name__ == "__main__":
    sys.exit(main())
