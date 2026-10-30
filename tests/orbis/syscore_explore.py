#!/usr/bin/env python3
"""S24: explore original SysCore 11.00 in the jail "sony"; mini boot is opt-in.

NOT part of the gate: tools/check.sh and tests/orbis/run.py never call it.
It requires at least eight guest CPUs before running Sony code, then records
how far the original firmware gets and what it hits
(docs/research/s24-syscore-blockers.md). Stdlib only.

  tests/orbis/syscore_explore.py image [--kernel]   stage the firmware, build the image
  tests/orbis/syscore_explore.py run --label r1 [--wait 60] [--workaround userdirs ...]
                                                    start SysCore once, collect

image: copies the original mini-syscore and SysAvControl root executables and
hard-links the whole decrypted firmware (OP_PS4_FW, default
~/src/orbkit-dev/obj/ps4fw-11.00/11.00) system/ and system_ex/ into <out>/extra as /system and
/system_ex of the image (no test /system: this image is not the gate's), then runs
tools/build/mkimage.sh into <out>/image. --kernel first runs tools/build/build.sh kernel from this
checkout (the kernel obj tree is shared). Both steps hold $MAKEOBJDIRPREFIX/image.lock in the
format of tools/check.sh and wait while a live owner holds it; a stale lock stops the driver.

run: puts tests/orbis/syscore_guest.sh and its configuration on a small ISO (a second virtio
disk), boots <out>/image (snapshot mode: the image is never changed), runs the script as root in
prison0 with its output on the result port, and splits the result into
<out>/runs/<label>/{setup,final,stdout,terminal,deci,klog,trace,cores,files,stacks,kevents}.txt.
terminal.txt and deci.txt contain the separate jail-owned nmdm drain logs. The boot does NOT hold the
image lock: it reads only <out>/image (never $MAKEOBJDIRPREFIX/image or the obj tree, and the
check's QEMU test does not match its path), so it cannot corrupt a check. It waits for a free
lock before it starts, only to avoid two TCG VMs at once; a check started during the run is
not blocked (tools/check.sh would refuse, not wait, if the run held the lock). The script starts the
program with jexec in the jail, traces every Orbis call that fails (with its entry arguments),
missing syscalls, path and name arguments, dynlib loads, process creation/exec/exit, signals
and mdbg text with DTrace, snapshots the jail's processes with kernel stacks, and reads cores
with procstat -v and lldb. Workarounds are named in the configuration and in the output.
GPU device requests (including success), submits, IB sizes and flips are always recorded.
IB bytes are copied at admission (64 KiB/IB, 512 KiB/run, 4096 records), saved
under gpu-ibs/ with gpu-captures.json metadata and gpu-ib-decoded.txt PM4 listings.
DCE input prefixes (64 bytes, 4096 records) include user PCs in that manifest.
Flip tokens are associated with the latest DCE flip in the submitting pid;
unsupported EOP tokens are explicitly unavailable, never fabricated.
kevents.txt records bounded compositor registration attempts (4096 records
split across CPUs); stacks.txt takes a final all-thread core snapshot of
GnmCompositor, ShellUI/eboot.bin and ShellCore. Core/debugger failure falls back
to a DTrace ustack snapshot, with an inventory to identify unscheduled sleepers.
Bounded GnmCompositor Unix stream hex capture is enabled by default; --no-gnm-payload
disables it. gpu-ipc-summary.json summarizes emitted records and trace diagnostics.
pad-ipmi-summary.json aggregates bounded HID/Mbus and IPMI metadata from the
exact Sony jail: successful and failed open/ioctl/read, actual copy extents,
caller PCs, and request sequence/endpoint/method/result correlation. No pad or
Mbus payloads, device/user IDs or arbitrary endpoint names are copied by this
extension. Its raw trace and the existing klog observers remain private.
--pad-script with --pad-module adds a test-only native producer bound to the
existing exact sony prison. Steps use absolute monotonic deadlines from the
main Sony launch and are recorded in pad-script.txt and the summary's script.
--observer FILE --observer-at SECONDS --observer-target NAME adds one bounded
DTrace capture at absolute guest monotonic uptime. The first live exact-name
process in the Sony jail and its initial thread are passed as $1/$2. Output
and diagnostics reach observer.txt before final snapshots and bulk log export.

Firmware and results stay outside the repository (ADR-000).
"""
import argparse
import base64
import gzip
import zlib
from contextlib import nullcontext
import fcntl
import hashlib
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import time
import shlex
from pathlib import Path

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
sys.path.insert(0, os.path.join(REPO, "tools", "qemu"))
sys.path.insert(0, HERE)
from smoke import Channel, Console  # noqa: E402
from title_guest import _link_tree  # noqa: E402
import evf_trace  # noqa: E402
import gpu_capture  # noqa: E402
import gpu_ipc_trace  # noqa: E402
import syscore_trace  # noqa: E402
import pad_trace  # noqa: E402
import pad_native_trace  # noqa: E402
import build  # noqa: E402
import pad_script  # noqa: E402

OBJ = os.environ.get("MAKEOBJDIRPREFIX", os.path.expanduser("~/src/orbkit-dev/obj"))
LOCK = os.path.join(OBJ, "image.lock")
PRIVATE_LOCK = False


def lstart(pid):
    return subprocess.run(["ps", "-o", "lstart=", "-p", str(pid)], capture_output=True,
                          text=True, env=dict(os.environ, LC_ALL="C")).stdout.strip()


def owner_alive(target):
    """Whether a lock target "<pid> <start time>" is a live process with that start time."""
    pid, _, start = target.partition(" ")
    if not pid.isdigit():
        return False
    try:
        os.kill(int(pid), 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        pass
    return lstart(pid) == start


def wait_free(what):
    """Wait while a live owner holds the image lock; stop on a stale one.

    Only the lock is checked. tools/check.sh holds it for its whole run, so no process list is
    searched (pgrep -f would also match an editor or a pager that has check.sh open). A stale
    lock (dead owner, or a reused pid) is not taken over: like tools/check.sh, the driver names
    it and stops, and a person removes it.
    """
    if PRIVATE_LOCK:
        return
    t0 = time.monotonic()
    while True:
        try:
            owner = os.readlink(LOCK)
        except FileNotFoundError:
            return
        except OSError as e:
            raise SystemExit(f"syscore_explore: cannot read {LOCK}: {e}")
        if not owner_alive(owner):
            try:
                if os.readlink(LOCK) != owner:
                    continue  # released and retaken meanwhile: look again
            except FileNotFoundError:
                return
            raise SystemExit(f"syscore_explore: stale lock {LOCK} ({owner} is gone); remove it "
                             f"by hand (and {LOCK}.step) if no VM run uses {OBJ}/image")
        if time.monotonic() - t0 > 4 * 3600:
            raise SystemExit(f"syscore_explore: {LOCK} stayed held by {owner} for 4 h")
        print(f"syscore_explore: {what}: waiting for {LOCK} (held by {owner})", flush=True)
        time.sleep(30)


class Lock:
    """$MAKEOBJDIRPREFIX/image.lock, owned by this process, as tools/check.sh takes it."""
    def __enter__(self):
        if PRIVATE_LOCK:
            self.private = open(os.path.join(OBJ, "image.flock"), "a+")
            fcntl.flock(self.private, fcntl.LOCK_EX)
            return self
        me = f"{os.getpid()} {lstart(os.getpid())}"
        while True:
            wait_free("lock")
            try:
                os.symlink(me, LOCK)
                self.me = me
                return self
            except FileExistsError:
                continue

    def __exit__(self, *exc):
        if PRIVATE_LOCK:
            self.private.close()
            return
        try:
            if os.readlink(LOCK) == self.me:
                os.unlink(LOCK)
        except FileNotFoundError:
            pass


def image(a):
    fw = Path(a.firmware).expanduser()
    extra = Path(a.out, "extra")
    shutil.rmtree(extra, ignore_errors=True)
    for sub in ("system", "system_ex", "preinst"):
        if not (fw / sub).is_dir():
            raise SystemExit(f"syscore_explore: no {fw / sub}")
        _link_tree(fw / sub, extra / sub)
    for name in ("mini-syscore.elf", "SceSysAvControl.elf"):
        shutil.copy2(fw / name, extra / name)
    with Lock():
        if a.kernel:
            with open(Path(a.out, "build.log"), "w") as f:
                subprocess.run([os.path.join(REPO, "tools", "build", "build.sh"), "kernel"],
                               check=True, stdout=f, stderr=subprocess.STDOUT)
        env = dict(os.environ, IMAGE_EXTRA=str(extra), IMAGE_SIZE=a.size, RETAIL_FIRMWARE=str(fw.resolve()))
        with open(Path(a.out, "mkimage.log"), "w") as f:
            subprocess.run([os.path.join(REPO, "tools", "build", "mkimage.sh"),
                            str(Path(a.out, "image"))], env=env, check=True,
                           stdout=f, stderr=subprocess.STDOUT)
    head = subprocess.run(["git", "-C", REPO, "rev-parse", "--short", "HEAD"],
                          capture_output=True, text=True).stdout.strip()
    dirty = subprocess.run(["git", "-C", REPO, "status", "--porcelain", "kernel"],
                           capture_output=True, text=True).stdout.strip()
    Path(a.out, "image", "source.txt").write_text(f"{head}{'-dirty' if dirty else ''}\n")
    print(f"image: {a.out}/image (source {head}{' dirty kernel' if dirty else ''})")


RETAIL_CPU = "EPYC-Rome,family=22,model=19,stepping=1"
SECTIONS = ("setup", "final", "stdout", "terminal", "deci", "klog", "trace", "cores", "files", "stacks", "teardown", "pad-script", "pad-native", "observer")


def observer_config(a):
    """Snapshot an optional authored script; no observer is staged by default."""
    path = getattr(a, "observer", None)
    at = getattr(a, "observer_at", None)
    target = getattr(a, "observer_target", None)
    duration = getattr(a, "observer_duration", None)
    if path is None:
        if any(value is not None for value in (at, target, duration)):
            raise ValueError("--observer-at/--observer-target/--observer-duration require --observer")
        return None
    if at is None or not 0 <= at <= 86400:
        raise ValueError("--observer requires --observer-at in 0..86400 seconds of guest uptime")
    if not target or not re.fullmatch(r"[A-Za-z0-9_.-]{1,63}", target):
        raise ValueError("--observer requires --observer-target as an exact process basename (1..63 characters)")
    duration = 90 if duration is None else duration
    if not 1 <= duration <= 600:
        raise ValueError("--observer-duration must be in 1..600 seconds")
    path = Path(path).expanduser().resolve()
    if not path.is_file():
        raise ValueError(f"--observer must name a regular file: {path}")
    try:
        with path.open("rb") as source:
            data = source.read(256 * 1024 + 1)
    except OSError as error:
        raise ValueError(f"cannot read --observer: {error}") from error
    if not data or len(data) > 256 * 1024 or b"\0" in data:
        raise ValueError("--observer must be nonempty D source, at most 256 KiB, without NULs")
    return dict(path=path, at=at, target=target, duration=duration, data=data)


def stage_observer(config, iso_dir):
    if config is None:
        return ""
    (iso_dir / "observer.d").write_bytes(config["data"])
    return (f"OBSERVER=1\nOBSERVER_AT={config['at']}\n"
            f"OBSERVER_TARGET={shlex.quote(config['target'])}\n"
            f"OBSERVER_DURATION={config['duration']}\n")


def receive_observer(channel, directory, deadline):
    """Persist the small early section even if later bulk export times out."""
    channel.expect(r"(?m)^S24-OBSERVER-EXPORT-END\r?$", max(0, deadline - time.monotonic()))
    section = result_sections(channel.buf.decode("utf-8", "replace").replace("\r", ""),
                              decode_trace=False).get("observer")
    if section is None:
        raise RuntimeError("observer export marker without its section")
    (directory / "observer.txt").write_text(section)


def pad_config(a):
    steps = pad_script.parse(getattr(a, "pad_script", None), a.wait)
    module = getattr(a, "pad_module", None)
    if bool(steps) != bool(module) or (module and not Path(module).is_file()):
        raise ValueError("--pad-script requires --pad-module pointing to s24_pad_test.ko (and vice versa)")
    return steps


def launch_config(a):
    """Default to the original mini-syscore boot (ADR-015); direct launch is for comparison."""
    mode = getattr(a, "launch", "mini")
    if mode == "mini":
        if a.pre or a.prog:
            raise ValueError("--pre/--prog require --launch direct; mini-syscore owns its children")
        return mode, "/mini-syscore.elf", ("/mini-syscore.elf", "/SceSysAvControl.elf")
    return mode, a.prog or "/system/sys/SceSysCore.elf", tuple(
        item.rsplit(":", 1)[0] for item in a.pre)


def stage_launch_files(fw, iso_dir, paths, *, required=True):
    files = []
    for index, guest_path in enumerate(dict.fromkeys(paths)):
        local = fw / guest_path.lstrip("/")
        if not local.is_file():
            if required:
                raise ValueError(f"missing original firmware executable: {local}")
            continue  # direct mode can name a program already in the image
        name = f"launch-{index}.elf"
        shutil.copy2(local, iso_dir / name)
        files.append(f"/mnt/{name}:{guest_path}")
    return files


RETAIL_NAMES = ("da0x4.crypt", "da0x5.crypt", "da0x0.crypt", "da0x1.crypt",
                "da0x9.crypt", "da0x13.crypt", "da0x14.crypt", "da0x12.crypt",
                "da0x8", "da0x15")


def retail_drives(directory):
    """Explicit serials and per-run snapshots; never mutate clean base images."""
    directory = Path(directory).resolve()
    records = json.loads((directory / "manifest.json").read_text())
    if len(records) != len(RETAIL_NAMES) or {r["name"] for r in records} != set(RETAIL_NAMES):
        raise ValueError("retail manifest must contain exactly the ADR-015 providers")
    args = []
    for index, name in enumerate(RETAIL_NAMES):
        record = next(r for r in records if r["name"] == name)
        path = directory / (name + ".img")
        if (record["file"] != path.name or record["serial"] != "op-" + name or
                record["bytes"] != path.stat().st_size or "," in str(path)):
            raise ValueError(f"invalid private retail provider: {name}")
        args.extend(["-drive", f"file={path},format=raw,if=none,id=retail{index},snapshot=on",
                     "-device", f"virtio-blk-pci,drive=retail{index},serial=op-{name}"])
    return args


def iso_args(iso):
    return ["-drive", f"file={iso},format=raw,if=none,id=s24config,readonly=on",
            "-device", "virtio-blk-pci,drive=s24config,serial=op-s24-config"]


# The configuration disk can enumerate after explicit storage devices.
# Select by serial here too; never rely on /dev/vtbd1 for the ISO.
ISO_MOUNT = ('s24iso=; for disk in $(sysctl -n kern.disks); do '
             '[ "$(diskinfo -s /dev/$disk 2>/dev/null)" != op-s24-config ] || s24iso=/dev/$disk; '
             'done; [ -n "$s24iso" ] && mount -t cd9660 -o ro "$s24iso" /mnt')


def prepare_module(img, iso, d, module, *, devfs_rules=False):
    """Sony's loader requires boot preload: install only in a private overlay."""
    expected = hashlib.sha256(module.read_bytes()).hexdigest()
    overlay = d / "boot.qcow2"
    subprocess.run(["qemu-img", "create", "-f", "qcow2", "-F",
                    "qcow2" if img.suffix == ".qcow2" else "raw",
                    "-b", str(img.resolve()), str(overlay)], check=True)
    with (d / "prepare-console.log").open("wb") as log:
        c = Console([os.path.join(REPO, "tools", "qemu", "run.sh"),
                     *iso_args(iso)], log,
                    env=dict(os.environ, IMAGE=str(overlay), PERSIST="1"))
        try:
            c.expect(r"login: ", 900)
            c.send("root\r")
            c.expect(r"root@[^ ]+:~ # ", 120)
            rules_install = "cp -f /mnt/devfs.rules /etc/devfs.rules && " if devfs_rules else ""
            c.send(ISO_MOUNT + " && "
                   "cp -f /mnt/orbis.ko /boot/kernel/orbis.ko && " + rules_install + "umount /mnt && "
                   "sync && installed=$(sha256 -q /boot/kernel/orbis.ko) && "
                   "printf '\\nS24-MODULE-INSTALLED %s\\n' \"$installed\"\r")
            installed = c.expect(r"(?m)^S24-MODULE-INSTALLED ([0-9a-f]{64})\r?\n", 120)
            if installed.group(1).decode() != expected:
                raise RuntimeError("installed orbis.ko SHA-256 differs from the built module")
            c.expect(r"root@[^ ]+:~ # ", 120)
            c.send("poweroff\r")
            c.expect(r"Uptime|Powering off|halted", 300)
            c.wait_exit(120)
        finally:
            c.quit()
    return overlay


def result_sections(text, *, decode_trace=True):
    """Decode the lossless trace transport; retain old plaintext runs too."""
    parts = re.split(r"^=== ([\w-]+) ===$", text, flags=re.M)
    sections = {name: body.lstrip("\n") for name, body in zip(parts[1::2], parts[2::2])}
    if decode_trace and "trace_gzip_base64" in sections:
        encoded = sections.pop("trace_gzip_base64")
        try:
            raw = base64.b64decode("".join(encoded.split()), validate=True)
            if not raw:
                raise ValueError("empty compressed trace")
            trace = gzip.decompress(raw).decode("utf-8", "replace")
        except (ValueError, OSError, EOFError, zlib.error) as error:
            raise ValueError("invalid compressed trace export") from error
        sections["trace"] = trace + sections.pop("trace_stderr", "")
    return sections


def guest_status(exit_code, transcript, *, observer_required=False):
    """Success requires bounded cleanup and an intact DTrace observation."""
    if exit_code:
        return f"guest script failed with exit {exit_code}; see setup.txt and results.log"
    cleanup = transcript.rsplit("=== teardown ===\n", 1)[-1] if "=== teardown ===\n" in transcript else ""
    if not re.search(r"^teardown-left=0$", cleanup, re.M) or not re.search(
            r"^teardown-status=0$", cleanup, re.M):
        return "guest teardown incomplete; see teardown.txt and results.log"
    # Inspect observer stderr only: firmware text can mention unrelated errors,
    # and normal buffer-size notices do not invalidate the measurement.
    sections = result_sections(transcript, decode_trace=False)
    if observer_required or "observer" in sections:
        observation = sections.get("observer", "")
        if (not re.search(r"^observer-worker-status=0 phase=complete$", observation, re.M) or
                "S24-OBSERVER-EXPORT-END\n" not in observation or re.search(
                    r"^dtrace:.*\b(?:drops?|error|fault|aborted|failed)\b", observation, re.M | re.I)):
            return "additional observer incomplete; see observer.txt and results.log"
    diagnostics = sections.get("trace_stderr", "")
    if re.search(r"^dtrace:.*\b(?:drops?|error|fault|aborted|failed)\b",
                 diagnostics, re.M | re.I):
        return "DTrace observation incomplete; see trace.txt and results.log"
    return "ok"


class NoDrawBackend:
    """Per-run vhost connection and shared RAM; never touches the base image."""
    def __init__(self, directory, executable, memory, frames=None, frame_interval_ms=None, window=False, draws=False, capture_draw_class=None, capture_after_submit=None, capture_window=None, capture_window_bytes=None):
        self.directory, self.executable, self.memory = Path(directory), Path(executable), memory
        self.frames, self.frame_interval_ms, self.window = frames, frame_interval_ms, window
        self.draws = draws
        self.capture_draw_class = capture_draw_class
        self.capture_after_submit = capture_after_submit
        self.capture_window = capture_window
        self.capture_window_bytes = capture_window_bytes
        self.process = None
        self.pair = None
        self.log = None

    def __enter__(self):
        ram = self.directory / "opgpu-ram"
        if any("," in str(v) for v in (ram, self.memory)):
            raise ValueError("opgpu shared RAM path and MEM cannot contain commas")
        try:
            self.log = (self.directory / "opgpu-backend.log").open("wb")
            self.pair = socket.socketpair()
            command = [str(self.executable), "vhost", "--draws" if self.draws else "--no-draw", "--fd", str(self.pair[0].fileno()),
                       "--capture", str(self.directory / "opgpu-ibs")]
            if self.capture_draw_class:
                command.extend(["--capture-draw-class", self.capture_draw_class])
            if self.capture_after_submit is not None:
                command.extend(["--capture-after-submit", str(self.capture_after_submit)])
            if self.capture_window is not None:
                command.extend(["--capture-window", self.capture_window])
            if self.capture_window_bytes is not None:
                command.extend(["--capture-window-bytes", str(self.capture_window_bytes)])
            if self.frames:
                command.extend(["--frames", str(Path(self.frames).resolve())])
            if self.frame_interval_ms is not None:
                command.extend(["--frame-interval-ms", str(self.frame_interval_ms)])
            if self.window:
                command.append("--window")
            self.process = subprocess.Popen(command, stdout=self.log, stderr=subprocess.STDOUT,
                                            pass_fds=(self.pair[0].fileno(),))
            self.pair[0].close()
            if self.process.poll() is not None:
                raise RuntimeError("opgpu backend exited before QEMU startup; see opgpu-backend.log")
            self.args = ["-object", f"memory-backend-file,id=opgpu_ram,size={self.memory},mem-path={ram},share=on",
                         "-machine", "memory-backend=opgpu_ram", "-chardev",
                         f"socket,id=opgpu_vhost,fd={self.pair[1].fileno()}", "-device",
                         "vhost-user-test-device-pci,chardev=opgpu_vhost,virtio-id=6,num_vqs=1,config_size=8"]
            (self.directory / "opgpu-launch.json").write_text(json.dumps(dict(
                backend=command, qemu_args=self.args, clock="27000000 Hz, offset=1",
                display="60000/1001 Hz, asynchronous scanout" if self.frames or self.window else "60000/1001 Hz, sink disabled", module_sha256=hashlib.sha256(
                    (self.directory / "iso/opgpu.ko").read_bytes()).hexdigest()), indent=2) + "\n")
            return self
        except BaseException:
            self.__exit__(None, None, None)
            raise

    @property
    def pass_fds(self):
        return (self.pair[1].fileno(),)

    def __exit__(self, *_):
        if self.process is not None:
            if self.process.poll() is None:
                self.process.terminate()
            try:
                self.process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait(timeout=10)
        if self.pair:
            for endpoint in self.pair:
                endpoint.close()
        if self.log:
            self.log.close()
        (self.directory / "opgpu-ram").unlink(missing_ok=True)


def nodraw_config(a):
    draws = getattr(a, "opgpu_draws", False)
    if draws and getattr(a, "opgpu_no_draw", False):
        raise ValueError("choose --opgpu-draws or --opgpu-no-draw")
    enabled = draws or getattr(a, "opgpu_no_draw", False)
    if not enabled:
        if any(getattr(a, name, None) for name in ("opgpu_module", "opgpu_backend", "opgpu_frames", "opgpu_window", "opgpu_capture_draw_class", "opgpu_capture_admission_tails", "opgpu_capture_window")) or getattr(a, "opgpu_capture_window_bytes", None) is not None or getattr(a, "opgpu_frame_interval_ms", None) is not None or getattr(a, "opgpu_capture_after_submit", None) is not None:
            raise ValueError("--opgpu-module/--opgpu-backend/--opgpu-frames/--opgpu-window require --opgpu-no-draw or --opgpu-draws")
        return False
    if getattr(a, "opgpu_capture_after_submit", None) is not None and a.opgpu_capture_after_submit < 0:
        raise ValueError("--opgpu-capture-after-submit must be nonnegative")
    capture_window = getattr(a, "opgpu_capture_window", None)
    if capture_window is not None:
        match = re.fullmatch(r"([0-9]+):([0-9]+)", capture_window)
        if not match or not 1 <= int(match[2]) <= 64 or int(match[1]) + int(match[2]) >= 2**64:
            raise ValueError("--opgpu-capture-window requires START:COUNT, COUNT 1..64, without ID overflow")
        if not draws:
            raise ValueError("--opgpu-capture-window requires --opgpu-draws")
    budget = getattr(a, "opgpu_capture_window_bytes", None)
    if budget is not None and (budget <= 0 or capture_window is None):
        raise ValueError("--opgpu-capture-window-bytes requires a window and positive byte budget")
    interval = getattr(a, "opgpu_frame_interval_ms", None)
    if interval is not None and interval <= 0:
        raise ValueError("--opgpu-frame-interval-ms must be positive")
    if interval is not None and not (getattr(a, "opgpu_frames", None) or getattr(a, "opgpu_window", False)):
        raise ValueError("--opgpu-frame-interval-ms requires --opgpu-frames or --opgpu-window")
    module = getattr(a, "opgpu_module", None)
    if module is None or not Path(module).is_file():
        raise ValueError("--opgpu-no-draw/--opgpu-draws requires --opgpu-module pointing to the built opgpu.ko")
    backend = getattr(a, "opgpu_backend", None) or Path(REPO, "graphics/runtime/target/release/opgpu")
    if not Path(backend).is_file() or not os.access(backend, os.X_OK):
        raise ValueError(f"build the opgpu backend first: {backend}")
    return True


def run(a):
    no_draw = nodraw_config(a)
    mode, prog, launch_paths = launch_config(a)
    pad_steps = pad_config(a)
    observer = observer_config(a)
    native_pad = getattr(a, 'pad_native_trace', False)
    fw = Path(a.firmware).expanduser()
    img = Path(getattr(a, "image", None) or Path(a.out, "image", "openprospero.qcow2"))
    if not img.exists():
        raise SystemExit(f"syscore_explore: no {img}; run the image step first")
    d = Path(a.out, "runs", a.label)
    shutil.rmtree(d, ignore_errors=True)
    iso_dir = d / "iso"
    iso_dir.mkdir(parents=True)
    shutil.copy2(os.path.join(HERE, "syscore_guest.sh"), iso_dir / "guest.sh")
    shutil.copy2(os.path.join(HERE, "syscore_stacks.sh"), iso_dir / "stacks.sh")
    observer_conf = stage_observer(observer, iso_dir)
    if observer:
        (d / "observer-plan.json").write_text(json.dumps(dict(
            source=str(observer["path"]), sha256=hashlib.sha256(observer["data"]).hexdigest(),
            at_uptime_seconds=observer["at"], target=observer["target"],
            duration_seconds=observer["duration"]), indent=2) + "\n")
    if native_pad:
        pad_native_trace.write(iso_dir, fw)
        shutil.copy2(Path(HERE, 'pad_native_guest.sh'), iso_dir / 'pad-native-guest.sh')
        binp = build.llvm_bin()
        cc, lld = str(Path(binp, 'clang')), str(Path(binp, 'ld.lld'))
        build.build_native(cc, lld, 'pad-native-register',
                           [str(Path(HERE, 'images', name)) for name in
                            ('native_crt.S', 'pad_native_register.c')], str(iso_dir))
    if pad_steps:
        shutil.copy2(a.pad_module, iso_dir / "s24_pad_test.ko")
        (iso_dir / "pad-script.sh").write_text(pad_script.guest_script(pad_steps))
        (iso_dir / "pad-script-trace.d").write_text(pad_script.trace_script())
        (d / "pad-script-plan.json").write_text(json.dumps(pad_steps, indent=2) + "\n")
    shutil.copy2(os.path.join(REPO, "tools/build/retail-storage-guest.sh"), iso_dir / "retail-storage.sh")
    shutil.copy2(os.path.join(REPO, "tools/build/orbis-identity.sh"), iso_dir / "identity.sh")
    if a.module:
        shutil.copy2(a.module, iso_dir / "orbis.ko")
        shutil.copy2(os.path.join(REPO, "config/devfs.orbis.rules"), iso_dir / "devfs.rules")
    if no_draw:
        shutil.copy2(a.opgpu_module, iso_dir / "opgpu.ko")
    evf_names = getattr(a, "evf_name", None) or evf_trace.DEFAULT_NAMES
    evf_all_ops = getattr(a, "evf_all_ops", False)
    syscore_trace.write_fragments(iso_dir, evf_names, evf_all_ops,
                                 snapshot=getattr(a, "exec_snapshot", False),
                                 admission_tails=getattr(a, "opgpu_capture_admission_tails", False),
                                 native_controls=native_pad)
    # Root firmware programs were absent from older image staging. Carry
    # the original supervisor and AV service on the private read-only ISO too.
    fw = Path(a.firmware).expanduser()
    try:
        pre_files = stage_launch_files(fw, iso_dir, launch_paths, required=mode == "mini")
    except ValueError as error:
        raise SystemExit(f"syscore_explore: {error}") from error
    (iso_dir / "s24.conf").write_text(
        f"LAUNCH={mode}\nPROG={shlex.quote(prog)}\nWAIT={a.wait}\nWORKAROUNDS='{' '.join(a.workaround)}'\n"
        f"PRE='{' '.join(getattr(a, 'pre', []))}'\nNP_SNAPSHOT={int(getattr(a, 'np_snapshot', False))}\n")
    with (iso_dir / "s24.conf").open("a") as config:
        config.write(f"PRE_FILES='{' '.join(pre_files)}'\n")
        config.write(f"EVF_NAMES={shlex.quote(','.join(evf_names))}\n"
                     f"EVF_ALL_OPS={int(evf_all_ops)}\n")
        if no_draw:
            config.write("OPGPU_NO_DRAW=1\n")
        config.write(f"GNM_PAYLOAD={int(getattr(a, 'gnm_payload', True))}\n")
        config.write(f"PAD_SCRIPT={int(bool(pad_steps))}\n")
        config.write(f"PAD_NATIVE_TRACE={int(native_pad)}\n")
        config.write(observer_conf)
    iso = d / "guest.iso"
    subprocess.run(["hdiutil", "makehybrid", "-quiet", "-iso", "-o", str(iso), str(iso_dir)],
                   check=True)
    storage = []
    if mode == "mini":
        storage = retail_drives(getattr(a, "retail_dir", None) or Path(a.out, "image", "retail"))
    wait_free("boot")
    if a.module:
        img = prepare_module(img, iso, d, a.module, devfs_rules=True)
    results = d / "results.log"
    env = dict(os.environ, RESULTS=str(results), IMAGE=str(img), PERSIST="0")
    # CPUID leaf 1 as measured on retail 11.00 (tests/experiments/t2_cpuid.expected: eax 0x00710f31,
    # family 22, model 19, stepping 1); libSceVencCore's SoC check reads it (op-mol.30).
    env.setdefault("CPU", RETAIL_CPU)
    manager = NoDrawBackend(d, getattr(a, "opgpu_backend", None) or Path(
        REPO, "graphics/runtime/target/release/opgpu"), env.get("MEM", "4G"),
        frames=getattr(a, "opgpu_frames", None),
        frame_interval_ms=getattr(a, "opgpu_frame_interval_ms", None),
        window=getattr(a, "opgpu_window", False), draws=getattr(a, "opgpu_draws", False),
        capture_draw_class=getattr(a, "opgpu_capture_draw_class", None),
        capture_after_submit=getattr(a, "opgpu_capture_after_submit", None),
        capture_window=getattr(a, "opgpu_capture_window", None),
        capture_window_bytes=getattr(a, "opgpu_capture_window_bytes", None)) if no_draw else nullcontext()
    with manager as backend, open(d / "console.log", "wb") as log:
        extras, kwargs = [], {}
        if backend:
            env["QEMU_VHOST"] = "1"
            extras, kwargs = backend.args, dict(pass_fds=backend.pass_fds)
        command = [os.path.join(REPO, "tools", "qemu", "run.sh"), *iso_args(iso), *storage, *extras]
        if backend:
            metadata = d / "opgpu-launch.json"
            record = json.loads(metadata.read_text())
            record.update(launcher=command, QEMU_VHOST=env["QEMU_VHOST"],
                          qemu=env.get("QEMU") or str(Path(env.get("QEMU_PREFIX", str(
                              Path.home() / "src/orbkit-dev/qemu-vhost")), "bin/qemu-system-x86_64")),
                          cpu=env["CPU"], memory=env.get("MEM", "4G"), smp=env.get("SMP", "8"))
            metadata.write_text(json.dumps(record, indent=2) + "\n")
        c = Console(command, log, env=env, **kwargs)
        try:
            ch = Channel(str(results), c)
        except BaseException:
            c.quit()
            raise
        status = "ok"
        try:
            c.expect(r"login: ", 900)
            c.send("root\r")
            c.expect(r"root@[^ ]+:~ # ", 120)
            c.send(ISO_MOUNT + " && sh /mnt/guest.sh > /dev/cuau1 2>&1;"
                   " echo S24-GUEST-EXIT=$?\r")
            deadline = time.monotonic() + a.wait + 900
            if observer:
                receive_observer(ch, d, deadline)
            exited = c.expect(r"S24-GUEST-EXIT=(\d+)", max(0, deadline - time.monotonic()))
            ch.expect(r"=== end ===", 60)
            status = guest_status(int(exited.group(1)), ch.buf.decode("utf-8", "replace").replace("\r", ""),
                                  observer_required=bool(observer))
            if backend and backend.process.poll() is not None:
                status = "opgpu backend exited during observation; see opgpu-backend.log"
            c.send("poweroff\r")
            c.expect(r"Uptime|Powering off|halted", 300)
            c.wait_exit(120)
        except (TimeoutError, EOFError, RuntimeError, OSError) as e:
            status = f"{e!r} after {c.elapsed():.1f}s"
        finally:
            c.quit()
            ch._read()
            ch.close()
            log.close()
    text = ch.buf.decode("utf-8", "replace").replace("\r", "")
    try:
        sections = result_sections(text)
    except ValueError as error:
        status = str(error) + "; see results.log"
        sections = result_sections(text, decode_trace=False)
    for name, body in sections.items():
        (d / f"{name}.txt").write_text(body)
    trace = sections.get("trace", "")
    (d / "gpu-ipc-summary.json").write_text(json.dumps(gpu_ipc_trace.summarize(
        trace), indent=2) + "\n")
    pad_summary = pad_trace.summarize(trace)
    if native_pad:
        native_summary = pad_native_trace.summarize(trace, trace)
        pad_summary['native'] = native_summary
        (d / 'pad-native-summary.json').write_text(json.dumps(native_summary, indent=2) + '\n')
        if (not native_summary['ready'] or not native_summary['ended'] or
                not native_summary['worker_complete'] or native_summary['diagnostics']):
            failure = 'native pad observation incomplete; see pad-native-summary.json and trace.txt'
            status = failure if status == 'ok' else status + '; ' + failure
    if pad_steps:
        pad_summary["script"] = pad_script.summarize(pad_steps, sections.get("pad-script", ""), trace)
        if not pad_summary["script"]["complete"] or any(
                step["status"] != "applied" for step in pad_summary["script"]["steps"]):
            failure = "pad script incomplete or failed; see pad-script.txt and pad-ipmi-summary.json"
            status = failure if status == "ok" else status + "; " + failure
    (d / "pad-ipmi-summary.json").write_text(json.dumps(pad_summary, indent=2) + "\n")
    gpu_capture.write_artifacts(trace, d, REPO)
    (d / "status.txt").write_text(status + "\n")
    print(f"run {a.label}: {status}; results in {d}")
    return 0 if status == "ok" else 1


def main():
    global PRIVATE_LOCK
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--out", default=os.path.join(OBJ, "s24"))
    ap.add_argument("--private-lock", action="store_true",
                    help="file lock for private /tmp object directories; source remains read-only")
    sub = ap.add_subparsers(dest="cmd", required=True)
    i = sub.add_parser("image")
    i.add_argument("--kernel", action="store_true", help="build.sh kernel first")
    i.add_argument("--firmware", default=os.environ.get(
        "OP_PS4_FW", os.path.expanduser("~/src/orbkit-dev/obj/ps4fw-11.00/11.00")))
    i.add_argument("--size", default="8g")
    r = sub.add_parser("run")
    r.add_argument("--label", required=True)
    r.add_argument("--image", type=Path, help="explicit existing private disk image (raw or qcow2)")
    r.add_argument("--retail-dir", type=Path, help="ADR-015 provider directory (default: <out>/image/retail)")
    r.add_argument("--module", type=Path, help="boot a replacement orbis.ko using a private disk overlay")
    r.add_argument("--pad-script", help="S24 test-only SECONDS:attach,SECONDS:press:ps,SECONDS:release:ps,...; buttons: cross,circle,up,right,down,left,ps")
    r.add_argument("--pad-module", type=Path, help="test-only s24_pad_test.ko, required with --pad-script")
    r.add_argument("--pad-native-trace", action="store_true",
                   help="bounded pid-provider Pad/PSM/setup-page scalar probes; fingerprinted 11.00 ShellUI only")
    r.add_argument("--opgpu-capture-after-submit", type=int, help="start dependency selection at this submit ID; IB/fault observation is always active")
    r.add_argument("--opgpu-capture-window", help="full dependency snapshots for COUNT consecutive submits, starting with the first executed draw at/after START (e.g. 1200:12); requires --opgpu-draws")
    r.add_argument("--opgpu-capture-window-bytes", type=int, help="total full-snapshot byte budget for the window (default: 4294967296); exhaustion stops with a diagnostic")
    r.add_argument("--opgpu-capture-admission-tails", action="store_true", help="observe raw GC descriptor tables before graphics locking and CPU-readable IB tails at admission; bounded private diagnostics, no execution changes")
    r.add_argument("--opgpu-capture-draw-class", choices=["rectangles", "textures"], help="capture strips; textures adds first shader classes and up to eight distinct texture/target layout snapshots (including unsupported descriptors)")
    r.add_argument("--opgpu-draws", action="store_true", help="execute supported Vulkan draws; unsupported features are named refusals")
    r.add_argument("--opgpu-no-draw", action="store_true",
                   help="opt-in real vhost runtime, shared RAM, synthetic display; default S24 stays inert")
    r.add_argument("--opgpu-module", type=Path, help="built opgpu.ko (required with --opgpu-no-draw)")
    r.add_argument("--opgpu-backend", type=Path, help="opgpu executable (default: graphics/runtime/target/release/opgpu)")
    r.add_argument("--opgpu-frames", type=Path, help="write numbered PPM scanouts and metadata outside the repository")
    r.add_argument("--opgpu-frame-interval-ms", type=int, help="minimum milliseconds between samples per output (default: 1000 with files, 16 for window only)")
    r.add_argument("--opgpu-window", action="store_true", help="present scanout in a Vulkan/MoltenVK window on macOS")
    r.add_argument("--launch", choices=("mini", "direct"), default="mini",
                   help="original mini-syscore boot (default, ADR-015), or direct SysCore launch for comparison")
    r.add_argument("--prog", help="main program in --launch direct (default: SceSysCore)")
    r.add_argument("--firmware", default=os.environ.get(
        "OP_PS4_FW", os.path.expanduser("~/src/orbkit-dev/obj/ps4fw-11.00/11.00")))
    r.add_argument("--wait", type=int, default=60)
    r.add_argument("--observer", type=Path, help="additional authored DTrace script (at most 256 KiB); disabled by default")
    r.add_argument("--observer-at", type=int, help="earliest activation at absolute guest DTrace monotonic uptime, seconds (0..86400)")
    r.add_argument("--observer-target", help="exact process basename in the Sony jail; oldest live match, initial thread; passed as PID/TID")
    r.add_argument("--observer-duration", type=int, help="capture timeout in seconds (1..600, default 90); also bounded by --wait")
    r.add_argument("--gnm-payload", action=argparse.BooleanOptionalAction, default=True,
                   help="bounded GnmCompositor Unix stream hex capture (default on; "
                        "--no-gnm-payload disables it; 64 bytes/op, 16 KiB/connection, "
                        "64 KiB total, 2048 operations; budgets split across CPUs)")
    def evf_name(value):
        try:
            return evf_trace.name_arg(value)
        except ValueError as error:
            raise argparse.ArgumentTypeError(str(error)) from error
    r.add_argument("--evf-name", action="append", type=evf_name,
                   help="trace exact EVF name (repeatable; * for all); defaults to "
                        + ', '.join(evf_trace.DEFAULT_NAMES))
    r.add_argument("--evf-all-ops", action="store_true",
                   help="include unchanged EVF sets/clears; waits/polls always included")
    def prelaunch(value):
        if (not re.fullmatch(r"/[A-Za-z0-9_./-]+:[0-9]+", value) or
                any(part in (".", "..") for part in value.rsplit(':', 1)[0].split('/')) or
                not 0 <= int(value.rsplit(':', 1)[1]) <= 30):
            raise argparse.ArgumentTypeError("use /absolute/own-or-firmware-path:seconds (0..30)")
        return value
    r.add_argument("--pre", action="append", default=[], type=prelaunch,
                   help="--launch direct only: start an original program before SysCore, with a bounded lead")
    r.add_argument("--exec-snapshot", action="store_true", help="record bounded exec argv/envp/auxv, fds and Sony identity")
    r.add_argument("--np-snapshot", action="store_true", help="read 11.00 ShellCore NP heap scalars at final snapshot")
    r.add_argument("--workaround", action="append", default=[],
                   help="a workaround name from syscore_guest.sh (repeatable)")
    a = ap.parse_args()
    if a.cmd == "run":
        try:
            launch_config(a)
            nodraw_config(a)
            pad_config(a)
            observer_config(a)
        except ValueError as error:
            ap.error(str(error))
    if a.private_lock:
        private = Path("/private/tmp").resolve()
        if not Path(OBJ).resolve().is_relative_to(private):
            ap.error("--private-lock requires MAKEOBJDIRPREFIX under /private/tmp")
        PRIVATE_LOCK = True
        os.makedirs(OBJ, exist_ok=True)
    os.makedirs(a.out, exist_ok=True)
    return image(a) if a.cmd == "image" else run(a)


if __name__ == "__main__":
    sys.exit(main())
