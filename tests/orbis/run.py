#!/usr/bin/env python3
"""F3 kernel-lab test: build the test files, put them in the image, boot it, check the Orbis
personality, the hello experiment and DTrace. Exit status 0 only when every check passes.
Stdlib only, like tools/qemu/smoke.py; this is what CI runs (op-bmr.2).

  tests/orbis/run.py                  build.py + mkimage.sh (needs build.sh kernel/world first) + boot
  tests/orbis/run.py --no-image       boot the existing image
  ACCEL=kvm tests/orbis/run.py        on Legion

Writes <out>/console.log, <out>/checks.txt and, per experiment, <out>/runs/<date>-<name>/run.klog
in the console's klog format (tests/orbis/klog.py).
"""
import argparse
import datetime
import json
import os
import re
import subprocess
import sys
import tomllib

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
sys.path.insert(0, os.path.join(REPO, "tools", "qemu"))
sys.path.insert(0, HERE)
from smoke import Console  # noqa: E402
import klog  # noqa: E402

# The ENOSYS probes the syscalls image calls, read by the same code that keeps them free of
# live records (tools/contracts/contracts.py check).
sys.path.insert(0, os.path.join(REPO, "tools", "contracts"))
import contracts  # noqa: E402
PROBES = contracts.probe_defines(REPO)
INSIDE, BEYOND = PROBES["ENOSYS_PROBE_INSIDE"][0], PROBES["ENOSYS_PROBE_BEYOND"][0]

DTRACE = (
    "dtrace -q -o /tmp/dt.out "
    "-n 'BEGIN { printf(\"DTRACE-READY\\n\"); }' "
    "-n 'syscall:orbis::entry /execname == \"syscalls\"/ "
    "{ printf(\"DT entry %s %x %x %x\\n\", probefunc, arg0, arg1, arg2); }' "
    "-n 'syscall:orbis::return /execname == \"syscalls\"/ "
    "{ printf(\"DT return %s = %d errno %d\\n\", probefunc, (int)arg0, errno); }' "
    "-n 'orbis:::nosys { printf(\"DT nosys %d %s\\n\", (int)arg0, execname); }' "
    "-n 'sce:::mdbg-out-text { printf(\"DT mdbg %s %s\\n\", execname, stringof(arg1)); }' "
    "-n 'syscall:orbis:dynlib_*:return /execname == \"dynlib_test\"/ "
    "{ printf(\"DT dynlib %s = %d errno %d\\n\", probefunc, (int)arg0, errno); }' "
    "-n 'syscall:orbis:orbis_kevent:return /execname == \"events\"/ "
    "{ printf(\"DT return %s = %d errno %d\\n\", probefunc, (int)arg0, errno); }' "
    # op-5xv.4: both providers, each for its own half of the parallel test.
    "-n 'syscall:orbis::entry /execname == \"parallel_orbis\"/ "
    "{ printf(\"DT par orbis %d %s\\n\", pid, probefunc); }' "
    "-n 'syscall:freebsd::entry /execname == \"parallel_native\"/ "
    "{ printf(\"DT par native %d %s\\n\", pid, probefunc); }' &"
    " i=0; until grep -q DTRACE-READY /tmp/dt.out 2>/dev/null || [ $i -ge 120 ];"
    " do sleep 1; i=$((i+1)); done; echo dtrace-waited=$i"
)


def rc_of(out):
    """The `name=<integer>` lines a step echoed, each on a line of its own. The typed command is
    part of the output too, but there the value is still `$?` or `$w`, so it never matches."""
    return {m.group(1): int(m.group(2))
            for m in re.finditer(r"^([a-z][a-z-]*)=(\d+)$", out, re.M)}


class Run:
    def __init__(self, console):
        self.c = console
        self.n = 0
        self.results = []
        self.passed = set()  # (test file, check name) for anchors in contracts/orbis/syscalls.toml

    def sh(self, cmd, timeout=600):
        tag = f"F3-STEP-{self.n}-DONE"
        self.n += 1
        start = len(self.c.buf)
        self.c.send(cmd + f"; echo {tag}\r")
        self.c.expect(rf"\n{tag}", timeout)
        return self.c.buf[start:].decode("utf-8", "replace").replace("\r", "")

    def image(self, src, out, klog=None, tag=None):
        """Remember the checks a test image printed as passed: "ok   <name>" on its own line,
        or, for an image that logs through 601 (klog = its process name), the console's
        "[<pid> <klog>] <tag> ok   <name>". Only that process's lines count."""
        head = (rf"\[\d+ {re.escape(klog)}\] " if klog else "") + \
            (re.escape(tag) + " " if tag else "")
        line = re.compile(rf"^{head}ok   (.+?)\s*$", re.M)
        self.passed.update((src, m.group(1)) for m in line.finditer(out))

    def check(self, name, ok, detail=""):
        self.results.append((name, bool(ok), detail))
        if ok:
            self.passed.add(("tests/orbis/run.py", name))
        print(f"{'PASS' if ok else 'FAIL'}  {name}" + (f"  ({detail})" if detail and not ok else ""))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=os.path.join(
        os.environ.get("MAKEOBJDIRPREFIX", os.path.expanduser("~/src/orbkit-dev/obj")),
        "tests-orbis"))
    ap.add_argument("--no-build", action="store_true", help="reuse <out>/extra")
    ap.add_argument("--no-image", action="store_true", help="boot the existing image")
    ap.add_argument("--ps4abi", default=os.environ.get(
        "PS4ABI_CONSOLE_RUN", os.path.expanduser("~/src/orbis-ports/ps4-abi-console-run")))
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)

    if not a.no_build:
        subprocess.run([sys.executable, os.path.join(HERE, "build.py"), "--out", a.out,
                        "--ps4abi", a.ps4abi], check=True, stdout=subprocess.DEVNULL)
    if not a.no_image:
        env = dict(os.environ, IMAGE_EXTRA=os.path.join(a.out, "extra"))
        with open(os.path.join(a.out, "mkimage.log"), "w") as f:
            subprocess.run([os.path.join(REPO, "tools", "build", "mkimage.sh")], env=env,
                           check=True, stdout=f, stderr=subprocess.STDOUT)
    manifest = json.load(open(os.path.join(a.out, "payloads.json")))

    log = open(os.path.join(a.out, "console.log"), "wb")
    c = Console([os.path.join(REPO, "tools", "qemu", "run.sh")], log)
    r = Run(c)
    try:
        c.expect(r"login: ", 900)
        c.send("root\r")
        c.expect(r"root@[^ ]+:~ # ", 120)

        # The loader loads orbis.ko (boot/loader.conf, tools/build/mkimage.sh); the DTrace
        # modules stay manual. kldload -n skips a module that is already loaded.
        o = r.sh("cd /root/orbis; kldstat -n orbis")
        r.check("orbis.ko is loaded at boot", "orbis.ko" in o, o)

        o = r.sh("kldload -n orbis systrace_orbis sdt; echo load-rc=$?; kldstat | grep -E 'orbis|systrace|sdt'")
        r.check("systrace_orbis and sdt load beside orbis", rc_of(o).get("load-rc") == 0
                and "orbis.ko" in o and "systrace_orbis.ko" in o and "sdt.ko" in o, o)

        o = r.sh(DTRACE, 300)
        m = re.search(r"dtrace-waited=(\d+)", o)
        r.check("dtrace starts", m and int(m.group(1)) < 120, o)

        o = r.sh("./syscalls; echo rc=$?")
        r.image("tests/orbis/images/syscalls.c", o)
        r.check("syscalls image: every check passes", "rc=0" in o and "FAIL" not in o, o)

        o = r.sh("./exp-loader-hello601; echo rc=$?")
        r.check("exp-loader runs hello601", "rc=0" in o and "<118>run.end hello601" in o, o)

        o = r.sh("./exp-loader-hello; echo rc=$?")
        r.check("exp-loader runs ps4-abi's hello", "rc=0" in o and "<118>run.end hello" in o, o)

        o = r.sh("./pages; echo rc=$?")
        r.image("tests/orbis/images/pages.c", o)
        r.check("S07 pages: 16 KiB page semantics", "rc=0" in o and "FAIL" not in o, o)
        o = r.sh("./exp-loader-pages16k; echo rc=$?")
        r.check("S07 pages16k payload runs in the VM", "rc=0" in o and "<118>run.end pages16k" in o, o)

        o = r.sh("./exp-loader-pages16k_unmap; echo rc=$?")
        r.check("S07 munmap of 4 KiB removes the whole 16 KiB page (read faults)",
                "reading byte 0 next" in o and "only 4 KiB" not in o and "rc=0" not in o, o)

        o = r.sh("./pages_mprotect; echo rc=$?")
        r.check("S07 mprotect inside a 16 KiB page covers the whole page", "rc=138" in o
                and "went through" not in o, o)

        # Two stack limits, below and above 2 MiB: the fixed Sony main stack ignores both.
        o = r.sh("sh -c 'ulimit -s 200 && ulimit -d 4100 && exec ./boundaries $$ 200'; echo boundaries-rc=$?;"
                 " sh -c 'ulimit -s 8192 && ulimit -d 4100 && exec ./boundaries $$ 8192';"
                 " echo boundaries-big-rc=$?")
        r.image("tests/orbis/images/boundaries.c", o)
        r.check("op-s98.14: no two mappings of a Sony process share a 16 KiB page (MAP_STACK region,"
                " fixed 2 MiB main stack with a 16 KiB guard under RLIMIT_STACK 200 KiB and 8 MiB);"
                " widened munmap and mprotect change only the named mapping; wrapping ranges fail EINVAL",
                rc_of(o).get("boundaries-rc") == 0 and rc_of(o).get("boundaries-big-rc") == 0
                and "FAIL" not in o, o)
        # The same layout questions for a FreeBSD process: the Sony-only changes leave it alone.
        o = r.sh("sh -c 'ulimit -s 200 && exec proccontrol -m aslr -s disable ./boundaries_native $$ grow';"
                 " echo native-rc=$?")
        r.image("tests/orbis/images/boundaries_native.c", o)
        r.check("op-s98.14: a FreeBSD process keeps FreeBSD's MAP_STACK, stack limit and shared page",
                rc_of(o).get("native-rc") == 0 and "FAIL" not in o, o)
        # A native process lowers a running Sony process's RLIMIT_STACK through kern.proc.rlimit
        # (root, 8 MiB inherited, 200 KiB set). The Sony process reads min(limit, 2 MiB) rounded
        # down to 16 KiB (orbis_fixlimit): 192 KiB. kern_proc_setrlimit then makes the stack below
        # top - 192 KiB inaccessible, a 16 KiB-aligned part of the fixed stack, and nothing else
        # changes. Snapshots: procstat must succeed and list the stack and the guard.
        o = r.sh("(sh -c 'ulimit -s 8192 && exec ./spin' > /dev/null &); w=0; while ! pgrep -x spin"
                 " > /dev/null; do w=$((w+1)); if [ $w -ge 100 ]; then ps ax; break; fi; sleep 0.1; done;"
                 " P=$(pgrep -x spin); procstat -v $P > /tmp/m1; echo snap-one=$?; ./rlimit_native $P 200;"
                 " echo helper-rc=$?; procstat -v $P > /tmp/m2; echo snap-two=$?;"
                 " awk 'NR>1 {print \"MAPA\", $2, $3, $4, $10}' /tmp/m1;"
                 " awk 'NR>1 {print \"MAPB\", $2, $3, $4, $10}' /tmp/m2; pkill -x spin")
        v = rc_of(o)
        snap = {t: sorted((int(m.group(1), 16), int(m.group(2), 16), m.group(3), m.group(4))
                          for m in re.finditer(rf"^{t} (0x[0-9a-f]+) (0x[0-9a-f]+) (\S+) (\S+)$", o, re.M))
                for t in ("MAPA", "MAPB")}
        sa, sb = snap["MAPA"], snap["MAPB"]
        top = next((x[0] for x in sa if x[3] == "ph"), 0)
        stack, guard = (top - 0x200000, top, "rw-", "sw"), (top - 0x204000, top - 0x200000, "---", "gd")
        want = sorted([x for x in sa if x != stack] + [(top - 0x200000, top - 0x30000, "---", "sw"),
                                                      (top - 0x30000, top, "rw-", "sw")])
        r.check("op-s98.14: kern.proc.rlimit lowering a Sony process's RLIMIT_STACK to 200 KiB reads"
                " 192 KiB and makes only the stack below top - 192 KiB inaccessible (16 KiB-aligned);"
                " no other mapping changes", v.get("snap-one") == 0 and v.get("snap-two") == 0
                and v.get("setrl-errno") == 0 and v.get("readback-errno") == 0
                and v.get("readback-cur") == 0x30000 and v.get("readback-max") == 0x30000
                and top != 0 and stack in sa and guard in sa and len(sa) >= 5 and sb == want, o)

        # Unprivileged (nobody, inherited hard limit 200 KiB): a request above the hard limit fails
        # EPERM; lowering to 64 KiB works; raising again to 2 MiB fails EPERM. The stored limit is
        # at most what was requested, so it can only go down.
        o = r.sh("cp /root/orbis/spin /root/orbis/rlimit_native /tmp/ && chmod 755 /tmp/spin"
                 " /tmp/rlimit_native && (su -m nobody -c 'ulimit -s 200 && exec /tmp/spin' > /dev/null"
                 " 2>&1 &); w=0; while ! pgrep -x -U nobody spin > /dev/null; do w=$((w+1)); if [ $w -ge"
                 " 100 ]; then ps ax; break; fi; sleep 0.1; done; P=$(pgrep -x -U nobody spin);"
                 " su -m nobody -c \"/tmp/rlimit_native $P 8192 above\";"
                 " su -m nobody -c \"/tmp/rlimit_native $P 64 lower\";"
                 " su -m nobody -c \"/tmp/rlimit_native $P 2048 raise\"; pkill -x -U nobody spin")
        v = rc_of(o)
        r.check("op-s98.14: unprivileged, a Sony process's stack limit cannot be raised above the"
                " inherited hard limit, not even after lowering it (no elevation through orbis_fixlimit)",
                v.get("above-setrl-errno") == 1 and v.get("above-readback-max") == 0x30000
                and v.get("lower-setrl-errno") == 0 and v.get("lower-readback-max") == 0x10000
                and v.get("raise-setrl-errno") == 1 and v.get("raise-readback-cur") == 0x10000
                and v.get("raise-readback-max") == 0x10000, o)
        # RLIMIT_AS below what the fixed stack needs: exec fails cleanly (the process dies with
        # the error printed), no panic; a limit with room for it runs the image.
        # (imgact_sce's uprintf goes to the terminal, so it is read from the console output.)
        o = r.sh("sh -c 'ulimit -v 1024 && exec ./syscalls'; echo vlow-rc=$?;"
                 " sh -c 'ulimit -v 65536 && exec ./syscalls' > /dev/null 2>&1; echo vok-rc=$?")
        v = rc_of(o)
        r.check("op-s98.14: RLIMIT_AS too low for the 2 MiB stack fails the Sony exec with ENOMEM;"
                " a larger one runs it", v.get("vlow-rc", 0) != 0
                and "the main stack cannot be mapped (error 12)" in o and v.get("vok-rc") == 0, o)

        o = r.sh("./events; echo rc=$?")
        r.image("tests/orbis/images/events.c", o)
        r.check("S03 events: equeue on kqueue, Sony filters translated", "rc=0" in o
                and "FAIL" not in o, o)

        # op-5xv.4: a FreeBSD and an Orbis process at once (tests/orbis/parallel.sh).
        o = r.sh("cd /root/orbis; t0=$(date +%s); sh ./parallel.sh; echo rc=$?; "
                 "echo parallel-seconds=$(( $(date +%s) - t0 ))", 300)
        r.image("tests/orbis/images/parallel_orbis.c", o, tag="orbis:")
        r.image("tests/orbis/images/parallel_native.c", o, tag="native:")
        m = re.search(r"parallel: pids orbis (\d+) native (\d+)", o)
        par_pids = m.groups() if m else ("none", "none")
        r.check("parallel: 601 in the Orbis process prints its klog line (mdbg_service)",
                f"[{par_pids[0]} parallel_orbis] <118>parallel: 601 is mdbg_service in the Orbis "
                "process" in o, o)
        r.check("parallel: an Orbis and a FreeBSD process blocked in their own syscalls at once, "
                "in every round", "rc=0" in o and "parallel: both ABIs blocked at once" in o
                and "FAIL" not in o, o)
        r.check("parallel: emul shows Orbis ELF64 and FreeBSD ELF64 side by side",
                "parallel: emul of orbis/native: Orbis ELF64 FreeBSD ELF64" in o, o)
        r.check("parallel: an Orbis child of a FreeBSD shell, killed by SIGTERM, reported to its "
                "parent, and its table freed", re.search(
                    r"orbis status 143 .* native status 0", o) is not None and re.search(
                    r"sce_dynlib in use: before (\d+), while running \d+, after \1\b", o)
                is not None, o)

        # op-5xv.8: the privileged-call policy (withheld numbers, sysarch).
        o = r.sh("cd /root/orbis; ./privileged; echo rc=$?")
        r.image("tests/orbis/images/privileged.c", o)
        r.check("privileged image: every check passes", "rc=0" in o and "FAIL" not in o, o)

        # op-5xv.7: Sony clock ids.
        o = r.sh("cd /root/orbis; ./clocks; echo rc=$?")
        r.image("tests/orbis/images/clocks.c", o)
        r.check("clocks image: every check passes", "rc=0" in o and "FAIL" not in o, o)

        # dynlib_test's hostile-module checks (op-s98.7) need a FIFO and a noexec mount.
        r.sh("mkdir -p /tmp/nx && mount -t tmpfs -o noexec tmpfs /tmp/nx &&"
             " cp /root/orbis/dynlib/testmod.prx /tmp/nx/; rm -f /tmp/fifo.prx; mkfifo /tmp/fifo.prx")
        o = r.sh("cd /root/orbis/dynlib && ./dynlib_test; echo rc=$?; cd /root/orbis", 300)
        r.check("S04 dynlib_test: every check passes", "rc=0" in o and "FAIL" not in o, o)
        dyn_out = o
        r.image("tests/orbis/dynlib/main.c", o, klog="dynlib_test", tag="dynlib:")
        for what in [
            "594 of a module relocating its text fails ENOEXEC",
            "the failed 594 left nothing behind (592 count unchanged)",
            "594 of a module with a PT_LOAD not on a 16 KiB page fails ENOEXEC",
            "594 of a module whose strtab is outside DYNLIBDATA fails ENOEXEC",
            "594 of a FIFO fails at once",
            "594 of a device fails EACCES",
            "594 from a noexec mount fails EACCES",
            "594 of a directory fails EACCES",
            "the last 595 retires the handle (608 and 595 ESRCH, 592 lists 1)",
            "594 again loads a fresh copy with a new handle; code bound to the old one still runs",
        ]:
            r.check(f"dynlib hardening: {what}", f"dynlib: ok   {what}" in dyn_out, "")

        o = r.sh("cd /tmp && /root/orbis/crash; echo rc=$?; readelf -h crash.core | "
                 "grep -E 'Type:|Machine:'; cd /root/orbis")
        r.check("a crashing Sony process dumps an ELF core", "CORE" in o and "X86-64" in o, o)

        o = r.sh("sleep 2; kill %1; wait; cat /tmp/dt.out")
        for want, what in [
            (r"DT entry orbis_mdbg_service 7 ", "systrace: mdbg_service entry with op 7"),
            (r"DT return orbis_mdbg_service = -1 errno 78", "systrace: mdbg_service(3) ENOSYS"),
            (r"DT entry orbis_mmap 0 4000 3", "systrace: mmap arguments"),
            (r"DT return orbis_mmap = -1 errno 22", "systrace: mmap unknown prot EINVAL"),
            (r"DT return orbis_munmap = -1 errno 22", "systrace: munmap errno"),
            (r"DT return write = 16 errno 0", "systrace: write result"),
            (rf"DT nosys {INSIDE} syscalls", "orbis:::nosys inside the table"),
            (rf"DT nosys {BEYOND} syscalls", "orbis:::nosys beyond the table"),
            (r"DT mdbg exp-loader-hello60\S* <118>run.begin hello601", "sce:::mdbg-out-text"),
            (r"DT dynlib dynlib_process_needed_and_relocate = 0 errno 0", "systrace: 599"),
            (r"DT dynlib dynlib_get_info_ex = 0 errno 0", "systrace: 608"),
            (r"DT dynlib dynlib_dlsym = -1 errno 3", "systrace: 591 ESRCH"),
            (r"DT return orbis_kevent = 1 errno 0", "systrace: 363 kevent"),
        ]:
            r.check(what, re.search(want, o), "")
        # Both providers fired for the driver's two processes; no claim about order (timing).
        r.check("parallel: syscall:orbis fired for parallel_orbis (dynlib_dlsym) and "
                "syscall:freebsd for parallel_native (setcred), by their pids",
                f"DT par orbis {par_pids[0]} dynlib_dlsym" in o
                and f"DT par native {par_pids[1]} setcred" in o, f"pids {par_pids}")

        o = r.sh("dmesg | grep -E 'unknown syscall|sce: pid' | sort | uniq -c")
        r.check("parallel: the Orbis process's 304 logged as an unknown syscall",
                re.search(r"pid \d+ \(parallel_orbis\): unknown syscall 304", o) is not None, o)
        r.check("unknown syscall logged", f"unknown syscall {INSIDE}" in o
                and f"unknown syscall {BEYOND}" in o, o)
        r.check("unsupported mmap bit logged", "unsupported mmap: prot 0x11" in o, o)
        r.check("unsupported mdbg op logged", "unsupported mdbg_service: op 3" in o, o)

        # Hardening (op-5xv.6).
        o = r.sh("cd /root/orbis; ./badentry; echo badentry-rc=$?")
        r.check("imgact_sce refuses an entry outside the text segment", "outside the text segment" in o, o)
        o = r.sh("cd /root/orbis; B=$(vmstat -m | awk '$1==\"sce_dynlib\" {print $2}');"
                 " for i in 1 2 3 4 5 6 7 8 9 10; do ./badentry > /dev/null 2>&1; done;"
                 " A=$(vmstat -m | awk '$1==\"sce_dynlib\" {print $2}'); echo leak-before=$B leak-after=$A")
        m = re.search(r"leak-before=(\d*) leak-after=(\d*)", o)
        r.check("a refused Sony exec from a native shell frees its table (no sce_dynlib leak)",
                m is not None and m.group(1) == m.group(2), o)
        # Hostile executables (op-s98.7): refused by the loader, nothing leaked.
        # One shell command each: the image dies after exec replaced its address space.
        before = r.sh("vmstat -m | awk '$1==\"sce_dynlib\" {print \"leak=\" $2}'")
        for b, what in [("misaligned", "a PT_LOAD not on a 16 KiB page"),
                        ("overlap", "two PT_LOADs on one 16 KiB page"),
                        ("offwrap", "a p_offset + p_filesz that wraps around 2^64"),
                        ("tlsalign", "a PT_TLS alignment that is not a power of 2"),
                        ("tls2", "two PT_TLS")]:
            o = r.sh(f"cd /root/orbis; ./bad/{b}")
            r.check(f"dynlib hardening: an executable with {what} is refused (ENOEXEC)",
                    "cannot be loaded (error 8)" in o, o)
        after = r.sh("vmstat -m | awk '$1==\"sce_dynlib\" {print \"leak=\" $2}'")
        inuse = [re.findall(r"leak=(\d+)", x) for x in (before, after)]
        r.check("dynlib hardening: refused executables free their table",
                inuse[0] != [] and inuse[0] == inuse[1], f"{before} {after}")
        o = r.sh("echo reloc-log=$(dmesg | grep -c 'relocation at 0x100 outside its writable segments')")
        m = re.search(r"reloc-log=(\d+)", o)
        r.check("dynlib hardening: the refused text relocation is logged", m is not None and int(m.group(1)) > 0, o)
        # Counts, not marker text: the shell's "[1] Done (...)" notice repeats the background
        # command, so any text in it can show up in the output (rc_of).
        o = r.sh("rm -f /tmp/dm.fails; (f=0; i=0; while [ $i -lt 200 ]; do"
                 " sysctl -n kern.sce.dynlib_maps > /dev/null || f=$((f+1)); i=$((i+1)); done;"
                 " echo $f > /tmp/dm.fails) & s=0; for j in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do"
                 " ./syscalls > /dev/null || s=$((s+1)); done; wait; echo syscalls-fails=$s;"
                 " echo sysctl-fails=$(cat /tmp/dm.fails)")
        v = rc_of(o)
        r.check("kern.sce.dynlib_maps while Sony processes come and go",
                v.get("sysctl-fails") == 0 and v.get("syscalls-fails") == 0, o)
        # Unload and reload orbis.ko, which the loader loaded at boot. The block ends with the
        # module state it started with (orbis, systrace_orbis and sdt loaded), so later steps
        # keep the DTrace provider. Every result is read from a `name=value` line of its own
        # (rc_of), never from text that also appears in the typed command. The polls are capped
        # at 100 x 0.1 s; a cap that expires prints `ps` and fails its check.
        poll = ("w=0; while {cond}; do w=$((w+1)); if [ $w -ge 100 ]; then ps ax; break; fi;"
                " sleep 0.1; done; echo {name}=$w;")
        o = r.sh("kldunload systrace_orbis; echo dtrace-unload-rc=$?; (./spin > /dev/null &); "
                 + poll.format(cond="! pgrep -x spin > /dev/null", name="spin-up-polls") +
                 " kldunload orbis 2>&1; echo unload-busy-rc=$?; pkill -x spin; "
                 + poll.format(cond="pgrep -x spin > /dev/null", name="spin-gone-polls") +
                 " kldunload orbis 2>&1; echo unload-rc=$?; echo orbis-left=$(kldstat | grep -c orbis);"
                 " ./syscalls; echo noorbis-rc=$?; kldload orbis; echo reload-rc=$?;"
                 " ./syscalls > /dev/null; echo reload-syscalls-rc=$?;"
                 " kldload -n systrace_orbis sdt; echo dtrace-reload-rc=$?")
        v = rc_of(o)
        r.check("systrace_orbis unloads, so only a Sony process can hold orbis",
                v.get("dtrace-unload-rc") == 0, o)
        r.check("spin is running before the unload (bounded poll)", v.get("spin-up-polls", 100) < 100, o)
        r.check("kldunload orbis refused while a Sony process runs", v.get("unload-busy-rc") == 1
                and "Device busy" in o, o)
        r.check("spin is gone before the second unload (bounded poll)",
                v.get("spin-gone-polls", 100) < 100, o)
        r.check("kldunload of the boot-loaded orbis succeeds once no Sony process is left",
                v.get("unload-rc") == 0 and v.get("orbis-left") == 0, o)
        r.check("without orbis.ko a Sony image does not run", v.get("noorbis-rc", 0) != 0
                and "Exec format error" in o, o)
        r.check("orbis loads again and runs the syscalls image",
                v.get("reload-rc") == 0 and v.get("reload-syscalls-rc") == 0, o)
        r.check("systrace_orbis and sdt are loaded again (module state restored)",
                v.get("dtrace-reload-rc") == 0, o)

        c.send("poweroff\r")
        c.expect(r"Uptime|Powering off|halted", 300)
    except (TimeoutError, EOFError) as e:
        r.check("console session", False, f"waiting for {e!r} after {c.elapsed():.1f}s")
    finally:
        c.quit()
        log.close()

    # The experiments' klogs, cut the way the console's are.
    date = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%d")
    for name in ("hello601", "hello", "pages16k"):
        lines = klog.cut(c.lines, name)
        d = os.path.join(a.out, "runs", f"{date}-{name}")
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, "run.klog"), "w") as f:
            f.write("".join(l + "\n" for l in lines))
        if name == "hello601":
            commit = manifest["payloads"][name]["commit"]
            want = open(os.path.join(REPO, "tests", "experiments", "hello601.expected")).read()
            want = want.replace("{commit}", commit).splitlines()
            got = klog.text_of(lines)
            r.check("hello601 klog equals tests/experiments/hello601.expected", got == want,
                    f"got {got}")
        else:
            ref = os.path.join(a.ps4abi, "hardware", "2026-09-25-hello-9", "run.klog")
            if os.path.exists(ref):
                cons = klog.text_of(open(ref).read().splitlines())
                got = klog.text_of(lines)
                only_console = [l for l in cons if l not in got]
                only_vm = [l for l in got if l not in cons]
                with open(os.path.join(d, "diff-vs-console.txt"), "w") as f:
                    f.write("only on the console:\n" + "".join(f"  {l}\n" for l in only_console))
                    f.write("only in the VM:\n" + "".join(f"  {l}\n" for l in only_vm))
                # Informational: dlsym (591) is M2/M3, so the calls and the firmware stamp differ.
                print(f"INFO  hello vs console record: {len(only_console)} line(s) only on the "
                      f"console, {len(only_vm)} only in the VM ({d}/diff-vs-console.txt)")

    # S04 differential: the kernel's binding, TLS offsets and init against the host oracle that
    # reads the same images (tests/orbis/dynlib_oracle.py).
    try:
        import dynlib_oracle
        want = dynlib_oracle.expected(os.path.join(a.out, "extra", "root", "orbis", "dynlib"))
        got = [l[l.find("<118>"):].strip() for l in klog.text_of(
            [x.decode("utf-8", "replace") for _, x in c.lines]) if "<118>sce.dynlib" in l]
        for w in want:
            r.check(f"S04 oracle: {w[len('<118>sce.dynlib '):][:70]}", w in got, f"got {got}")
    except Exception as e:  # noqa: BLE001
        r.check("S04 oracle", False, repr(e))

    # Every live record whose test names a check (`<file>#<check name>`) needs that check passed
    # in this run (docs/research/m1-syscall-table.md, point 4).
    with open(os.path.join(REPO, "contracts", "orbis", "syscalls.toml"), "rb") as f:
        records = tomllib.load(f).get("syscall", [])
    anchored = [x for x in records if x.get("status") in ("partial", "implemented")
                and "#" in x.get("test", "")]
    unmet = [f"{x['nr']} {x['test']}" for x in anchored
             if tuple(x["test"].split("#", 1)) not in r.passed]
    r.check(f"contracts: the check each live record names passed ({len(anchored)} named)",
            not unmet, "; ".join(unmet))

    with open(os.path.join(a.out, "checks.txt"), "w") as f:
        for name, ok, detail in r.results:
            f.write(f"{'PASS' if ok else 'FAIL'}  {name}\n")
    failed = [n for n, ok, _ in r.results if not ok]
    print(f"{len(r.results) - len(failed)}/{len(r.results)} checks passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
