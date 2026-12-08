#!/usr/bin/env python3
"""S24: explore original SysCore 11.00 in the jail "sony"; mini boot is opt-in.

NOT part of the gate: tools/check.sh and tests/orbis/run.py never call it.
It requires at least eight guest CPUs before running Sony code, then records
how far the original firmware gets and what it hits
(docs/research/s24-syscore-blockers.md). Stdlib only.

  tests/orbis/syscore_explore.py image [--arch arm64] [--kernel]   stage/build the image
  tests/orbis/syscore_explore.py run --label r1 [--wait 60] [--workaround userdirs ...]
                                                    start SysCore once, collect
  tests/orbis/syscore_explore.py dev up <run options>  wait for home, keep VM alive
  tests/orbis/syscore_explore.py dev deploy <app-dir> / logs / down
                                                    see tests/orbis/README.md
  tests/orbis/syscore_explore.py dev reload-kernel <orbis.ko>
                                                    clean restart; retain options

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
terminal.txt and deci.txt contain the separate jail-owned nmdm drain logs. The boot reads
the image through its private snapshot/overlays. Ordinary runs wait for the image
lock before boot without holding it; private runs skip that wait. Only dev workers
hold it through module preparation, observation and shutdown. The script starts the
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
memory-xlate.json records translated-process allocation snapshots and observed
maxima from XI reports; the run prints a compact table alongside its status.
These categories do not sum to RSS; the procstat memory sampler is unchanged.
pad-ipmi-summary.json aggregates bounded HID/Mbus and IPMI metadata from the
exact Sony jail: successful and failed open/ioctl/read, actual copy extents,
caller PCs, and request sequence/endpoint/method/result correlation. No pad or
Mbus payloads, device/user IDs or arbitrary endpoint names are copied by this
extension. Its raw trace and the existing klog observers remain private.
--pad-script with --pad-module adds a test-only native producer bound to the
existing exact sony prison. Steps use absolute monotonic deadlines from the
main Sony launch and are recorded in pad-script.txt and the summary's script.
--pad-script-scale stretches those offsets; --pad-script-max-seconds explicitly
raises the default 600-second script budget. --wait must cover the scaled plan.
--observer FILE --observer-at SECONDS --observer-target NAME adds one bounded
DTrace capture at absolute guest monotonic uptime. The first live exact-name
process in the Sony jail and its initial thread are passed as $1/$2. Output
and diagnostics reach observer.txt before final snapshots and bulk log export.
--launch-title TITLE_ID --launch-at SECONDS adds the ADR-014 development
requester at absolute guest monotonic uptime. Supply --lnc-kick eboot.bin (or
OP_LNC_KICK); only that helper is jexec'd in sony. The target must be installed
under system_ex/app or user/app (including --title-app); original LNC launches
it. Output and process status are saved in lnc_kick.txt / lnc-kick-status.json.
This does not establish the home-tile/pad step of T3 acceptance.

--title-app DIR (repeatable, mini only) stages eboot.bin, sce_module files and
sce_sys/{param.sfo,icon0.png}; TITLE_ID is parsed from the SFO. Prison0 copies
them to /app/<TITLE_ID> on the system_ex provider (da0x5.crypt), mounted UFS
read-write in prison0 only for the copy, then unmounted before mini mounts it
read-only through the exfatfs alias. Existing IDs are refused, including firmware
apps. Original ShellCore owns registration. Runs export app.db and an optional
journal plus complete system-ex-app.txt, user-app.txt, user-appmeta.txt and mms.txt
listings after Sony processes stop.
--save-baseline DIR retains all writable retail providers as standalone qcow2
images after a successful run and clean shutdown. DIR must not exist. The
default required literal in terminal.txt is 'LoadSync : TopMenu : LayerScene'
(observed in r97/r98-nodraw); --baseline-marker TEXT overrides it. This records
ShellUI's home scene load, not a visual or login acceptance assertion.
--baseline DIR uses private per-run qcow2 overlays of those images, preserving
the baseline's openpsid. The manifest records source run, image source.txt,
firmware path, UTC date and marker. No offline filesystem edits are performed.
--title-app with --baseline is allowed only when the baseline excludes system_ex.
It stays a disposable snapshot, so supply --title-app on every run, including
after --save-baseline. Staging a new title on a post-setup baseline does not
register it: the scan belongs to the original DbRecovery/AppDb update flow,
not an unconditional boot rescan. Seed its registration before saving the
baseline or run the original recovery/update flow (READ offsets and metadata
conditions: docs/research/s28-budget.md). No database rows are fabricated.
Without these options providers retain their existing disposable snapshots.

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
import struct
import tempfile
from datetime import datetime, timezone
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
import memory_xlate  # noqa: E402
import time_xlate  # noqa: E402
import vm_clock  # noqa: E402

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
    # kill(pid, 0) and lstart both succeed for an unreaped zombie. In particular,
    # down must not wait for a worker to reap QEMU while holding shutdown.lock.
    status = subprocess.run(['ps', '-o', 'lstart=,stat=', '-p', pid], capture_output=True,
                            text=True, env=dict(os.environ, LC_ALL='C')).stdout.strip().rsplit(None, 1)
    return len(status) == 2 and status[0].strip() == start and not status[1].startswith('Z')


def dev_lock_marker(owner):
    return Path(LOCK + '.dev-' + hashlib.sha256(owner.encode()).hexdigest()[:16])


def recover_known_dev_lock(out):
    """Recognize an older dev worker's unmarked lock through its private state."""
    if PRIVATE_LOCK:
        return
    try:
        state = json.loads(Path(out, 'dev/state.json').read_text())
        owner = os.readlink(LOCK)
    except (OSError, ValueError):
        return
    if state.get('owner') == owner and not owner_alive(owner):
        try:
            if os.readlink(LOCK) == owner:
                os.unlink(LOCK)
                dev_lock_marker(owner).unlink(missing_ok=True)
                print(f'syscore_explore: recovered stale dev lock ({owner})', flush=True)
        except FileNotFoundError:
            pass  # Another driver recovered or released it.


def wait_free(what):
    """Wait while a live owner holds the image lock; stop on a stale one.

    Only the lock is checked. tools/check.sh holds it for its whole run, so no process list is
    searched (pgrep -f would also match an editor or a pager that has check.sh open). A stale
    unmarked gate lock (dead owner, or a reused pid) is not taken over: like tools/check.sh,
    the driver names it and stops. Marked stale dev locks are recovered automatically.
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
            marker = dev_lock_marker(owner)
            try:
                if marker.exists() and marker.read_text() == owner:
                    if os.readlink(LOCK) != owner:
                        continue
                    os.unlink(LOCK)
                    marker.unlink(missing_ok=True)
                    print(f'syscore_explore: recovered stale dev lock ({owner})', flush=True)
                    continue
            except FileNotFoundError:
                continue
            raise SystemExit(f"syscore_explore: stale lock {LOCK} ({owner} is gone); remove it "
                             f"by hand (and {LOCK}.step) if no VM run uses {OBJ}/image")
        if time.monotonic() - t0 > 4 * 3600:
            raise SystemExit(f"syscore_explore: {LOCK} stayed held by {owner} for 4 h")
        print(f"syscore_explore: {what}: waiting for {LOCK} (held by {owner})", flush=True)
        time.sleep(30)


class Lock:
    """$MAKEOBJDIRPREFIX/image.lock, owned by this process, as tools/check.sh takes it."""
    def __init__(self, *, dev=False):
        self.dev = dev

    def __enter__(self):
        if PRIVATE_LOCK:
            self.private = open(os.path.join(OBJ, "image.flock"), "a+")
            try:
                fcntl.flock(self.private, fcntl.LOCK_EX)
            except BaseException:
                self.private.close()
                raise
            return self
        me = f"{os.getpid()} {lstart(os.getpid())}"
        self.me = me
        self.marker = dev_lock_marker(me) if self.dev else None
        try:
            while True:
                wait_free("lock")
                if self.marker:
                    self.marker.write_text(me)  # Before the link: a killed owner is recoverable.
                try:
                    os.symlink(me, LOCK)
                    return self
                except FileExistsError:
                    time.sleep(0.1)
        except BaseException:
            self.__exit__()
            raise

    def __exit__(self, *exc):
        if PRIVATE_LOCK:
            self.private.close()
            return
        try:
            if os.readlink(LOCK) == self.me:
                os.unlink(LOCK)
        except FileNotFoundError:
            pass
        if self.marker:
            self.marker.unlink(missing_ok=True)


def image(a):
    if getattr(a, 'arch', 'amd64') == 'arm64':
        return arm64_image(a)
    fw = Path(a.firmware).expanduser()
    extra = Path(a.out, "extra")
    shutil.rmtree(extra, ignore_errors=True)
    for sub in ("system", "system_ex", "preinst"):
        if not (fw / sub).is_dir():
            raise SystemExit(f"syscore_explore: no {fw / sub}")
        _link_tree(fw / sub, extra / sub)
    for name in ("mini-syscore.elf", "SceSysAvControl.elf"):
        shutil.copy2(fw / name, extra / name)
    # ADR-017: the VM trophy library is part of the image (resolved at mountroot).
    vmlib = Path(a.out, "vmlib")
    shutil.rmtree(vmlib, ignore_errors=True)
    subprocess.run([sys.executable, os.path.join(REPO, "tests", "orbis", "build.py"),
                    "--vmlib-only", "--out", str(vmlib)], check=True, stdout=subprocess.DEVNULL)
    shutil.copytree(vmlib / "extra" / "usr", extra / "usr")
    with Lock():
        if a.kernel or getattr(a, 'build_all', False):
            with open(Path(a.out, "build.log"), "w") as f:
                subprocess.run([os.path.join(REPO, "tools", "build", "build.sh"),
                                "all" if getattr(a, 'build_all', False) else "kernel"],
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


def arm64_image(a):
    """A1's private source snapshot and build recipe; no generated source edits."""
    sys.path.insert(0, str(Path(REPO, 'tools/s32')))
    from a1_hvf import snapshot
    out = Path(a.out).resolve()
    fw = Path(a.firmware).expanduser().resolve()
    source, extra = out / 'source', out / 'extra'
    # Never use an output tree inside a snapshot input directory.
    if out.is_relative_to(Path(REPO).resolve()):
        raise ValueError('--arch arm64 image requires --out outside the repository')
    for sub in ('system', 'system_ex', 'preinst'):
        if not (fw / sub).is_dir():
            raise ValueError(f'missing firmware tree: {fw / sub}')
    for directory in (source, extra):
        shutil.rmtree(directory, ignore_errors=True)
    snapshot(Path(REPO), source)
    # Private copies, as in the A1 boot probe; never mutate firmware hardlinks.
    for sub in ('system', 'system_ex', 'preinst'):
        shutil.copytree(fw / sub, extra / sub)
    for name in ('mini-syscore.elf', 'SceSysAvControl.elf'):
        shutil.copy2(fw / name, extra / name)
    env = dict(os.environ, IMAGE_EXTRA=str(extra), IMAGE_SIZE=a.size,
               RETAIL_FIRMWARE=str(fw), JOBS=os.environ.get('JOBS', '4'),
               LOCAL_MODULES='orbis systrace_orbis opgpu s24_pad_test')
    env.pop('MEM', None)
    with Lock():
        subprocess.run(['sh', str(source / 'tools/s32/arm64-build.sh'), str(source), str(out)],
                       env=env, check=True)
        runtime = extra / 'root/orbis/orbis-xlate'
        runtime.parent.mkdir(parents=True)
        shutil.copy2(out / 'orbis-xlate', runtime)
        runtime.chmod(0o755)
        vmlib = out / 'vmlib'
        shutil.rmtree(vmlib, ignore_errors=True)
        subprocess.run([sys.executable, str(source / 'tests/orbis/build.py'),
                        '--vmlib-only', '--out', str(vmlib)], env=env,
                       check=True, stdout=subprocess.DEVNULL)
        shutil.copytree(vmlib / 'extra/usr', extra / 'usr')
        with (out / 'mkimage.log').open('w') as log:
            subprocess.run([str(source / 'tools/build/mkimage.sh'), '--arch', 'arm64',
                            str(out / 'image')], env=env, check=True,
                           stdout=log, stderr=subprocess.STDOUT)
    (out / 'image/source.txt').write_text((source / '.op-source-commit').read_text())
    for module in ('opgpu', 's24_pad_test'):
        shutil.copy2(out / f'image/stage/boot/kernel/{module}.ko', out / f'{module}.ko')
    (out / 'image/arch.txt').write_text('arm64\n')
    print(f'image: {out}/image (arm64; source {(out / "image/source.txt").read_text().strip()})')


# Serial queue example (private output, warm arm64 world; VM budget 14 minutes):
# A1_ACCEL=hvf python3 tests/orbis/syscore_explore.py --out /private/tmp/s32-m8a image --arch arm64
# A1_ACCEL=hvf python3 tests/orbis/syscore_explore.py --out /private/tmp/s32-m8a run --arch arm64 --label direct-r1 --wait 180
# Add --launch mini for the original supervisor. Direct needs no workarounds:
# S24 r9/r14 and S27 use the implemented kernel contracts, not kernelsys/userdirs.


# Keep the oracle feature set; only leaf 1's identity differs for the retail SoC check.
RETAIL_CPU = (Path(REPO, "tools/qemu/amd64-cpu.txt").read_text().strip()
              + ",family=22,model=19,stepping=1")
SECTIONS = ("setup", "final", "stdout", "terminal", "deci", "klog", "trace", "cores", "files", "stacks", "teardown", "pad-script", "pad-native", "observer", "user-app", "user-appmeta", "mms", "lnc_kick")


def launch_requester_config(a):
    """ADR-014 development requester; the installed target is checked in the guest."""
    title = getattr(a, 'launch_title', None)
    at = getattr(a, 'launch_at', None)
    path = getattr(a, 'lnc_kick', None)
    if title is None:
        if at is not None:
            raise ValueError('--launch-at requires --launch-title')
        return None
    if not re.fullmatch(r'[A-Z]{4}[0-9]{5}', title):
        raise ValueError('--launch-title must match AAAA12345')
    if getattr(a, 'launch', 'mini') != 'mini':
        raise ValueError('--launch-title requires --launch mini')
    if at is None or not 0 <= at <= 86400:
        raise ValueError('--launch-title requires --launch-at in 0..86400 seconds of guest uptime')
    if not path:
        raise ValueError('--launch-title requires --lnc-kick eboot.bin (or OP_LNC_KICK)')
    path = Path(path).expanduser().resolve()
    if not path.is_file():
        raise ValueError(f'--lnc-kick must name a regular fake SELF: {path}')
    with path.open('rb') as source:
        data = source.read(16 * 1024 * 1024 + 1)
    if not data.startswith(bytes.fromhex('4f153d1d')) or len(data) > 16 * 1024 * 1024:
        raise ValueError('--lnc-kick must be a fake SELF, at most 16 MiB')
    return dict(title=title, at=at, path=path, data=data)


def make_guest_iso(iso_dir, iso):
    # cd9660 folds plain ISO9660 names to lower case. Joliet retains the
    # package's exact PRX names when prison0 copies them onto case-sensitive UFS.
    if sys.platform == "darwin":
        subprocess.run(["hdiutil", "makehybrid", "-quiet", "-iso", "-joliet",
                        "-o", str(iso), str(iso_dir)], check=True)
    else:
        # Linux runner hosts (KVM): the same ISO9660 + Joliet image via xorriso.
        subprocess.run(["xorriso", "-as", "mkisofs", "-quiet", "-J", "-joliet-long",
                        "-o", str(iso), str(iso_dir)], check=True)


def stage_launch_requester(config, iso_dir):
    if config is None:
        return ''
    destination = iso_dir / 'lnc_kick'
    destination.mkdir()
    (destination / 'eboot.bin').write_bytes(config['data'])
    (destination / 'title_id').write_text(config['title'] + '\n')
    return f"LAUNCH_TITLE={config['title']}\nLAUNCH_AT={config['at']}\n"


def launch_requester_result(section):
    exits = re.findall(r'^lnc-kick-exit-status=(\d+)$', section, re.M)
    return dict(exit_status=int(exits[0]) if len(exits) == 1 else None,
                complete=bool(re.search(r'^lnc-kick-worker-status=0 phase=complete$', section, re.M)))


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
    module = getattr(a, "pad_module", None)
    script = getattr(a, 'pad_script', None)
    login = getattr(a, 'pad_login', False)
    if login and script is not None:
        raise ValueError('--pad-login and --pad-script are mutually exclusive')
    if getattr(a, 'dev_cmd', None) == 'up' and module and script is None:
        login = True
    scale = getattr(a, 'pad_script_scale', 1)
    max_seconds = getattr(a, 'pad_script_max_seconds', pad_script.MAX_DURATION_SECONDS)
    timed = pad_script.parse(script, a.wait, scale=scale, max_seconds=max_seconds)
    # Translated ShellUI on arm64 reports heartbeat gaps beyond the amd64
    # 16 s guard while it keeps rendering; allow two minutes there.
    heartbeat_ms = 120000 if getattr(a, 'arch', 'amd64') == 'arm64' else 16000
    steps = pad_script.login_plan(a.wait, heartbeat_lost_ms=heartbeat_ms) if login else timed
    if bool(steps) != bool(module) or (module and not Path(module).is_file()):
        raise ValueError('--pad-script/--pad-login requires --pad-module pointing to s24_pad_test.ko (and vice versa)')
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


def sfo_title_id(path):
    """Read the PSF index/key/data tables, never the pkg-stage directory name."""
    if not path.is_file() or path.is_symlink():
        raise ValueError(f"--title-app requires a regular sce_sys/param.sfo: {path}")
    data = path.read_bytes()
    if len(data) < 20:
        raise ValueError(f"invalid param.sfo header: {path}")
    magic, version, keys, values, count = struct.unpack_from('<4s4I', data)
    if (magic != b'\0PSF' or version != 0x101 or
            not 20 + count * 16 <= keys <= values <= len(data)):
        raise ValueError(f"invalid param.sfo tables: {path}")
    titles = []
    for index in range(count):
        key, fmt, size, capacity, offset = struct.unpack_from('<HHIII', data, 20 + index * 16)
        start = keys + key
        end = data.find(b'\0', start, values)
        if (not keys <= start < values or end < 0 or size > capacity or
                values + offset + capacity > len(data)):
            raise ValueError(f"invalid param.sfo entry: {path}")
        if data[start:end] == b'TITLE_ID':
            value = data[values + offset:values + offset + size]
            if fmt != 0x204 or not re.fullmatch(rb'[A-Z]{4}[0-9]{5}\0', value):
                raise ValueError(f"invalid param.sfo TITLE_ID: {path}")
            titles.append(value[:-1].decode('ascii'))
    if len(titles) != 1:
        raise ValueError(f"param.sfo needs exactly one TITLE_ID: {path}")
    return titles[0]


def title_apps(paths):
    """Allow only the directory-install payload; reject links and special nodes."""
    titles = {}
    for directory in paths or []:
        root = Path(directory).expanduser().resolve()
        if (root / 'sce_sys').is_symlink():
            raise ValueError(f"--title-app sce_sys must not be a symlink: {root}")
        title = sfo_title_id(root / 'sce_sys/param.sfo')
        if title in titles:
            raise ValueError(f"duplicate --title-app TITLE_ID: {title}")
        selected = [root / name for name in ('eboot.bin', 'sce_sys/param.sfo', 'sce_sys/icon0.png')]
        # Directory installs must retain the title's SaveData keystone when
        # supplied. Title-specific verify.py owns whether it is required.
        keystone = root / 'sce_sys/keystone'
        if keystone.exists() or keystone.is_symlink():
            selected.append(keystone)
        for path in selected:
            if not path.is_file() or path.is_symlink():
                raise ValueError(f"--title-app requires a regular {path.relative_to(root)}: {path}")
        modules = root / 'sce_module'
        if modules.exists() or modules.is_symlink():
            if modules.is_symlink() or not modules.is_dir():
                raise ValueError(f"--title-app requires a regular sce_module directory: {modules}")
            for path in sorted(modules.rglob('*')):
                if path.is_symlink() or not (path.is_file() or path.is_dir()):
                    raise ValueError(f"--title-app contains a nonregular module: {path}")
                if path.is_file():
                    selected.append(path)
        titles[title] = (root, selected)
    return titles


def stage_title_apps(titles, iso_dir):
    for title, (root, files) in titles.items():
        for source in files:
            target = iso_dir / 'title-apps' / title / source.relative_to(root)
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, target)
    return ' '.join(titles)


RETAIL_NAMES = ("da0x4.crypt", "da0x5.crypt", "da0x0.crypt", "da0x1.crypt",
                "da0x9.crypt", "da0x13.crypt", "da0x14.crypt", "da0x12.crypt",
                "da0x8", "da0x15")
# Retain every potentially writable provider, including existence-only disks.
# In particular da0x9 owns RegMgr/settings and da0x13 owns account/home state;
# resuming just one cannot restore a usable post-setup session.
WRITABLE_NAMES = tuple(name for name in RETAIL_NAMES
                       if name not in ('da0x4.crypt', 'da0x5.crypt', 'da0x0.crypt'))
HOME_MARKER = 'LoadSync : TopMenu : LayerScene'


def storage_config(a):
    baseline = getattr(a, 'baseline', None)
    save = getattr(a, 'save_baseline', None)
    titles = getattr(a, 'title_app', None)
    marker = getattr(a, 'baseline_marker', None)
    if (baseline or save or titles) and getattr(a, 'launch', 'mini') != 'mini':
        raise ValueError('--title-app/--baseline/--save-baseline require --launch mini')
    if marker is not None and (not save or not marker.strip() or '\n' in marker or '\r' in marker):
        raise ValueError('--baseline-marker requires --save-baseline and a nonempty single-line literal')
    run_dir = Path(a.out, 'runs', a.label).resolve()
    for option, directory in (('--baseline', baseline), ('--save-baseline', save)):
        if directory is not None:
            path = Path(directory).expanduser().resolve()
            if path == run_dir or path.is_relative_to(run_dir) or run_dir.is_relative_to(path):
                raise ValueError(f'{option} must be separate from the source run directory')
            if option == '--save-baseline' and path.exists():
                raise ValueError(f'--save-baseline refuses existing destination: {path}')
    selected = title_apps(titles)
    if any(root == run_dir or root.is_relative_to(run_dir) for root, _ in selected.values()):
        raise ValueError('--title-app source must be outside the run directory (which is replaced)')
    return selected


def load_baseline(directory):
    directory = Path(directory).expanduser().resolve()
    manifest = json.loads((directory / 'manifest.json').read_text())
    if (isinstance(manifest, dict) and isinstance(manifest.get('providers'), dict) and
            'da0x5.crypt' in manifest['providers']):
        raise ValueError('baseline must not contain system_ex (da0x5.crypt); titles require a fresh snapshot')
    if (not isinstance(manifest, dict) or manifest.get('version') != 1 or not all(manifest.get(key) for key in
            ('source_run', 'image_source', 'firmware', 'date', 'marker')) or
            not isinstance(manifest.get('providers'), dict) or
            set(manifest['providers']) != set(WRITABLE_NAMES)):
        raise ValueError('invalid baseline manifest: expected all writable ADR-015 providers and provenance')
    paths = {}
    for name, record in manifest['providers'].items():
        path = directory / (name + '.qcow2')
        if (not isinstance(record, dict) or record.get('file') != path.name or
                type(record.get('bytes')) is not int or record['bytes'] <= 0 or
                path.is_symlink() or not path.is_file()):
            raise ValueError(f'invalid baseline provider: {name}')
        info = json.loads(subprocess.run(['qemu-img', 'info', '--output=json', str(path)],
                                        check=True, capture_output=True, text=True).stdout)
        if (info['format'] != 'qcow2' or info.get('backing-filename') or
                info['virtual-size'] != record['bytes']):
            raise ValueError(f'baseline must contain standalone qcow2 providers: {name}')
        paths[name] = (path, record['bytes'])
    return paths


def retail_drives(directory, *, overlays=None, baseline=None):
    """Explicit serials and per-run snapshots; never mutate clean base images."""
    if baseline is not None and overlays is None:
        raise ValueError('a baseline requires private writable overlays')
    if baseline is not None and set(baseline) != set(WRITABLE_NAMES):
        raise ValueError('baseline must contain only writable providers, excluding system_ex (da0x5.crypt)')
    directory = Path(directory).resolve()
    records = json.loads((directory / "manifest.json").read_text())
    if len(records) != len(RETAIL_NAMES) or {r["name"] for r in records} != set(RETAIL_NAMES):
        raise ValueError("retail manifest must contain exactly the ADR-015 providers")
    args = []
    for index, name in enumerate(RETAIL_NAMES):
        record = next(r for r in records if r["name"] == name)
        path = directory / (name + ".img")
        from_baseline = baseline is not None and name in WRITABLE_NAMES
        if (record["file"] != path.name or record["serial"] != "op-" + name or
                (not from_baseline and record["bytes"] != path.stat().st_size) or "," in str(path)):
            raise ValueError(f"invalid private retail provider: {name}")
        fmt, snapshot = 'raw', 'on'
        if overlays is not None and name in WRITABLE_NAMES:
            if from_baseline:
                path, size = baseline[name]
                if size != record['bytes']:
                    raise ValueError(f'baseline provider capacity differs from retail image: {name}')
                fmt = 'qcow2'
            backing = path
            path = Path(overlays).resolve() / (name + '.qcow2')
            if ',' in str(path) or ',' in str(backing):
                raise ValueError('retail provider paths must not contain commas')
            # qemu-img create can overwrite an existing image. Refuse before
            # invoking it, including aliases back into the saved baseline.
            if path.exists() or path.is_symlink():
                raise ValueError(f'private retail overlay already exists: {path}')
            path.parent.mkdir(parents=True, exist_ok=True)
            subprocess.run(['qemu-img', 'create', '-f', 'qcow2', '-F', fmt,
                            '-b', str(backing), str(path)], check=True, capture_output=True)
            fmt, snapshot = 'qcow2', 'off'  # Override run.sh's global -snapshot for these overlays only.
        # sceFsUfsMkfs trims scratch through native DIOCGDELETE before pwrite.
        discard = ",discard=unmap" if name == "da0x8" else ""
        args.extend(["-drive", f"file={path},format={fmt},if=none,id=retail{index},snapshot={snapshot}{discard}",
                     "-device", f"virtio-blk-pci,drive=retail{index},serial=op-{name}"])
    return args


def save_baseline(destination, run_dir, image, firmware, marker, *, status, shutdown):
    """Publish flattened providers only after successful observation and clean QEMU exit."""
    if status != 'ok' or not shutdown:
        raise ValueError('--save-baseline refused: run failed or clean guest shutdown was not observed')
    terminal = run_dir / 'terminal.txt'
    if not terminal.is_file() or not marker or marker not in terminal.read_text():
        raise ValueError(f'--save-baseline refused: marker {marker!r} not seen in terminal.txt')
    source = image.parent / 'source.txt'
    if not source.is_file() or not source.read_text().strip():
        raise ValueError(f'--save-baseline requires image provenance: {source}')
    destination = Path(destination).expanduser().resolve()
    if destination.exists():
        raise ValueError(f'--save-baseline refuses existing destination: {destination}')
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.s24-baseline-', dir=destination.parent) as tmp:
        stage = Path(tmp) / 'baseline'
        stage.mkdir()
        providers = {}
        for name in WRITABLE_NAMES:
            path = run_dir / 'retail-overlays' / (name + '.qcow2')
            target = stage / path.name
            subprocess.run(['qemu-img', 'convert', '-f', 'qcow2', '-O', 'qcow2',
                            str(path), str(target)], check=True, capture_output=True)
            info = json.loads(subprocess.run(['qemu-img', 'info', '--output=json', str(target)],
                                            check=True, capture_output=True, text=True).stdout)
            providers[name] = dict(file=target.name, bytes=info['virtual-size'])
        manifest = dict(version=1, source_run=str(run_dir.resolve()), image_source=source.read_text(),
                        firmware=str(Path(firmware).expanduser().resolve()),
                        date=datetime.now(timezone.utc).isoformat(), marker=marker, providers=providers)
        (stage / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
        stage.rename(destination)


def export_app_databases(sections, directory):
    for name, section in (('app.db', 'app_db_base64'), ('app.db-journal', 'app_db_journal_base64')):
        if section in sections:
            try:
                data = base64.b64decode(''.join(sections.pop(section).split()), validate=True)
            except ValueError as error:
                raise ValueError(f'invalid {name} export') from error
            (directory / name).write_bytes(data)


def iso_args(iso):
    return ["-drive", f"file={iso},format=raw,if=none,id=s24config,readonly=on",
            "-device", "virtio-blk-pci,drive=s24config,serial=op-s24-config"]


# The configuration disk can enumerate after explicit storage devices.
# Select by serial here too; never rely on /dev/vtbd1 for the ISO.
ISO_MOUNT = ('s24iso=; for disk in $(sysctl -n kern.disks); do '
             '[ "$(diskinfo -s /dev/$disk 2>/dev/null)" != op-s24-config ] || s24iso=/dev/$disk; '
             'done; [ -n "$s24iso" ] && mount -t cd9660 -o ro "$s24iso" /mnt')


def prepare_module(img, iso, d, module, *, devfs_rules=False, dev_directory=None):
    """Sony's loader requires boot preload: install only in a private overlay."""
    expected = hashlib.sha256(module.read_bytes()).hexdigest()
    overlay = d / "boot.qcow2"
    subprocess.run(["qemu-img", "create", "-f", "qcow2", "-F",
                    "qcow2" if img.suffix == ".qcow2" else "raw",
                    "-b", str(img.resolve()), str(overlay)], check=True)
    with (d / "prepare-console.log").open("wb") as log:
        c = Console([os.path.join(REPO, "tools", "qemu", "run.sh"),
                     *vm_clock.qemu_args(), *iso_args(iso)], log,
                    env=dict(os.environ, IMAGE=str(overlay), PERSIST="1"))
        try:
            if dev_directory:
                import syscore_dev
                syscore_dev.update_state(Path(dev_directory), phase='preparing-module',
                                         qemu_owner=f'{c.p.pid} {lstart(c.p.pid)}')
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
            if dev_directory and c.p.poll() is not None:
                syscore_dev.update_state(Path(dev_directory), phase='booting', qemu_owner='')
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


def guest_status(exit_code, transcript, *, observer_required=False, launch_required=False):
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
    if launch_required or 'lnc_kick' in sections:
        result = launch_requester_result(sections.get('lnc_kick', ''))
        if result['exit_status'] != 0 or not result['complete']:
            return 'development launch requester failed or incomplete; see lnc_kick.txt and results.log'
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


def memory_bytes(memory):
    """QEMU -m uses MiB for bare integers; backend-file sizes use bytes."""
    match = re.fullmatch(r'([0-9]+)([KMGT]?)', str(memory), re.I)
    if not match:
        raise ValueError('MEM must be a positive integer with optional K/M/G/T suffix')
    size = int(match[1]) * (1024 ** ('KMGT'.index(match[2].upper()) + 1)
                            if match[2] else 1024 ** 2)
    if size <= 0:
        raise ValueError('MEM must be positive')
    return size


class NoDrawBackend:
    """Per-run vhost connection and shared RAM; never touches the base image."""
    def __init__(self, directory, executable, memory, frames=None, frame_interval_ms=None, window=False, draws=False, capture_draw_class=None, capture_after_submit=None, capture_window=None, capture_window_bytes=None, capture=True, pad_input=None):
        self.inventory_enabled = False
        self.capture = capture
        self.pad_input = pad_input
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

    @staticmethod
    def ram_mode(dma_buf_capable=False):
        """macOS: POSIX shm guest RAM (chapter 09, S09). A shared file mapping makes the
        host write dirty guest pages back to disk; a 32 GiB guest on the private USB
        volume wrote 13 GiB in minutes and the Mac panicked in the storage stack
        (2026-11-10). OP_OPGPU_RAM=file keeps the sparse file for diagnosis. Linux defaults to
        a sealed memfd when the backend advertises dma-buf RAM support."""
        mode = os.environ.get("OP_OPGPU_RAM") or ("shm" if sys.platform == "darwin" else
                                                    "memfd" if sys.platform == "linux" and dma_buf_capable else "file")
        if mode not in ("shm", "file", "memfd"):
            raise ValueError("OP_OPGPU_RAM must be shm, file or memfd")
        if mode == "memfd" and sys.platform != "linux":
            raise ValueError("OP_OPGPU_RAM=memfd requires Linux")
        return mode

    def supports_dma_buf_ram(self):
        if sys.platform != "linux" or os.environ.get("OP_OPGPU_RAM"):
            return False
        try:
            output = subprocess.check_output([str(self.executable), "capabilities"],
                                             stderr=subprocess.DEVNULL, timeout=5, text=True)
            return "ram_memfd_dma_buf=true" in output.splitlines()
        except (OSError, subprocess.SubprocessError):
            return False

    def __enter__(self):
        ram = self.directory / "opgpu-ram"
        if any("," in str(v) for v in (ram, self.memory)):
            raise ValueError("opgpu shared RAM path and MEM cannot contain commas")
        mode = self.ram_mode(self.supports_dma_buf_ram())
        shm = mode == "shm"
        try:
            if mode == "file":
                # ftruncate leaves holes; never write/preallocate tens of GiB of zeros.
                with ram.open("xb") as backing:
                    backing.truncate(memory_bytes(self.memory))
            self.log = (self.directory / "opgpu-backend.log").open("wb")
            self.pair = socket.socketpair()
            command = [str(self.executable), "vhost", "--draws" if self.draws else "--no-draw", "--fd", str(self.pair[0].fileno())]
            if self.capture:
                command.extend(["--capture", str(self.directory / "opgpu-ibs")])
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
            if self.pad_input:
                command.extend(["--pad-input", self.pad_input])
            backend_env = os.environ.copy()
            if backend_env.get("OPGPU_DISCOVERY") == "1" and not backend_env.get("OPGPU_INVENTORY"):
                backend_env["OPGPU_INVENTORY"] = "run"
            self.inventory_enabled = bool(backend_env.get("OPGPU_INVENTORY"))
            if backend_env.get("OPGPU_INVENTORY") == "run":
                backend_env["OPGPU_INVENTORY"] = str((self.directory / "gpu-requirements.json").resolve())
            self.process = subprocess.Popen(command, stdout=self.log, stderr=subprocess.STDOUT,
                                            pass_fds=(self.pair[0].fileno(),), env=backend_env)
            self.pair[0].close()
            if self.process.poll() is not None:
                raise RuntimeError("opgpu backend exited before QEMU startup; see opgpu-backend.log")
            # All syscore GPU launches share this backend: fault Linux memfd RAM
            # in at VM start, before a title submit can trigger direct reclaim.
            backend = (f"memory-backend-memfd,id=opgpu_ram,size={memory_bytes(self.memory)},share=on,seal=on,prealloc=on" if mode == "memfd" else
                       f"memory-backend-shm,id=opgpu_ram,size={memory_bytes(self.memory)},share=on,prealloc=off" if shm else
                       f"memory-backend-file,id=opgpu_ram,size={memory_bytes(self.memory)},mem-path={ram},share=on,prealloc=off")
            self.args = ["-object", backend,
                         "-machine", "memory-backend=opgpu_ram", "-chardev",
                         f"socket,id=opgpu_vhost,fd={self.pair[1].fileno()}", "-device",
                         f"vhost-user-test-device-pci,chardev=opgpu_vhost,virtio-id=6,num_vqs={2 if self.pad_input else 1},config_size=8"]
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
                if self.inventory_enabled and self.pair:
                    # EOF lets the backend join its workers and flush the final
                    # inventory through normal teardown before the watchdog.
                    try:
                        self.pair[1].shutdown(socket.SHUT_RDWR)
                    except OSError:
                        self.process.terminate()
                else:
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
    pad_input = getattr(a, "opgpu_pad_input", None)
    if pad_input is not None:
        if pad_input != "keyboard":
            raise ValueError("--opgpu-pad-input requires keyboard")
        if not getattr(a, "opgpu_window", False):
            raise ValueError("--opgpu-pad-input requires --opgpu-window")
    draws = getattr(a, "opgpu_draws", False)
    if draws and getattr(a, "opgpu_no_draw", False):
        raise ValueError("choose --opgpu-draws or --opgpu-no-draw")
    enabled = draws or getattr(a, "opgpu_no_draw", False)
    if not enabled:
        if any(getattr(a, name, None) for name in ("opgpu_module", "opgpu_backend", "opgpu_frames", "opgpu_window", "opgpu_pad_input", "opgpu_capture_draw_class", "opgpu_capture_admission_tails", "opgpu_capture_window")) or getattr(a, "opgpu_capture_window_bytes", None) is not None or getattr(a, "opgpu_frame_interval_ms", None) is not None or getattr(a, "opgpu_capture_after_submit", None) is not None:
            raise ValueError("--opgpu-module/--opgpu-backend/--opgpu-frames/--opgpu-window require --opgpu-no-draw or --opgpu-draws")
        return False
    if getattr(a, "opgpu_capture_after_submit", None) is not None and a.opgpu_capture_after_submit < 0:
        raise ValueError("--opgpu-capture-after-submit must be nonnegative")
    capture_window = getattr(a, "opgpu_capture_window", None)
    if capture_window is not None:
        windows = capture_window.split(",")
        contexts = set()
        valid = 1 <= len(windows) <= 2
        for window in windows:
            match = re.fullmatch(r"([0-9]+):([0-9]+)(?:@([0-9]+))?", window)
            if (not match or not 1 <= int(match[2]) <= 64
                    or int(match[1]) + int(match[2]) >= 2**64
                    or len(windows) > 1 and match[3] is None):
                valid = False
                continue
            if match[3] is not None:
                ctx = int(match[3])
                if ctx >= 2**32 or ctx in contexts:
                    valid = False
                contexts.add(ctx)
        if not valid:
            raise ValueError("--opgpu-capture-window requires START:COUNT[@CTX], at most two distinct contexts, COUNT 1..64, without ID overflow")
        if not draws:
            raise ValueError("--opgpu-capture-window requires --opgpu-draws")
    budget = getattr(a, "opgpu_capture_window_bytes", None)
    if budget is not None and (budget <= 0 or capture_window is None):
        raise ValueError("--opgpu-capture-window-bytes requires a window and positive byte budget")
    interval = getattr(a, "opgpu_frame_interval_ms", None)
    if interval is not None and interval < 0:
        raise ValueError("--opgpu-frame-interval-ms must be nonnegative (0 = uncapped)")
    if interval is not None and not (getattr(a, "opgpu_frames", None) or getattr(a, "opgpu_window", False)):
        raise ValueError("--opgpu-frame-interval-ms requires --opgpu-frames or --opgpu-window")
    module = getattr(a, "opgpu_module", None)
    if module is None and getattr(a, 'arch', 'amd64') == 'arm64':
        module = a.opgpu_module = Path(a.out, 'opgpu.ko')
    if module is None or not Path(module).is_file():
        raise ValueError("--opgpu-no-draw/--opgpu-draws requires --opgpu-module pointing to the built opgpu.ko")
    backend = getattr(a, "opgpu_backend", None) or Path(REPO, "graphics/runtime/target/release/opgpu")
    if not Path(backend).is_file() or not os.access(backend, os.X_OK):
        raise ValueError(f"build the opgpu backend first: {backend}")
    return True


def audio_config(a, directory):
    """ASSUMED single native HDA sink; original captures stay private."""
    audio = getattr(a, "audio", None)
    if audio is None:
        return []
    if audio not in ("wav", "coreaudio"):
        raise ValueError("--audio must be wav or coreaudio")
    directory = Path(directory).resolve()
    if directory.is_relative_to(Path(REPO).resolve()):
        raise ValueError("--audio requires --out outside the repository")
    sink = {"driver": audio, "id": "audioout", "out": {
        "fixed-settings": True, "frequency": 48000, "channels": 2, "format": "s16"}}
    if audio == "wav":
        sink["path"] = str(directory / "audio.wav")
    return ["-audiodev", json.dumps(sink), "-device", "intel-hda",
            "-device", "hda-output,audiodev=audioout"]


def vm_environment(environ, a):
    env = dict(environ)
    if getattr(a, 'arch', 'amd64') == 'arm64':
        accel = env.get('A1_ACCEL', env.get('ACCEL', 'hvf'))
        if accel != 'hvf':
            raise ValueError('arm64-hvf-required: set A1_ACCEL=hvf; no TCG fallback')
        env.update(ACCEL='hvf', CPU='host')
        # 8 GiB (native size) OOM-killed Celeste in 3 of 8 runs (op-xe1.26.34, 2026-11-11).
        env.setdefault('MEM', '16G')
        env.setdefault('SMP', '8')
        env.setdefault('QEMU', str(Path(env.get('QEMU_PREFIX') or
                       Path.home() / 'src/orbkit-dev/qemu-aarch64', 'bin/qemu-system-aarch64')))
        env.pop('RESULTS_CONTROL', None)
        env.pop('QEMU_VHOST', None)
    # ASSUMED host policy, owner 2026-11-02; match opgpu's RAM backend too.
    title = (getattr(a, "title_app", None) or getattr(a, "launch_title", None)
             or getattr(a, "dev_worker", False))
    env.setdefault("MEM", "8G" if title else "4G")
    return env


def startup_timeout(a):
    """Shared outer/worker startup budget; persistent time starts after READY."""
    if getattr(a, 'arch', 'amd64') == 'arm64':
        return max(840, a.wait + 480)
    return a.wait + 3600  # Includes the optional amd64 module preparation boot.


ARM64_SKIPS = (
    'pad-ipmi-metadata: amd64 SMAP copy probes are not available on arm64',
    'gnm-payload: arm64 compositor payload observation is not validated',
    'amd64-register-observers: native registers are translator state on arm64',
    'userspace-stacks: native ustack cannot unwind translated x86 frames',
    'x86-core-lldb: translated process core reading is not validated on arm64',
)


def arm64_skips(gpu):
    return ARM64_SKIPS + (('gpu-byte-captures: arm64 GPU byte observers are not validated',)
                          if gpu else ('gpu-captures: GPU runtime disabled; opt in with --opgpu-draws/--opgpu-no-draw',))


def validate_arch(a):
    if getattr(a, 'arch', 'amd64') != 'arm64':
        return
    for name, reason in (
            ('audio', 'arm64-audio: native HDA host device is not available'),
            ('module', 'arm64-module-overlay: use the arm64 image build for boot preload'),
            ('np_snapshot', 'x86-core-lldb: translated x86 heap/core reading is not validated'),
            ('pad_native_trace', 'arm64-pid-probes: x86 native instruction probes cannot trace translation')):
        if getattr(a, name, None):
            raise ValueError(reason)
    for name in ('opgpu_capture_draw_class', 'opgpu_capture_admission_tails',
                 'opgpu_capture_after_submit', 'opgpu_capture_window', 'opgpu_capture_window_bytes'):
        value = getattr(a, name, None)
        if value is not None and value is not False:
            raise ValueError(f'arm64-gpu-byte-captures: --{name.replace("_", "-")} is not validated')
    vm_environment(os.environ, a)  # Refuse a non-HVF request before any side effects.


def vm_command(a, iso, storage=(), extras=()):
    arch = ['--arch', 'arm64'] if getattr(a, 'arch', 'amd64') == 'arm64' else []
    return [str(Path(REPO, 'tools/qemu/run.sh')), *arch,
            *vm_clock.qemu_args(arch=getattr(a, 'arch', 'amd64')),
            *iso_args(iso), *storage, *extras]


def guest_command(a):
    if getattr(a, 'arch', 'amd64') == 'arm64':
        # Keep the opener alive while stty configures the non-console port.
        return (ISO_MOUNT + ' && (exec 3> /dev/ttyV0.1; '
                'stty -f /dev/ttyV0.1 raw -echo -ixon -ixoff clocal && '
                # 3>&- after the dup: Sony processes must see amd64 fd numbering.
                'sh /mnt/guest.sh >&3 2>&1 3>&-); echo S24-GUEST-EXIT=$?\r')
    return (ISO_MOUNT + ' && sh /mnt/guest.sh > /dev/cuau1 2>&1;'
            ' echo S24-GUEST-EXIT=$?\r')


def run(a):
    validate_arch(a)
    # A persistent development session must exclude both checks and other S24
    # boots, including the optional sequential module-preparation boot.
    if getattr(a, 'dev_worker', False):
        import syscore_dev
        syscore_dev.shared_apps(a, sys.modules[__name__])
        with Lock(dev=True):
            return _run(a)
    recover_known_dev_lock(a.out)
    wait_free('boot')
    return _run(a)


def qemu_binary(env):
    """Use exactly run.sh's QEMU/QEMU_VHOST/PATH precedence."""
    command = env.get('QEMU')
    if not command and env.get('QEMU_VHOST', '0') == '1':
        prefix = env.get('QEMU_PREFIX') or str(Path(env.get('HOME', str(Path.home())),
                                                  'src/orbkit-dev/qemu-vhost'))
        command = str(Path(prefix, 'bin/qemu-system-x86_64'))
    command = command or 'qemu-system-x86_64'
    found = shutil.which(command, path=env.get('PATH', os.defpath))
    return str(Path(found).resolve()) if found else command


def _run(a):
    arm64 = getattr(a, 'arch', 'amd64') == 'arm64'
    try:
        titles = storage_config(a)
        baseline = load_baseline(a.baseline) if getattr(a, 'baseline', None) else None
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        raise SystemExit(f'syscore_explore: {error}') from error
    no_draw = nodraw_config(a)
    mode, prog, launch_paths = launch_config(a)
    pad_steps = pad_config(a)
    observer = observer_config(a)
    dev = getattr(a, 'dev_worker', False)
    if dev:
        import syscore_dev
        dev_apps = syscore_dev.shared_apps(a, sys.modules[__name__])
        request_args = argparse.Namespace(**vars(a))
        request_args.launch_title, request_args.launch_at = next(iter(dev_apps)), 0
        requester = launch_requester_config(request_args)
    else:
        requester = launch_requester_config(a)
    native_pad = getattr(a, 'pad_native_trace', False)
    fw = Path(a.firmware).expanduser()
    img = Path(getattr(a, "image", None) or Path(a.out, "image", "openprospero.qcow2"))
    if not img.exists():
        raise SystemExit(f"syscore_explore: no {img}; run the image step first")
    source_image = img  # Module preparation may replace the boot path with a private overlay.
    d = Path(a.out, "runs", a.label)
    try:
        audio_args = audio_config(a, d)
    except ValueError as error:
        raise SystemExit(f"syscore_explore: {error}") from error
    shutil.rmtree(d, ignore_errors=True)
    iso_dir = d / "iso"
    iso_dir.mkdir(parents=True)
    staged_titles = stage_title_apps(titles, iso_dir)
    requester_conf = stage_launch_requester(requester, iso_dir)
    if requester:
        (d / 'lnc-kick-plan.json').write_text(json.dumps(dict(
            title=requester['title'], at_uptime_seconds=requester['at'],
            source=str(requester['path']), sha256=hashlib.sha256(requester['data']).hexdigest(),
            identity='ASSUMED development requester, not a retail identity'), indent=2) + '\n')
    shutil.copy2(os.path.join(HERE, "syscore_guest.sh"), iso_dir / "guest.sh")
    if dev:
        shutil.copy2(Path(HERE, 'syscore_dev_guest.sh'), iso_dir / 'dev-guest.sh')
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
                                 native_controls=native_pad, arch='arm64' if arm64 else 'amd64')
    if arm64:
        (iso_dir / 'arm64-trace.d').write_text(syscore_trace.arm64_base())
        (d / 'skips.txt').write_text(''.join(f'SKIP {reason}\n' for reason in arm64_skips(no_draw)))
        for reason in arm64_skips(no_draw):
            print(f'SKIP {reason}', flush=True)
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
        config.write(f"XLATE_START_FLAGS={getattr(a, 'xlate_start_flags', 0)}\n")
        config.write(f"PRE_FILES='{' '.join(pre_files)}'\n")
        config.write(f"EVF_NAMES={shlex.quote(','.join(evf_names))}\n"
                     f"EVF_ALL_OPS={int(evf_all_ops)}\n")
        if no_draw:
            config.write("OPGPU_NO_DRAW=1\n")
            config.write(f"OPGPU_MODE={'draws' if getattr(a, 'opgpu_draws', False) else 'no-draw'}\n")
        config.write(f"GNM_PAYLOAD={int(not arm64 and getattr(a, 'gnm_payload', True))}\n")
        config.write(f"PAD_SCRIPT={int(bool(pad_steps))}\n")
        if pad_steps and pad_steps[0].get('mode') == 'login':
            config.write(f"PAD_LOGIN_BUDGET={pad_steps[0]['budget_ms'] // 1000}\n")
        config.write(f"PAD_NATIVE_TRACE={int(native_pad)}\n")
        config.write(f"AUDIO={int(bool(audio_args))}\n")
        config.write(observer_conf)
        config.write(requester_conf)
        if dev:
            config.write('DEV=1\n')
            config.write(f"DEV_TITLES={shlex.quote(' '.join(dev_apps))}\n")
            config.write(f"DEV_TITLE_DIRS={shlex.quote(' '.join(t for t in dev_apps if t not in titles))}\n")
        if staged_titles:
            config.write(f"TITLE_APPS={shlex.quote(staged_titles)}\n")
    iso = d / "guest.iso"
    make_guest_iso(iso_dir, iso)
    storage = []
    if mode == "mini" or arm64:
        overlays = d / 'retail-overlays' if baseline or getattr(a, 'save_baseline', None) else None
        storage = retail_drives(getattr(a, "retail_dir", None) or Path(a.out, "image", "retail"),
                                overlays=overlays, baseline=baseline)
    if a.module:
        options = dict(dev_directory=a.dev_directory) if dev else {}
        img = prepare_module(img, iso, d, a.module, devfs_rules=True, **options)
    results = d / "results.log"
    env = dict(os.environ, RESULTS=str(results), IMAGE=str(img), PERSIST="0")
    env = vm_environment(env, a)
    if dev:
        env['RESULTS_CONTROL'] = str(Path(a.dev_directory, 'control.sock'))
    # CPUID leaf 1 as measured on retail 11.00 (tests/experiments/t2_cpuid.expected: eax 0x00710f31,
    # family 22, model 19, stepping 1); libSceVencCore's SoC check reads it (op-mol.30).
    if not arm64:
        env.setdefault("CPU", RETAIL_CPU)
    manager = NoDrawBackend(d, getattr(a, "opgpu_backend", None) or Path(
        REPO, "graphics/runtime/target/release/opgpu"), env.get("MEM", "4G"),
        frames=getattr(a, "opgpu_frames", None),
        frame_interval_ms=getattr(a, "opgpu_frame_interval_ms", None),
        window=getattr(a, "opgpu_window", False), draws=getattr(a, "opgpu_draws", False),
        capture_draw_class=getattr(a, "opgpu_capture_draw_class", None),
        capture_after_submit=getattr(a, "opgpu_capture_after_submit", None),
        capture_window=getattr(a, "opgpu_capture_window", None),
        capture_window_bytes=getattr(a, "opgpu_capture_window_bytes", None),
        capture=not arm64, pad_input=getattr(a, "opgpu_pad_input", None)) if no_draw else nullcontext()
    shutdown = False
    with manager as backend, open(d / "console.log", "wb") as log:
        extras, kwargs = [], {}
        if backend:
            if sys.platform == "darwin" and not arm64:
                # Stock QEMU on Linux has vhost-user; macOS needs the local build.
                env["QEMU_VHOST"] = "1"
            extras, kwargs = backend.args, dict(pass_fds=backend.pass_fds)
        if audio_args:
            extras = [*extras, *audio_args]
            (d / "audio.json").write_text(json.dumps(dict(
                classification="ASSUMED native HDA capture configuration",
                qemu_args=audio_args, guest_sink="/dev/dsp"), indent=2) + "\n")
        if dev:
            extras = [*extras, *syscore_dev.qemu_args(Path(a.dev_directory), dev_apps)]
        command = vm_command(a, iso, storage, extras)
        if backend:
            metadata = d / "opgpu-launch.json"
            record = json.loads(metadata.read_text())
            env['QEMU'] = qemu_binary(env)
            record.update(launcher=command, QEMU_VHOST=env.get("QEMU_VHOST", "0"), qemu=env['QEMU'],
                          arch='arm64' if arm64 else 'amd64',
                          cpu=env["CPU"], memory=env.get("MEM", "4G"), smp=env.get("SMP", "8"))
            metadata.write_text(json.dumps(record, indent=2) + "\n")
        c = Console(command, log, env=env, **kwargs)
        # 14 minutes covers the default observation; a longer --wait (slow
        # translated ShellUI) extends it with the same boot/export margin.
        wall_deadline = time.monotonic() + startup_timeout(a) if arm64 else None

        def budget(seconds):
            return (min(seconds, max(0.01, wall_deadline - time.monotonic()))
                    if wall_deadline is not None else seconds)

        def send(command):
            if arm64:
                c.send(command, timeout=budget(60))
            else:
                c.send(command)
        try:
            if dev:
                syscore_dev.update_state(Path(a.dev_directory), phase='booting',
                                         qemu_owner=f'{c.p.pid} {lstart(c.p.pid)}')
            ch = Channel(str(results), c)
        except BaseException:
            c.quit()
            raise
        status = "ok"
        terminal = syscore_dev.TerminalStream(d / 'terminal.txt') if dev else None
        cleanup_deadline = None
        shutdown_attempted = False
        try:
            c.expect(r"login: ", budget(300 if arm64 else 900))
            send("root\r")
            c.expect(r"root@[^ ]+:~ # ", budget(120))
            send(guest_command(a))
            deadline = (min(time.monotonic() + a.wait + 300, wall_deadline - 90)
                        if arm64 else time.monotonic() + a.wait + 900)
            if dev:
                ready = syscore_dev.wait_ready(c, ch, terminal, max(0, deadline - time.monotonic()))
                if ready:
                    # Dev sessions can live for hours. Startup limits must not
                    # shorten result collection or shutdown after a later down.
                    wall_deadline = None
                    syscore_dev.update_state(Path(a.dev_directory), phase='ready')
                else:
                    cleanup_deadline = time.monotonic() + 30
                syscore_dev.wait_for_exit(c, ch, backend, terminal=terminal,
                                          timeout=None if ready else 30,
                                          watchdog=syscore_dev.TitleWatchdog(a.dev_directory) if ready else None)
                deadline = time.monotonic() + (900 if ready else 30)
            if observer:
                receive_observer(ch, d, deadline)
            exited = c.expect(r"S24-GUEST-EXIT=(\d+)", max(0, deadline - time.monotonic()))
            ch.expect(r"=== end ===", budget(5 if dev else 60))
            status = guest_status(int(exited.group(1)), ch.buf.decode("utf-8", "replace").replace("\r", ""),
                                  observer_required=bool(observer), launch_required=bool(requester) and not dev)
            if dev and not ready and status == 'ok':
                status = 'dev guest exited before home/pad readiness'
            if backend and backend.process.poll() is not None:
                status = "opgpu backend exited during observation; see opgpu-backend.log"
            if dev:
                shutdown_attempted = True
                shutdown = syscore_dev.shutdown_vm(c, Path(a.dev_directory), d)
                if not shutdown:
                    failure = 'dev VM forced stop; see shutdown.json and shutdown-diagnostics.txt'
                    status = failure if status == 'ok' else status + '; ' + failure
            else:
                send("poweroff\r")
                c.expect(r"Uptime|Powering off|halted", budget(300))
                c.wait_exit(budget(120))
                shutdown = True
        except (TimeoutError, EOFError, RuntimeError, OSError) as e:
            status = f"{e!r} after {c.elapsed():.1f}s"
            if dev and not shutdown_attempted:
                try:
                    syscore_dev.stop_failed_start(Path(a.dev_directory), c, ch, terminal,
                        deadline=cleanup_deadline)
                except (TimeoutError, EOFError, RuntimeError, OSError) as cleanup_error:
                    status += f'; guest teardown failed: {cleanup_error!r}'
                try:
                    shutdown_attempted = True
                    shutdown = syscore_dev.shutdown_vm(c, Path(a.dev_directory), d)
                    if not shutdown:
                        status += '; dev VM forced stop; see shutdown.json and shutdown-diagnostics.txt'
                except (TimeoutError, EOFError, RuntimeError, OSError) as cleanup_error:
                    status += f'; VM shutdown failed: {cleanup_error!r}'
        finally:
            c.quit()
            ch._read()
            if terminal:
                terminal.read(ch)
                terminal.close()
            ch.close()
            log.close()
    text = ch.buf.decode("utf-8", "replace").replace("\r", "")
    try:
        sections = result_sections(text)
    except ValueError as error:
        status = str(error) + "; see results.log"
        sections = result_sections(text, decode_trace=False)
    try:
        export_app_databases(sections, d)
    except ValueError as error:
        status = str(error) + '; see results.log'
    for name, body in sections.items():
        (d / f"{name}.txt").write_text(body)
    if requester and not dev:
        (d / 'lnc-kick-status.json').write_text(json.dumps(launch_requester_result(
            sections.get('lnc_kick', '')), indent=2) + '\n')
    trace = sections.get("trace", "")
    memory_table = memory_xlate.write_summary(trace, d)
    time_table = time_xlate.write_summary(trace, d)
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
                step["status"] not in ("applied", "skipped") for step in pad_summary["script"]["steps"]):
            failure = "pad script incomplete or failed; see pad-script.txt and pad-ipmi-summary.json"
            status = failure if status == "ok" else status + "; " + failure
    (d / "pad-ipmi-summary.json").write_text(json.dumps(pad_summary, indent=2) + "\n")
    if not arm64:
        gpu_capture.write_artifacts(trace, d, REPO)
    if getattr(a, 'save_baseline', None):
        try:
            save_baseline(a.save_baseline, d, source_image, a.firmware,
                          getattr(a, 'baseline_marker', None) or HOME_MARKER,
                          status=status, shutdown=shutdown)
        except (ValueError, OSError, subprocess.CalledProcessError) as error:
            status = str(error)
    (d / "status.txt").write_text(status + "\n")
    print(f"run {a.label}: {status}; results in {d}")
    print(memory_table)
    print(time_table)
    return 0 if status == "ok" else 1


def main():
    global PRIVATE_LOCK
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument('--arch', choices=('amd64', 'arm64'), default='amd64')
    ap.add_argument("--out", default=os.path.join(OBJ, "s24"))
    ap.add_argument("--private-lock", action="store_true",
                    help="file lock for private /tmp object directories; source remains read-only")
    sub = ap.add_subparsers(dest="cmd", required=True)
    i = sub.add_parser("image")
    i.add_argument('--arch', choices=('amd64', 'arm64'), default=argparse.SUPPRESS)
    i.add_argument("--kernel", action="store_true", help="build.sh kernel first")
    i.add_argument('--build-all', action='store_true', help='build world and kernel under the image lock; no VM')
    i.add_argument("--firmware", default=os.environ.get(
        "OP_PS4_FW", os.path.expanduser("~/src/orbkit-dev/obj/ps4fw-11.00/11.00")))
    i.add_argument("--size", default="8g")
    r = sub.add_parser("run")
    r.add_argument('--xlate-start-flags', type=lambda value: int(value, 0), default=0,
                   help='arm64 debug.sce_xlate.start_flags (decimal or hex; recorded in setup.txt)')
    r.add_argument('--arch', choices=('amd64', 'arm64'), default=argparse.SUPPRESS)
    r.add_argument("--label", required=True)
    r.add_argument("--image", type=Path, help="explicit existing private disk image (raw or qcow2)")
    r.add_argument("--retail-dir", type=Path, help="ADR-015 provider directory (default: <out>/image/retail)")
    r.add_argument('--title-app', type=Path, action='append',
                   help='copy kit pkg-stage to disposable /system_ex/app/<TITLE_ID>, refusing existing IDs '
                        '(repeatable, mini only); baseline must exclude system_ex; supply again each run; '
                        'a new baseline title is NOT auto-registered: requires existing registration or '
                        'original DbRecovery/AppDb update; TITLE_ID comes from param.sfo')
    r.add_argument('--launch-title', help='development LNC request for installed TITLE_ID or --title-app; mini only (ADR-014)')
    r.add_argument('--launch-at', type=int, help='request at absolute guest monotonic uptime, seconds (0..86400); requires --launch-title')
    r.add_argument('--lnc-kick', type=Path, default=os.environ.get('OP_LNC_KICK'),
                   help='kit-built lnc_kick eboot.bin (default: OP_LNC_KICK); copied onto the private guest ISO')
    r.add_argument('--save-baseline', type=Path,
                   help='save all writable providers as standalone qcow2 after a successful run and clean shutdown; refuses existing DIR')
    r.add_argument('--baseline', type=Path,
                   help='start writable providers from private copy-on-write baseline overlays; mini only')
    r.add_argument('--baseline-marker',
                   help=f'literal required in terminal.txt with --save-baseline (default: {HOME_MARKER!r})')
    r.add_argument("--module", type=Path, help="boot a replacement orbis.ko using a private disk overlay")
    r.add_argument("--audio", choices=("wav", "coreaudio"),
                   help="opt-in stock Intel HDA output, S16 stereo 48000 Hz; "
                        "wav writes <run>/audio.wav; requires private --out (default off)")
    r.add_argument("--pad-script", help="S24 test-only SECONDS:attach,SECONDS:press:ps,SECONDS:release:ps,...; 1..1024 steps; buttons: " + pad_script.supported_buttons())
    r.add_argument('--pad-script-scale', default='1',
                   help='positive multiplier for all absolute script offsets, including pulse widths (default 1)')
    r.add_argument('--pad-script-max-seconds', type=int, default=pad_script.MAX_DURATION_SECONDS,
                   help='maximum scaled script offset, seconds (1..86400, default 600); --wait must exceed the last offset')
    r.add_argument('--pad-login', action='store_true',
                   help='home-menu3 login gated by guest terminal state; --wait is the login budget; requires --pad-module; incompatible with --pad-script')
    r.add_argument("--pad-module", type=Path, help="test-only s24_pad_test.ko; dev up defaults to state-based login when --pad-script is omitted")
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
    r.add_argument("--opgpu-module", type=Path, help="built opgpu.ko (arm64 default: <out>/opgpu.ko; required on amd64 with GPU mode)")
    r.add_argument("--opgpu-backend", type=Path, help="opgpu executable (default: graphics/runtime/target/release/opgpu)")
    r.add_argument("--opgpu-frames", type=Path, help="write numbered PPM scanouts and metadata outside the repository")
    r.add_argument("--opgpu-frame-interval-ms", type=int, help="minimum milliseconds between samples per output; 0 = uncapped (default with a window), 1000 for files only")
    r.add_argument("--opgpu-pad-input", choices=("keyboard",), help="host keyboard pad input; requires --opgpu-window")
    r.add_argument("--opgpu-window", action="store_true", help="present scanout in a Vulkan window on macOS (MoltenVK) or Linux (X11/Wayland)")
    r.add_argument("--launch", choices=("mini", "direct"),
                   help="original mini-syscore boot (amd64 default), or direct SysCore (arm64 default)")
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
    dev = sub.add_parser('dev', help='persistent title development session (stock serial/9p)')
    commands = dev.add_subparsers(dest='dev_cmd', required=True)
    up = commands.add_parser('up', parents=[r], add_help=False,
                             help='boot once; run options, --wait bounds home/pad readiness')
    up.add_argument('--dev-worker', action='store_true', help=argparse.SUPPRESS)
    up.add_argument('--stacks-after', type=int, default=120,
                    help='capture title thread state once after N seconds without a draw on a new launch context (1..86400)')
    up.add_argument('--share-app', type=Path, action='append',
                    help='export a complete app tree read-only using virtio-9p; no copy or registration '
                         '(repeatable); declare every deploy source at up')
    deploy = commands.add_parser('deploy', help='mount/relaunch an app shared at dev up')
    deploy.add_argument('app_dir', type=Path)
    deploy.add_argument('--observer', type=Path, help='authored launch DTrace script; ASCII, at most 64 KiB; '
                        'it must reference $1, the Sony jail ID')
    deploy.add_argument('--observer-seconds', type=int, default=30,
                        help='launch observer timeout in seconds (1..1800, default 30); use aggregate fragments for long captures')
    pad = commands.add_parser('pad', help='send an authored S24 pad script to the ready session')
    pad.add_argument('script', nargs='?', help='timed script, starting with 0:attach; at most 600 seconds; must finish neutral')
    pad.add_argument('--cancel', action='store_true', help='stop the pad job and retry writing neutral')
    pad.add_argument('--wait', type=int, default=60, help='script deadline in seconds (1..86400, default 60)')
    logs = commands.add_parser('logs', help='stream console/klog and guest results; Ctrl-C detaches')
    logs.add_argument('--observer', action='store_true', help='wait for and fetch the latest deploy observer')
    commands.add_parser('down', help='stop Sony processes and power off cleanly')
    commands.add_parser('stacks', help='read-only thread state of the most recently launched title')
    reload_kernel = commands.add_parser('reload-kernel', help='clean down/up with a new orbis.ko and remembered options')
    reload_kernel.add_argument('module', type=Path)
    a = ap.parse_args()
    if getattr(a, 'arch', 'amd64') == 'arm64' and a.out == os.path.join(OBJ, 's24'):
        a.out = os.path.join(OBJ, 's24-arm64')
    if hasattr(a, 'launch') and a.launch is None:
        a.launch = 'direct' if a.arch == 'arm64' else 'mini'
    if a.cmd == "run" or (a.cmd == 'dev' and a.dev_cmd == 'up'):
        try:
            validate_arch(a)
            launch_config(a)
            nodraw_config(a)
            pad_config(a)
            observer_config(a)
            launch_requester_config(a)
            storage_config(a)
            if a.cmd == 'dev':
                import syscore_dev
                syscore_dev.validate_up(a, sys.modules[__name__])
        except ValueError as error:
            ap.error(str(error))
    if a.private_lock:
        private = Path("/private/tmp").resolve()
        if not Path(OBJ).resolve().is_relative_to(private):
            ap.error("--private-lock requires MAKEOBJDIRPREFIX under /private/tmp")
        PRIVATE_LOCK = True
        os.makedirs(OBJ, exist_ok=True)
    os.makedirs(a.out, exist_ok=True)
    if a.cmd == 'dev':
        import syscore_dev
        return syscore_dev.main(a, sys.modules[__name__])
    return image(a) if a.cmd == "image" else run(a)


if __name__ == "__main__":
    sys.exit(main())
