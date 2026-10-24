"""Exercise delayed FreeBSD unmounts without mounting anything on the host."""
import json
import os
import re
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest

REPO = Path(__file__).resolve().parents[2]
HOOK = REPO / "tools/build/orbis-jail.sh"

DOUBLE = r'''#!/usr/bin/env python3
import fcntl, json, os, pathlib, signal, subprocess, sys, time
base = pathlib.Path(os.environ["MOUNT_DOUBLE"])
root = str(base / "root")
cmd, args = pathlib.Path(sys.argv[0]).name, sys.argv[1:]
with (base / "events").open("a") as f: f.write(json.dumps([cmd, *args]) + "\n")
state = base / "mounts"
mounts = json.loads(state.read_text())
def save(): state.write_text(json.dumps(mounts))
def unmount_target(target):
    assert target == root or target.startswith(root + "/"), "unsafe unmount"
    with (base / "events").open("a") as f: f.write(json.dumps(["umount", target]) + "\n")
    if os.environ.get("STUCK_RETRY") and (base / "prior-failure").exists():
        time.sleep(3)
    if os.environ.get("STUCK_UMOUNT"):
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        (base / "umount-pid").write_text(str(os.getpid()))
        # A late mutation would expose a worker surviving its lifecycle call.
        time.sleep(3)
        (base / "late-unmount").touch()
    if os.environ.get("SLOW_UMOUNT"): time.sleep(.3)
    assert not any(p.startswith(target + "/") for p in mounts), "parent before child"
    count = base / "sleeps"
    n = int(count.read_text()) if count.exists() else 0
    deadline = int(os.environ.get("DEV_BUSY" if target.endswith("/dev") else "ROOT_BUSY", "0"))
    if n < deadline:
        (base / "prior-failure").touch()
        print("umount: Resource busy", file=sys.stderr)
        sys.exit(1)
    del mounts[target]
    save()
if cmd == "mount":
    if args == ["-p"]:
        if os.environ.get("FAIL_SNAPSHOT"): sys.exit(1)
        print("/dev/root / ufs rw 0 0")
        for path, kind in mounts.items(): print("source", path, kind, "rw 0 0")
    else:
        assert args in (["-t", "nullfs", "-o", "rw", "/", root],
                        ["-t", "devfs", "-o", "ruleset=100", ".", root + "/dev"])
        if args[1] == "devfs" and os.environ.get("FAIL_DEVFS"): sys.exit(1)
        assert args[-1] not in mounts
        mounts[args[-1]] = args[1]
        save()
elif cmd == "sysctl":
    assert args in (["-q", "kern.sce.mount_lifecycle=0"], ["-q", "kern.sce.mount_lifecycle=1"])
    if os.environ.get("FAIL_SNAPSHOT"): sys.exit(1)
    release = args[-1].endswith("=1")
    for p, kind in mounts.items():
        expected = "devfs" if p == root + "/dev" else "nullfs"
        if not release or kind != expected: sys.exit(1)
    # Model the kernel's structured selection and held mount reference. The
    # separate C test executes the production implementation with hostile names.
    for target in sorted(mounts, key=len, reverse=True):
        unmount_target(target)
elif cmd == "umount":
    unmount_target(args[0])
elif cmd == "ls":
    assert args == ["-1", root + "/dev"]
elif cmd == "sleep":
    assert args == ["1"]
    count = base / "sleeps"
    n = int(count.read_text()) if count.exists() else 0
    count.write_text(str(n + 1))
    time.sleep(.01)
elif cmd == "lockf":
    assert args == ["-t", "0", "9"]
    try: fcntl.flock(9, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError: sys.exit(75)
elif cmd == "timeout":
    assert args[:2] == ["-k", "2"] and args[2] in ("5", "15", "90")
    # Model the base timeout contract with a process group on this host.
    # The production FreeBSD utility uses PROC_REAP_ACQUIRE/KILL and waitid.
    seconds = float(os.environ.get("CLEANUP_SECONDS", "3")) if args[2] == "90" else 3
    child = subprocess.Popen(args[3:], start_new_session=True)
    def terminate(signum, frame):
        os.killpg(child.pid, signal.SIGTERM)
    signal.signal(signal.SIGTERM, terminate)
    try: status = child.wait(timeout=seconds)
    except subprocess.TimeoutExpired:
        os.killpg(child.pid, signal.SIGTERM)
        try: child.wait(timeout=.1)
        except subprocess.TimeoutExpired:
            os.killpg(child.pid, signal.SIGKILL)
            child.wait()
        print("sony unmount timed out (timeout double)", file=sys.stderr)
        status = 124
    (base / "reaped").touch()
    sys.exit(status)
elif cmd == "jls":
    assert args in (["-d", "-j", "sony", "jid"], ["-j", "sony", "jid"])
    sys.exit(0 if (base / "live").exists() else 1)
elif cmd == "jail":
    stage = os.environ.get("FAIL_STAGE")
    if "-c" in args:
        assert mounts == {root: "nullfs", root + "/dev": "devfs"}
        assert (pathlib.Path(root) / "data").is_dir()
        assert (pathlib.Path(root) / "user/data").is_dir()
        # Model pinned jail's backward startcommands walk on each failure.
        if stage != "create": (base / "live").touch()
        for name in ("created", "start4", "start6"):
            with (base / "events").open("a") as f: f.write(json.dumps(["phase", name]) + "\n")
            if stage in ("create", name):
                (base / "live").unlink(missing_ok=True)  # IP__OP removes the prison
                # prepare, created and start are skipped; neither poststop nor
                # release is in startcommands. No mount hook is run here.
                sys.exit(1)
    else:
        assert "-r" in args
        if not os.environ.get("FAIL_REMOVE"): (base / "live").unlink(missing_ok=True)
        else: sys.exit(1)
else: raise AssertionError(cmd)
'''


class MountLifecycle(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="jail-mounts-")
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name)
        self.root = str(self.base / "root")
        # Model the image underlay, not runtime mkdir in the lifecycle wrapper.
        Path(self.root).mkdir()
        Path(self.root, "METALOG").touch()
        subprocess.run(["sh", str(REPO / "tools/build/sony-tree.sh"), self.root,
                        str(REPO / "config/sony-tree.mtree")], check=True)
        self.hook = self.base / "hook.sh"
        self.hook.write_text(HOOK.read_text().replace("root=/jails/sony", f"root={self.root}")
                             .replace("lock=/var/run/orbis-jail.lock", f"lock={self.base}/lock")
                             .replace("/etc/orbis-console", str(self.base / "console.sh")))
        (self.base / "console.sh").write_text('#!/bin/sh\ntest "$1" = release\n')
        binpath = self.base / "bin"
        binpath.mkdir()
        for name in ("mount", "umount", "sysctl", "sleep", "ls", "timeout", "lockf", "jail", "jls"):
            command = binpath / name
            command.write_text(DOUBLE.replace("#!/usr/bin/env python3", "#!" + sys.executable))
            command.chmod(0o755)
        self.env = dict(os.environ, PATH=f"{binpath}:{os.environ['PATH']}", MOUNT_DOUBLE=str(self.base),
                        JAIL_CONF=str(REPO / "tools/build/jail.conf"))
        self.set_mounts({})

    def set_mounts(self, mounts):
        (self.base / "mounts").write_text(json.dumps(mounts))

    def mounts(self):
        return json.loads((self.base / "mounts").read_text())

    def events(self):
        return [json.loads(line) for line in (self.base / "events").read_text().splitlines()]

    def invoke(self, action, **env):
        return subprocess.run(["/bin/sh", str(self.hook), *action.split()], capture_output=True,
                              text=True, env=dict(self.env, **env), timeout=30)

    def test_prepare_preserves_the_images_writable_data_and_system_data(self):
        self.assertTrue(Path(self.root, "data").is_dir())
        result = self.invoke("-c sony")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(Path(self.root, "data").is_dir())
        self.assertTrue(Path(self.root, "user/data").is_dir())
        marker = Path(self.root, "data/persistent")
        marker.write_text("data survives jail recreation")
        state = Path(self.root, "system_data/persistent")
        state.write_text("system state survives jail recreation")
        self.assertEqual(self.invoke("-r sony").returncode, 0)
        self.assertEqual(self.invoke("-c sony").returncode, 0)
        self.assertEqual(marker.read_text(), "data survives jail recreation")
        self.assertEqual(state.read_text(), "system state survives jail recreation")
        self.assertEqual(state.parent.stat().st_mode & 0o7777, 0o755)

    def test_restart_retries_root_after_jail_delisting_until_vnet_releases_vnode(self):
        self.assertEqual(self.invoke("prepare").returncode, 0)
        self.assertEqual(self.mounts(), {self.root: "nullfs", self.root + "/dev": "devfs"})
        # Delisting is already complete, but vrele is delayed.
        stopped = self.invoke("release", ROOT_BUSY="4", DEV_BUSY="2")
        self.assertEqual(stopped.returncode, 0, stopped.stderr)
        self.assertEqual(self.mounts(), {})
        self.assertEqual((self.base / "sleeps").read_text(), "4")
        self.assertEqual(self.invoke("prepare").returncode, 0)
        self.assertEqual(self.mounts(), {self.root: "nullfs", self.root + "/dev": "devfs"})

    def test_busy_root_and_devfs_have_bounded_failure_with_diagnostics(self):
        for target in ("ROOT_BUSY", "DEV_BUSY"):
            with self.subTest(target=target):
                (self.base / "sleeps").unlink(missing_ok=True)
                (self.base / "prior-failure").unlink(missing_ok=True)
                self.set_mounts({self.root: "nullfs", self.root + "/dev": "devfs"})
                result = self.invoke("release", STUCK_RETRY="1", **{target: "999"})
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("sony unmount timed out", result.stderr)
                self.assertIn("Resource busy", result.stderr)
                self.assertGreater(int((self.base / "sleeps").read_text()), 0)
                self.assertIn(self.root, self.mounts())

    def test_failed_devfs_mount_unwinds_the_root(self):
        self.assertNotEqual(self.invoke("prepare", FAIL_DEVFS="1").returncode, 0)
        self.assertEqual(self.mounts(), {})

    def test_prepare_rejects_stale_mount_and_release_is_idempotent(self):
        self.set_mounts({self.root: "nullfs"})
        self.assertNotEqual(self.invoke("prepare").returncode, 0)
        self.assertEqual(self.mounts(), {self.root: "nullfs"})
        self.assertFalse(any(event[0] == "umount" for event in self.events()))
        self.assertEqual(self.invoke("release").returncode, 0)
        self.assertEqual(self.invoke("release").returncode, 0)
        self.assertEqual(self.mounts(), {})

    def test_unexpected_submount_or_type_fails_without_unmounting(self):
        for mounts in ({self.root: "ufs"}, {self.root: "nullfs", self.root + "/dev": "ufs"},
                       {self.root: "nullfs", self.root + "/fixture": "tmpfs"}):
            with self.subTest(mounts=mounts):
                self.set_mounts(mounts)
                self.assertNotEqual(self.invoke("release").returncode, 0)
                self.assertEqual(self.mounts(), mounts)
        self.assertFalse(any(event[0] == "umount" for event in self.events()))

    def test_nmount_aliases_are_removed_children_first_before_devfs_and_restart(self):
        mounts = {self.root: "nullfs", self.root + "/dev": "devfs",
                  self.root + "/user/data": "nullfs",
                  self.root + "/mnt/sandbox/NPXS20001_000/app0": "nullfs",
                  self.root + "/user/data/child": "nullfs"}
        self.set_mounts(mounts)
        self.assertNotEqual(self.invoke("prepare").returncode, 0)
        self.assertEqual(self.mounts(), mounts)
        stopped = self.invoke("release", ROOT_BUSY="2")
        self.assertEqual(stopped.returncode, 0, stopped.stderr)
        self.assertEqual(self.mounts(), {})
        self.assertEqual(self.invoke("prepare").returncode, 0)
        self.assertEqual(self.mounts(), {self.root: "nullfs", self.root + "/dev": "devfs"})

    def test_failed_mount_snapshot_cannot_prove_cleanup(self):
        self.set_mounts({self.root: "nullfs"})
        self.assertNotEqual(self.invoke("release", FAIL_SNAPSHOT="1").returncode, 0)
        self.assertEqual(self.mounts(), {self.root: "nullfs"})

    def test_failed_creation_after_prepare_console_and_either_start_cleans_mounts(self):
        for stage in ("create", "created", "start4", "start6"):
            with self.subTest(stage=stage):
                result = self.invoke("-i -f " + self.env["JAIL_CONF"] + " -c sony", FAIL_STAGE=stage)
                self.assertNotEqual(result.returncode, 0, result.stderr)
                self.assertEqual(self.mounts(), {})
                self.assertFalse((self.base / "live").exists())
                self.assertEqual(self.invoke("-c sony").returncode, 0)
                self.assertEqual(self.invoke("-q -f " + self.env["JAIL_CONF"] + " -r sony").returncode, 0)
                self.assertEqual(self.mounts(), {})

    def test_failed_removal_of_live_jail_never_unmounts_it(self):
        self.assertEqual(self.invoke("-c sony").returncode, 0)
        result = self.invoke("-r sony", FAIL_REMOVE="1")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("sony still running", result.stderr)
        self.assertEqual(self.mounts(), {self.root: "nullfs", self.root + "/dev": "devfs"})

    def test_slow_commands_consume_elapsed_budget_instead_of_retry_count(self):
        self.assertEqual(self.invoke("prepare").returncode, 0)
        start = time.monotonic()
        result = self.invoke("release", SLOW_UMOUNT="1", ROOT_BUSY="999", CLEANUP_SECONDS=".7")
        self.assertNotEqual(result.returncode, 0)
        self.assertLess(time.monotonic() - start, 2)
        attempts = [event for event in self.events() if event == ["umount", self.root]]
        self.assertLess(len(attempts), 4)

    def test_stuck_unmount_is_terminated_before_lock_is_released(self):
        self.assertEqual(self.invoke("prepare").returncode, 0)
        (self.base / "reaped").unlink(missing_ok=True)
        proc = subprocess.Popen(["/bin/sh", str(self.hook), "release"], stdout=subprocess.PIPE,
                                stderr=subprocess.PIPE, text=True,
                                env=dict(self.env, STUCK_UMOUNT="1", CLEANUP_SECONDS=".7"))
        self.addCleanup(lambda: proc.poll() is None and proc.kill())
        deadline = time.monotonic() + 3
        while not (self.base / "umount-pid").exists() and time.monotonic() < deadline:
            time.sleep(.01)
        self.assertTrue((self.base / "umount-pid").exists())
        # Both cleanup and new creation must refuse the held lifecycle lock.
        for action in ("release", "-c sony", "-r sony"):
            self.assertNotEqual(self.invoke(action).returncode, 0)
        proc.communicate(timeout=5)
        self.assertNotEqual(proc.returncode, 0)
        self.assertTrue((self.base / "reaped").exists())
        self.assertEqual(self.invoke("release").returncode, 0)
        self.assertEqual(self.invoke("prepare").returncode, 0)
        time.sleep(3)
        self.assertFalse((self.base / "late-unmount").exists())
        self.assertEqual(self.mounts(), {self.root: "nullfs", self.root + "/dev": "devfs"})


class PinnedRollback(unittest.TestCase):
    def test_creation_rollback_has_no_poststop_or_release_hook(self):
        src = Path(os.environ.get("FREEBSD_SRC", Path.home() / "src/orbkit-dev/freebsd-src"))
        if not src.is_dir():
            self.skipTest("requires pinned FreeBSD source")
        jail = (src / "usr.sbin/jail/jail.c").read_text()
        command = (src / "usr.sbin/jail/command.c").read_text()
        start = re.search(r"startcommands\[\] = \{(.*?)\};", jail, re.S)[1]
        self.assertNotIn("IP_EXEC_POSTSTOP", start)
        self.assertNotIn("IP_EXEC_RELEASE", start)
        self.assertIn("j->comparam += create_failed ? -1 : 1", command)
        skip = re.search(r"\(create_failed && \(comparam == IP_EXEC_PRESTART.*?continue;",
                         command, re.S)[0]
        for phase in ("IP_EXEC_PREPARE", "IP_EXEC_CREATED", "IP_EXEC_START"):
            self.assertIn(phase, skip)


if __name__ == "__main__":
    unittest.main()
