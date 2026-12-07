#!/usr/bin/env python3
"""F3 kernel-lab test: build the test files, put them in the image, boot it, check the Orbis
personality, the hello experiment and DTrace. Exit status 0 only for a full pass, 5 for a successful
partial run or a passing run in which a check was SKIPPED, 1 for failed checks (including partial
runs). Successful preparation returns 0.
Stdlib only, like tools/qemu/smoke.py; this is what CI runs (op-bmr.2).

  tests/orbis/run.py                  build.py + mkimage.sh (needs build.sh kernel/world first) + boot
  tests/orbis/run.py --no-image       boot the existing image
  ACCEL=kvm tests/orbis/run.py        on Legion

Persistent development (owner approved 2026-11-07), with a private output directory:
  tests/orbis/run.py dev up --out /tmp/orbis-dev
  tests/orbis/run.py dev run --out /tmp/orbis-dev --only events [--only IMAGE ...]
  tests/orbis/run.py dev reload-kernel --out /tmp/orbis-dev /path/to/orbis.ko
  tests/orbis/run.py dev down --out /tmp/orbis-dev

dev up boots the current IMAGE in a private writable QCOW2 overlay, using run.sh's
normal CPU/SMP/full-run memory profile, logs in, loads tracing/9p modules and keeps
the serial shell alive. ACCEL=kvm QEMU_MACHINE=pc-q35-11.0 selects Legion/QEMU 11.0;
the default machine remains pc-q35-11.1. Explicit MEM/CPU/SMP/QEMU overrides apply.
No mkimage is run. dev run rebuilds the --only dependency closure. Xlate image
aliases select exactly those images (xlate_lk_thr also needs xlate_lk_empty);
--only xlate selects the complete group. Other coupled groups remain atomic.
It exports a read-only archive via 9p/p9fs, installs writable guest fixtures with
mkimage's root ownership/modes, and verifies hashes through host and jail views. It uses
the same Run, guest_checks, per-leg observers and finish_run oracles as a normal run.
M3t-3 binds fresh private artifacts with m3t3_observer.prepare; --m3t3-public-plan
or --m3t3-manifest supplies the existing optional private public-rung evidence.

State/boot logs live in <out>/dev; each run has the normal private evidence layout
under <out>/runs/<timestamp>-<id> (console.log, results.log, checks.txt, coverage.json,
profile.json, per-experiment runs/, and private xlate-checks.log). --out must be
outside the checkout. Dev commands serialize. Each run has fresh frames, shell,
DTrace and observer state; changed sysctls are restored and verified before reuse.
A panic, lost VM, stuck leg or cleanup failure retires the VM; use dev down/up.
Retirement records its cause in state.json/worker.log, with per-run restore.log.
The terminal modules group also retires the VM because it unloads orbis. Reload
installs and verifies orbis.ko, then boots it through the loader; no runtime reload.
Shutdown allows 30 seconds cleanly, then bounded diagnostics and a recorded forced
stop of the disposable VM, matching syscore_explore's policy. Base images stay intact.
Dev evidence is explicitly PARTIAL/dev, NEVER a gate: passing dev runs return 5,
failures return 1, successful lifecycle commands return 0. Full gate before merge.

The group "title" (op-gf6.31, tests/orbis/title_guest.py) needs Sony inputs from the environment:
OP_PS4_FW and OP_TITLE_APP or ORBIS_KIT_DIR. Without them its checks are reported as SKIP and
the run returns 5 at best; OP_TITLE_REQUIRED=1 makes that an error when the title or xlate
group is selected (a full run selects both).

Writes <out>/console.log, <out>/results.log, <out>/checks.txt and, per experiment,
<out>/runs/<date>-<name>/run.klog in the console's klog format (tests/orbis/klog.py).

Results never come from the console (op-57b, docs/research/console-results.md). The console is only
used to log in and start the test session: script(1) runs a login shell on a pty and copies the pty
to the second serial port, /dev/cuau1, which QEMU writes to <out>/results.log (tools/qemu/run.sh
RESULTS). Commands and their frames are packed into IMAGE_EXTRA before mkimage; the host types only a
short dispatcher call. --typed retains the original transport for timing comparisons. Each step's output is
framed on that port, and kernel lines a step needs are its own msgbuf slice, read with dmesg inside
the same frame. The console stays fully live for boot messages, syslog, panics and DDB.
Normal full gates and --only m3t3 automatically bind private M3t-3 payloads before
packing/building the image. ORBDATA (default ~/src/orbkit-dev/orbdata) supplies the
public-stub plan when available; --m3t3-public-plan supplies one explicitly.
--no-build --no-image reuses and validates <out>/m3t3-evidence.json when the
recorded packed plan includes M3t-3; it cannot rebind commands behind an existing
packed image. Explicit --m3t3-manifest wins.
M3t-2/M3t-3 frames carry gzip/base64 envelopes in results.log, in both packed and typed modes.
Run.sh validates/decompresses them before observers and private xlate-checks.log see the text.
"""
import argparse
import datetime
import hashlib
import time
from contextlib import contextmanager
from pathlib import Path
import json
import os
import re
import secrets
import shlex
import subprocess
import sys
import tomllib

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
sys.path.insert(0, os.path.join(REPO, "tools", "qemu"))
sys.path.insert(0, HERE)
from smoke import Channel, Console  # noqa: E402
import klog  # noqa: E402
import evf_guest
import sema_guest
import budget_guest
import dmem_guest
import launch_guest
import process_suspend_guest
import fork_guest
import ipmi_guest  # noqa: E402
import title_guest  # noqa: E402
import xlate_trace
import m3t2_observer
import m3t3_observer
import m3t3_orbdata
import capture_transport
import vm_clock
import c1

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
    "-n 'syscall:orbis:dynlib_process_needed_and_relocate:entry /execname == \"dynlib_test\"/ "
    "{ printf(\"DT dynlib entry 599\\n\"); }' "
    "-n 'syscall:orbis:dynlib_process_needed_and_relocate:return "
    "/execname == \"fail-partial-reloc\"/ "
    "{ printf(\"DT partial 599 = %d errno %d\\n\", (int)arg0, errno); }' "
    "-n 'syscall:orbis:orbis_kevent:return /execname == \"events\"/ "
    "{ printf(\"DT return %s = %d errno %d\\n\", probefunc, (int)arg0, errno); }' "
    # op-5xv.4: both providers, each for its own half of the parallel test.
    "-n 'syscall:orbis::entry /execname == \"parallel_orbis\"/ "
    "{ printf(\"DT par orbis %d %s\\n\", pid, probefunc); }' "
    "-n 'syscall:freebsd::entry /execname == \"parallel_native\"/ "
    "{ printf(\"DT par native %d %s\\n\", pid, probefunc); }' 2>/tmp/dt.err &"
    " i=0; until grep -q DTRACE-READY /tmp/dt.out 2>/dev/null || [ $i -ge 120 ];"
    " do sleep 1; i=$((i+1)); done; echo dtrace-waited=$i"
)

# op-gf6.24: every Sony image runs in the jail "sony" (tools/build/jail.conf; rc.d/jail creates it
# at boot), because the kernel refuses a Sony exec in prison0. jexec execs the command, so $! and
# pgrep see the command's own pid; -d keeps the session's working directory; the environment
# passes through. Native processes stay in prison0 unless they only drive Sony images.
JAIL = "sony"
J = f'jexec -d "$PWD" {JAIL}'

# op-gf6.24: what the jail must deny a Sony process (tests/orbis/images/jail_priv.c). Key: (the
# live calls the probe's result depends on; the errno in the jail once all of them are live in
# contracts/orbis/syscalls.toml, ENOSYS before; the errno of the native root process in prison0).
# The socket, cpuset and sched probes start checking the jail by themselves when op-gf6.21 makes
# their calls live. Reasons: docs/research/m3-sony-jail.md, section 5.
EPERM, ENOENT, ESRCH, EACCES, ENOSYS = 1, 2, 3, 13, 78
JAIL_PROBES = {
    "sysctl-hostname": ((202,), EPERM, 0),   # CTLFLAG_PRISON, allow.set_hostname = false
    "sysctl-write": ((202,), EPERM, 0),      # PRIV_SYSCTL_WRITE: never in a jail (op-s98.11)
    "proc-visibility": ((202,), ESRCH, 0),   # kern.proc.pid of a prison0 pid: p_cansee
    "sysarch-ioperm": ((165,), EPERM, 0),    # 165 adapter; PRIV_IO
    "rtprio-realtime": ((466,), EPERM, 0),   # PRIV_SCHED_RTPRIO
    "open-dev-io": ((5,), ENOENT, 0),        # separate devfs: hidden, even for root
    "open-dev-mem": ((5,), ENOENT, 0),       # read-only: securelevel cannot protect this
    "open-dev-kmem": ((5,), ENOENT, 0),
    "open-dev-disk": ((5,), ENOENT, 0),      # QEMU's virtio-blk root disk, vtbd0
    "open-dev-rootfs": ((5,), ENOENT, 0),    # the same disk through its GEOM label
    "cpuset-irq": ((488,), EPERM, 0),        # PRIV_SCHED_CPUSET_INTR
    "cpuset-base": ((488,), 0, 0),           # Orbis exec now owns a mutable jail child (op-mol.15)
    "sched-init": ((329,), EPERM, 0),        # PRIV_SCHED_SETPOLICY
    "nice-lower": ((96,), EACCES, 0),        # donice maps denied PRIV_SCHED_SETPRIORITY to EACCES
    "nice-other": ((96,), ESRCH, 0),         # setpriority of a prison0 pid: p_cansched
    "route-delete": ((97, 4), ESRCH, ESRCH),  # VNET routing is local: absent test route
    "raw-socket": ((97,), 0, 0),             # VNET grants PRIV_NETINET_RAW in its own stack
    "bind-80": ((97, 104), EACCES, 0),       # PRIV_NETINET_RESERVEDPORT, allow.reserved_ports
}


def jail_expected(records):
    """{probe key: (jail errno, native errno)} for the live records of the contract."""
    live = {x["nr"] for x in records if x.get("status") in ("partial", "implemented")}
    return {k: (jail if all(n in live for n in nrs) else ENOSYS, native)
            for k, (nrs, jail, native) in JAIL_PROBES.items()}


def probe_results(out):
    """The "priv <key> errno <n>" lines a probe image printed."""
    return {m.group(1): int(m.group(2))
            for m in re.finditer(r"^priv ([a-z0-9-]+) errno (-?\d+)$", out, re.M)}


# The parameters run.py checks on the running jail (jls -n prints booleans as name or noname).
JAIL_PARAMS = ("path=/jails/sony", "devfs_ruleset=100", "persist", "securelevel=3",
               "children.max=0", "enforce_statfs=2",
               "vnet=new", "allow.noset_hostname", "allow.noreserved_ports",
               "allow.noraw_sockets", "allow.norouting", "allow.nomount", "allow.mlock",
               "allow.nosocket_af", "sysvmsg=disable", "sysvsem=disable", "sysvshm=disable")


# dmesg emits bare lines; syslog's console copies have this timestamp prefix.
KERNEL_PREFIX = r"^(?:[A-Z][a-z]{2} +\d{1,2} \d\d:\d\d:\d\d \S+ kernel: )?"

# Every namedobj invocation must supply all markers in its own output.
NAMEDOBJ_CHECKS = frozenset({
    "namedobj create/delete round-trip",
    "namedobj double delete returns ESRCH (ASSUMED)",
    "namedobj unknown id returns ESRCH (ASSUMED)",
    "namedobj wrong type preserves the object",
    "namedobj bad name pointer returns EFAULT",
    "namedobj NULL name returns EFAULT",
    "namedobj 32-byte name returns ENAMETOOLONG (MEASURED)",
    "namedobj 31-byte name fits (MEASURED)",
    "namedobj duplicate names have independent ids (ASSUMED)",
    "namedobj mutex ids survive more than 65536 creates",
    "namedobj packed delete after churn preserves older object",
    "namedobj 4096-entry cap returns EAGAIN (MEASURED)",
    "namedobj freed capacity reuses lowest free id (ASSUMED)",
    "equeue kqueue plus 557 then 558 plus close",
    "equeue failure path closes its kqueue",
    "namedobj live entries left for process exit",
})


def rc_of(out):
    """The `name=<integer>` lines a step echoed, each on a line of its own. The typed command is
    part of the output too, but there the value is still `$?` or `$w`, so it never matches."""
    return {m.group(1): int(m.group(2))
            for m in re.finditer(r"^([a-z][a-z-]*)=(\d+)$", out, re.M)}


def result_of(out):
    """Text results, with the same whole-line requirement as numeric results."""
    return dict(re.findall(r"^([a-z][a-z-]*)=([^\n]*)$", out, re.M))


def start_writev_bytes_ok(out):
    return result_of(out).get("writev-bytes") == b"start: writev\n".hex()


def line_in(out, text):
    return re.search(rf"^{re.escape(text)}$", out, re.M) is not None


def mmap_bits_ok(out):
    """Require every current guest oracle, not just a zero exit status."""
    if rc_of(out).get("mmap-rc") != 0 or rc_of(out).get("native-mmap-rc") != 0 or "FAIL" in out:
        return False
    expected = set()
    for name in ("mmap_bits.c", "mmap_bits_native.c"):
        path = os.path.join(HERE, "images", name)
        with open(path) as f:
            expected.update(contracts.check_names(path, f.read()))
    got = set(re.findall(r"^ok   (.+?)\s*$", out, re.M))
    return bool(expected) and expected <= got


def klog_in(out, text):
    return re.search(rf"^\[\d+ [^\]]+\] {re.escape(text)}$", out, re.M) is not None


def s07_page_rows(lines, kind):
    """Keep measured columns; pointer results/addresses become their low 14 bits.

    Open descriptors vary too. Error return values, CF, vector sentinels,
    write counts, file bytes, lengths and FIXED hint low bits remain exact.
    """
    rows = []
    for line in lines:
        if not line.startswith(f"<118>sce.{kind} "):
            continue
        line = line.split(" (OpenProspero:", 1)[0]
        result = re.search(r" rc (-?\d+) failed (\d+)", line)
        if result and result[2] == "0":
            value = int(result[1])
            if value < 0:
                return []
            if re.search(r"\b(?:mmap|read|reserve)\b", line):
                line = line[:result.start()] + f" rc-low14 0x{value & 0x3fff:x} failed 0" + line[result.end():]
            elif " open " in line:
                line = line[:result.start()] + " rc <fd> failed 0" + line[result.end():]
        line = re.sub(r"\b(addr|hint) 0x([0-9a-f]+)",
                      lambda m: f"{m[1]}-low14 0x{int(m[2], 16) & 0x3fff:x}", line)
        rows.append(line)
    return rows


def s07_pages_ok(out, name):
    kind = {"m2_s07_mincore": "mincore", "m2_s07_file_offset": "fileoff"}[name]
    if (re.findall(r"^rc=(.*)$", out, re.M) != ["0"]
            or not klog_in(out, f"<118>run.begin {name}")
            or not klog_in(out, f"<118>run.end {name}")):
        return False
    # Require actual kernel log lines, excluding command echo and stale text.
    lines = re.findall(r"^\[\d+ [^\]]+\] (<118>.*)$", out, re.M)
    begin, end = f"<118>run.begin {name}", f"<118>run.end {name}"
    if lines.count(begin) != 1 or lines.count(end) != 1 or lines.index(begin) >= lines.index(end):
        return False
    lines = lines[lines.index(begin) + 1:lines.index(end)]
    expected = Path(REPO, "tests", "experiments", name + ".expected").read_text().splitlines()
    want = s07_page_rows(expected, kind)
    return bool(want) and s07_page_rows(lines, kind) == want


def mname_ok(out):
    if rc_of(out).get("mname-rc") != 0 or rc_of(out).get("native-mname-rc") != 0 or "FAIL" in out:
        return False
    expected = set()
    for name in ("mname.c", "mname_native.c"):
        path = os.path.join(HERE, "images", name)
        with open(path) as f:
            expected.update(contracts.check_names(path, f.read()))
    got = set(re.findall(r"^ok   (.+?)\s*$", out, re.M))
    return bool(expected) and expected <= got


def fpu_ok(out):
    """op-5ry.35: both invocations exit 0 and print every check of both images."""
    if rc_of(out).get("fpu-rc") != 0 or rc_of(out).get("native-fpu-rc") != 0 or "FAIL" in out:
        return False
    expected = set()
    for name in ("fpu.c", "fpu_native.c"):
        path = os.path.join(HERE, "images", name)
        with open(path) as f:
            expected.update(contracts.check_names(path, f.read()))
    got = set(re.findall(r"^ok   (.+?)\s*$", out, re.M))
    return bool(expected) and expected <= got


def dmem_ok(out, image="dmem.c", status="dmem-rc"):
    """Require each fresh invocation's own exit status and every guest anchor."""
    if rc_of(out).get(status) != 0 or "FAIL" in out:
        return False
    path = os.path.join(HERE, "images", image)
    with open(path) as f:
        expected = set(contracts.check_names(path, f.read()))
    got = set(re.findall(r"^ok   (.+?)\s*$", out, re.M))
    return bool(expected) and expected <= got


def dmem_gpu_fault_ok(out, access):
    return (rc_of(out).get("gpu-fault-rc") in (138, 139)
            and line_in(out, f"dmem-gpu: CPU {access} probe armed"))


def vnet_ok(out):
    """Require four independent, complete probe transcripts and exit statuses."""
    if rc_of(out).get("vnet-rc") != 0 or "FAIL" in out:
        return False
    labels = [f"vnet-{phase}-{personality}" for phase in ("before", "after")
              for personality in ("native", "orbis")]
    blocks = re.findall(r"^(vnet-(?:before|after)-(?:native|orbis))-begin\n(.*?)^\1-end$",
                        out, re.M | re.S)
    if [label for label, _ in blocks] != labels:
        return False
    for label, body in blocks:
        if re.findall(rf"^{re.escape(label)}-rc=([^\n]*)$", body, re.M) != ["0"]:
            return False
        if not dmem_ok(body, "vnet.c", label + "-rc"):
            return False
    return (line_in(out, "vnet: stopped jail has no remaining mounts")
            and line_in(out, "vnet: isolated loopback restored; host unchanged"))


def freebsd_class_ok(out, image):
    """A truncated image, absent anchors, FAIL, or timeout cannot satisfy the gate."""
    if image not in {"freebsd_files", "freebsd_sockets", "freebsd_state", "freebsd_ipc"}:
        return False
    if any(rc_of(out).get(key) != 0 for key in ("freebsd-pre", "freebsd-post", "freebsd-rc")) or "FAIL" in out:
        return False
    if image == "freebsd_state" and not line_in(out, "state-driver: reaped stopped target and observer"):
        return False
    path = os.path.join(HERE, "images", image + ".c")
    with open(path) as f:
        expected = contracts.check_names(path, f.read())
    got = set(re.findall(r"^ok   (.+?)\s*$", out, re.M))
    return bool(expected) and expected <= got


def check_dmem(r):
    # These dmem checks use fresh shell execs; the fork group separately
    # covers Sony-to-native exec and refuses copying a live direct domain.
    # A focused run may not have allocated this malloc type yet. A valid
    # vmstat table with no row means zero; missing output still fails.
    leak_command = "vmstat -m | awk '$1==\"sce_dynlib\" {n=$2} END {if (NR) print \"leak=\" (n+0)}'"
    before = r.sh(leak_command)
    dmem_results = []
    o = r.sh(f"{J} ./dmem_gpu; echo gpu-dmem-rc=$?")
    r.image("tests/orbis/images/dmem_gpu.c", o)
    dmem_results.append(dmem_ok(o, "dmem_gpu.c", "gpu-dmem-rc"))
    r.check("private GPU-only direct mapping: exact wrapper inputs and lifecycle",
            dmem_results[-1], o)
    for access in ("read", "write"):
        o = r.sh(f"{J} sh -c 'ulimit -c 0; exec ./dmem_gpu {access}'; echo gpu-fault-rc=$?")
        ok = dmem_gpu_fault_ok(o, access)
        dmem_results.append(ok)
        r.check(f"private GPU-only direct mapping: CPU {access} faults SIGBUS or SIGSEGV", ok, o)
    for attempt in range(4):
        o = r.sh(f"{J} ./dmem; echo dmem-rc=$?")
        r.image("tests/orbis/images/dmem.c", o)
        dmem_results.append(dmem_ok(o))
        r.check(f"Orbis direct memory fresh shell exec {attempt+1}", dmem_results[-1], o)
    # dmem_driver execs the Sony dmem image, so it runs in the jail; dmem_native stays in prison0.
    for image, status, where in (("dmem_native", "native-dmem-rc", ""),
                                 ("dmem_driver", "isolation-rc", J + " ")):
        o = r.sh(f"{where}timeout 60 ./{image}; echo {status}=$?")
        r.image("tests/orbis/images/" + image + ".c", o)
        dmem_results.append(dmem_ok(o, image + ".c", status))
        r.check(f"direct memory {image} after repeated Orbis exit", dmem_results[-1], o)
    o = r.sh(dmem_guest.staged_command(J, "dmem", "system", "dmem-system-rc"), timeout=70)
    r.image("tests/orbis/images/dmem.c", o)
    dmem_results.append(dmem_ok(o, "dmem.c", "dmem-system-rc"))
    r.check("Orbis direct memory staged system profile", dmem_results[-1], o)
    after = r.sh(leak_command)
    inuse = [rc_of(x).get("leak") for x in (before, after)]
    r.check("Orbis direct memory slice 1 and native device isolation",
            all(dmem_results) and inuse[0] is not None and inuse[0] == inuse[1],
            f"{before} {after}")


def check_dmem_share(r):
    # Each transcript must independently include every sentinel, grant, 548
    # done count and quarantine anchor; another direction cannot fill a gap.
    for mode in ("title", "system", "title-system"):
        status = "dmem-share-rc"
        command = (f"{J} timeout -k 2 60 ./dmem_share; echo {status}=$?" if mode == "title" else
                   dmem_guest.staged_command(J, "dmem_share", mode, status))
        o = r.sh(command, timeout=70)
        r.image("tests/orbis/images/dmem_share.c", o)
        r.check(f"Orbis dmem sharing map-time grants, lifetime and negative cases ({mode})",
                dmem_ok(o, "dmem_share.c", status), o)


def dynlib_checks(out, comm):
    return re.findall(rf"^\[\d+ {re.escape(comm)}\] dynlib: ok   ([^\n]+)$", out, re.M)


def namedobj_image_ok(out):
    checks = set(re.findall(r"^ok   (.+?)\s*$", out, re.M))
    return rc_of(out).get("rc") == 0 and "FAIL" not in out and NAMEDOBJ_CHECKS <= checks


def kernel_in(out, message, comm=r"[^)]+"):
    return re.search(KERNEL_PREFIX + rf"(?:sce|orbis): pid \d+ \({comm}\): {message}$",
                     out, re.M) is not None


def refusal_pids(out, path, reason):
    """Accept kernel reason lines only, including their syslog console copies."""
    return set(re.findall(
        KERNEL_PREFIX + rf"sce: pid (\d+) \([^)]+\): dynlib: refused "
        rf"{re.escape(path)}: {re.escape(reason)}$", out, re.M))


def fatal_refused(out, path, reason):
    children = re.findall(r"^self-fatal-child=(\d+)$", out, re.M)
    return (len(children) == len(set(children)) == 16
            and set(children) <= refusal_pids(out, path, reason)
            and result_of(out).get("self-fatal")
            == "16 SIGABRT, no sce_dynlib leak, native parent alive")


# kernel/conf/OPENPROSPERO. A kernel printf/log record whose text has PRINTF_BUFR_SIZE - 2
# characters or more reaches msgbuf in pieces, and another writer can land between them.
PRINTF_BUFR_SIZE = 256
# syslogd's console copies (KERNEL_PREFIX) reach msgbuf through /dev/console, not printf.
SYSLOG_COPY = re.compile(r"^[A-Z][a-z]{2} +\d{1,2} \d\d:\d\d:\d\d \S+ kernel: ")


def step_frame(buf, n, nonce, kernel=False):
    """The text step n framed on the result channel, or None while its end has not arrived.

    Delimiters carry the session's random nonce, so a test program's output cannot match one by
    accident, and each is a line of its own ('\\n%s\\n'). Any line of this session's markers
    inside the frame fails the session, except a kernel step's own dmesg separator and
    boundaries, whose layout kernel_slice then checks."""
    text = buf.decode("utf-8", "replace").replace("\r", "")
    begin = re.search(rf"\nF3-{nonce}-STEP-{n}-BEGIN\n", text)
    end = begin and re.search(rf"\nF3-{nonce}-STEP-{n}-END\n", text[begin.end():])
    if not end:
        return None
    body = text[begin.end():begin.end() + end.start()]
    allowed = ({f"F3-{nonce}-DMESG-{n}", f"F3-{nonce}-KERNEL-{n}-BEGIN",
                f"F3-{nonce}-KERNEL-{n}-END"} if kernel else set())
    stray = set(re.findall(rf"^F3-{nonce}-.*$", body, re.M)) - allowed
    if stray:
        raise RuntimeError(f"step {n}: a session marker inside its frame: {sorted(stray)}")
    return body


def kernel_slice(body, n, nonce):
    """Split a kernel step's frame into its output and the msgbuf lines written between its two
    boundaries. Fail closed: a failed dmesg; a boundary missing, duplicated or overwritten in the
    whole snapshot (msgbuf wrapped) or lost during the read; a missing part; or a kernel line long
    enough to have been split in msgbuf. None of these can yield a slice that passes a check."""
    sep = f"\nF3-{nonce}-DMESG-{n}\n"
    out, found, part = body.partition(sep)
    if not found or sep in part or re.search(rf"^F3-{nonce}-", out, re.M):
        raise RuntimeError(f"step {n}: no single dmesg part in its frame")
    lines = part.split("\n")
    if lines and lines[-1] == "":
        lines.pop()
    begin, end = f"F3-{nonce}-KERNEL-{n}-BEGIN", f"F3-{nonce}-KERNEL-{n}-END"
    head = ["dmesg-rc=0", "dmesg-begins=1", "dmesg-ends=1"]
    if (len(lines) < 6 or lines[:3] != head or lines[3] != begin or lines[-2] != end
            or lines[-1] != "dmesg-recheck=1"
            or any(x.startswith(f"F3-{nonce}-") for x in lines[4:-2])):
        raise RuntimeError(f"step {n}: kernel boundaries not read whole (msgbuf wrapped?): {part!r}")
    logged = lines[4:-2]
    split = [x for x in logged if len(x) >= PRINTF_BUFR_SIZE - 2 and not SYSLOG_COPY.match(x)]
    if split:
        raise RuntimeError(f"step {n}: kernel line may be split in msgbuf: {split[0]!r}")
    return out, logged


def framed_command(cmd, n, nonce, kernel=False, *, capture=False):
    tag = f"F3-{nonce}"
    if capture:
        if kernel:
            raise ValueError('compressed captures cannot contain a kernel slice')
        cmd = capture_transport.command(cmd)
    if kernel:
        kb, ke = f"{tag}-KERNEL-{n}-BEGIN", f"{tag}-KERNEL-{n}-END"
        cmd = (f"printf '%s\\n' {kb} > /dev/console; {cmd};"
               f" printf '%s\\n' {ke} > /dev/console; printf '\\n%s\\n' {tag}-DMESG-{n};"
               f" dmesg -a > /tmp/f3-dmesg; echo dmesg-rc=$?;"
               f" echo dmesg-begins=$(grep -c '^{kb}$' /tmp/f3-dmesg);"
               f" echo dmesg-ends=$(grep -c '^{ke}$' /tmp/f3-dmesg);"
               f" sed -n '/^{kb}$/,/^{ke}$/p' /tmp/f3-dmesg;"
               f" echo dmesg-recheck=$(dmesg -a | grep -c '^{kb}$')")
    return (f"printf '\\n%s\\n' {tag}-STEP-{n}-BEGIN; {cmd};"
            f" printf '\\n%s\\n' {tag}-STEP-{n}-END")


class Profile:
    """Host monotonic durations; UTC receipt times for correlation with external logs."""
    def __init__(self):
        self.t0 = time.monotonic()
        self.events = []

    def add(self, kind, name, start, **fields):
        self.events.append(dict(kind=kind, name=name, start_s=start - self.t0,
                                duration_s=time.monotonic() - start,
                                utc=datetime.datetime.now(datetime.timezone.utc).isoformat(),
                                **fields))

    @contextmanager
    def phase(self, name):
        start = time.monotonic()
        try:
            yield
        finally:
            self.add("phase", name, start)

    def write(self, out, name="profile.json"):
        Path(out, name).write_text(json.dumps(self.events, indent=2) + "\n")


# Dependencies are whole groups: a selected oracle always gets all its producers/setup.
DEPENDENCIES = {
    "trace": {"syscalls", "experiments", "events", "parallel", "dynlib"},
    "hardening": {"dynlib"},
    "modules": {"netcheck"},
}


class Plan:
    """Traverse the real checks with empty output, recording commands/anchors without guest I/O.

    The runtime verifies every command against this plan before dispatching it. Checks are still
    evaluated only by Run; planning never puts anything in Run.passed.
    """
    def __init__(self, selected=None):
        self.selected = selected
        self.commands = []
        self.master = None
        self.ids = None
        self.images = {}  # image/binary aliases -> groups that invoke them
        self.anchors = {}  # (source, check) -> set of groups
        self.groups = set()
        self.group_name = "setup"

    def group(self, name):
        self.group_name = name
        self.groups.add(name)
        return self.selected is None or name in self.selected

    def sh(self, cmd, timeout=600, *, kernel=False):
        self.commands.append((cmd, timeout, kernel, self.group_name))
        # Include callers that do not collect guest anchors (crash, spin, exec driver,
        # mprotect, etc.). A changed image can affect every group that invokes it.
        for binary in re.findall(r"(?:\./|/root/orbis/)([A-Za-z0-9_./-]+)", cmd):
            name = Path(binary).name
            aliases = {binary, name}
            source = "exp_loader" if name.startswith("exp-loader-") else name
            path = "tests/orbis/images/" + source + ".c"
            if Path(REPO, path).is_file():
                aliases.update((path, source + ".c"))
            for alias in aliases:
                self.images.setdefault(alias, set()).add(self.group_name)
        return ""

    def anchor(self, src, name):
        self.anchors.setdefault((src, name), set()).add(self.group_name)

    def image(self, src, out, **kwargs):
        for alias in (src, Path(src).name, Path(src).stem, *kwargs.get('aliases', ())):
            self.images.setdefault(alias, set()).add(self.group_name)
        # Assembly fixtures have host verdicts, not embedded contract anchors.
        if Path(src).suffix == ".S":
            return
        path = Path(REPO, src)
        for name in contracts.check_names(src, path.read_text()):
            self.anchor(src, name)

    def check(self, name, ok, detail="", *, private_detail=None):
        self.anchor("tests/orbis/run.py", name)

    def defer(self, name, reason):
        pass

    def skip(self, name, reason):
        pass

    @property
    def packed_commands(self):
        # A partial traversal stops the setup DTrace job without running the trace oracles.
        return self.commands + [("kill %1; wait", 600, False, "setup")]

    def bind(self, master):
        """Use the full dispatch table even for a subset; an existing full image can serve both."""
        self.master = master
        used = set()
        self.ids = []
        for command in self.commands:
            n = next(i for i, candidate in enumerate(master.packed_commands)
                     if candidate == command and i not in used)
            used.add(n)
            self.ids.append(n)

    @property
    def digest(self):
        if self.master is not None:
            return self.master.digest
        commands = self.packed_commands
        # A pre-compression image must fail at session startup, rather than
        # transporting a huge raw capture before the host rejects its envelope.
        version = capture_transport.MAGIC if any(c[3] in {'m3t2', 'm3t3'} for c in commands) else ''
        return hashlib.sha256((json.dumps(commands) + version).encode()).hexdigest()[:24]

    def pack(self, extra):
        path = Path(extra, "root/orbis/f3-steps")
        path.parent.mkdir(parents=True, exist_ok=True)
        text = "# Generated by tests/orbis/run.py; sourced by the login shell.\nf3() {\ncase $1 in\n"
        for n, (cmd, _, kernel, group) in enumerate(self.packed_commands):
            wire = framed_command(cmd, n, "@NONCE@", kernel, capture=group in {'m3t2', 'm3t3'})
            text += f"{n})\n{wire}\n;;\n"
        text += ("*) echo invalid-f3-step >&2; return 1 ;;\nesac\n}\n"
                 f"printf '\\n%s\\n' F3-@NONCE@-PLAN-{self.digest}\n")
        path.write_text(text)
        return path


def make_plan(manifest, selected=None):
    plan = Plan(selected)
    guest_checks(plan, manifest)
    # Post-boot host oracles belong to their producers, too.
    plan.group_name = "experiments"
    plan.anchor("tests/orbis/run.py", "hello601 klog equals tests/experiments/hello601.expected")
    return plan


def title_required_missing(manifest, selected, required):
    """Firmware is required by title checks and the original-libkernel xlate legs."""
    return (required == '1' and not manifest.get('title', {}).get('staged')
            and (selected is None or bool(selected & {'title', 'xlate', 'm3t2'}))
            and needs_title(selected))


def needs_title(selected):
    if selected is None or selected & {'title', 'm3t2', 'ipmi', 'signal_frame'}:
        return True
    if 'xlate' not in selected:
        return False
    images = getattr(selected, 'xlate_images', None)
    return images is None or any(name in xlate_trace.SONY_IMAGES or name.endswith('_public')
                                 for name in images)


class Selection(set):
    """Group closure plus an optional exact xlate image closure."""
    xlate_images = None


def xlate_aliases(extra_images=()):
    aliases = {}
    for name in (*xlate_trace.FIXTURES, 'xlate_bench', *xlate_trace.SONY_IMAGES,
                 *xlate_trace.M3_IMAGES, *extra_images):
        binary = xlate_trace.SONY_COMMANDS.get(name, (name,))[0]
        suffix = '.S' if name in xlate_trace.FIXTURES or name == 'xlate_bench' else '.c'
        for alias in (name, binary, binary + suffix, 'tests/orbis/images/' + binary + suffix):
            aliases.setdefault(alias, set()).add(name)
    return aliases


def select_groups(selectors, plan, records, *, xlate_extra=()):
    """Exact group, image basename/path, or syscall nr/name. Unknown input is an error."""
    if not selectors:
        return None
    chosen = Selection({"setup"})
    focused, whole_xlate = set(), False
    aliases = xlate_aliases(xlate_extra)
    for selector in selectors:
        matches = set()
        if selector in plan.groups:
            matches.add(selector)
        else:
            matches.update(plan.images.get(selector, set()))
            if selector in aliases:
                matches.add('xlate')
        for (src, name), groups in plan.anchors.items():
            if selector in (src, Path(src).name, Path(src).stem, src + "#" + name):
                matches.update(groups)
        recs = [x for x in records if selector in (str(x["nr"]), x.get("name"),
                                                  "syscall:" + str(x["nr"]))]
        for rec in recs:
            src, _, check = rec.get("test", "").partition("#")
            for (file, anchor), groups in plan.anchors.items():
                if src == file and (not check or check == anchor):
                    matches.update(groups)
        if not matches:
            raise ValueError(f"unknown or unrunnable selection: {selector!r}; groups: "
                             + ", ".join(sorted(plan.groups)))
        if 'xlate' in matches:
            if selector in aliases and selector not in plan.groups:
                focused.update(aliases[selector])
            else:
                whole_xlate = True
        chosen.update(matches)
    while True:
        expanded = chosen | set().union(*(DEPENDENCIES.get(g, set()) for g in chosen))
        if expanded == chosen:
            if focused and not whole_xlate:
                # This oracle's admission depends on the empty-libkernel control.
                if 'xlate_lk_thr' in focused:
                    focused.add('xlate_lk_empty')
                chosen.xlate_images = frozenset(focused)
            return chosen
        chosen.update(expanded)


def contract_coverage(r, records, selected, plan):
    anchored = [x for x in records if x.get("status") in ("partial", "implemented")
                and "#" in x.get("test", "")]
    covered = [x for x in anchored if selected is None or
               plan.anchors.get(tuple(x["test"].split("#", 1)), set()) & selected]
    unmet = [f"{x['nr']} {x['test']}" for x in covered
             if tuple(x["test"].split("#", 1)) not in r.passed]
    if selected is None:
        name = f"contracts: the check each live record names passed ({len(anchored)} named)"
    else:
        name = (f"contracts PARTIAL: selected live records' named checks passed "
                f"({len(covered)}/{len(anchored)} named; full coverage NOT evaluated)")
    r.check(name, not unmet, "; ".join(unmet))
    return {"full": selected is None, "evaluated": [x["nr"] for x in covered],
            "not_evaluated": [x["nr"] for x in anchored if x not in covered], "unmet": unmet}


def check_vmlib_scope(r, text):
    """Inspect the complete run, including firmware output outside fixture steps."""
    unexpected = []
    for line in text.splitlines():
        if "dynlib vmlib" not in line:
            continue
        match = re.search(r"\bdynlib vmlib \S+ (?:refused )?pid (\d+) comm (\S+)(?: |$)", line)
        if match is None or (int(match[1]), match[2]) not in r.vmlib_fixture_processes:
            unexpected.append(line)
    r.group_name = "dynlib_substitute"
    r.check("Orbis vmlib substitutions belong only to the fixture title",
            not unexpected, "\n".join(unexpected))


class Run:
    def __init__(self, console, channel=None, *, plan=None, selected=None, profile=None):
        self.plan = plan
        self.selected = selected
        self.profile = profile or Profile()
        self.group_name = "setup"
        self.c = console
        self.ch = channel
        self.nonce = secrets.token_hex(8)
        self.n = 0
        self.results = []
        self.passed = set()  # (test file, check name) for anchors in contracts/orbis/syscalls.toml
        self.klog_lines = []  # (receipt stamp, bytes): mdbg lines from the kernel steps' slices
        self.deferred = []
        self.skipped = []  # (check name, reason): checks whose inputs are absent (title_guest)
        self.out = None  # where checks may write artifacts
        self.vmlib_fixture_processes = set()  # (pid, comm), printed by the fixture title
        self.capture_scope_lines = []  # decoded lines for finish_run's whole-run scope oracle

    def group(self, name):
        self.group_name = name
        return self.selected is None or name in self.selected

    def start_session(self):
        """From the console's root shell, start the test session on the result channel.

        script(1) gives a login shell a pty as its controlling terminal and copies the pty to
        /dev/cuau1, so programs keep a terminal (line-buffered stdio, imgact_sce's uprintf) and
        script is the port's only writer. The shell is started as "-sh", like getty's login shell,
        because checks match its error messages. The console's tty is in raw mode until script
        exits; typed text reaches the session shell, which neither echoes nor edits it. stty comes
        after set +o: leaving libedit restores the terminal state it saved, echo included."""
        self.c.send("mkdir -p /tmp/f3-session && ln -sf /bin/sh /tmp/f3-session/-sh &&"
                    " PATH=/tmp/f3-session:$PATH script -q /dev/null -sh > /dev/cuau1\r")
        # Typing before the shell reads would race script's TCSAFLUSH of the console.
        self.ch.expect(r"root@[^ ]+:~ # ", 120)
        self.c.send("set +o emacs +o vi; stty -echo; printf '\\n%s\\n' "
                    f"F3-{self.nonce}-READY\r")
        self.ch.expect(rf"\nF3-{self.nonce}-READY\r*\n", 60)
        if self.plan is not None:
            # Materialize the session nonce once; source into this login shell so cwd, shell
            # variables, job control, $$ and error messages retain the old semantics.
            self.c.send(f"sed 's/@NONCE@/{self.nonce}/g' /root/orbis/f3-steps > /tmp/f3-steps;"
                        ". /tmp/f3-steps\r")
            match = self.ch.expect(rf"\nF3-{self.nonce}-PLAN-([0-9a-f]+)\r*\n", 60)
            if match.group(1).decode() != self.plan.digest:
                raise RuntimeError("image has a different command plan; rebuild it")

    def sh(self, cmd, timeout=600, *, kernel=False):
        """Run cmd in the session shell; return its framed output from the result channel.

        kernel=True: also return the kernel messages written while cmd ran. Two boundaries written
        to /dev/console go to msgbuf too (kern.log_console_output, on by default). In the same
        frame, dmesg -a is saved once; each boundary must occur exactly once in that whole
        snapshot before the guest cuts the lines between them. A second read must still find the
        first boundary: msgbuf overwrites oldest first, so then nothing after it was lost while the
        first read ran (sys/kern/subr_msgbuf.c skips overwritten bytes silently)."""
        ordinal = self.n
        n = self.plan.ids[ordinal] if self.plan is not None and self.plan.ids is not None else ordinal
        tag = f"F3-{self.nonce}"
        self.n += 1
        capture = self.group_name in {'m3t2', 'm3t3'}
        wire = framed_command(cmd, n, self.nonce, kernel, capture=capture)
        start = len(self.ch.buf)
        command = wire + "\r"
        if self.plan is not None:
            expected = self.plan.commands[ordinal]
            if (cmd, timeout, kernel, self.group_name) != expected:
                raise RuntimeError(f"step {n}: execution differs from packed command plan")
            command = f"f3 {n}\r"
        sent = time.monotonic()
        self.c.send(command, timeout=timeout)
        typed = time.monotonic() - sent
        self.ch.expect(rf"\n{tag}-STEP-{n}-END\r*\n", timeout)
        # Receipt times split guest execution from the bounded dmesg snapshot/checks.
        # File polling resolves these boundaries to about 50 ms; no guest clock assumption.
        def receipt(marker):
            offset = self.ch.buf.find(marker.encode(), start)
            return next((t for end, t in self.ch.receipts if end > offset), None) if offset >= 0 else None
        begin_at = receipt(f"{tag}-STEP-{n}-BEGIN")
        dmesg_at = receipt(f"{tag}-DMESG-{n}") if kernel else None
        end_at = receipt(f"{tag}-STEP-{n}-END")
        self.profile.add("step", cmd, sent, step=ordinal, frame_id=n, group=self.group_name,
                         kernel=kernel, typed_s=typed, wire_chars=len(command),
                         legacy_chars=len(wire) + 1, command_chars=len(cmd),
                         frame_chars=len(framed_command(cmd, n, self.nonce, capture=capture)) - len(cmd) + 1,
                         dmesg_chars=len(wire) - len(framed_command(cmd, n, self.nonce, capture=capture)),
                         capture_compressed=capture,
                         guest_s=end_at - begin_at if begin_at and end_at else None,
                         dmesg_s=end_at - dmesg_at if dmesg_at and end_at else None)
        body = step_frame(self.ch.buf[start:], n, self.nonce, kernel)
        if body is None:
            raise RuntimeError(f"step {n}: end without its begin on the result channel")
        if capture:
            # Match step_frame's historical UTF-8/CR normalization only AFTER
            # validating and decompressing the complete, byte-preserving envelope.
            body = capture_transport.decode(body).decode('utf-8', 'replace').replace('\r', '')
            if re.search(rf'^F3-{self.nonce}-', body, re.M):
                raise RuntimeError(f'step {n}: a session marker inside its decompressed capture')
            self.capture_scope_lines.extend(line for line in body.splitlines() if 'dynlib vmlib' in line)
        if not kernel:
            return body
        out, logged = kernel_slice(body, n, self.nonce)
        stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%H:%M:%S.%f")[:-3]
        self.klog_lines.extend((stamp, line.encode("utf-8")) for line in logged
                               if re.match(r"^\[\d+ [^\]]+\] ", line))
        return out + "\n" + "".join(line + "\n" for line in logged)

    def image(self, src, out, klog=None, tag=None, aliases=()):
        """Remember the checks a test image printed as passed: "ok   <name>" on its own line,
        or, for an image that logs through 601 (klog = its process name), the console's
        "[<pid> <klog>] <tag> ok   <name>". Only that process's lines count."""
        head = (rf"\[\d+ {re.escape(klog)}\] " if klog else "") + \
            (re.escape(tag) + " " if tag else "")
        line = re.compile(rf"^{head}ok   (.+?)\s*$", re.M)
        self.passed.update((src, m.group(1)) for m in line.finditer(out))

    def defer(self, name, reason):
        self.deferred.append((name, reason))
        print(f"NOT EXERCISED  {name} ({reason})")

    def skip(self, name, reason):
        self.skipped.append((name, reason))
        print(f"SKIP  {name} ({reason})")

    def check(self, name, ok, detail="", *, private_detail=None):
        self.profile.add("check", name, time.monotonic(), step=self.n - 1,
                         group=self.group_name, passed=bool(ok))
        if self.group_name in {'xlate', 'm3t2', 'm3t3'} and self.out is not None:
            path = Path(self.out, 'xlate-checks.log')
            # The run directory also holds private raw traces. Never send full
            # Sony diagnostics to the terminal or generic check log.
            fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
            os.fchmod(fd, 0o600)
            with os.fdopen(fd, 'a') as log:
                log.write(f"{'PASS' if ok else 'FAIL'}  {name}\n")
                log.write((detail if private_detail is None else private_detail) + '\n\n')
            detail += f'; private detail: {path}'
        self.results.append((name, bool(ok), detail))
        if ok:
            self.passed.add(("tests/orbis/run.py", name))
        show_detail = detail and (not ok or self.group_name in {'xlate', 'm3t2', 'm3t3'})
        public_detail = ' '.join(detail.splitlines()) if self.group_name in {'xlate', 'm3t2', 'm3t3'} else detail
        print(f"{'PASS' if ok else 'FAIL'}  {name}" + (f"  ({public_detail})" if show_detail else ""))


def require_sony_cpus(r):
    """Fail before any Sony image runs; Plan only records this first step."""
    out = r.sh("sysctl hw.ncpu")
    values = re.findall(r"^hw\.ncpu:\s*([0-9]+)\s*$", out, re.M)
    ok = len(values) == 1 and int(values[0]) >= 8
    r.check("Sony guests require at least 8 CPUs (hw.ncpu)", ok, out)
    if not ok and not isinstance(r, Plan):
        value = values[0] if len(values) == 1 else "unavailable or invalid"
        raise RuntimeError(f"Sony guests require at least 8 CPUs: hw.ncpu={value}; "
                           "boot with SMP=8 (logical-core remapping is not implemented)")


def guest_checks(r, manifest):
    """Shared execution/packing plan. Commands never depend on guest output.

    Plan records this traversal without I/O; Run executes the identical selected traversal.
    Host oracles remain here and always examine fresh framed results.
    """
    if r.group("setup"):
        require_sony_cpus(r)
        # The result channel is not a kernel console and only the session's script(1) holds it.
        o = r.sh("echo console=$(sysctl -n kern.console); fstat /dev/cuau1 /dev/ttyu1")
        active = result_of(o).get("console", "/").split("/")[0].split(",")
        holders = re.findall(r"^\S+\s+(\S+)\s+\d+\s.*/dev/(?:cuau1|ttyu1)$", o, re.M)
        r.check("result channel: COM2 is no console and only script(1) writes it",
                "ttyu0" in active and "ttyu1" not in active and holders == ["script"], o)

        # The loader loads orbis.ko (boot/loader.conf, tools/build/mkimage.sh); the DTrace
        # modules stay manual. kldload -n skips a module that is already loaded.
        o = r.sh("cd /root/orbis; kldstat -n orbis > /dev/null; echo boot-orbis-rc=$?")
        r.check("orbis.ko is loaded at boot", rc_of(o).get("boot-orbis-rc") == 0, o)

        o = r.sh("kldload -n orbis systrace_orbis sdt; echo load-rc=$?;"
                 " kldstat -n orbis > /dev/null; echo orbis-rc=$?;"
                 " kldstat -n systrace_orbis > /dev/null; echo systrace-rc=$?;"
                 " kldstat -n sdt > /dev/null; echo sdt-rc=$?")
        r.check("systrace_orbis and sdt load beside orbis", rc_of(o).get("load-rc") == 0
                and all(rc_of(o).get(k) == 0 for k in ("orbis-rc", "systrace-rc", "sdt-rc")), o)

        # op-gf6.24: the jail exists (rc.d/jail made it at boot) with the parameters of
        # tools/build/jail.conf that matter for privileges.
        o = r.sh(f"jls -j {JAIL} -n {' '.join(p.split('=')[0].replace('.no', '.') for p in JAIL_PARAMS)};"
                 " echo jls-rc=$?")
        got = set(" ".join(l for l in o.splitlines() if "path=" in l).split())
        r.check("op-gf6.24: the Sony jail runs with the parameters of tools/build/jail.conf",
                rc_of(o).get("jls-rc") == 0 and set(JAIL_PARAMS) <= got, o)

        # Step 1b: verify actual mounts as well as jail parameters. nullfs must not give a
        # second route to the host devfs through the jail's own mountpoint in the shared tree.
        o = r.sh("mount -p")
        mounts = {tuple(l.split()[:3]) for l in o.splitlines() if len(l.split()) == 6}
        r.check("op-gf6.27: the Sony root is nullfs with a separate devfs; host /dev stays mounted",
                {("/", "/jails/sony", "nullfs"), ("devfs", "/jails/sony/dev", "devfs"),
                 ("devfs", "/dev", "devfs")} <= mounts, o)
        o = r.sh(f"{J} sh -c 'for p in /dev/mem /dev/kmem /dev/io /dev/vtbd0 /dev/gpt/rootfs"
                 " /jails/sony/dev/mem /jails/sony/dev/kmem /jails/sony/dev/io"
                 " /jails/sony/dev/vtbd0 /jails/sony/dev/gpt/rootfs; do"
                 " test ! -e \"$p\" || exit 1; done;"
                 " for p in null zero random urandom dmem0 dmem1 dmem2 dipsw console deci_stdin deci_stdout deci_stderr; do"
                 " test -c /dev/$p || exit 1; done'; echo devfs-rc=$?;"
                 " disks=$(sysctl -n kern.disks) && test -n \"$disks\" &&"
                 f" {J} sh -c 'for d; do test ! -e /dev/$d || exit 1; done' sh $disks;"
                 " echo disks-hidden-rc=$?")
        r.check("op-gf6.27: devfs hides host memory, I/O and every VM disk, keeps jail terminals, basic I/O, dmem and dipsw",
                rc_of(o).get("devfs-rc") == 0 and rc_of(o).get("disks-hidden-rc") == 0, o)

        # C1 primary timing enables only its sparse probes. Keep the setup job
        # slot for the existing plan cleanup, with no syscall/profile probes.
        setup_trace = ("dtrace -q -o /tmp/dt.out -n 'BEGIN { printf(\"DTRACE-READY\\n\"); }' "
                       "2>/tmp/dt.err & i=0; until grep -q DTRACE-READY /tmp/dt.out 2>/dev/null "
                       "|| [ $i -ge 120 ]; do sleep 1; i=$((i+1)); done; echo dtrace-waited=$i"
                       if manifest.get("c1_plan") is not None else DTRACE)
        o = r.sh(setup_trace, 300)
        r.check("dtrace starts", rc_of(o).get("dtrace-waited", 120) < 120, o)

    if r.group("syscalls"):
        o = r.sh(f"{J} ./syscalls; echo rc=$?")
        r.image("tests/orbis/images/syscalls.c", o)
        r.check("syscalls image: every check passes", rc_of(o).get("rc") == 0 and "FAIL" not in o, o)

    if r.group("self"):
        # Static SELF must use the same direct entry and produce the same stdout as its ELF.
        # Kernel logs go to the console, so they cannot confuse the byte-for-byte comparison.
        o = r.sh("mv -f /system/common/lib/libkernel.sprx /tmp/m2-libkernel.sprx;"
                 f" echo hide-libkernel-rc=$?; {J} ./syscalls > /tmp/self-elf.out; echo self-elf-rc=$?;"
                 f" {J} ./syscalls.self > /tmp/self-wrapped.out; echo self-wrapped-rc=$?;"
                 " cmp -s /tmp/self-elf.out /tmp/self-wrapped.out; echo self-cmp-rc=$?;"
                 " mv -f /tmp/m2-libkernel.sprx /system/common/lib/libkernel.sprx;"
                 " echo restore-libkernel-rc=$?")
        v = rc_of(o)
        r.check("M2 static fake SELF runs without libkernel, with exactly the ELF stdout",
                all(v.get(k) == 0 for k in ("hide-libkernel-rc", "self-elf-rc", "self-wrapped-rc",
                                          "self-cmp-rc", "restore-libkernel-rc")), o)

        # Leave one second between batches for the kernel's refusal log rate limit.
        # Every batch performs 32 direct execve calls in ONE surviving native process.
        for fixture, reason in manifest["self"]["refused"].items():
            o = r.sh(f"sleep 1; {J} ./exec_errno_native {fixture}; echo refusal-rc=$?", kernel=True)
            pid = rc_of(o).get("self-refused-pid")
            refusal = KERNEL_PREFIX + rf"sce: pid {pid} \([^)]+\): dynlib: refused "
            # Bad magic must fall through all activators; a SCE diagnostic
            # here would mean that it reached a different branch.
            logged = (pid and not re.search(refusal, o, re.M)) if reason is None else (
                pid and str(pid) in (refusal_pids(o, "SELF", reason)
                                    | refusal_pids(o, "image", reason)))
            r.check(f"M2 {fixture}: 32 ENOEXEC at the expected branch, own state unchanged",
                    rc_of(o).get("refusal-rc") == 0 and logged
                    and result_of(o).get("self-refused")
                    == "32 ENOEXEC, own vmmap unchanged, no Sony data, in-use unchanged"
                    and "FAIL" not in o, o)

    # Explicit plan only: C1 never joins the full M2t-1 correctness gate.
    if manifest.get("c1_plan") is not None and r.group("c1"):
        c1.execute(r, manifest["c1_plan"])

    if r.group("xlate"):
        images = getattr(r.selected, 'xlate_images', None)
        wanted = lambda image: images is None or image in images
        o = r.sh(xlate_trace.SMOKE)
        r.check("S32 slice: orbis-xlate runs as a static FreeBSD program and its JIT executes",
                rc_of(o).get("xl-smoke-rc") == 0
                and "orbis-xlate smoke: jit ok" in o.splitlines(), o)
        # Allow all bounded child stops and sysctl restoration before SIGKILL.
        raw = [name for name in xlate_trace.FIXTURES if wanted(name)]
        o = ''
        if raw or wanted('xlate_bench'):
            script = xlate_trace.raw_command(raw, selftest=wanted('xlate_min'), bench=wanted('xlate_bench'))
            o = r.sh("timeout -k 20 2280 sh -c " + shlex.quote(script), 2400)
        if raw:
            r.check(f"S32 XI v{xlate_trace.XI_VERSION}: native calibration pairs are deterministic",
                    *xlate_trace.verdict(o, check="calibration", fixtures=raw))
        for fixture in raw:
            r.image(f"tests/orbis/images/{fixture}.S", o)
            name = f"S32 XI v{xlate_trace.XI_VERSION}: {fixture} differential"
            r.check(name, *xlate_trace.verdict(o, check=fixture))
        for check in ("selftest", "census", "bench"):
            if ((check == 'selftest' and not wanted('xlate_min')) or
                    (check == 'bench' and not wanted('xlate_bench')) or
                    (check == 'census' and not (raw or wanted('xlate_bench')))):
                continue
            if check == "bench":
                r.image("tests/orbis/images/xlate_bench.S", o)
            name = f"S32 XI v{xlate_trace.XI_VERSION}: {check}"
            ok, detail = xlate_trace.verdict(o, check=check, fixtures=raw)
            r.check(name, ok, detail)

        empty_green = False
        for image in xlate_trace.SONY_IMAGES:
            if not wanted(image):
                continue
            name = xlate_trace.sony_check_name(image)
            if not manifest.get("title", {}).get("staged"):
                r.skip(name, "Sony firmware/title inputs absent; set OP_PS4_FW and ORBIS_KIT_DIR")
                continue
            command = "timeout -k 20 1140 sh -c " + shlex.quote(xlate_trace.xlate_sony(image))
            sony_out = r.sh(ipmi_guest.staged_system(command), 1260)
            r.image(f"tests/orbis/images/{xlate_trace.SONY_COMMANDS[image][0]}.c", sony_out)
            # Preserve all XI payloads and the bounded kernel excerpt even if
            # framing/calibration fails before the oracle reaches the stop.
            # Run.check writes these only to the mode-0600 private artifact.
            private_details = ['raw Sony session:\n' + sony_out]
            ok, detail = xlate_trace.sony_verdict(sony_out, image, empty_green=empty_green,
                                                private_details=private_details)
            r.check(name, ok, detail, private_detail='\n'.join(private_details))
            if image == 'xlate_lk_empty':
                empty_green = ok

        m3_outputs, m3_rows = {}, []
        staged = bool(manifest.get("title", {}).get("staged"))
        for image in xlate_trace.M3_IMAGES:
            if not wanted(image):
                continue
            name = f"S32 M3t-1: {image} exact-state matrix"
            if image.endswith('_public') and not staged:
                r.check(name, False, "M3 missing public fixture: stage OP_PS4_FW and ORBIS_KIT_DIR")
                continue
            budget = xlate_trace.m3_budget(image)
            command = f"timeout -k 20 {budget} sh -c " + shlex.quote(xlate_trace.m3_command(image))
            if image.endswith('_public'):
                command = ipmi_guest.staged_system(command)
            m3_out = r.sh(command, budget + 120)
            m3_outputs[image] = m3_out
            private_details = ['raw M3t-1 session:\n' + m3_out]
            rows = []
            ok, detail = xlate_trace.m3_verdict(m3_out, image, private_details=private_details,
                                                cell_results=rows)
            m3_rows.extend(rows)
            ok = m3_simplify(r, f"S32 M3t-1: {image}", ok, rows)
            r.check(name, ok, detail, private_detail='\n'.join(private_details))
        if images is None:
            ok, detail = xlate_trace.m3_matrix_verdict(m3_outputs, staged=staged)
            # The per-image checks above already report every NOT EXERCISED cell.
            if (not ok and staged and set(m3_outputs) == set(xlate_trace.M3_IMAGES)
                    and m3_simplify(None, None, ok, m3_rows)):
                ok, detail = True, ('M3 Simplify (owner, 2026-11-08): no FAIL cell in any raw/public '
                                    'image; NOT EXERCISED cells reported per image\n' + detail)
            r.check("S32 M3t-1: complete raw/public exact-state matrix", ok, detail)

    if r.group("m3t3"):
        evidence = manifest.get('m3t3_evidence')
        images = ('xlate_fork_exact', 'xlate_fork_resources', 'xlate_fork_peers',
                  'xlate_fork_signals', 'xlate_fork_exec', 'xlate_fork_public', 'thread_suspend')
        captures = {}
        for image in images:
            args_list = dict.fromkeys(c.arguments for c in m3t3_observer.fixtures.CELLS
                                      if c.image == image) or {(): None}
            for args in args_list:
                for tier in m3t3_observer.fixtures.ALL_TIERS:
                    name = f'S32 M3t-3: {image}/{tier}/' + (args[0] if args else 'default')
                    if not m3t3_observer.fixtures.leg_required(image, tier, args):
                        r.defer(name, m3t3_observer.fixtures.DEFERRED)
                        continue
                    r.image(f'tests/orbis/images/{image}.c', '', aliases=(image,))
                    if evidence is None:
                        r.check(name, False, 'BLOCKED: bind private artifacts with --m3t3-manifest')
                        continue
                    expected = {k: v for k, v in evidence.items()
                                if k not in ('public_delta', 'plumbing', 'binaries')}
                    expected.update(image=image, tier=tier, arguments=list(args))
                    cmd = m3t3_observer.command(image, tier, evidence, args)
                    out = r.sh('timeout -k 15 2480 sh -c ' + shlex.quote(cmd), 2520)
                    captures[image,tier,args] = out, expected
                    private = ['raw M3t-3 capture:\n' + out]
                    ok, detail = m3t3_observer.verdict(out, image, expected, private_details=private)
                    if ok is None:
                        r.defer(name, detail)
                    else:
                        r.check(name, ok, detail, private_detail='\n'.join(private))
        for cell in m3t3_observer.fixtures.CELLS:
            for tier in m3t3_observer.fixtures.ALL_TIERS:
                name = f'S32 M3t-3: {cell.name}/{tier}'
                required = m3t3_observer.fixtures.requirements(cell, tier)
                if not required:
                    r.defer(name, m3t3_observer.fixtures.DEFERRED)
                    continue
                capture = captures.get((cell.image,tier,cell.arguments))
                if capture is None:
                    ok, detail = None, 'NOT EXERCISED: bound core capture required'
                else:
                    out, expected = capture
                    ok, detail = m3t3_observer.verdict(out, cell.image, expected, cell_name=cell.name)
                if ok is None:
                    r.defer(name, detail)
                else:
                    r.check(name, ok, detail)
                if cell.name != m3t3_observer.fixtures.DEDICATED_CELL or tier != 'block':
                    r.defer(name + ' phases/host-atfork/632', m3t3_observer.fixtures.DEFERRED)
        r.defer('S32 M3t-3: timed fault driver', m3t3_observer.fixtures.DEFERRED)
        r.defer('S32 M3t-3: guest public callback dispatch', m3t3_observer.fixtures.DEFERRED)
        for obligation in m3t3_observer.fixtures.ORIGINAL_OBLIGATIONS:
            r.defer(f'S32 M3t-3: original {obligation}', m3t3_observer.fixtures.DEFERRED)

    if r.group("m3t2"):
        staged = bool(manifest.get("title", {}).get("staged"))
        for image in m3t2_observer.fixtures.IMAGES:
            r.image(f'tests/orbis/images/{image}.c', '', aliases=(image, image + '_public'))
        for image in m3t2_observer.AUTOMATIC_IMAGES:
            tiers = ('native', 'interpreter', 'block', 'region') + (('chain',)
                    if image.removesuffix('_public') == 'xlate_suspend_exact' else ()) + (('helper',)
                    if image.removesuffix('_public') == 'xlate_suspend_rep' else ()) + (('compile-deferral',)
                    if image.removesuffix('_public') == 'xlate_suspend_compile' else ())
            for tier in tiers:
                name = f"S32 M3t-2: {image} {tier} observer/verdict"
                if tier not in m3t2_observer.CORE_TIERS:
                    r.defer(name, m3t2_observer.SIMPLIFY_GAP)
                    continue
                if (image.removesuffix('_public') == 'xlate_suspend_exact'
                        and tier == 'block'):
                    r.defer(name, 'NOT EXERCISED: DTrace drops on compiled exact tiers '
                            '(op-xe1.26.6.3.1)')
                    continue
                if image.endswith('_public') and not staged:
                    r.defer(name, 'NOT EXERCISED: public wrapper requires staged firmware')
                    continue
                budget = m3t2_observer.budget(image)
                command = f'timeout -k 20 {budget} sh -c ' + shlex.quote(m3t2_observer.command(image, tier))
                if image.endswith('_public'):
                    command = ipmi_guest.staged_system(command)
                out = r.sh(command, budget + 120)
                private = ['raw M3t-2 capture:\n' + out]
                core = m3t2_observer.verdict(out, image, private_details=private)
                if core.core_success is None:
                    r.defer(name, core.detail)
                else:
                    r.check(name, core.core_success, core.detail, private_detail='\n'.join(private))
        for scenario in ('internal-target', *m3t2_observer.fixtures.DRIVER_SCENARIOS):
            r.defer(f'S32 M3t-2: controlled {scenario}',
                    'NOT EXERCISED: requires independent actual-boundary rendezvous/driver capture')
        r.defer('S32 M3t-2: full original suite', m3t2_observer.DEPENDENCY)

    if r.group("experiments"):
        o = r.sh(f"{J} ./exp-loader-hello601; echo rc=$?", kernel=True)
        r.check("exp-loader runs hello601", rc_of(o).get("rc") == 0 and klog_in(o, "<118>run.end hello601"), o)

        o = r.sh(f"{J} ./exp-loader-hello; echo rc=$?", kernel=True)
        r.check("exp-loader runs ps4-abi's hello", rc_of(o).get("rc") == 0 and klog_in(o, "<118>run.end hello"), o)

    if r.group("memory"):
        o = r.sh(f"{J} ./pages; echo rc=$?")
        r.image("tests/orbis/images/pages.c", o)
        r.check("S07 pages: 16 KiB page semantics", rc_of(o).get("rc") == 0 and "FAIL" not in o, o)
        o = r.sh(f"{J} proccontrol -m aslr -s disable ./mmap_bits; echo mmap-rc=$?; "
                 "./mmap_bits_native; echo native-mmap-rc=$?")
        r.image("tests/orbis/images/mmap_bits.c", o)
        r.image("tests/orbis/images/mmap_bits_native.c", o)
        r.check("Sony mmap bits and native MAP_GUARD isolation",
                mmap_bits_ok(o), o)
    if r.group("dmem"):
        check_dmem(r)
    if r.group("dmem_share"):
        check_dmem_share(r)
    if r.group("evf"):
        evf_guest.check_evf(r, rc_of, J)
    if r.group("sema"):
        sema_guest.check_sema(r, rc_of, J)

    if r.group("launch"):
        launch_guest.check_launch(r, rc_of, J)

    if r.group("budget"):
        budget_guest.check_budget(r, rc_of, J)

    if r.group("fork"):
        fork_guest.check_fork(r, rc_of, J)

    if r.group("rdup"):
        o = r.sh(f"{J} timeout -k 2 20 ./rdup; echo rdup-rc=$?; "
                 "timeout -k 2 10 ./rdup_native; echo rdup-native-rc=$?", timeout=40)
        r.image("tests/orbis/images/rdup.c", o)
        r.image("tests/orbis/images/rdup_native.c", o)
        r.check("remote descriptor handover, errors, exec survival and native 603 isolation",
                rc_of(o).get("rdup-rc") == 0 and rc_of(o).get("rdup-native-rc") == 0
                and "FAIL" not in o, o)

    if r.group("ipmi"):
        ipmi_guest.check_ipmi(r, rc_of, J)
        ipmi_guest.check_step3(r, rc_of, J, manifest.get("title"))
        ipmi_guest.check_step46(r, rc_of, J, manifest.get("title"))
        ipmi_guest.check_step57(r, rc_of, J, manifest.get("title"))
        ipmi_guest.check_step78(r, rc_of, J)
        ipmi_guest.check_step8(r, rc_of, J)
    if r.group("mname"):
        o = r.sh(f"{J} ./mname; echo mname-rc=$?; ./mname_native; echo native-mname-rc=$?")
        r.image("tests/orbis/images/mname.c", o)
        r.image("tests/orbis/images/mname_native.c", o)
        r.check("Orbis mname ranges and native 588 isolation", mname_ok(o), o)
    if r.group("fpu"):
        # op-5ry.35: Orbis threads start with the console's MXCSR; native ones keep FreeBSD's.
        o = r.sh(f"{J} ./fpu; echo fpu-rc=$?; ./fpu_native; echo native-fpu-rc=$?")
        r.image("tests/orbis/images/fpu.c", o)
        r.image("tests/orbis/images/fpu_native.c", o)
        r.check("op-5ry.35: Orbis MXCSR 0x9fc0 and native MXCSR 0x1f80", fpu_ok(o), o)
    if r.group("pages"):
        o = r.sh(f"{J} ./exp-loader-m2_s07_mincore; echo rc=$?", kernel=True)
        r.check("S07 mincore matches retail vector lengths and bytes",
                s07_pages_ok(o, "m2_s07_mincore"), o)

        o = r.sh(f"{J} ./exp-loader-m2_s07_file_offset; echo rc=$?", kernel=True)
        r.check("S07 file offsets match retail errors, low14 addresses and file bytes",
                s07_pages_ok(o, "m2_s07_file_offset"), o)

        o = r.sh(f"{J} ./exp-loader-pages16k; echo rc=$?", kernel=True)
        r.check("S07 pages16k payload runs in the VM", rc_of(o).get("rc") == 0
                and klog_in(o, "<118>run.end pages16k"), o)

        o = r.sh(f"{J} ./exp-loader-pages16k_unmap; echo rc=$?", kernel=True)
        r.check("S07 munmap of 4 KiB removes the whole 16 KiB page (read faults)",
                klog_in(o, "<118>sce.unmap munmap(+0x1000, 0x1000) rc 0 failed 0; reading byte 0 next")
                and "only 4 KiB" not in o and rc_of(o).get("rc", 0) != 0, o)

        o = r.sh(f"{J} ./pages_mprotect; echo rc=$?")
        r.check("S07 mprotect inside a 16 KiB page covers the whole page", rc_of(o).get("rc") == 138
                and "went through" not in o, o)

        # Two stack limits, below and above 2 MiB: the fixed Sony main stack ignores both.
        o = r.sh(f"{J} sh -c 'ulimit -s 200 && ulimit -d 4100 && exec ./boundaries $$ 200'; echo boundaries-rc=$?;"
                 f" {J} sh -c 'ulimit -s 8192 && ulimit -d 4100 && exec ./boundaries $$ 8192';"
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
        o = r.sh(f"({J} sh -c 'ulimit -s 8192 && exec ./spin' > /dev/null &); w=0; while ! pgrep -x spin"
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
                 f" /tmp/rlimit_native && ({J} su -m nobody -c 'ulimit -s 200 && exec /tmp/spin' > /dev/null"
                 " 2>&1 &); w=0; while ! pgrep -x -U nobody spin > /dev/null; do w=$((w+1)); if [ $w -ge"
                 " 100 ]; then ps ax; break; fi; sleep 0.1; done; P=$(pgrep -x -U nobody spin);"
                 f" {J} su -m nobody -c \"/tmp/rlimit_native $P 8192 above\";"
                 f" {J} su -m nobody -c \"/tmp/rlimit_native $P 64 lower\";"
                 f" {J} su -m nobody -c \"/tmp/rlimit_native $P 2048 raise\"; pkill -x -U nobody spin")
        v = rc_of(o)
        r.check("op-s98.14: unprivileged, a Sony process's stack limit cannot be raised above the"
                " inherited hard limit, not even after lowering it (no elevation through orbis_fixlimit)",
                v.get("above-setrl-errno") == 1 and v.get("above-readback-max") == 0x30000
                and v.get("lower-setrl-errno") == 0 and v.get("lower-readback-max") == 0x10000
                and v.get("raise-setrl-errno") == 1 and v.get("raise-readback-cur") == 0x10000
                and v.get("raise-readback-max") == 0x10000, o)
        # RLIMIT_AS below what the fixed stack needs: exec fails cleanly (the process dies with
        # the error printed), no panic; a limit with room for it runs the image.
        # (imgact_sce's uprintf goes to the session's terminal, the pty that script copies.)
        o = r.sh(f"{J} sh -c 'ulimit -v 1024 && exec ./syscalls'; echo vlow-rc=$?;"
                 f" {J} sh -c 'ulimit -v 65536 && exec ./syscalls' > /dev/null 2>&1; echo vok-rc=$?")
        v = rc_of(o)
        r.check("op-s98.14: RLIMIT_AS too low for the 2 MiB stack fails the Sony exec with ENOMEM;"
                " a larger one runs it", v.get("vlow-rc", 0) != 0
                and line_in(o, "imgact_sce: the main stack cannot be mapped (error 12)")
                and v.get("vok-rc") == 0, o)

    if r.group("events"):
        o = r.sh(f"{J} ./events; echo rc=$?")
        r.image("tests/orbis/images/events.c", o)
        r.check("S03 events: equeue on kqueue, Sony filters translated", rc_of(o).get("rc") == 0
                and "FAIL" not in o, o)

    if r.group("namedobj"):
        for attempt in range(2):
            o = r.sh(f"{J} ./namedobj; echo rc=$?")
            r.image("tests/orbis/images/namedobj.c", o)
            r.check(f"namedobj image run {attempt + 1}: every check passes",
                    namedobj_image_ok(o), o)

    if r.group("parallel"):
        # op-5xv.4: a FreeBSD and an Orbis process at once (tests/orbis/parallel.sh).
        o = r.sh(f"cd /root/orbis; t0=$(date +%s); PARALLEL_JAIL={JAIL} sh ./parallel.sh; echo rc=$?; "
                 "echo parallel-seconds=$(( $(date +%s) - t0 ))", 300, kernel=True)
        r.image("tests/orbis/images/parallel_orbis.c", o, tag="orbis:")
        r.image("tests/orbis/images/parallel_native.c", o, tag="native:")
        m = re.search(r"^parallel: pids orbis (\d+) native (\d+)$", o, re.M)
        par_pids = m.groups() if m else ("none", "none")
        r.check("parallel: 601 in the Orbis process prints its klog line (mdbg_service)",
                line_in(o, f"[{par_pids[0]} parallel_orbis] <118>parallel: 601 is mdbg_service in the Orbis "
                        "process"), o)
        r.check("parallel: an Orbis and a FreeBSD process blocked in their own syscalls at once, "
                "in every round", rc_of(o).get("rc") == 0
                and line_in(o, "parallel: both ABIs blocked at once in all 4 rounds")
                and "FAIL" not in o, o)
        r.check("parallel: emul shows Orbis ELF64 and FreeBSD ELF64 side by side",
                line_in(o, "parallel: emul of orbis/native: Orbis ELF64 FreeBSD ELF64"), o)
        r.check("parallel: an Orbis child of a FreeBSD shell, killed by SIGTERM, reported to its "
                "parent, and its table freed", re.search(
                    r"^parallel: orbis status 143 \(143 is SIGTERM\), native status 0$", o, re.M)
                is not None and re.search(
                    r"^parallel: sce_dynlib in use: before (\d+), while running \d+, after \1$", o, re.M)
                is not None, o)

    if r.group("privileged"):
        # op-5xv.8: the privileged-call policy (withheld numbers, sysarch).
        o = r.sh(f"cd /root/orbis; {J} ./privileged; echo rc=$?")
        r.image("tests/orbis/images/privileged.c", o)
        r.check("privileged image: every check passes", rc_of(o).get("rc") == 0 and "FAIL" not in o, o)

    if r.group("static-exec"):
        o = r.sh(f"cd /root/orbis; STATIC_EXEC_TEST=present {J} ./static_orbis fixture; echo static-orbis-rc=$?;"
                 f" STATIC_EXEC_TEST=present {J} ./static_native fixture; echo static-native-jail-rc=$?;"
                 " STATIC_EXEC_TEST=present ./static_native fixture; echo static-native-rc=$?;"
                 " STATIC_EXEC_TEST=present ./static_native_marked fixture; echo static-marked-native-rc=$?", kernel=True)
        status = rc_of(o)
        r.check("op-mol.28: marked ET_EXEC uses Orbis raw 610, own TLS, procparam and empty dynlib",
                status.get("static-orbis-rc") == 0 and line_in(o,
                "static-orbis: Orbis sysvec, raw 610, procparam, empty dynlib, stack and TLS PASS"), o)
        r.check("op-mol.28: unmarked static FreeBSD twin stays native inside and outside the jail",
                status.get("static-native-jail-rc") == 0 and status.get("static-native-rc") == 0
                and o.count("static-native: FreeBSD sysvec, stack and TLS PASS") >= 2, o)
        r.check("op-mol.28: valid procparam ET_EXEC retains native branding in prison0",
                status.get("static-marked-native-rc") == 0
                and o.count("static-native: FreeBSD sysvec, stack and TLS PASS") >= 3, o)
        collision_commands = []
        collision_labels = []
        for kind in ("static", "dynamic"):
            for context, prefix in (("host", ""), ("sony", J + " "),
                                    ("other", "jail -c name=native_collision path=/ command=")):
                label = f"collision-{kind}-{context}-rc"
                collision_labels.append(label)
                collision_commands.append(
                    f"{prefix}/root/orbis/collision_{kind}; echo {label}=$?")
        o = r.sh("; ".join(collision_commands))
        r.check("native static and dynamic fake-PHDR collisions retain FreeBSD branding in all contexts",
                all(rc_of(o).get(label) == 0 for label in collision_labels)
                and o.count("native-collision: FreeBSD sysvec PASS") == 6, o)
        for suffix, label in (("tlsalign", "alignment"), ("tlssize", "size"),
                              ("tls2", "duplicate")):
            o = r.sh(f"cd /root/orbis; {J} ./exec_errno_native ./static_bad_{suffix};"
                     f" echo static-{label}-rc=$?", kernel=True)
            r.check(f"malformed TLS {label} returns ENOEXEC and the caller survives",
                    rc_of(o).get(f"static-{label}-rc") == 0 and line_in(o,
                    "self-refused=32 ENOEXEC, own vmmap unchanged, no Sony data, in-use unchanged"), o)

    if r.group("jail"):
        # op-gf6.24: the jail denies the Sony process each live path to a privilege and the sight
        # of prison0 processes; the same probes in a native root process in prison0 succeed. The
        # Sony process tries another hostname; neither the host's nor the jail's may change.
        with open(os.path.join(REPO, "contracts", "orbis", "syscalls.toml"), "rb") as f:
            want = jail_expected(tomllib.load(f).get("syscall", []))
        o = r.sh(f"cd /root/orbis; echo host-before=$(hostname); jh=$({J} hostname) && echo \"jail-host-before=[$jh]\";"
                 f" {J} ./jail_priv $$; echo rc=$?; echo host-after=$(hostname);"
                 f" jh=$({J} hostname) && echo \"jail-host-after=[$jh]\"")
        got = probe_results(o)
        r.check("op-gf6.24: in the jail a Sony process is denied every live path to a privilege and"
                " sees no prison0 process (ENOSYS where the call is not live yet)",
                rc_of(o).get("rc") == 0 and line_in(o, "jail-priv: done")
                and got == {k: v[0] for k, v in want.items()},
                f"got {got}, want { {k: v[0] for k, v in want.items()} }")
        host = result_of(o)
        r.check("op-gf6.24: the Sony process's kern.hostname write changed neither hostname",
                host.get("host-before") and host.get("host-before") == host.get("host-after")
                and host.get("jail-host-before")
                and host.get("jail-host-before") == host.get("jail-host-after"), o)
        o = r.sh("cd /root/orbis; ./jail_priv_native $$; echo native-rc=$?")
        got = probe_results(o)
        r.check("op-gf6.24: a native root process in prison0 passes the same probes",
                rc_of(o).get("native-rc") == 0 and line_in(o, "jail-priv: done")
                and got == {k: v[1] for k, v in want.items()},
                f"got {got}, want { {k: v[1] for k, v in want.items()} }")

        # op-gf6.24: a Sony image is refused in prison0 with EPERM before exec changes anything
        # (32 attempts in one native process, its VM and in-use count unchanged), with one kernel
        # line; from the shell, sh reports the error and the session goes on.
        o = r.sh("cd /root/orbis; sleep 1; ./exec_errno_native prison0 ./syscalls; echo prison-helper-rc=$?;"
                 " ./syscalls; echo prison-shell-rc=$?", kernel=True)
        v = rc_of(o)
        r.check("op-gf6.24: exec of a Sony image in prison0 fails EPERM, logged, caller unchanged",
                v.get("prison-helper-rc") == 0 and result_of(o).get("self-refused")
                == "32 EPERM, own vmmap unchanged, no Sony data, in-use unchanged"
                and kernel_in(o, r"exec of a Sony image outside a jail refused: \S+")
                and v.get("prison-shell-rc") == 126
                and line_in(o, "imgact_sce: a Sony image runs only inside a jail")
                and line_in(o, "-sh: ./syscalls: Operation not permitted"), o)

    if r.group("service_syscalls"):
        script = """s=/system/sys/SceSysCore.elf
if [ -e "$s" ] || [ -L "$s" ]; then echo FAIL-service-fixture-path-exists; exit 1; fi
trap 'rm -f "$s"' EXIT HUP INT TERM
mkdir -p /system/sys /tmp && cp -f /root/orbis/service_syscalls "$s" || exit 1
timeout -k 2 30 /root/orbis/service_syscalls; echo service-syscalls-rc=$?
timeout -k 2 10 "$s" lifetime; echo service-lifetime-rc=$?
"""
        o = r.sh(f"{J} sh -c " + shlex.quote(script), timeout=50, kernel=True)
        r.image("tests/orbis/images/service_syscalls.c", o)
        with open(os.path.join(HERE, "images/service_syscalls.c")) as source:
            expected = contracts.check_names("service_syscalls.c", source.read())
        r.check("service syscall names accounting and time outputs",
                rc_of(o).get("service-syscalls-rc") == 0 and
                rc_of(o).get("service-lifetime-rc") == 0 and "FAIL" not in o and
                expected <= set(re.findall(r"^ok   (.+?)\s*$", o, re.M)), o)

    if r.group("clocks"):
        # op-5xv.7: Sony clock ids.
        o = r.sh(f"cd /root/orbis; {J} ./clocks; echo rc=$?")
        r.image("tests/orbis/images/clocks.c", o)
        r.check("clocks image: every check passes", rc_of(o).get("rc") == 0 and "FAIL" not in o, o)

    if r.group("umtx"):
        for image, where in (("umtx", J + " "), ("umtx_native", "")):
            o = r.sh(f"{where}timeout -k 2 45 /root/orbis/{image}; echo umtx-rc=$?",
                     timeout=55, kernel=True)
            r.image(f"tests/orbis/images/{image}.c", o)
            completion = "native umtx operation family" if image == "umtx_native" else "Orbis umtx operation family"
            r.check(f"{image}: all queue checks and normal exit",
                    rc_of(o).get("umtx-rc") == 0 and "FAIL" not in o and
                    line_in(o, "ok   " + completion), o)

    if r.group("signal_frame"):
        o = r.sh(f"{J} timeout -k 2 20 /root/orbis/signal_frame; echo signal-frame-rc=$?",
                 timeout=30, kernel=True)
        r.image("tests/orbis/images/signal_frame.c", o)
        r.check("Orbis raw 416 returning signal handlers",
                rc_of(o).get("signal-frame-rc") == 0 and "FAIL" not in o and
                line_in(o, "ok   Sony signal frame complete"), o)
        name = "Orbis real libkernel sigaction returning signal handlers"
        title = manifest.get("title")
        if not title or not title.get("staged"):
            r.skip(name, "Sony firmware/title inputs absent; set OP_PS4_FW and ORBIS_KIT_DIR")
        else:
            command = "/root/orbis/signal_frame_public; echo signal-frame-rc=$?"
            o = r.sh(ipmi_guest.public_command(J, command), timeout=50, kernel=True)
            r.image("tests/orbis/images/signal_frame.c", o)
            r.check(name, rc_of(o).get("signal-frame-rc") == 0 and "FAIL" not in o and
                    line_in(o, "ok   Sony signal frame complete"), o)

    if r.group("thread_suspend"):
        o = r.sh(f"{J} timeout -k 2 180 /root/orbis/thread_suspend; echo thread-suspend-rc=$?",
                 timeout=190, kernel=True)
        r.image("tests/orbis/images/thread_suspend.c", o)
        r.check("Sony user context stop resume and lifecycle stress",
                rc_of(o).get("thread-suspend-rc") == 0 and "FAIL" not in o and
                line_in(o, "ok   thread suspend complete"), o)

    if r.group("thr_prio"):
        # All children remain blocked while procstat reads the real kernel
        # names. A FIFO on stdin releases the same process after the snapshot.
        o = r.sh(f"cd /root/orbis; {J} sh -c " + shlex.quote(
            'work=$(mktemp -d /tmp/thr-prio.XXXXXX) || exit 1; '
            'mkfifo "$work/go" || exit 1; '
            'exec 3<>"$work/go"; '
            './thr_prio <"$work/go" >"$work/out" 2>&1 & p=$!; '
            'i=0; while ! grep -q "^thr-prio: ready$" "$work/out" && '
            'kill -0 "$p" 2>/dev/null && [ "$i" -lt 15 ]; do sleep 1; i=$((i+1)); done; '
            'procstat -t "$p" >"$work/threads"; '
            'printf G >&3; '
            'i=0; while kill -0 "$p" 2>/dev/null && [ "$i" -lt 20 ]; '
            'do sleep 1; i=$((i+1)); done; '
            'kill -KILL "$p" 2>/dev/null; wait "$p"; status=$?; '
            'cat "$work/out"; cat "$work/threads"; '
            'echo thr-prio-rc=$status; exec 3>&-; rm -rf "$work"'), timeout=45)
        r.image("tests/orbis/images/thr_prio.c", o)
        r.check("Sony thread priorities: all checks complete in the jail",
                rc_of(o).get("thr-prio-rc") == 0 and "FAIL" not in o and
                line_in(o, "thr-prio: done"), o)
        expected_names = {f"Op{kind}{prio}" for kind in ("FIFO", "RR")
                          for prio in (256, 500, 680, 700, 767)} | {"OpInherit", "OpNoTID"}
        r.check("Sony thr_new names appear in procstat -t",
                expected_names <= set(o.split()), o)
        o = r.sh(f"{J} /root/orbis/thr_prio_native; echo thr-prio-native-rc=$?")
        r.check("native jailed FIFO retains EPERM for thr_new and rtprio_thread",
                rc_of(o).get("thr-prio-native-rc") == 0 and
                line_in(o, "ok   native jailed FIFO still returns EPERM") and "FAIL" not in o, o)

    if r.group("start_syscalls"):
        # op-gf6.10: a regular stdin tests read/lseek without enabling open(5).
        # exec preserves the shell PID, giving getpid an independent oracle.
        for image, where in (("start_syscalls", J + " "), ("start_syscalls_native", "")):
            o = r.sh("printf 'start\\n' > /tmp/start-input; "
                     f"{where}sh -c 'exec ./{image} $$' < /tmp/start-input 2>/tmp/start-writev; "
                     "echo rc=$?; printf 'writev-bytes='; "
                     "od -An -tx1 /tmp/start-writev | tr -d ' \\n'; echo")
            r.image(f"tests/orbis/images/{image}.c", o)
            r.check(f"{image} image: every check passes",
                    rc_of(o).get("rc") == 0 and "FAIL" not in o, o)
            r.check(f"{image}: 121 writev emits exactly both vectors",
                    start_writev_bytes_ok(o), o)

    if r.group("freebsd"):
        # Each Sony executable is a fresh jailed child; native helpers stay in prison0.
        # /tmp is on the shared UFS root (no submount); mktemp and relative fixtures
        # therefore have the same path through the jail's nullfs view.
        # POSIX IPC names are jail-scoped, so the Sony cleanup twin cleans that
        # namespace too; the native cleanup alone cannot see the jail's queues.
        cleanup = ("/root/orbis/freebsd_cleanup; native=$?; "
                   f"{J} /root/orbis/freebsd_cleanup_guest; jailed=$?; "
                   'test "$native" = 0 && test "$jailed" = 0')
        for image in ("freebsd_files", "freebsd_sockets", "freebsd_state", "freebsd_ipc"):
            args = ' "$(id -u)" "$(id -g)"' if image == "freebsd_state" else ""
            command = ("/root/orbis/freebsd_state_driver /root/orbis/freebsd_state"
                       if image == "freebsd_state" else f"/root/orbis/{image}")
            o = r.sh(cleanup + "; pre=$?; "
                     "work=$(mktemp -d /tmp/orbis-freebsd.XXXXXX) || exit 1; "
                     '(cd "$work" && ' +
                     f"{J} timeout -f -k 2 30 {command}" + args +
                     "); status=$?; " + cleanup + "; post=$?; "
                     'rm -rf "$work"; echo freebsd-pre=$pre; echo freebsd-post=$post; '
                     "echo freebsd-rc=$status", timeout=45)
            r.image("tests/orbis/images/" + image + ".c", o)
            r.check(f"{image}: all raw ABI checks and exit status", freebsd_class_ok(o, image), o)

    if r.group("process_suspend"):
        process_suspend_guest.check_process_suspend(r, rc_of, J)
    if r.group("cpusets"):
        o = r.sh(f"cd /root/orbis; {J} timeout -f -k 2 30"
                 " ./cpusets_native ./cpusets; echo cpusets-rc=$?", timeout=40)
        r.image("tests/orbis/images/cpusets.c", o)
        r.check("Orbis named cpusets change real affinity and leave the native jailed parent unchanged",
                rc_of(o).get("cpusets-rc") == 0
                and line_in(o, "ok   native jailed base and root denial are unchanged")
                and line_in(o, "ok   native admin assigned child survives Sony exec")
                and not any(line.startswith("FAIL ") for line in o.splitlines()), o)

    if r.group("openpsid"):
        o = r.sh("sh /etc/identity.sh /system_data && "
                 "sh /etc/identity.sh /system_data && "
                 f"{J} ./openpsid; echo openpsid-rc=$?; "
                 f"{J} sysctl -q kern.sce.openpsid_seed=00000000000000000000000000000000 "
                 ">/dev/null 2>&1; echo openpsid-jailed-seed-rc=$?; "
                 "sysctl -n machdep.openpsid >/dev/null 2>&1; echo openpsid-native-rc=$?")
        r.image("tests/orbis/images/openpsid.c", o)
        r.check("OpenPSID measured reads, persistent idempotent handoff and namespace isolation",
                rc_of(o).get("openpsid-rc") == 0
                and rc_of(o).get("openpsid-jailed-seed-rc") == 1
                and rc_of(o).get("openpsid-native-rc") == 1 and "FAIL" not in o, o)

    if r.group("sysctl"):
        # op-gf6.9: no fork from Orbis; the native shell owns both processes.
        # The whole step runs in the jail: the native target ($$, the jailed sh) must be a process
        # the Sony one can see, so ESRCH for it is the personality's answer, not the jail's.
        o = r.sh(f"B=$$; {J} sh -c " + shlex.quote(
                 "./spin >/tmp/sysctl-spin.out 2>&1 & P=$!; "
                 "trap 'kill $P 2>/dev/null; wait $P 2>/dev/null' EXIT; "
                 "i=0; until grep -q 'spin: running' /tmp/sysctl-spin.out || [ $i -ge 20 ]; "
                 "do sleep 1; i=$((i+1)); done; "
                 "F=$(sysctl -n machdep.tsc_freq); "
                 "./sysctl_sony $P $$ $F $1; echo sony-rc=$?; "
                 # Own fixture only: refuse to replace a staged original image.
                 "S=/system/sys/SceSysCore.elf; "
                 "if [ -e $S ] || [ -L $S ]; then echo sony-system-rc=99; else "
                 "mkdir -p /system/sys && cp -f sysctl_sony $S && "
                 "timeout -k 2 30 $S $P $$ $F $1 system; echo sony-system-rc=$?; rm -f $S; fi; "
                 "SYSCTL_SONY_NATIVE=freebsd-env-proof ./sysctl_sony_native; echo jailed-native-rc=$?; "
                 "kill $P; wait $P 2>/dev/null; trap - EXIT") + " sysctl-driver $B; "
                 "SYSCTL_SONY_NATIVE=freebsd-env-proof ./sysctl_sony_native; echo native-rc=$?")
        r.image("tests/orbis/images/sysctl_sony.c", o)
        r.image("tests/orbis/images/sysctl_sony_native.c", o)
        r.check("Sony and native sysctl namespaces",
                all(rc_of(o).get(k) == 0 for k in
                    ("sony-rc", "sony-system-rc", "jailed-native-rc", "native-rc"))
                and "FAIL" not in o, o)

    if r.group("sandbox"):
        o = r.sh(f"{J} ./sandbox_path; echo rc=$?")
        r.image("tests/orbis/images/sandbox_path.c", o)
        r.check("Orbis sandbox path raw ABI and pointer validation",
                rc_of(o).get("rc") == 0 and "FAIL" not in o, o)

    if r.group("app_sandbox"):
        o = r.sh("sh /root/orbis/app_sandbox_guest.sh; echo app-sandbox-rc=$?", timeout=120, kernel=True)
        r.image("tests/orbis/images/app_sandbox.c", o)
        r.check("Orbis application sandbox preparation and native confinement",
                rc_of(o).get("app-sandbox-rc") == 0 and "FAIL " not in o and
                line_in(o, "sandbox: source preparation, native chroot and synthetic exec PASS"), o)
        r.check("Orbis sandbox console and deci share jail terminals and drained output",
                rc_of(o).get("app-sandbox-rc") == 0 and "FAIL " not in o and
                line_in(o, "sandbox: terminal identities, modes and hidden host console PASS") and
                line_in(o, "sandbox: Sony console and deci markers reached jail drains PASS"), o)
        r.check("Orbis ShellUI backing identity and runtime through nullfs and chroot",
                rc_of(o).get("app-sandbox-rc") == 0 and "FAIL " not in o and
                line_in(o, "sandbox: ShellUI backing identity and libkernel_sys PASS") and
                line_in(o, "sandbox: other eboot backing identity and libkernel PASS"), o)

    if r.group("dynlib_substitute"):
        o = r.sh("sh /root/orbis/trophy_substitute_guest.sh; echo trophy-substitute-rc=$?",
                 timeout=90, kernel=True)
        r.image("tests/orbis/images/trophy_substitute.c", o)
        r.image("tests/orbis/dynlib/trophy_substitute.c", o)
        r.vmlib_fixture_processes = {
            (int(pid), comm) for pid, comm in re.findall(
                r"^trophy-substitute: title pid ([1-9]\d*) comm (\S+)\r?$", o, re.M)}
        r.check("Orbis title trophy image substitution in word sandbox",
                rc_of(o).get("trophy-substitute-rc") == 0 and "FAIL " not in o and
                all(line_in(o, line) for line in (
                    "trophy-substitute: title replacement PASS",
                    "trophy-substitute: system original PASS",
                    "trophy-substitute: word sandbox load reuse unload reload and identity PASS")), o)

    if r.group("netcheck"):
        o = r.sh(f"{J} ./netcheck_native; echo netcheck-native-rc=$?")
        r.image("tests/orbis/images/netcheck_native.c", o)
        r.check("Native personality refuses Orbis network event sockets",
                dmem_ok(o, "netcheck_native.c", "netcheck-native-rc"), o)
        o = r.sh(f"{J} ./netcheck; echo netcheck-rc=$?")
        r.image("tests/orbis/images/netcheck.c", o)
        r.check("Cable-less Ethernet enumeration and event callbacks",
                dmem_ok(o, "netcheck.c", "netcheck-rc"), o)
    if r.group("net_init"):
        o = r.sh(f"{J} ./net_init; echo net-init-rc=$?")
        r.image("tests/orbis/images/net_init.c", o)
        r.check("Orbis network init and epoll socket readiness",
                dmem_ok(o, "net_init.c", "net-init-rc"), o)

    if r.group("regmgr"):
        o = r.sh("sh /root/orbis/regmgr_guest.sh; echo rc=$?", timeout=120, kernel=True)
        r.image("tests/orbis/images/regmgr.c", o)
        r.check("Orbis persistent registry overlay", rc_of(o).get("rc") == 0 and "FAIL" not in o
                and line_in(o, "registry VFS persistence, domain reload, recovery and corrupt-store rejection PASS"), o)

    if r.group("start_stubs"):
        # op-gf6.11: 532, 605 and 612 as a title's start path calls them, inside the jail.
        o = r.sh(f"{J} ./start_stubs; echo rc=$?")
        r.image("tests/orbis/images/start_stubs.c", o)
        r.check("Orbis start stubs 532, 605 and 612 raw ABI",
                rc_of(o).get("rc") == 0 and "FAIL" not in o, o)

    if r.group("dipsw"):
        # op-gf6.12: /dev/dipsw in the jail as a title reads it; native processes are refused
        # (EPERM at open); console is now a jail-local terminal alias.
        o = r.sh(f"{J} ./dipsw; echo dipsw-rc=$?;"
                 " sh -c ': < /dev/dipsw' 2>&1 | grep -q 'Operation not permitted';"
                 " echo native-dipsw-eperm=$?;"
                 f" {J} sh -c 'test -c /dev/dipsw && test -L /dev/console';"
                 " echo dipsw-devfs-rc=$?")
        r.image("tests/orbis/images/dipsw.c", o)
        r.check("Orbis /dev/dipsw retail reads and native isolation",
                dmem_ok(o, "dipsw.c", "dipsw-rc") and rc_of(o).get("native-dipsw-eperm") == 0
                and rc_of(o).get("dipsw-devfs-rc") == 0, o)

    if r.group("av_devices"):
        o = r.sh(f"timeout -k 2 15 {J} sh ./av_devices_guest.sh; echo av-rc=$?;"
                 " ./av_devices_native; echo av-host-rc=$?;"
                 f" {J} ./av_devices_native; echo av-native-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/hdmi /dev/av_control /dev/mbus_av /dev/scanin;"
                 " ( trap 'for n in hdmi av_control mbus_av scanin; do"
                 " devfs -m /jails/sony/dev rule apply path $n unhide; done' EXIT;"
                 " for n in hdmi av_control mbus_av scanin; do"
                 " devfs -m /jails/sony/dev rule apply path $n hide || exit 1; done;"
                 f" {J} ./av_devices_native hidden; echo av-hidden-rc=$?;"
                 " ./av_devices_native; echo av-host-still-rc=$? );"
                 " echo av-visibility-rc=$?;"
                 f" {J} sh -c 'test -c /dev/hdmi && test -c /dev/av_control && test -c /dev/mbus_av && test -c /dev/scanin';"
                 " echo av-restored-rc=$?", 30)
        r.image("tests/orbis/images/av_devices.c", o)
        r.image("tests/orbis/images/av_devices_native.c", o)
        r.check("Orbis headless AV queries events and isolation",
                dmem_ok(o, "av_devices.c", "av-rc")
                and "ok   av_devices read sleeps in sce_av wait channel and is not stopped" in o
                and "ok   av_devices killed sleeping reader exits and is reaped" in o
                and o.splitlines().count("600:0:0") == 4
                and all(rc_of(o).get(k) == 0 for k in
                    ("av-host-rc", "av-native-rc", "av-hidden-rc", "av-host-still-rc",
                     "av-visibility-rc", "av-restored-rc")), o)

    if r.group("devctl"):
        o = r.sh("timeout -k 2 45 sh ./devctl_guest.sh; echo devctl-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/devctl", 50)
        r.image("tests/orbis/images/devctl.c", o)
        r.image("tests/orbis/images/devctl_native.c", o)
        r.check("Orbis native devctl quiet reads and host events",
                dmem_ok(o, "devctl.c", "devctl-rc") and line_in(o, "600:0:0")
                and "ok   devctl sony reader received a host md event; disk stays hidden" in o
                and "ok   devctl native reader received a host md event; disk stays hidden" in o
                and "ok   devctl host and Sony share native semantics; no reader left open" in o, o)

    if r.group("hmd"):
        o = r.sh(f"timeout -k 2 15 {J} ./hmd; echo hmd-rc=$?;"
                 " ./hmd_native; echo hmd-host-rc=$?;"
                 f" {J} ./hmd_native; echo hmd-native-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/hmd_cmd /dev/hmd_snsr /dev/hmd_3da /dev/hmd_dist", 25)
        r.image("tests/orbis/images/hmd.c", o)
        r.image("tests/orbis/images/hmd_native.c", o)
        r.check("Orbis disconnected HMD status page and native isolation",
                dmem_ok(o, "hmd.c", "hmd-rc") and o.splitlines().count("666:0:0") == 4
                and all(rc_of(o).get(k) == 0 for k in ("hmd-host-rc", "hmd-native-rc")), o)

    if r.group("sshot"):
        o = r.sh(f"timeout -k 2 10 {J} ./sshot; echo sshot-rc=$?;"
                 " ./sshot_native; echo sshot-host-rc=$?;"
                 f" {J} ./sshot_native; echo sshot-native-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/sshot", 20)
        r.image("tests/orbis/images/sshot.c", o)
        r.image("tests/orbis/images/sshot_native.c", o)
        r.check("Orbis screenshot descriptor admission and native isolation",
                dmem_ok(o, "sshot.c", "sshot-rc") and line_in(o, "600:0:0")
                and all(rc_of(o).get(k) == 0 for k in ("sshot-host-rc", "sshot-native-rc")), o)

    if r.group("npdrm"):
        o = r.sh(f"timeout -k 2 10 {J} ./npdrm; echo npdrm-rc=$?;"
                 " ./npdrm_native; echo npdrm-host-rc=$?;"
                 f" {J} ./npdrm_native; echo npdrm-native-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/npdrm", 20)
        r.image("tests/orbis/images/npdrm.c", o)
        r.image("tests/orbis/images/npdrm_native.c", o)
        r.check("Orbis NPDRM empty query and native isolation",
                dmem_ok(o, "npdrm.c", "npdrm-rc") and line_in(o, "600:0:0")
                and all(rc_of(o).get(k) == 0 for k in ("npdrm-host-rc", "npdrm-native-rc")), o)

    if r.group("mbus"):
        o = r.sh("timeout -k 2 35 sh ./mbus_guest.sh; echo mbus-rc=$?;"
                 " ./mbus_native; echo mbus-host-rc=$?;"
                 f" {J} ./mbus_native; echo mbus-native-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/mbus", 45)
        r.image("tests/orbis/images/mbus.c", o)
        r.image("tests/orbis/images/mbus_native.c", o)
        r.check("Orbis Mbus pad discovery and exact-jail isolation",
                dmem_ok(o, "mbus.c", "mbus-rc") and line_in(o, "600:0:0")
                and line_in(o, "ok   Mbus exact-jail attach detach readiness and interruptible reads PASS")
                and all(rc_of(o).get(k) == 0 for k in ("mbus-host-rc", "mbus-native-rc")), o)

    if r.group("hid"):
        o = r.sh("timeout -k 2 30 sh ./hid_state_guest.sh; echo hid-state-rc=$?;"
                 f"timeout -k 2 30 {J} sh ./hid_guest.sh; echo hid-rc=$?;"
                 " ./hid_native; echo hid-host-rc=$?;"
                 f" {J} ./hid_native; echo hid-native-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/hid", 75)
        r.image("tests/orbis/images/hid.c", o)
        r.image("tests/orbis/images/hid_pad.c", o)
        r.image("tests/orbis/images/hid_native.c", o)
        r.check("Orbis HID focus and headless input isolation",
                dmem_ok(o, "hid.c", "hid-rc") and line_in(o, "600:0:0")
                and all(rc_of(o).get(k) == 0 for k in
                        ("hid-state-rc", "hid-host-rc", "hid-native-rc")), o)

    if r.group("ajm_boot"):
        o = r.sh(f"timeout -k 2 30 {J} ./ajm_boot; echo ajm-boot-rc=$?;"
                 " ./ajm_boot_native; echo ajm-host-rc=$?;"
                 f" {J} ./ajm_boot_native; echo ajm-native-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/ajm", 40)
        r.image("tests/orbis/images/ajm_boot.c", o)
        r.image("tests/orbis/images/shm_pages.h", o)
        r.image("tests/orbis/images/ajm_boot_native.c", o)
        r.check("Orbis AJM boot contract and isolation",
                dmem_ok(o, "ajm_boot.c", "ajm-boot-rc") and line_in(o, "644:0:0")
                and all(rc_of(o).get(k) == 0 for k in ("ajm-host-rc", "ajm-native-rc")), o)

    if r.group("codec_boot"):
        o = r.sh(f"timeout -k 2 30 {J} ./codec_boot; echo codec-boot-rc=$?;"
                 " ./codec_boot_native; echo codec-host-rc=$?;"
                 f" {J} ./codec_boot_native; echo codec-native-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/uvd /dev/vce", 40)
        r.image("tests/orbis/images/codec_boot.c", o)
        r.image("tests/orbis/images/codec_boot_native.c", o)
        r.check("Orbis codec boot contract and isolation",
                dmem_ok(o, "codec_boot.c", "codec-boot-rc") and o.count("600:0:0") == 2
                and all(rc_of(o).get(k) == 0 for k in ("codec-host-rc", "codec-native-rc")), o)

    if r.group("gc_boot"):
        o = r.sh(f"timeout -k 2 30 {J} ./gc_boot; echo gc-boot-rc=$?;"
                 " ./gc_boot_native; echo gc-host-rc=$?;"
                 f" {J} ./gc_boot_native; echo gc-native-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/gc /dev/gbase /dev/dce", 40)
        r.image("tests/orbis/images/gc_boot.c", o)
        r.image("tests/orbis/images/gc_boot_native.c", o)
        r.check("Orbis S26 graphics boot contract and isolation",
                dmem_ok(o, "gc_boot.c", "gc-boot-rc") and o.count("600:0:0") == 3
                and all(rc_of(o).get(k) == 0 for k in ("gc-host-rc", "gc-native-rc")), o)

    if r.group("file_allocate"):
        o = r.sh(f"{J} ./file_allocate; echo file-allocate-rc=$?;"
                 f" {J} ./file_allocate_native; echo file-allocate-native-rc=$?")
        r.image("tests/orbis/images/file_allocate.c", o)
        r.image("tests/orbis/images/file_allocate_native.c", o)
        r.check("Orbis image file allocation and native isolation",
                dmem_ok(o, "file_allocate.c", "file-allocate-rc")
                and dmem_ok(o, "file_allocate_native.c", "file-allocate-native-rc"), o)

    if r.group("audio"):
        # run.sh supplies stock HDA with a silent audiodev. GENERIC includes
        # sound/snd_hda; kldload -n also supports modular development kernels.
        # A missing sink must fail this gate, not bypass the mapping probe.
        o = r.sh("kldload -n snd_hda; echo audio-load-rc=$?;"
                 " test -c /dev/dsp0 && echo audio-has-sink;"
                 f" {J} ./audio_sink; echo audio-sink-rc=$?;"
                 " ./audio_native; echo audio-host-rc=$?;"
                 f" {J} ./audio_native; echo audio-native-rc=$?;"
                 " jail -c name=audio_other path=/ command=/root/orbis/audio_native;"
                 " echo audio-other-rc=$?")
        r.image("tests/orbis/images/audio_sink.c", o)
        r.image("tests/orbis/images/audio_sink_native.c", o)
        r.image("tests/orbis/images/audio_native.c", o)
        r.check("Orbis audio native descriptors, missing sink and isolation",
                rc_of(o).get("audio-load-rc") == 0 and line_in(o, "audio-has-sink")
                and dmem_ok(o, "audio_sink.c", "audio-sink-rc")
                and dmem_ok(o, "audio_sink_native.c", "audio-sink-rc")
                and dmem_ok(o, "audio_native.c", "audio-host-rc")
                and dmem_ok(o, "audio_native.c", "audio-native-rc")
                and dmem_ok(o, "audio_native.c", "audio-other-rc"), o)

    if r.group("rng"):
        o = r.sh(f"{J} ./rng; echo rng-rc=$?;"
                 " ./rng_native; echo rng-host-rc=$?;"
                 f" {J} ./rng_native; echo rng-native-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/rng")
        r.image("tests/orbis/images/rng.c", o)
        r.image("tests/orbis/images/rng_native.c", o)
        r.check("Orbis RNG random ioctl and native isolation",
                dmem_ok(o, "rng.c", "rng-rc") and line_in(o, "444:0:0")
                and all(rc_of(o).get(k) == 0 for k in ("rng-host-rc", "rng-native-rc")), o)

    if r.group("sbl_srv"):
        o = r.sh(f"{J} ./sbl_srv; echo sbl-srv-rc=$?;"
                 " ./sbl_srv_native; echo sbl-srv-host-rc=$?;"
                 f" {J} ./sbl_srv_native; echo sbl-srv-native-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/sbl_srv")
        r.image("tests/orbis/images/sbl_srv.c", o)
        r.image("tests/orbis/images/sbl_srv_native.c", o)
        r.check("Orbis SBL save records, keystone status and native isolation",
                dmem_ok(o, "sbl_srv.c", "sbl-srv-rc") and line_in(o, "666:0:0")
                and all(rc_of(o).get(k) == 0 for k in ("sbl-srv-host-rc", "sbl-srv-native-rc")), o)

    if r.group("mkfs"):
        o = r.sh("sh /root/orbis/mkfs_guest.sh; echo mkfs-rc=$?;"
                 " ./mkfs_native; echo mkfs-host-rc=$?;"
                 f" {J} ./mkfs_native; echo mkfs-native-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/pfsctldev", timeout=120)
        r.image("tests/orbis/images/mkfs.c", o)
        r.image("tests/orbis/images/mkfs_native.c", o)
        r.check("Orbis save UFS2 format, fsck, read-write mount and native isolation",
                dmem_ok(o, "mkfs.c", "mkfs-rc") and line_in(o, "444:0:0")
                and line_in(o, "mkfs: fsck, read-write mount, file roundtrip and second fsck PASS")
                and all(rc_of(o).get(k) == 0 for k in ("mkfs-host-rc", "mkfs-native-rc")), o)

    if r.group("lvd"):
        o = r.sh("sh /root/orbis/lvd_guest.sh; echo lvd-rc=$?;"
                 " ./lvd_native; echo lvd-host-rc=$?;"
                 f" {J} ./lvd_native; echo lvd-native-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/lvdctl", timeout=90)
        r.image("tests/orbis/images/lvd.c", o)
        r.image("tests/orbis/images/lvd_native.c", o)
        r.check("Orbis LVD attachment, bytes, busy detach and prison isolation",
                dmem_ok(o, "lvd.c", "lvd-rc") and line_in(o, "600:0:0")
                and line_in(o, "lvd: attachment, bytes, busy, ownership and devfs PASS")
                and all(rc_of(o).get(k) == 0 for k in ("lvd-host-rc", "lvd-native-rc")), o)

    if r.group("devact"):
        o = r.sh(f"timeout -k 2 10 {J} ./devact; echo devact-rc=$?;"
                 " ./devact_native; echo devact-host-rc=$?;"
                 f" {J} ./devact_native; echo devact-native-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/devact", 20)
        r.image("tests/orbis/images/devact.c", o)
        r.image("tests/orbis/images/devact_native.c", o)
        r.check("Orbis DevAct not expired query and native isolation",
                dmem_ok(o, "devact.c", "devact-rc") and line_in(o, "600:0:0")
                and all(rc_of(o).get(k) == 0 for k in ("devact-host-rc", "devact-native-rc")), o)

    if r.group("icc"):
        # Assert refusal results in the guest. The shared diagnostic rate limiter
        # and dmesg ring can be exhausted by earlier groups; bounded logging is
        # exercised directly by test_icc.py with the production handlers/logger.
        o = r.sh(f"timeout -k 2 40 {J} ./icc; echo icc-rc=$?;"
                 " ./icc_native; echo icc-host-rc=$?;"
                 f" {J} ./icc_native; echo icc-native-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/icc_power /dev/icc_configuration"
                 " /dev/icc_device_power /dev/icc_indicator", 60)
        r.image("tests/orbis/images/icc.c", o)
        r.image("tests/orbis/images/icc_native.c", o)
        r.check("Orbis ICC idle queries thermal polling and native isolation",
                dmem_ok(o, "icc.c", "icc-rc") and o.splitlines().count("600:0:0") == 4
                and all(rc_of(o).get(k) == 0 for k in ("icc-host-rc", "icc-native-rc")), o)

    if r.group("scanin"):
        o = r.sh(f"timeout -k 2 20 {J} ./scanin; echo scanin-rc=$?;"
                 " ./av_devices_native; echo scanin-host-rc=$?;"
                 f" {J} ./av_devices_native; echo scanin-native-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/scanin", 25)
        r.image("tests/orbis/images/scanin.c", o)
        r.check("Orbis headless scanin backing lifetime and isolation",
                dmem_ok(o, "scanin.c", "scanin-rc") and "600:0:0" in o
                and all(rc_of(o).get(k) == 0 for k in ("scanin-host-rc", "scanin-native-rc")), o)

    if r.group("metadbg"):
        o = r.sh(f"timeout -k 2 15 {J} sh ./metadbg_guest.sh; echo metadbg-rc=$?;"
                 " ./metadbg_native; echo metadbg-host-rc=$?;"
                 f" {J} ./metadbg_native; echo metadbg-native-rc=$?;"
                 f" {J} stat -f '%Lp:%u:%g' /dev/metadbg;"
                 " ( trap 'devfs -m /jails/sony/dev rule apply path metadbg unhide' EXIT;"
                 " devfs -m /jails/sony/dev rule apply path metadbg hide &&"
                 f" {J} ./metadbg_native hidden; echo metadbg-hidden-rc=$?;"
                 " ./metadbg_native; echo metadbg-host-still-rc=$? );"
                 " echo metadbg-visibility-rc=$?;"
                 f" {J} test -c /dev/metadbg; echo metadbg-restored-rc=$?", 30)
        r.image("tests/orbis/images/metadbg.c", o)
        r.image("tests/orbis/images/metadbg_native.c", o)
        r.check("Orbis metadbg empty queue, signals and isolation",
                dmem_ok(o, "metadbg.c", "metadbg-rc")
                and "ok   metadbg read sleeps in metadbg wait channel and is not stopped" in o
                and "ok   metadbg blocked read interrupted with EINTR and unchanged buffer" in o
                and "ok   metadbg killed sleeping reader exits and is reaped" in o
                and line_in(o, "600:0:0") and all(rc_of(o).get(k) == 0 for k in
                    ("metadbg-host-rc", "metadbg-native-rc", "metadbg-hidden-rc", "metadbg-host-still-rc",
                     "metadbg-visibility-rc", "metadbg-restored-rc")), o)

    if r.group("console"):
        o = r.sh(f"timeout -k 2 15 {J} ./console_native; echo console-rc=$?;"
                 f" timeout -k 2 15 {J} ./console_native read; echo console-read-rc=$?;"
                 f" timeout -k 2 15 {J} ./console_native survive; echo console-survive-rc=$?;"
                 " i=0; while [ $i -lt 50 ]; do"
                 " cat /var/log/orbis-sony-console.log /var/log/orbis-sony-deci.log |"
                 " tr -d '\\r' > /tmp/orbis-console-log;"
                 " grep -qx OP-CONSOLE-OUT /tmp/orbis-console-log &&"
                 " grep -qx OP-CONSOLE-ERR /tmp/orbis-console-log &&"
                 " grep -qx OP-CONSOLE-TTY /tmp/orbis-console-log &&"
                 " grep -qx OP-DECI-BEFORE-LEADER-EXIT /tmp/orbis-console-log &&"
                 " grep -qx OP-DECI-AFTER-LEADER-EXIT /tmp/orbis-console-log &&"
                 " grep -qx OP-DECI-ERR-AFTER-LEADER-EXIT /tmp/orbis-console-log && break;"
                 " sleep 0.1; i=$((i+1)); done; echo console-log-polls=$i;"
                 " cat /tmp/orbis-console-log", 60)
        r.check("Orbis jail terminal opens, drains output and accepts TIOCSCTTY",
                rc_of(o).get("console-rc") == 0
                and rc_of(o).get("console-log-polls", 50) < 50
                and all(line_in(o, marker) for marker in
                        ("OP-CONSOLE-OUT", "OP-CONSOLE-ERR", "OP-CONSOLE-TTY"))
                and line_in(o, "console opens, writes and TIOCSCTTY: ok"), o)
        r.check("Orbis jail terminal stdin blocks without supplied input (bounded read)",
                rc_of(o).get("console-read-rc") == 0
                and line_in(o, "deci read blocked without job-control stop: ok"), o)
        r.check("Orbis deci stdio remains usable after the console session leader exits",
                rc_of(o).get("console-survive-rc") == 0
                and line_in(o, "deci stdio survives console leader exit: ok")
                and line_in(o, "OP-DECI-BEFORE-LEADER-EXIT")
                and line_in(o, "OP-DECI-AFTER-LEADER-EXIT")
                and line_in(o, "OP-DECI-ERR-AFTER-LEADER-EXIT"), o)
        o = r.sh(f"host=$(stat -L -f %r /dev/console); jailed=$({J} stat -L -f %r /dev/console);"
                 f" deci=$({J} stat -L -f %r /dev/deci_stdout);"
                 ' test -n "$host" && test -n "$jailed" && test -n "$deci" &&'
                 ' test "$host" != "$jailed" && test "$jailed" != "$deci";'
                 " echo console-distinct-rc=$?;"
                 " devfs -m /jails/sony/dev rule applyset; echo console-applyset-rc=$?;"
                 f" {J} sh -c 'test \"$(readlink /dev/console)\" = nmdm-orbis-sony-consoleA &&"
                 ' test "$(stat -L -f %Lp /dev/console)" = 600 || exit 1;'
                 " for p in deci_stdin deci_stdout deci_stderr; do"
                 ' test "$(readlink /dev/$p)" = nmdm-orbis-sony-deciA &&'
                 ' test "$(stat -L -f %Lp /dev/$p)" = 666 || exit 1; done;'
                 " test ! -e /dev/nmdm-orbis-sony-consoleB &&"
                 " test ! -e /dev/nmdm-orbis-sony-deciB'; echo console-links-rc=$?;"
                 f" {J} rm -f /dev/console; {J} test ! -e /dev/console;"
                 " echo console-covered-host-hidden-rc=$?;"
                 " ln -s nmdm-orbis-sony-consoleA /jails/sony/dev/console; echo console-restore-rc=$?")
        r.check("Orbis jail console is distinct from host console, whose covered node stays hidden",
                all(rc_of(o).get(k) == 0 for k in ("console-distinct-rc", "console-applyset-rc", "console-links-rc",
                    "console-covered-host-hidden-rc", "console-restore-rc")), o)

    if r.group("mempool"):
        # op-gf6.8: 653-655 memory pool, GPU bits of 74 and 379 mtypeprotect, inside the jail.
        o = r.sh(f"{J} ./mempool; echo rc=$?")
        r.image("tests/orbis/images/mempool.c", o)
        r.check("Orbis memory pool, GPU protection bits and mtypeprotect raw ABI",
                rc_of(o).get("rc") == 0 and "FAIL" not in o, o)

    if r.group("fs_sandbox_type"):
        o = r.sh(f"{J} ./fs_sandbox_type; echo fs-title-rc=$?; "
                 f"{J} sh -c " + shlex.quote(
                     "set -e; S=/system/sys/SceSysCore.elf; A=/system_ex/app/NPXS20001; "
                     "test ! -e $S; test ! -e $A/eboot.bin; "
                     "mkdir -p /system/sys $A; cp -f fs_sandbox_type $S; "
                     "cp -f fs_sandbox_type $A/eboot.bin; "
                     "ln -sf $S /tmp/fs-sandbox-link; echo text >/tmp/fs-sandbox-text; "
                     "set +e; $S system; R=$?; "
                     "rm -f $S $A/eboot.bin /tmp/fs-sandbox-link /tmp/fs-sandbox-text; exit $R")
                 + "; echo fs-system-rc=$?; ./authinfo_native; echo fs-native-rc=$?")
        r.image("tests/orbis/images/fs_sandbox_type.c", o)
        r.check("607 file authinfo and ShellCore sandbox byte",
                all(rc_of(o).get(k) == 0 for k in
                    ("fs-title-rc", "fs-system-rc", "fs-native-rc")) and "FAIL" not in o, o)

    if r.group("authinfo"):
        # op-gf6.5: authinfo by the executed vnode's path inside the caller's jail. The test
        # image has no /system/sys; the listed path is staged and removed here. A symlink resolves
        # to the listed file; a chroot does not change the path, a jail strips its root. A title
        # reading machdep.idps dies with SIGSYS (12): the shell reports 128 + 12.
        # The Sony images run in the jail "sony", in one jailed sh, so the native target ($$) is
        # visible to them; the jail case is a jail of its own, made from prison0 (children.max = 0
        # in "sony"), and authinfo_native stays in prison0.
        o = r.sh("if [ -e /system/sys/SceSysCore.elf ]; then echo staged-exists=1; else "
                 "S=/system/sys/SceSysCore.elf; R=/tmp/authinfo-root; "
                 f"{J} sh -c " + shlex.quote(
                     "./spin >/tmp/authinfo-spin.out 2>&1 & P=$!; "
                     "trap 'kill $P 2>/dev/null; wait $P 2>/dev/null' EXIT; "
                     "i=0; until grep -q 'spin: running' /tmp/authinfo-spin.out || [ $i -ge 20 ]; "
                     "do sleep 1; i=$((i+1)); done; "
                     "S=/system/sys/SceSysCore.elf; R=/tmp/authinfo-root; "
                     "./authinfo title $P $$; echo title-rc=$?; "
                     "./appinfo_write; echo appinfo-title-rc=$?; "
                     "mkdir -p /system/sys && cp -f appinfo_write $S && "
                     "timeout -k 2 20 $S system; echo appinfo-system-rc=$?; "
                     "mkdir -p /system/sys && cp authinfo $S && $S $S $P $$; echo listed-rc=$?; "
                     "ln -sf $S /tmp/authinfo-link && /tmp/authinfo-link $S $P $$; echo link-rc=$?; "
                     "rm -rf $R && mkdir -p $R/system/sys && cp authinfo $R$S && "
                     "chroot $R $S title 0 0; echo chroot-rc=$?; "
                     "(ulimit -c 0; exec ./authinfo_idps); echo idps-rc=$?; "
                     "kill $P; wait $P 2>/dev/null; trap - EXIT") + "; "
                 "jail -c path=$R command=$S $S 0 0; echo jail-rc=$?; "
                 "./authinfo_native; echo native-rc=$?; "
                 "rm -rf $S /system/sys /tmp/authinfo-link $R; fi")
        r.image("tests/orbis/images/authinfo.c", o)
        r.image("tests/orbis/images/authinfo_idps.c", o)
        r.image("tests/orbis/images/authinfo_native.c", o)
        r.image("tests/orbis/images/appinfo_write.c", o)
        rcs = rc_of(o)
        appinfo_checks = contracts.check_names("tests/orbis/images/appinfo_write.c",
                            Path(REPO, "tests/orbis/images/appinfo_write.c").read_text())
        r.check("appinfo writes: system profile, child identity and independent records",
                all(rcs.get(k) == 0 for k in ("appinfo-title-rc", "appinfo-system-rc"))
                and appinfo_checks <= set(re.findall(r"^ok   (.+)$", o, re.M))
                and "FAIL" not in o, o)
        r.check("Orbis authinfo: title, listed path, symlink, chroot and jail",
                "staged-exists" not in rcs
                and all(rcs.get(k) == 0 for k in ("title-rc", "listed-rc", "link-rc", "chroot-rc",
                                                  "jail-rc"))
                and o.count("ok   Orbis authinfo contract") == 5 and "FAIL" not in o, o)
        r.check("a title reading machdep.idps gets SIGSYS after name2oid succeeds",
                rcs.get("idps-rc") == 128 + 12 and "ok   idps name2oid" in o
                and "FAIL idps" not in o, o)
        r.check("native 587/607/610 and sysctl keep FreeBSD semantics",
                rcs.get("native-rc") == 0 and "FAIL" not in o, o)

        # S27's measured paths are /system/vsh/app (s27-home.md), including
        # WebRTC's separate image. Appinfo is launcher input, preserved by exec.
        daemon_paths = [f"/system/vsh/app/NPXS{title}/eboot.bin" for title in
                        ("21000", "21002", "21003", "21004", "21006", "21007",
                         "21010", "21016", "21019", "21020")]
        daemon_paths.insert(2, "/system/vsh/app/NPXS21002/webrtc_daemon.self")
        staged = "/system/sys/SceSysCore.elf " + " ".join(daemon_paths)
        daemon_runs = []
        daemon_rcs = []
        for letter, path in zip("abcdefghijk", daemon_paths):
            key = f"daemon-{letter}-rc"
            daemon_rcs.append(key)
            daemon_runs.append(
                f"D={path}; mkdir -p \"${{D%/*}}\"; cp -f authinfo \"$D\"; "
                f"if timeout -k 2 20 $S launch \"$D\" 0 0; then echo {key}=0; "
                f"else echo {key}=$?; fi")
        o = r.sh(f"{J} sh -c " + shlex.quote(
            "set -e; S=/system/sys/SceSysCore.elf; "
            f"for D in {staged}; do test ! -e \"$D\"; test ! -L \"$D\"; done; "
            f"trap 'rm -f {staged}' EXIT; "
            "mkdir -p /system/sys; cp -f authinfo $S; " + "; ".join(daemon_runs)))
        r.image("tests/orbis/images/authinfo.c", o)
        r.check("Orbis authinfo: recorded daemon profiles and launch appinfo",
                all(rc_of(o).get(key) == 0 for key in daemon_rcs)
                and set(re.findall(r"^authinfo daemon (.+)$", o, re.M)) == set(daemon_paths)
                and o.count("ok   Orbis authinfo contract") == len(daemon_paths)
                and o.count("ok   daemon appinfo matches all recorded launch words, nothing past 0x48")
                    == len(daemon_paths)
                and o.count("ok   daemon launcher seeds recorded appinfo before exec") == len(daemon_paths)
                and "FAIL" not in o, o)

    if r.group("dynlib"):
        # dynlib_test's hostile-module checks (op-s98.7) need a FIFO and a noexec mount.
        # Mount in the jail's view: nullfs does not mirror mounts made on host /tmp/nx.
        # The native runner owns the fixture; Sony retains allow.mount=false.
        o = r.sh("mkdir -p /jails/sony/tmp/nx &&"
                 " mount -t tmpfs -o noexec tmpfs /jails/sony/tmp/nx &&"
                 " cp /root/orbis/dynlib/testmod.prx /jails/sony/tmp/nx/ &&"
                 " rm -f /tmp/fifo.prx && mkfifo /tmp/fifo.prx; echo dynlib-fixtures-rc=$?")
        r.check("dynlib hardening: FIFO and jail-visible noexec fixture created",
                rc_of(o).get("dynlib-fixtures-rc") == 0, o)
        # sce_unsupported shares a ten-per-second budget across all groups.
        # Give this diagnostic producer a fresh window, even in the full gate.
        o = r.sh(f"cd /root/orbis/dynlib && sleep 1 && M2_ENTRY=ok {J} ./dynlib_test m2 self;"
                 " echo rc=$?; cd /root/orbis", 300, kernel=True)
        r.check("S04 dynlib_test: every check passes", rc_of(o).get("rc") == 0 and "FAIL" not in o, o)
        dyn_out = o
        r.check("dynlib hardening: the refused text relocation is logged",
                kernel_in(dyn_out,
                    r"unsupported dynlib: testmod: relocation at 0x100 outside its writable segments",
                    "dynlib_test"), dyn_out)
        # One image, identical needed list: only its exec profile changes.
        # Refuse occupied firmware paths and clean up only our staged files.
        o = r.sh("(set -e; S=/system/sys/SceSysCore.elf; H=/system/vsh/SceShellCore.elf;"
                 " test ! -e $S && test ! -e $H;"
                 " mkdir -p /system/sys /system/vsh;"
                 " trap 'rm -f $S $H' EXIT;"
                 " cp -f /root/orbis/dynlib/kernel_profile_test $S;"
                 " cp -f /root/orbis/dynlib/kernel_profile_test $H;"
                 f" {J} /root/orbis/dynlib/kernel_profile_test; {J} $S; {J} $H);"
                 " echo profile-rc=$?", 300, kernel=True)
        r.image("tests/orbis/dynlib/kernel_profile.c", o)
        r.check("exec profile selects libkernel for a title and libkernel_sys for SysCore/ShellCore",
                rc_of(o).get("profile-rc") == 0
                and line_in(o, "kernel-profile: title libkernel")
                and sum(line == "kernel-profile: system libkernel_sys"
                        for line in o.splitlines()) == 2, o)
        # The staged priv bootdep has a different cookie: startup proves that
        # the common copy won. In a fresh process, leave only the good priv
        # copy to exercise a common module's dependency across directories.
        r.check("M2 DT_NEEDED: common shadows a different priv copy",
                rc_of(dyn_out).get("rc") == 0 and "FAIL" not in dyn_out, dyn_out)
        o = r.sh("(set -e;"
                 " mv -f /system/priv/lib/bootdep.sprx /tmp/m2-bootdep-shadow.sprx;"
                 " trap 'mv -f /system/priv/lib/bootdep.sprx /system/common/lib/bootdep.sprx;"
                 " mv -f /tmp/m2-bootdep-shadow.sprx /system/priv/lib/bootdep.sprx' EXIT;"
                 " mv -f /system/common/lib/bootdep.sprx /system/priv/lib/bootdep.sprx;"
                 f" cd /root/orbis/dynlib; {J} ./priv_needed_test);"
                 " echo priv-rc=$?", 300, kernel=True)
        r.check("M2 DT_NEEDED: common module resolves a priv-only dependency",
                rc_of(o).get("priv-rc") == 0 and line_in(o,
                    "priv-needed: common libkernel resolved private bootdep"), o)
        r.image("tests/orbis/dynlib/main.c", dyn_out, klog="dynlib_test", tag="dynlib:")
        for what in [
            "594 of a module relocating its text fails ENOEXEC",
            "the failed 594 left nothing behind (592 count unchanged)",
            "594 of a module with a PT_LOAD not on a 16 KiB page fails ENOEXEC",
            "594 of a module whose strtab is outside DYNLIBDATA fails ENOEXEC",
            "594 of a FIFO fails at once",
            "594 of a device fails EACCES",
            "594 from a noexec mount fails EACCES",
            "594 of a directory fails EACCES",
            "the last 595 retires the handle (608 and 595 ESRCH, 592 lists 5)",
            "594 again loads a fresh copy with a new handle; PLT binds to the new uninitialized copy",
        ]:
            r.check(f"dynlib hardening: {what}", what in dynlib_checks(dyn_out, "dynlib_test"), "")

        for what in [
            "585 selects /system/common/lib through the libkernel test double and 594",
            "exec entered libkernel, relocated its private dependency and reached AT_ENTRY",
            "libkernel preserves argc, argv and their terminator",
            "libkernel preserves envp, AT_ENTRY, AT_BASE and 16 KiB auxv",
            "592 get_list: exec, libkernel, two bootstrap objects and two explicit loads",
            "repeated 599 preserves objects, refs and relocated imports",
            "595 refuses the last exec libkernel reference with EBUSY",
            "594 of a libkernel alias reuses handle 8193",
            "595 drops an extra libkernel reference without retiring the exec role",
            "649 of libkernel returns its own module parameters",
            "594 maps a generated fake SELF module through the shared reader",
            "fake SELF module has working RELATIVE and JUMP_SLOT relocations",
            "593 exec, libkernel and testmod bytes match 608 and fingerprint fixtures; tail untouched",
            "593 and 608 flags 1/2 return file basenames with extensions",
            "593 bad sizes return EINVAL without changing any bytes (ASSUMED)",
            "593 bad handles return ESRCH without changing any bytes (ASSUMED)",
            "593 unreadable size and unwritable output return EFAULT (ASSUMED)",
            "593 rejects the retired testmod handle with ESRCH (ASSUMED)",
        ]:
            r.check(f"M2 dynamic exec: {what}", what in dynlib_checks(dyn_out, "dynlib_test"), "")
        r.check("M2 libkernel double reaches its pre-599 marker",
                re.search(r"^self-entry: libkernel before 599$", dyn_out, re.M) is not None, dyn_out)
        # op-s98.6: our own missing imports; the native observer waits for
        # exact child statuses and checks its personality/allocation count.
        o = r.sh(f"cd /root/orbis; {J} ./exec_errno_native unresolved /root/orbis/dynlib/unresolved_test;"
                 " echo unresolved-rc=$?", kernel=True)
        r.check("M2 unresolved JMP_SLOT: 599 succeeds, PLT continuations, only callers die SIGBUS",
                rc_of(o).get("unresolved-rc") == 0
                and result_of(o).get("unresolved-result") ==
                "observe exit 0, two SIGBUS, native parent alive, no sce_dynlib leak"
                and len(re.findall(r"^unresolved: 599 success, both JMPREL slots at PLT continuation$", o, re.M)) == 3
                and len(re.findall(r"^unresolved: wrapper PLT bindings match real exports$", o, re.M)) == 3
                and len(re.findall(r"^unresolved: later 594 binds old imports; unload restores resolver$", o, re.M)) == 3
                and len(re.findall(r"^unresolved: strong DATA and weak imports still refused ENOENT$", o, re.M)) == 3,
                o)
        from dynlib_oracle import nid
        r.check("T2 lazy-miss: one diagnostic per called import before SIGBUS",
                all(len(re.findall(r"^dynlib lazy-miss testmod testmod " + re.escape(nid(name)) +
                    r" pid [0-9]+ comm unresolved_test$", o, re.M)) == 1
                    for name in ("m2_missing_first", "m2_missing_second")), o)
        o = r.sh(f"cd /root/orbis; {J} ./exec_errno_native unresolved /root/orbis/dynlib/absfunc_test;"
                 " echo absfunc-rc=$?", kernel=True)
        r.check("S25 absolute FUNC: pending at main, arrival/reload binding, unload reset and eager OBJECT",
                rc_of(o).get("absfunc-rc") == 0 and
                all(line_in(o, line) for line in (
                    "absfunc: main reached, provider absent, R64/GLOB_DAT/addend slots pending",
                    "absfunc: explicit provider arrival binds executable and already-loaded module",
                    "absfunc: copying fork inherits pending slots; child arrival/reset leaves parent pending",
                    "absfunc: packed unaligned R64 binds with provider present and on arrival",
                    "absfunc: unload resets all function address slots to diagnostic thunks",
                    "absfunc: reload rebinds R64 with addend and GLOB_DAT without addend",
                    "absfunc: STT_OBJECT eagerly discovers provider and prevents live-data unload")), o)
        r.check("S25 absolute FUNC: early R64 and GLOB_DAT calls log lazy-miss and die SIGBUS",
                len(re.findall(r"^dynlib lazy-miss abs-provider abs-provider " +
                    re.escape(nid("absfunc_target")) + r" pid [0-9]+ comm absfunc_test$", o, re.M)) == 2 and
                result_of(o).get("unresolved-result") ==
                "observe exit 0, two SIGBUS, native parent alive, no sce_dynlib leak", o)
        # unresolved_test can use nine diagnostic slots; lazy-data consumes
        # another before the sibling probe. Do not inherit that spent budget.
        o = r.sh("sleep 1; chmod 000 /tmp/needed-denied/op-unreadable.prx /tmp/data-auto/unreadable.prx && "
                 f"(cd /root/orbis/dynlib; {J} ./needed_test); echo needed-rc=$?",
                 kernel=True)
        r.check("T2 lazy modules: arrival binding, unload reset, DATA alias/eager/refusal and EACCES",
                rc_of(o).get("needed-rc") == 0
                and all(line_in(o, line) for line in (
                    "needed: provider absent at main, import unresolved",
                    "needed: module with 89 DT_NEEDED filenames loads and unloads",
                    "needed: absent DATA provider refused and rolled back",
                    "needed: explicit provider load binds existing executable PLT",
                    "needed: unload resets executable PLT to resolver",
                    "needed: initially resolved RELA JMP_SLOT resets and rebinds replacement provider",
                    "needed: absent sibling library logs unresolved-data and rolls back",
                    "needed: same-module sibling libraries resolve R64 and JUMP_SLOT; DATA pins both",
                    "needed: DATA provider eagerly loaded; live DATA prevents unload",
                    "needed: DATA alias found after unreadable and malformed unrelated candidates",
                    "needed: explicit unreadable provider fails EACCES")), o)
        r.check("T2 sibling library absent: unresolved-data R64 diagnostic",
                kernel_in(o, r"unsupported unresolved-data: sibling-import: [^ ]+ relocation type 1",
                    "needed_test"), o)
        r.check("T2 DATA refusal supplies eager-learning evidence",
                len(re.findall(r"^sce: pid [0-9]+: dynlib: eager by data import: "
                               r"unresolved needs op-absent$", o, re.M)) == 1, o)
        o = r.sh(f"cd /root/orbis/dynlib; M2_ENTRY=ok {J} ./dynlib_test.self m2 self;"
                 " echo wrapped-dynlib-rc=$?; cd /root/orbis", 300, kernel=True)
        r.check("M2 dynamic fake SELF runs through libkernel and passes every dynlib check",
                rc_of(o).get("wrapped-dynlib-rc") == 0 and "FAIL" not in o
                and dynlib_checks(o, "dynlib_test.self") == dynlib_checks(dyn_out, "dynlib_test")
                and len(dynlib_checks(o, "dynlib_test.self")) > 0, o)

        # M2 rollback and confinement, using only our generated images. A separate
        # chroot has no host libraries; a PIC probe exits before 599 with its own marker.
        o = r.sh("mkdir -p /tmp/m2-root/app /tmp/m2-root/system/common/lib;"
                 " cp -f dynlib/dynlib_test /tmp/m2-root/app/main;"
                 " cp -f dynlib/root-probe.sprx /tmp/m2-root/inside.sprx;"
                 " cp -f dynlib/root-probe.sprx /tmp/m2-outside.sprx;"
                 " cmp -s dynlib/root-probe.sprx /tmp/m2-outside.sprx; echo outside-probe-rc=$?;"
                 " ln -sf /../../inside.sprx /tmp/m2-root/system/common/lib/libkernel.sprx;"
                 f" {J} /usr/sbin/chroot /tmp/m2-root /app/main; echo root-probe-rc=$?")
        r.check("M2 libkernel absolute symlink and dot-dot resolve within the process root",
                rc_of(o).get("root-probe-rc") == 42 and rc_of(o).get("outside-probe-rc") == 0
                and re.search(r"^self-entry: confined libkernel root probe$", o, re.M), o)
        o = r.sh("ln -sf /tmp/m2-outside.sprx /tmp/m2-root/system/common/lib/libkernel.sprx;"
                 f" {J} ./exec_errno_native fatal /app/main /tmp/m2-root; echo root-escape-rc=$?")
        r.check("M2 libkernel lookup cannot escape chroot via an absolute symlink to a host file",
                rc_of(o).get("root-escape-rc") == 0
                and line_in(o, "imgact_sce: exec libkernel cannot be loaded (error 2)")
                and result_of(o).get("self-fatal")
                == "16 SIGABRT, no sce_dynlib leak, native parent alive", o)
        o = r.sh("rm -f /tmp/m2-root/system/common/lib/libkernel.sprx;"
                 f" {J} ./exec_errno_native fatal /app/main /tmp/m2-root; echo missing-libkernel-rc=$?")
        r.check("M2 missing libkernel in the process root fails after exec mapping, without fallback",
                rc_of(o).get("missing-libkernel-rc") == 0
                and line_in(o, "imgact_sce: exec libkernel cannot be loaded (error 2)")
                and result_of(o).get("self-fatal")
                == "16 SIGABRT, no sce_dynlib leak, native parent alive", o)
        for name, source, reason in (
            ("not-module", "syscalls", "not a Sony module"),
            ("after-libkernel", "dynlib/testmod.prx", "exec libkernel has the wrong module identity"),
        ):
            o = r.sh(f"sleep 1; cp -f {source} /tmp/m2-root/system/common/lib/libkernel.sprx;"
                     f" {J} ./exec_errno_native fatal /app/main /tmp/m2-root; echo invalid-libkernel-rc=$?",
                     kernel=True)
            r.check(f"M2 libkernel {name}: expected refusal and complete rollback after 16 attempts",
                    rc_of(o).get("invalid-libkernel-rc") == 0
                    and fatal_refused(o, "/system/common/lib/libkernel.sprx", reason)
                    and line_in(o, "imgact_sce: exec libkernel cannot be loaded (error 8)"), o)
        # Restore the known libkernel identity in the isolated root too; the
        # malformed executable must fail at its own dynamic table, before runtime lookup.
        o = r.sh("sleep 1; cp -f dynlib/libkernel.prx /tmp/m2-root/system/common/lib/libkernel.sprx;"
                 " echo reset-root-libkernel-rc=$?;"
                 " cp -f dynlib/fail-after-exec /tmp/m2-root/app/fail-after-exec;"
                 " echo stage-malformed-exec-rc=$?;"
                 f" {J} ./exec_errno_native fatal /app/fail-after-exec /tmp/m2-root; echo mapped-exec-rc=$?",
                 kernel=True)
        r.check("M2 malformed dynamic table after mapping executable rolls back on every attempt",
                rc_of(o).get("mapped-exec-rc") == 0
                and rc_of(o).get("reset-root-libkernel-rc") == 0
                and rc_of(o).get("stage-malformed-exec-rc") == 0
                and fatal_refused(o, "/app/fail-after-exec", "a table outside PT_SCE_DYNLIBDATA"), o)
        # A controlled second RELA fails after the first wrote a writable slot. The
        # runtime poisons that slot and verifies 32 calls to 599 cannot rewrite it.
        o = r.sh("mv -f /system/common/lib/libkernel.sprx /tmp/m2-libkernel.sprx;"
                 " cp -f dynlib/failure-probe.sprx /system/common/lib/libkernel.sprx;"
                 " B=$(vmstat -m | awk '$1==\"sce_dynlib\" {print $2}');"
                 f" cd dynlib; {J} ./fail-partial-reloc; echo partial-reloc-rc=$?; cd ..;"
                 " A=$(vmstat -m | awk '$1==\"sce_dynlib\" {print $2}');"
                 " echo partial-before=$B; echo partial-after=$A;"
                 " mv -f /tmp/m2-libkernel.sprx /system/common/lib/libkernel.sprx;"
                 " echo restore-failure-probe-rc=$?")
        r.check("M2 partial relocation failure persists across 32 retries without changing slot/list/refs",
                rc_of(o).get("partial-reloc-rc") == 0
                and rc_of(o).get("restore-failure-probe-rc") == 0
                and rc_of(o).get("partial-before") is not None
                and rc_of(o).get("partial-before") == rc_of(o).get("partial-after")
                and re.search(r"^self-entry: partial relocation, 32 persistent ENOEXEC, "
                              r"slot/list/refs unchanged$", o, re.M), o)

        o = r.sh(f"cd /tmp && {J} /root/orbis/crash; echo rc=$?;"
                 " readelf -h crash.core | grep -q 'Type:.*CORE'; echo core-type-rc=$?;"
                 " readelf -h crash.core | grep -q 'Machine:.*X86-64'; echo core-machine-rc=$?;"
                 " cd /root/orbis")
        r.check("a crashing Sony process dumps an ELF core", rc_of(o).get("core-type-rc") == 0
                and rc_of(o).get("core-machine-rc") == 0, o)

    if r.group("trace"):
        o = r.sh("sleep 2; kill %1; wait; cat /tmp/dt.out")
        for want, what in [
            (r"DT entry orbis_mdbg_service 7 [0-9a-f]+ [0-9a-f]+", "systrace: mdbg_service entry with op 7"),
            (r"DT return orbis_mdbg_service = -1 errno 78", "systrace: mdbg_service(3) ENOSYS"),
            (r"DT entry orbis_mmap 0 4000 3", "systrace: mmap arguments"),
            (r"DT return orbis_mmap = -1 errno 22", "systrace: mmap unknown prot EINVAL"),
            (r"DT return orbis_munmap = -1 errno 22", "systrace: munmap errno"),
            (r"DT return write = 16 errno 0", "systrace: write result"),
            (rf"DT nosys {INSIDE} syscalls", "orbis:::nosys inside the table"),
            (rf"DT nosys {BEYOND} syscalls", "orbis:::nosys beyond the table"),
            (r"DT mdbg exp-loader-hello60\S* <118>run.begin hello601", "sce:::mdbg-out-text"),
            (r"DT dynlib dynlib_process_needed_and_relocate = 0 errno 0", "systrace: 599"),
            (r"DT dynlib entry 599", "systrace: libkernel enters 599"),
            (r"DT dynlib dynlib_get_info_ex = 0 errno 0", "systrace: 608"),
            (r"DT dynlib dynlib_dlsym = -1 errno 3", "systrace: 591 ESRCH"),
            (r"DT return orbis_kevent = 1 errno 0", "systrace: 363 kevent"),
        ]:
            r.check(what, re.search(rf"^{want}$", o, re.M), "")
        r.check("M2 systrace: initial partial-relocation 599 and all 32 retries return ENOEXEC",
                len(re.findall(r"^DT partial 599 = -1 errno 8$", o, re.M)) == 33, "")
        # Both providers fired for the driver's two processes; no claim about order (timing).
        r.check("parallel: syscall:orbis fired for parallel_orbis (dynlib_dlsym) and "
                "syscall:freebsd for parallel_native (setcred), by their pids",
                line_in(o, f"DT par orbis {par_pids[0]} dynlib_dlsym")
                and line_in(o, f"DT par native {par_pids[1]} setcred"), f"pids {par_pids}")

        o = r.sh("dmesg | grep -E 'unknown syscall|sce: pid'")
        r.check("parallel: the Orbis process's 304 logged as an unknown syscall",
                kernel_in(o, r"unknown syscall 304, rip 0x[0-9a-f]+", "parallel_orbis"), o)
        r.check("unknown syscall logged", kernel_in(o, rf"unknown syscall {INSIDE}, rip 0x[0-9a-f]+")
                and kernel_in(o, rf"unknown syscall {BEYOND}, rip 0x[0-9a-f]+"), o)
        r.check("unsupported mmap bit logged", kernel_in(o, "unsupported mmap: prot 0x41 flags 0x1002"), o)
        r.check("unsupported mdbg op logged", kernel_in(o, "unsupported mdbg_service: op 3"), o)

    if r.selected is not None and "trace" not in r.selected:
        r.group("setup")
        r.sh("kill %1; wait")

    if r.group("hardening"):
        # Hardening (op-5xv.6).
        for fixture, name in (
            ("badentry", "imgact_sce refuses an entry outside the text segment"),
            ("bad/empty-text-first", "M2 empty LOAD X before real text is refused before VM replacement"),
        ):
            # sh -c: the shell reports a refused exec as 126 (jexec itself would exit 1).
            o = r.sh(f"cd /root/orbis; sleep 1; {J} ./exec_errno_native {fixture}; echo entry-helper-rc=$?;"
                     f" {J} sh -c ./{fixture}; echo badentry-rc=$?", kernel=True)
            v = rc_of(o)
            r.check(name, v.get("entry-helper-rc") == 0 and v.get("badentry-rc") == 126
                    and result_of(o).get("self-refused")
                    == "32 ENOEXEC, own vmmap unchanged, no Sony data, in-use unchanged"
                    and str(v.get("self-refused-pid")) in refusal_pids(
                        o, "ELF", "entry is outside the text segment"), o)
        o = r.sh("cd /root/orbis; B=$(vmstat -m | awk '$1==\"sce_dynlib\" {print $2}');"
                 f" for i in 1 2 3 4 5 6 7 8 9 10; do {J} ./badentry > /dev/null 2>&1; done;"
                 " A=$(vmstat -m | awk '$1==\"sce_dynlib\" {print $2}'); echo leak-before=$B; echo leak-after=$A")
        v = rc_of(o)
        r.check("a refused Sony exec from a native shell frees its table (no sce_dynlib leak)",
                v.get("leak-before") is not None and v.get("leak-before") == v.get("leak-after"), o)
        # Hostile executables (op-s98.7): refused by the loader, nothing leaked.
        # One shell command each: the image dies after exec replaced its address space.
        before = r.sh("vmstat -m | awk '$1==\"sce_dynlib\" {print \"leak=\" $2}'")
        for b, what in [("misaligned", "a PT_LOAD not on a 16 KiB page"),
                        ("overlap", "two PT_LOADs on one 16 KiB page"),
                        ("offwrap", "a p_offset + p_filesz that wraps around 2^64"),
                        ("tlsalign", "a PT_TLS alignment that is not a power of 2"),
                        ("tls2", "two PT_TLS")]:
            o = r.sh(f"cd /root/orbis; {J} sh -c ./bad/{b}")
            r.check(f"dynlib hardening: an executable with {what} is refused (ENOEXEC)",
                    line_in(o, "imgact_sce: the image cannot be loaded (error 8)"), o)
        after = r.sh("vmstat -m | awk '$1==\"sce_dynlib\" {print \"leak=\" $2}'")
        inuse = [rc_of(x).get("leak") for x in (before, after)]
        r.check("dynlib hardening: refused executables free their table",
                inuse[0] is not None and inuse[0] == inuse[1], f"{before} {after}")
        # Counts, not marker text: the shell's "[1] Done (...)" notice repeats the background
        # command, so any text in it can show up in the output (rc_of).
        o = r.sh("rm -f /tmp/dm.fails; (f=0; i=0; while [ $i -lt 200 ]; do"
                 " sysctl -n kern.sce.dynlib_maps > /dev/null || f=$((f+1)); i=$((i+1)); done;"
                 " echo $f > /tmp/dm.fails) & s=0; for j in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do"
                 f" {J} ./syscalls > /dev/null || s=$((s+1)); done; wait; echo syscalls-fails=$s;"
                 " echo sysctl-fails=$(cat /tmp/dm.fails)")
        v = rc_of(o)
        r.check("kern.sce.dynlib_maps while Sony processes come and go",
                v.get("sysctl-fails") == 0 and v.get("syscalls-fails") == 0, o)
    if r.group("dynlib"):
        # Last guest step, inside the planned traversal: remove the runner's extra mount
        # before rc.d/jail unmounts the jail root at shutdown.
        o = r.sh("umount /jails/sony/tmp/nx; echo noexec-unmount-rc=$?")
        r.check("dynlib hardening: jail noexec fixture unmounted",
                rc_of(o).get("noexec-unmount-rc") == 0, o)

    if r.group("jail_tree"):
        o = r.sh(f"{J} sh /root/orbis/jail_tree_guest.sh; echo jail-tree-rc=$?")
        r.check("Sony image retail root directories and modes",
                rc_of(o).get("jail-tree-rc") == 0 and line_in(
                    o, "jail-tree: retail directories, modes and configured owners PASS"), o)

    if r.group("nmount"):
        o = r.sh("sh /root/orbis/nmount_guest.sh; echo nmount-rc=$?", timeout=600, kernel=True)
        r.image("tests/orbis/images/nmount.c", o)
        r.image("tests/orbis/images/privileged.c", o)
        r.check("nmount confined aliases, refusal and lifecycle",
                rc_of(o).get("nmount-rc") == 0 and "FAIL " not in o
                and line_in(o, "nmount: measured aliases, refusal and lifecycle PASS")
                and line_in(o, "nmount: PFS persistence, native statfs, LNC alias and force PASS")
                and line_in(o, "nmount: lifecycle supplied data source and target")
                and line_in(o, "nmount: complete LNC type-0 views and options PASS")
                and line_in(o, "nmount: sandbox devfs removed with device filter preserved")
                and line_in(o, "nmount: symlink destinations refused; host mount untouched")
                and "unsupported nmount: unmeasuredfs /data -> /tmp/nmount-target" in o
                and "unsupported nmount: nullfs /../../tmp/orbis-nmount-outside" in o, o)

    if r.group("vnet"):
        # All temporary submounts/clients above are finished before jail teardown.
        o = r.sh("sh /root/orbis/vnet_guest.sh; echo vnet-rc=$?", timeout=300)
        r.image("tests/orbis/images/vnet.c", o)
        r.check("Sony VNET: both IPv6 ioctl layouts, loopback, isolation and jail lifecycle",
                vnet_ok(o), o)

    if r.group("console"):
        # Fixture clients and temporary jail submounts are finished. Exercise
        # rc.d ownership, then leave the restored jail for the final title run.
        o = r.sh("jls -j sony jid; echo console-before-restart-rc=$?;"
                 " service jail restart sony; echo console-restart-rc=$?;"
                 f" {J} test -c /dev/console; echo console-restarted-node-rc=$?;"
                 " test \"$(ls -1 /dev | grep -Ec '^nmdm-orbis-sony-(console|deci)[AB]$')\" -eq 4;"
                 " echo console-before-stop-pairs-rc=$?;"
                 " mount -p > /tmp/orbis-console-mounts &&"
                 " awk '$2 == \"/jails/sony\" || $2 == \"/jails/sony/dev\" { n++ }"
                 " END { exit n != 2 }' /tmp/orbis-console-mounts; echo console-before-stop-mounts-rc=$?;"
                 " rm -f /tmp/orbis-console-shutdown-ready;"
                 " jexec sony /bin/sh -c '"
                 'exec > /dev/deci_stdout; trap "echo OP-CONSOLE-LAST-OUTPUT; exit 0" TERM; '
                 ': > /tmp/orbis-console-shutdown-ready; while :; do sleep 1; done'
                 "' > /tmp/orbis-console-shutdown-writer.log 2>&1 < /dev/null & writer=$!;"
                 " i=0; while [ ! -f /tmp/orbis-console-shutdown-ready ] && [ $i -lt 50 ]; do"
                 " sleep 0.1; i=$((i+1)); done; echo console-shutdown-ready-polls=$i;"
                 " service jail stop sony; echo console-stop-rc=$?;"
                 " i=0; while ls -1 /dev | grep -Eq '^nmdm-orbis-sony-(console|deci)[AB]$'; do"
                 " test $i -lt 100 || break; sleep 0.1; i=$((i+1)); done;"
                 " echo console-release-polls=$i;"
                 " test $i -lt 100 && ! jls -d -j sony jid > /dev/null 2>&1;"
                 " echo console-release-rc=$?;"
                 " mount -p > /tmp/orbis-console-mounts &&"
                 " awk '$2 == \"/jails/sony\" || $2 == \"/jails/sony/dev\" { n++ }"
                 " END { exit n != 0 }' /tmp/orbis-console-mounts; echo console-unmount-rc=$?;"
                 " grep -qx OP-CONSOLE-LAST-OUTPUT /var/log/orbis-sony-deci.log;"
                 " echo console-shutdown-output-rc=$?;"
                 " if ! jls -d -j sony jid > /dev/null 2>&1; then wait $writer; else false; fi;"
                 " echo console-shutdown-writer-rc=$?;"
                 " service jail start sony; echo console-start-rc=$?;"
                 f" {J} test -c /dev/deci_stdout; echo console-restored-node-rc=$?", 300)
        r.check("Orbis jail terminal drain and devices are released at jail stop and recreated",
                rc_of(o).get("console-stop-rc") == 0
                and rc_of(o).get("console-before-restart-rc") == 0
                and rc_of(o).get("console-before-stop-pairs-rc") == 0
                and rc_of(o).get("console-before-stop-mounts-rc") == 0
                and rc_of(o).get("console-shutdown-ready-polls", 50) < 50
                and rc_of(o).get("console-release-polls", 100) < 100
                and rc_of(o).get("console-release-rc") == 0
                and rc_of(o).get("console-unmount-rc") == 0
                and rc_of(o).get("console-shutdown-output-rc") == 0
                and rc_of(o).get("console-shutdown-writer-rc") == 0
                and rc_of(o).get("console-restart-rc") == 0
                and rc_of(o).get("console-restarted-node-rc") == 0
                and rc_of(o).get("console-start-rc") == 0
                and rc_of(o).get("console-restored-node-rc") == 0, o)


    if r.group("title"):
        # op-gf6.31: final Sony client, before terminal module unload checks.
        title_guest.check_title(r, manifest.get("title"), rc_of, J)

    if r.group("modules"):
        # Terminal step: runtime reload is forbidden because exec_register appends.
        # Run after every Sony client and title check; leave the module unloaded.
        # Every result is read from a `name=value` line of its own
        # (rc_of), never from text that also appears in the typed command. The polls are capped
        # at 100 x 0.1 s; a cap that expires prints `ps` and fails its check.
        poll = ("w=0; while {cond}; do w=$((w+1)); if [ $w -ge 100 ]; then ps ax; break; fi;"
                " sleep 0.1; done; echo {name}=$w;")
        # Without orbis.ko no activator claims the image, so the shell's own ENOEXEC message is
        # the same in prison0 as in the jail; the check keeps the prison0 shell.
        o = r.sh("kldunload systrace_orbis; echo dtrace-unload-rc=$?")
        r.check("systrace_orbis unloads before testing network and process lifetimes",
                rc_of(o).get("dtrace-unload-rc") == 0, o)
        # The Sony creator execs a native image, retaining a callback across
        # that exec. No dependent KLD or Sony process may mask the net guard.
        o = r.sh("cd /root/orbis && ./netcheck_lifetime_native $(jls -j sony jid); "
                 "echo netcheck-lifetime-rc=$?")
        r.image("tests/orbis/images/netcheck_lifetime_native.c", o)
        r.check("Network callback protection follows the final native socket lifetime",
                dmem_ok(o, "netcheck_lifetime_native.c", "netcheck-lifetime-rc"), o)
        o = r.sh(f"({J} ./spin > /dev/null &); "
                 + poll.format(cond="! pgrep -x spin > /dev/null", name="spin-up-polls") +
                 " kldunload orbis 2>&1; echo unload-busy-rc=$?; pkill -x spin; "
                 + poll.format(cond="pgrep -x spin > /dev/null", name="spin-gone-polls") +
                 " ./netcheck_lifetime_native idle-unload $(jls -j sony jid); echo unload-rc=$?;"
                 " echo orbis-left=$(kldstat | grep -c orbis);"
                 " jexec sony ifconfig eth0 >/dev/null 2>&1; echo network-left-rc=$?;"
                 " ./syscalls; echo noorbis-rc=$?; kldload orbis 2>&1; echo reload-rc=$?;"
                 " echo late-orbis-left=$(kldstat | grep -c orbis)", kernel=True)
        v = rc_of(o)
        r.check("spin is running before the unload (bounded poll)", v.get("spin-up-polls", 100) < 100, o)
        r.check("kldunload orbis refused while a Sony process runs", v.get("unload-busy-rc") == 1
                and line_in(o, "kldunload: can't unload file: Device busy"), o)
        r.check("spin is gone before the second unload (bounded poll)",
                v.get("spin-gone-polls", 100) < 100, o)
        r.check("kldunload of the boot-loaded orbis succeeds once no Sony process is left",
                v.get("unload-rc") == 0 and v.get("orbis-left") == 0, o)
        r.check("Idle network unload drains native ioctls and detaches the persistent VNET interface",
                v.get("unload-rc") == 0 and v.get("network-left-rc", 0) != 0
                and line_in(o, "network idle unload and native ioctl drain PASS"), o)
        r.check("without orbis.ko a Sony image does not run", v.get("noorbis-rc", 0) != 0
                and line_in(o, "-sh: ./syscalls: Exec format error"), o)
        r.check("late orbis load fails closed without registering behind native ELF",
                v.get("reload-rc", 0) != 0 and v.get("late-orbis-left") == 0
                and "late loading refused" in o, o)




XLATE_GROUPS = frozenset({'xlate', 'm3t2', 'm3t3'})


def m3_simplify(r, prefix, ok, rows):
    """M3t-1 under the owner's 'Simplify' decision (2026-11-08), as f6134782 applied it
    to M3t-2/M3t-3: a verdict with no FAIL cell closes on its PASS cells, and every
    NOT EXERCISED cell is reported as a NOT EXERCISED row (an accepted gap, never a
    pass). Any FAIL cell, or no PASS cell at all, keeps the check red. r=None only
    evaluates the rule."""
    if ok or any(row['status'] == 'FAIL' for row in rows) or not any(
            row['status'] == 'PASS' for row in rows):
        return ok
    for row in rows:
        if row['status'] == 'NOT EXERCISED' and r is not None:
            r.defer(f"{prefix} {row['fixture']}/{row['cell']} {row['tier']}",
                    '; '.join(row['reasons']))
    return True


def xlate_reference_cpu():
    """The QEMU CPU and SMP strings of the CPU the translator's embedded reference describes."""
    text = Path(REPO, "runtime/orbis-xlate/profiles/reference.meta").read_text()
    meta = dict(line.split("=", 1) for line in text.splitlines() if "=" in line)
    sockets, cores, threads = map(int, re.fullmatch(
        r"(\d+) sockets?, (\d+) cores?, (\d+) threads?", meta["topology"]).groups())
    return meta["cpu"], f"{sockets * cores * threads},sockets={sockets},cores={cores},threads={threads}"


def vm_environment(environ, title, results):
    env = dict(environ, RESULTS=results, OPGPU_FLOAT="exact")
    # ASSUMED host policy, owner 2026-11-02: title capacity needs 8 GiB RAM.
    env.setdefault("MEM", "8G" if title else "4G")
    # READ runtime/orbis-xlate/xlate/src/lib.rs: the translator checks the host CPUID
    # against its embedded reference (O6 plus S24's family/model/stepping) and exits 70 at
    # INIT MAP on any other CPU. MEASURED 2026-11-16 (check 20261116-122443): the plain O6
    # CPU fails every translated leg that way. Every orbis VM uses the reference CPU and
    # topology, so partial and dev runs match the gate; every main and S32 gate since
    # 2026-11-06 ran with it (docs/research/s32-m2t3-results.md, "V result"; supervisor
    # decision 2026-11-16). An explicit CPU or SMP still wins.
    cpu, smp = xlate_reference_cpu()
    env.setdefault("CPU", cpu)
    env.setdefault("SMP", smp)
    return env


def xlate_private_output(out, selected):
    """Raw XI/Sony evidence may never be written under the source checkout."""
    if selected is not None and not selected & XLATE_GROUPS:
        return True
    return not Path(out).resolve().is_relative_to(Path(REPO).resolve())


def finish_run(r, manifest, records, all_plan, out, ps4abi):
    """Shared post-run oracles, evidence and summary for fresh and persistent VMs."""
    selected = r.selected
    check_vmlib_scope(r, "\n".join([
        *(Path(out, name).read_text(errors="replace")
          for name in ("console.log", "results.log") if Path(out, name).exists()),
        *r.capture_scope_lines]))

    # The experiments' klogs, cut the way the console's are.
    date = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%d")
    r.group_name = "experiments"
    for name in ("hello601", "hello", "pages16k"):
        producer = "pages" if name == "pages16k" else "experiments"
        if selected is not None and producer not in selected:
            continue
        lines = klog.cut(r.klog_lines, name)
        d = os.path.join(out, "runs", f"{date}-{name}")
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
            ref = os.path.join(ps4abi, "hardware", "2026-09-25-hello-9", "run.klog")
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
    r.group_name = "dynlib"
    try:
        import dynlib_oracle
        if selected is not None and "dynlib" not in selected:
            raise StopIteration
        want = dynlib_oracle.expected(os.path.join(out, "extra", "root", "orbis", "dynlib"))
        got = [l[l.find("<118>"):].strip() for l in klog.text_of(
            [x.decode("utf-8", "replace") for _, x in r.klog_lines]) if "<118>sce.dynlib" in l]
        for w in want:
            r.check(f"S04 oracle: {w[len('<118>sce.dynlib '):][:70]}", w in got, f"got {got}")
    except StopIteration:
        pass
    except Exception as e:  # noqa: BLE001
        r.check("S04 oracle", False, repr(e))

    if r.plan is not None and r.n != len(r.plan.commands):
        r.check("all packed steps executed", False, f"{r.n}/{len(r.plan.commands)}")
    r.group_name = "contracts"
    coverage = contract_coverage(r, records, selected, all_plan)
    Path(out, "coverage.json").write_text(json.dumps(coverage, indent=2) + "\n")
    r.profile.write(out)

    with open(os.path.join(out, "checks.txt"), "w") as f:
        for name, ok, detail in r.results:
            f.write(f"{'PASS' if ok else 'FAIL'}  {name}\n")
        for name, reason in r.deferred:
            f.write(f"NOT EXERCISED  {name} ({reason})\n")
        for name, reason in r.skipped:
            f.write(f"SKIP  {name} ({reason})\n")
    failed = [n for n, ok, _ in r.results if not ok]
    # A SKIP does not fail the run, but it is never counted as a pass: a run with a SKIP returns
    # 5 like a partial run; 0 means only a full pass (chapter 12).
    print(f"{len(r.results) - len(failed)}/{len(r.results)} checks passed"
          + (f", {len(r.skipped)} SKIPPED (not a full pass)" if r.skipped else "")
          + (" (PARTIAL; not a merge gate)" if selected is not None else ""))
    if r.deferred:
        print(f"{len(r.deferred)} cells NOT EXERCISED (outside core acceptance)")
    return 1 if failed else (5 if selected is not None or r.skipped else 0)



def bind_m3t3(out, manifest_path=None, public_plan=None, *, reuse_image=False):
    """Bind before packing; an existing image must reuse the exact prior binding."""
    out = Path(out).resolve()
    if out.is_relative_to(Path(REPO).resolve()):
        raise ValueError('M3t-3 private artifacts require --out outside the repository')
    external = manifest_path is not None
    if manifest_path is None:
        if reuse_image:
            manifest_path = out / 'm3t3-evidence.json'
        else:
            if public_plan is None:
                orbdata = Path(os.environ.get('ORBDATA', '~/src/orbkit-dev/orbdata')).expanduser()
                library = out / 'extra/root/title/system/common/lib/libkernel.sprx'
                if orbdata.is_dir() and library.is_file():
                    public_plan = out / 'm3t3-public-plan.json'
                    # ABI facts only, using the same pinned plan as the supervisor.
                    data = m3t3_orbdata.public_plan(orbdata)
                    with open(os.open(public_plan, os.O_WRONLY | os.O_CREAT | os.O_TRUNC,
                                      0o600), 'w') as f:
                        os.fchmod(f.fileno(), 0o600)
                        json.dump(data, f, indent=2)
                        f.write('\n')
                # Missing inputs retain the public rung's existing deferred/
                # unexercised status. Never invent a delta or a passing result.
            manifest_path = m3t3_observer.prepare(out, public_plan)
    evidence = json.loads(Path(manifest_path).read_text())
    delta = None
    if external and not reuse_image and evidence.get('public_plan') != '0'*64:
        # The private delta travels with its binding, never with source code.
        delta = (Path(manifest_path).resolve().parent / 'extra/root/orbis/m3t3-public.delta').read_bytes()
    m3t3_observer.validate_binding(out, evidence, public_delta=delta)
    if external and not reuse_image:
        if delta is not None:
            path = out / 'extra/root/orbis/m3t3-public.delta'
            with open(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), 'wb') as f:
                os.fchmod(f.fileno(), 0o600)
                f.write(delta)
        # Subsequent --no-image subset runs need the same master binding.
        path = out / 'm3t3-evidence.json'
        with open(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), 'w') as f:
            os.fchmod(f.fileno(), 0o600)
            json.dump(evidence, f, indent=2)
            f.write('\n')
    return evidence


def main():
    # Separate dispatch keeps the amd64 gate and its COM2 transport unchanged.
    if '--arch' in sys.argv[1:] or any(a.startswith('--arch=') for a in sys.argv[1:]):
        arch_parser = argparse.ArgumentParser(add_help=False)
        arch_parser.add_argument('--arch', choices=('amd64', 'arm64'))
        arch, remaining = arch_parser.parse_known_args(sys.argv[1:])
        if arch.arch == 'arm64':
            import arm64_groups
            return arm64_groups.main(remaining)
        sys.argv[1:] = remaining
    if sys.argv[1:2] == ["dev"]:
        import orbis_dev
        return orbis_dev.main(sys.argv[2:])
    ap = argparse.ArgumentParser(description="Orbis VM checks. The full tools/check.sh all gate "
                                 "is mandatory before every merge.",
                                 epilog="Exit status: 0 full pass (or successful --prepare-only); "
                                 "1 failed checks, including partial runs; 5 partial pass (--only) "
                                 "or a pass with SKIPPED checks, not a merge gate. "
                                 "OP_TITLE_REQUIRED=1 makes a title SKIP an error when the "
                                 "title or xlate group is selected.")
    ap.add_argument("--arch", choices=("amd64", "arm64"), default="amd64",
                    help="arm64 uses the private translated-group HVF runner; requires --out")
    ap.add_argument("--out", default=os.path.join(
        os.environ.get("MAKEOBJDIRPREFIX", os.path.expanduser("~/src/orbkit-dev/obj")),
        "tests-orbis"))
    ap.add_argument("--no-build", action="store_true", help="reuse <out>/extra")
    ap.add_argument("--no-image", action="store_true",
                    help="explicitly reuse an image; caller must ensure its kernel/payloads are current")
    ap.add_argument("--ps4abi", default=os.environ.get(
        "PS4ABI_CONSOLE_RUN", os.path.expanduser("~/src/orbis-ports/ps4-abi-console-run")))
    ap.add_argument("--only", action="append", default=[], metavar="GROUP|IMAGE|RECORD",
                    help="development subset (repeatable); full gate required before every merge")
    ap.add_argument("--prepare-only", action="store_true", help="build payloads and image, no VM")
    ap.add_argument("--typed", action="store_true", help="legacy transport for timing comparison")
    ap.add_argument("--c1-plan", help="explicit sparse C1 oracle plan; requires --only c1 --no-build")
    ap.add_argument("--m3t3-manifest", default=os.environ.get('M3T3_MANIFEST') or None,
                    help="private source/artifact identity from m3t3_observer.py; full gate or --only m3t3 --no-build")
    ap.add_argument('--m3t3-public-plan', help='private libkernel stub plan; otherwise read ORBDATA when available')
    a = ap.parse_args()
    if a.m3t3_manifest:
        if a.only and (a.only != ['m3t3'] or not a.no_build):
            ap.error('--m3t3-manifest requires a full gate or --only m3t3 --no-build')
    c1_plan = None
    if a.c1_plan:
        if a.only != ["c1"] or not a.no_build:
            ap.error("--c1-plan requires --only c1 --no-build; stage packet F separately")
        try:
            c1_plan = c1.load_plan(a.c1_plan)
        except (ValueError, OSError, KeyError, TypeError) as error:
            ap.error(f"invalid C1 plan before VM launch: {error}")
        if a.no_image and not a.typed:
            ap.error("C1 with --no-image requires --typed so the new commands reach the guest")
    elif "c1" in a.only:
        ap.error("--only c1 requires --c1-plan")
    os.makedirs(a.out, exist_ok=True)

    profile = Profile()
    with profile.phase("payload build"):
        if not a.no_build:
            subprocess.run([sys.executable, os.path.join(HERE, "build.py"), "--out", a.out,
                            "--ps4abi", a.ps4abi], check=True, stdout=subprocess.DEVNULL)
            # After build.py, which writes <out>/extra; the record keeps the run phase's plan
            # equal to the packed one whatever its environment.
            title = title_guest.stage(a.out, os.environ, a.ps4abi)
            Path(a.out, "title.json").write_text(json.dumps(title, indent=2) + "\n")
    with open(os.path.join(a.out, "payloads.json")) as f:
        manifest = json.load(f)
    if c1_plan is not None:
        manifest["c1_plan"] = c1_plan
    title_json = Path(a.out, "title.json")
    manifest["title"] = (json.loads(title_json.read_text()) if title_json.exists()
                         else {"staged": False, "reason": "no title.json: payloads built before op-gf6.31"})
    with open(os.path.join(REPO, "contracts", "orbis", "syscalls.toml"), "rb") as f:
        records = tomllib.load(f).get("syscall", [])
    all_plan = make_plan(manifest)
    try:
        selected = select_groups(a.only, all_plan, records)
    except ValueError as e:
        ap.error(str(e))
    # Both title and original-libkernel xlate checks consume the staged firmware.
    if title_required_missing(manifest, selected, os.environ.get("OP_TITLE_REQUIRED")):
        ap.error("OP_TITLE_REQUIRED=1, but firmware-dependent title/xlate checks would be skipped: "
                 + manifest["title"]["reason"])
    reuse_image = a.no_image and not a.prepare_only and not a.typed
    focused = getattr(selected, 'xlate_images', None) is not None
    if focused and a.no_image and not a.typed:
        ap.error('focused xlate images with --no-image require --typed; otherwise rebuild the image')
    needs_m3t3 = selected is None or 'm3t3' in selected
    packed_digest = None
    if reuse_image:
        try:
            packed = Path(a.out, 'extra/root/orbis/f3-steps').read_text()
            digests = re.findall(r'F3-@NONCE@-PLAN-([0-9a-f]{24})', packed)
            if len(digests) != 1:
                raise ValueError('missing or ambiguous packed plan digest')
            packed_digest = digests[0]
        except (OSError, ValueError) as error:
            ap.error(f'cannot reuse recorded packed plan before VM launch: {error}')
        # An unbound master has no M3t-3 commands. Its recorded digest, rather
        # than this selection or a leftover evidence file, identifies that case.
        if packed_digest == all_plan.digest:
            if needs_m3t3:
                ap.error('packed plan has no M3t-3 binding; prepare the image with M3t-3 selected')
        else:
            needs_m3t3 = True
    if needs_m3t3:
        try:
            manifest['m3t3_evidence'] = bind_m3t3(
                a.out, a.m3t3_manifest, a.m3t3_public_plan,
                reuse_image=reuse_image)
        except (OSError, ValueError, KeyError, TypeError, subprocess.CalledProcessError) as error:
            ap.error(f'M3t-3 preparation failed before image/VM launch: {error}')
        # Binding adds commands/private metadata. Both the packed full plan and
        # the selected plan must be constructed from this same evidence.
        all_plan = make_plan(manifest)
    if packed_digest is not None and packed_digest != all_plan.digest:
        ap.error('recorded packed plan differs from the current master plan; prepare the image again')
    plan = make_plan(manifest, selected)
    if not focused:
        plan.bind(all_plan)
    if not a.typed and not a.no_image:
        (plan if focused else all_plan).pack(os.path.join(a.out, "extra"))
    with profile.phase("image build"):
        if not a.no_image:
            env = dict(os.environ, IMAGE_EXTRA=os.path.join(a.out, "extra"))
            with open(os.path.join(a.out, "mkimage.log"), "w") as f:
                subprocess.run([os.path.join(REPO, "tools", "build", "mkimage.sh")], env=env,
                               check=True, stdout=f, stderr=subprocess.STDOUT)
    profile.write(a.out, "prepare-profile.json" if a.prepare_only else "profile.json")
    if a.prepare_only:
        return 0
    if selected is not None:
        print("PARTIAL Orbis run; full gate required before every merge. Groups: "
              + ", ".join(sorted(selected)))

    if not xlate_private_output(a.out, selected):
        ap.error("xlate raw evidence requires --out outside the repository")
    log = open(os.open(os.path.join(a.out, "console.log"),
                       os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "wb")
    os.fchmod(log.fileno(), 0o600)
    results = os.path.join(a.out, "results.log")
    if os.path.exists(results):
        os.remove(results)  # never read a previous run's frames before QEMU truncates the file
    # Precreate QEMU's raw result channel with private permissions too.
    os.close(os.open(results, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600))
    c = Console([os.path.join(REPO, "tools", "qemu", "run.sh"), *vm_clock.qemu_args()], log,
                env=vm_environment(os.environ, manifest["title"]["staged"] and
                                   (selected is None or "title" in selected), results))
    ch = Channel(results, c)
    r = Run(c, ch, plan=None if a.typed else plan, selected=selected, profile=profile)
    r.out = a.out
    try:
        with profile.phase("boot and login"):
            c.expect(r"login: ", 900)
            c.send("root\r")
            c.expect(r"root@[^ ]+:~ # ", 120)
        with profile.phase("session setup"):
            r.start_session()
        guest_checks(r, manifest)

        with profile.phase("poweroff to uptime"):
            c.send("poweroff\r")
            c.expect(r"Uptime|Powering off|halted", 300)
        # FreeBSD prints the uptime before the shutdown_post_sync/final handlers run: watch the
        # console until QEMU exits (-no-reboot), so a panic in them is not missed.
        with profile.phase("wait_exit"):
            c.wait_exit(120)
        ch.check_panic()
    except (TimeoutError, EOFError, RuntimeError, OSError, IndexError) as e:
        r.check("console session", False, f"{e!r} after {c.elapsed():.1f}s")
    finally:
        c.quit()
        ch.close()
        log.close()

    return finish_run(r, manifest, records, all_plan, a.out, a.ps4abi)


if __name__ == "__main__":
    sys.exit(main())
