#!/usr/bin/env python3
"""S20 (op-5ry.25): DTrace and gdb against Sony processes.

Boots the image tests/orbis/run.py built (with the test images, `spin` and `sce-ustack` under
/root/orbis) with the QEMU gdbstub on, and records what each tool does with a Sony process:

  1. ustack() on syscall:orbis probes of dynlib_test, raw and through sce-ustack (sce:::dynlib-map)
  2. kern.sce.dynlib_maps and procstat -v for the running `spin`
  3. dtrace -p: syscall ustack() and a profile-997 aggregation, through sce-ustack -p
  4. the pid provider: by function name and by address
  5. dtrace -c with and without -x evaltime=exec; truss
  6. gdb over the gdbstub: find the vCPU running spin, load its symbols at the kernel's base, bt

  tests/orbis/run_s20.py [--out DIR] [--gdb gdb]
Stdlib only. Writes <out>/s20.txt (all transcripts) and <out>/console.log.
"""
import argparse
import os
import re
import shutil
import subprocess
import sys
import time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
sys.path.insert(0, os.path.join(REPO, "tools", "qemu"))
from smoke import Console  # noqa: E402

BIAS = 0
OBJ = os.environ.get("MAKEOBJDIRPREFIX", os.path.expanduser("~/src/orbkit-dev/obj"))
MAP_D = ("-n 'sce:::dynlib-map { printf(\"SCEMAP %d %d %s 0x%x 0x%x 0x%x\\n\", arg0, arg1, "
         "stringof(arg2), arg3, arg4, arg5); }'")
STEPS = [
    ("modules", "kldload -n orbis systrace_orbis sdt fasttrap profile 2>&1; kldstat | grep -cE 'orbis|sdt|fasttrap|profile'"),
    ("ustack raw and symbolised (dynlib_test)",
     "cd /root/orbis/dynlib; (dtrace -q -o /tmp/u.out " + MAP_D +
     " -n 'syscall:orbis::entry /execname == \"dynlib_test\"/ { printf(\"%s\\n\", probefunc); ustack(); }' &);"
     " sleep 8; ./dynlib_test > /dev/null; sleep 3; pkill dtrace; sleep 1;"
     " grep -A3 -m4 -E '^(SCEMAP|dynlib_get_info_ex|testmod)' /tmp/u.out; echo '--- sce-ustack:';"
     " /root/orbis/sce-ustack < /tmp/u.out | grep -A3 -m6 -E '^(dynlib_get_info_ex|orbis_mmap|dynlib_dlsym)'"),
    ("spin: module map and vmmap",
     "cd /root/orbis; (./spin > /dev/null &); sleep 2; P=$(pgrep -n spin); echo PID=$P;"
     " sysctl -n kern.sce.dynlib_maps; procstat -v $P; procstat -x $P | grep -E 'AT_BASE|AT_ENTRY'"),
    ("dtrace -p: syscall ustack",
     "P=$(pgrep -n spin); dtrace -q -p $P -n 'syscall:orbis::entry /pid == $target/ { ustack(); exit(0); }'"
     " > /tmp/p.out 2>&1; cat /tmp/p.out; echo '--- sce-ustack -p:'; /root/orbis/sce-ustack -p $P < /tmp/p.out"),
    ("dtrace -p: profile-997 stacks",
     "P=$(pgrep -n spin); dtrace -q -p $P -n 'profile-997 /pid == $target/ { @[ustack()] = count(); }'"
     " -n 'tick-3s { exit(0); }' > /tmp/prof.out 2>&1; /root/orbis/sce-ustack -p $P < /tmp/prof.out | tail -20"),
    ("pid provider by name", "P=$(pgrep -n spin); dtrace -x nolibs -p $P -n 'pid$target:a.out:spin_inner:entry"
     " { @ = count(); } tick-2s { exit(0); }' 2>&1 | head -3"),
    ("pid provider by address", "P=$(pgrep -n spin); dtrace -x nolibs -p $P -n 'pid$target::-:SPIN_INNER"
     " { @ = count(); } tick-2s { exit(0); }' 2>&1 | head -3"),
    ("dtrace -c (default evaltime)", "cd /root/orbis/dynlib; dtrace -q -n 'syscall:orbis::entry /pid == $target/"
     " { @n = count(); }' -c ./dynlib_test 2>&1 | grep -v -E 'dynlib:|<118>|^$' | tail -3"),
    ("dtrace -c -x evaltime=exec", "cd /root/orbis/dynlib; dtrace -q -x evaltime=exec -n 'syscall:orbis::entry"
     " /pid == $target/ { @n = count(); }' -c ./dynlib_test 2>&1 | grep -v -E 'dynlib:|<118>|^$' | tail -3"),
    ("truss", "P=$(pgrep -n spin); truss -p $P 2>&1 | head -2"),
]


def elf_symbol(path, name):
    """st_value of `name` in an ELF64's .symtab (stdlib only)."""
    import struct
    d = open(path, "rb").read()
    shoff, = struct.unpack_from("<Q", d, 0x28)
    shentsize, shnum = struct.unpack_from("<HH", d, 0x3a)
    sh = [struct.unpack_from("<IIQQQQIIQQ", d, shoff + i * shentsize) for i in range(shnum)]
    for _, typ, _, _, off, size, link, _, _, ent in sh:
        if typ != 2:  # SHT_SYMTAB
            continue
        stroff = sh[link][4]
        for i in range(size // ent):
            st_name, _, _, _, value, _ = struct.unpack_from("<IBBHQQ", d, off + i * ent)
            if d[stroff + st_name:d.index(b"\0", stroff + st_name)].decode() == name:
                return value
    return None


def gdb_bt(gdb, exe, out):
    """Find the vCPU that runs spin (rip in its text), load its symbols at the load bias, bt."""
    # gdb's BFD does not know e_type 0xFE10; give it a copy typed ET_EXEC (2).
    copy = os.path.join(out, "spin.gdb.elf")
    shutil.copy(exe, copy)
    with open(copy, "r+b") as f:
        f.seek(16)
        f.write((2).to_bytes(2, "little"))
    base = ["-nx", "-batch", "-ex", "set architecture i386:x86-64", "-ex", "target remote :1234"]
    r = subprocess.run([gdb] + base + ["-ex", "thread apply all p/x $rip"], capture_output=True,
                       text=True, timeout=120)
    text = r.stdout + r.stderr
    thread = None
    for m in re.finditer(r"Thread (\d+)[^\n]*\n\$\d+ = (0x[0-9a-f]+)", text):
        if 0x400000 <= int(m.group(2), 16) < 0x404000:
            thread = m.group(1)
            break
    res = "threads:\n" + text
    if thread is None:
        return res + "\nno vCPU was in spin's text at this instant\n"
    r = subprocess.run([gdb] + base + ["-ex", f"thread {thread}",
                                       "-ex", f"add-symbol-file {copy} -o {BIAS:#x}",
                                       "-ex", "bt", "-ex", "info symbol $pc"],
                       capture_output=True, text=True, timeout=120, input="y\n")
    return res + f"\nthread {thread}:\n" + r.stdout + r.stderr


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=os.path.join(OBJ, "s20"))
    ap.add_argument("--gdb", default=shutil.which("gdb") or "gdb")
    ap.add_argument("--extra", default=os.path.join(OBJ, "tests-orbis", "extra"))
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    rep = open(os.path.join(a.out, "s20.txt"), "w")
    c = Console([os.path.join(REPO, "tools", "qemu", "run.sh"), "-s"],
                open(os.path.join(a.out, "console.log"), "wb"))
    n = [0]

    def sh(cmd, timeout=600):
        tag = f"S20-STEP-{n[0]}-DONE"
        n[0] += 1
        start = len(c.buf)
        c.send(cmd + f"; echo {tag}\r")
        c.expect(rf"\n{tag}", timeout)
        return c.buf[start:].decode("utf-8", "replace").replace("\r", "")

    try:
        c.expect(r"login: ", 900)
        c.send("root\r")
        c.expect(r"root@[^ ]+:~ # ", 120)
        spin = os.path.join(a.extra, "root", "orbis", "spin")
        inner = elf_symbol(spin, "spin_inner")
        global BIAS
        # Linked at 0x400000 (sce.ld): symbols are absolute and the load bias is 0; an image linked
        # at 0 (orbsdk's ASLR executables) gets bias 0x400000 instead.
        BIAS = 0 if inner and inner >= 0x400000 else 0x400000
        for name, cmd in STEPS:
            cmd = cmd.replace("SPIN_INNER", f"{BIAS + (inner or 0):x}")
            o = sh(cmd)
            rep.write(f"=== {name}\n{o}\n")
            rep.flush()
            print(f"=== {name}\n{o}")
            if name.startswith("spin:"):
                time.sleep(1)
                g = gdb_bt(a.gdb, spin, a.out)
                rep.write(f"=== gdb over gdbstub\n{g}\n")
                print(f"=== gdb over gdbstub\n{g}")
        sh("pkill spin")
        c.send("poweroff\r")
        c.expect(r"Uptime|Powering off|halted", 300)
    except (TimeoutError, EOFError) as e:
        print(f"run_s20: FAIL waiting for {e!r} after {c.elapsed():.1f}s", file=sys.stderr)
        return 1
    finally:
        c.quit()
    return 0


if __name__ == "__main__":
    sys.exit(main())
