"""Host checks of the rc.d/jail terminal hook with base commands doubled.

These exercise failure cleanup and mount-local symlinks, not FreeBSD tty or
devfs semantics. The console guest group tests the real mechanism.
"""
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import tomllib
import unittest

REPO = Path(__file__).resolve().parents[2]
HOOK = REPO / "tools/build/orbis-console.sh"
PREFIX = "nmdm-orbis-sony"
NODES = ("console", "deci_stdin", "deci_stdout", "deci_stderr")

# Only unit doubles: no real terminal, module, jail or privileged host tool.
DOUBLE = r'''#!/usr/bin/env python3
import json, os, signal, sys, time
from pathlib import Path
base = Path(os.environ["CONSOLE_DOUBLE"])
cmd = Path(sys.argv[0]).name
args = sys.argv[1:]
with (base / "events").open("a") as f:
    f.write(json.dumps([cmd, *args]) + "\n")
if cmd == "jexec" and args[1] == "test":
    pair = args[-1].split("/")[-1][:-1]
    if not os.environ.get("FAIL_CLONE"):
        for side in "AB":
            (base / "host-dev" / (pair + side)).touch()
        # Populate exposes A, but B is whited out in the jail's readdir.
        (base / "root/dev" / (pair + "A")).symlink_to("/dev/null")
    sys.exit(1)  # B is hidden, but lookup cloned the pair.
elif cmd == "ls":
    if args == ["-1", str(base / "root/dev")]:
        # Only release may refresh this view; start must observe host names.
        assert os.environ.get("CONSOLE_RELEASE"), "pair detection inspected jail devfs"
        if os.environ.get("FAIL_REFRESH"): sys.exit(15)
        # Model readdir dropping dead entries and their jail credentials.
        for entry in (base / "root/dev").glob("nmdm-orbis-sony-*"):
            if not (base / "host-dev" / entry.name).exists(): entry.unlink()
        sys.exit(0)
    # Host observation must enumerate /dev, never look up a cloneable name.
    assert args == ["-1", "/dev"], "pair detection inspected jail devfs"
    print("\n".join(sorted(p.name for p in (base / "host-dev").iterdir())))
elif cmd == "jexec" and args[1] == "/bin/sh":
    assert args[2] == "-c"
    body, pair = args[3], args[5]
    if 'exec 3<>' in body:
        assert 'exec 3<> "/dev/$1"A' in body and 'exec 4<> "/dev/$1"B' in body
        assert 'stty -f "/dev/$1"A raw -echo clocal' in body
        assert 'stty -f "/dev/$1"B raw -echo clocal' in body
        assert 'exec /bin/cat -u <&4' in body
        (base / (pair + ".drain.pid")).write_text(str(os.getpid()))
        # Model the bootstrap's carrier handshake before A can open.
        for _ in range(5000):
            if (base / (pair + ".bootstrap.pid")).exists(): break
            time.sleep(0.001)
        else: sys.exit(7)
        if os.environ.get("FAIL_SETUP"): sys.exit(8)
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        Path(args[6]).touch()
    else:
        assert 'exec 4<> "/dev/$1"B' in body and 'exec /bin/sleep 30' in body
        (base / (pair + ".bootstrap.pid")).write_text(str(os.getpid()))
    while True: time.sleep(1)
elif cmd == "jexec" and args[1] == "/bin/kill":
    assert args[2] == "-KILL"
    allowed = {p.read_text() for p in base.glob("*.pid")}
    for pid in args[3:]:
        assert pid in allowed
        try: os.kill(int(pid), signal.SIGKILL)
        except ProcessLookupError: pass
elif cmd == "devfs":
    if args[-1] == "hide" and os.environ.get("FAIL_EXPOSURE"): sys.exit(13)
    entry = base / "root/dev" / args[-2]
    if args[-1] == "unhide": entry.symlink_to("/dev/null")
    elif args[-1] == "hide": entry.unlink()
    if args[-2:] == ["nmdm-orbis-sony-deciB", "hide"] and os.environ.get("FAIL_LINK"):
        (base / "root/dev/deci_stdout").symlink_to("foreign")
elif cmd == "kldload" and os.environ.get("FAIL_LOAD"):
    sys.exit(14)
elif cmd == "sysctl":
    assert args == ["-n", "net.inet.tcp.msl"]
    if os.environ.get("FAIL_SYSCTL"): sys.exit(16)
    print(os.environ.get("CONSOLE_MSL", "1000"))
elif cmd == "jls":
    assert args == ["-d", "-j", "sony", "jid"]
    # Device entries may retain a dying jail even after its processes exit.
    sys.exit(0 if (base / "dying").exists() or
             list((base / "root/dev").glob("nmdm-orbis-sony-*")) else 1)
elif cmd == "timeout":
    assert args[:3] == ["-k", "2", "5"]
    os.execvp(args[3], args[3:])
elif cmd == "sleep":
    count = base / "sleeps"
    n = int(count.read_text()) + 1 if count.exists() else 1
    count.write_text(str(n))
    if n == int(os.environ.get("STALE_RELEASE_AFTER", "0")):
        for p in (base / "host-dev").glob("nmdm-orbis-sony-*"): p.unlink()
    if n == int(os.environ.get("DYING_RELEASE_AFTER", "0")):
        (base / "dying").unlink()
    time.sleep(0.01)
'''


class Hook(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="orbis-console-")
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name)
        self.root = self.base / "root"
        (self.root / "dev").mkdir(parents=True)
        self.host_dev = self.base / "host-dev"
        self.host_dev.mkdir()
        self.bin = self.base / "bin"
        self.bin.mkdir()
        for cmd in ("jexec", "devfs", "kldload", "sleep", "timeout", "ls", "jls", "sysctl"):
            p = self.bin / cmd
            p.write_text(DOUBLE.replace("#!/usr/bin/env python3", f"#!{sys.executable}"))
            p.chmod(0o755)
        self.env = dict(os.environ, PATH=f"{self.bin}:{os.environ['PATH']}",
                        CONSOLE_DOUBLE=str(self.base))
        self.addCleanup(self.kill_doubles)

    def kill_doubles(self):
        for p in self.base.glob("*.pid"):
            try: os.kill(int(p.read_text()), signal.SIGKILL)
            except ProcessLookupError: pass

    def events(self):
        import json
        path = self.base / "events"
        return [json.loads(x) for x in path.read_text().splitlines()] if path.exists() else []

    def invoke(self, action="start", hook=HOOK, **env):
        if action == "release": env["CONSOLE_RELEASE"] = "1"
        return subprocess.run(["/bin/sh", str(hook), action, "sony", str(self.root),
                               str(self.base / "terminal")], env=dict(self.env, **env),
                              text=True, capture_output=True, timeout=15)

    def test_two_retained_pairs_and_stop_leaves_drains_alive(self):
        result = self.invoke()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        for node in NODES:
            kind = "console" if node == "console" else "deci"
            self.assertEqual(os.readlink(self.root / "dev" / node), f"{PREFIX}-{kind}A")
        calls = self.events()
        for kind in ("console", "deci"):
            self.assertEqual((self.base / f"terminal-{kind}.log").stat().st_mode & 0o777, 0o600)
            for operation in ("unhide", "hide"):
                self.assertIn(["devfs", "-m", str(self.root / "dev"), "rule", "apply",
                               "path", f"{PREFIX}-{kind}B", operation], calls)
            os.kill(int((self.base / f"{PREFIX}-{kind}.drain.pid").read_text()), 0)
        # Stop removes owned aliases, preserves foreign replacements, and sends
        # no signal before rc.d/jail's client shutdown/removal.
        (self.root / "dev/deci_stderr").unlink()
        (self.root / "dev/deci_stderr").symlink_to("foreign")
        self.assertEqual(self.invoke("stop").returncode, 0)
        self.assertEqual(calls, self.events())
        for node in NODES[:-1]:
            self.assertFalse((self.root / "dev" / node).is_symlink())
        self.assertEqual(os.readlink(self.root / "dev/deci_stderr"), "foreign")
        for kind in ("console", "deci"):
            os.kill(int((self.base / f"{PREFIX}-{kind}.drain.pid").read_text()), 0)

    def test_failed_exposure_kills_started_drains(self):
        self.assertNotEqual(self.invoke(FAIL_EXPOSURE="1").returncode, 0)
        self.assertTrue(any(x[0:3] == ["jexec", "sony", "/bin/kill"] for x in self.events()))
        self.assertTrue(all(not (self.root / "dev" / n).is_symlink() for n in NODES))

    def test_failed_clone_or_setup_is_bounded_and_installs_no_links(self):
        self.assertNotEqual(self.invoke(FAIL_CLONE="1").returncode, 0)
        self.assertTrue(all(not (self.root / "dev" / n).is_symlink() for n in NODES))
        self.assertNotEqual(self.invoke(FAIL_SETUP="1").returncode, 0)
        self.assertTrue(all(not (self.root / "dev" / n).is_symlink() for n in NODES))

    def test_partial_link_failure_preserves_foreign_node(self):
        self.assertNotEqual(self.invoke(FAIL_LINK="1").returncode, 0)
        for node in ("console", "deci_stdin", "deci_stderr"):
            self.assertFalse((self.root / "dev" / node).is_symlink())
        self.assertEqual(os.readlink(self.root / "dev/deci_stdout"), "foreign")

    def test_module_failure_starts_no_drain(self):
        self.assertNotEqual(self.invoke(FAIL_LOAD="1").returncode, 0)
        self.assertFalse(list(self.base.glob("*.pid")))

    def test_stale_pairs_are_waited_for_then_start_succeeds(self):
        # A can already be gone while hidden B is still being destroyed.
        (self.host_dev / (PREFIX + "-consoleB")).touch()
        result = self.invoke(STALE_RELEASE_AFTER="3")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual([x[0] for x in self.events() if x[0] != "ls"][:4],
                         ["sleep"] * 3 + ["kldload"])

    def test_every_pair_side_is_detected_only_in_host_listing(self):
        for suffix in ("-consoleA", "-consoleB", "-deciA", "-deciB"):
            with self.subTest(side=suffix):
                (self.host_dev / (PREFIX + suffix)).touch()
                (self.base / "sleeps").unlink(missing_ok=True)
                before = len(self.events())
                # Fail after the wait to avoid creating new pairs in this test.
                self.assertNotEqual(self.invoke(STALE_RELEASE_AFTER="3", FAIL_LOAD="1").returncode, 0)
                self.assertEqual(self.events()[before:],
                                 [["ls", "-1", "/dev"], ["sleep", "0.1"]] * 3
                                 + [["ls", "-1", "/dev"], ["kldload", "-n", "nmdm"]])

    def test_hidden_jail_B_requires_host_clone_observation(self):
        # Reproduce the old clone check. The fake rejects jail enumeration;
        # even a listing that merely omitted B would fail this grep.
        old_hook = self.base / "old-hook.sh"
        old_hook.write_text(HOOK.read_text().replace(
            'ls -1 /dev | grep -F -x -q "${pair}B"',
            'ls -1 "$dev" | grep -F -x -q "${pair}B"'))
        self.assertNotEqual(self.invoke(hook=old_hook).returncode, 0)
        self.assertTrue((self.host_dev / (PREFIX + "-consoleB")).exists())
        self.assertFalse((self.root / "dev" / (PREFIX + "-consoleB")).exists())
        self.assertFalse(list(self.base.glob("*.pid")))
        # Discard the failed clone, then require the production hook to work
        # with exactly the same hidden-B model and exclusively host listings.
        for directory in (self.host_dev, self.root / "dev"):
            for path in directory.iterdir(): path.unlink()
        before = len(self.events())
        result = self.invoke()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        listings = [event for event in self.events()[before:] if event[0] == "ls"]
        self.assertEqual(listings, [["ls", "-1", "/dev"]] * 3)
        for kind in ("console", "deci"):
            self.assertTrue((self.host_dev / f"{PREFIX}-{kind}B").exists())
            self.assertFalse((self.root / "dev" / f"{PREFIX}-{kind}B").exists())

    def test_permanent_stale_pair_and_existing_aliases_fail_closed(self):
        stale = self.host_dev / (PREFIX + "-deciB")
        stale.touch()
        self.assertNotEqual(self.invoke().returncode, 0)
        self.assertEqual(self.events(), [["ls", "-1", "/dev"], ["sleep", "0.1"]] * 100
                         + [["ls", "-1", "/dev"]])
        stale.unlink()
        for node in NODES:
            with self.subTest(node=node):
                alias = self.root / "dev" / node
                alias.symlink_to("missing-target")
                before = self.events()
                self.assertNotEqual(self.invoke().returncode, 0)
                self.assertEqual(self.events(), before + [["ls", "-1", "/dev"]])
                self.assertEqual(os.readlink(alias), "missing-target")
                alias.unlink()

    def test_poststop_waits_for_devices_and_dying_jail_and_purges_entries(self):
        (self.base / "dying").touch()
        for kind in ("console", "deci"):
            for side in "AB": (self.host_dev / f"{PREFIX}-{kind}{side}").touch()
            (self.root / "dev" / f"{PREFIX}-{kind}A").symlink_to("/dev/null")
        result = self.invoke("release", STALE_RELEASE_AFTER="2", DYING_RELEASE_AFTER="4")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.base / "sleeps").read_text(), "4")
        self.assertFalse(list((self.root / "dev").iterdir()))
        # Every attempt refreshes devfs before observing host devices/jail.
        attempt = [["ls", "-1", str(self.root / "dev")],
                   ["ls", "-1", "/dev"], ["jls", "-d", "-j", "sony", "jid"]]
        self.assertEqual(self.events(), [["sysctl", "-n", "net.inet.tcp.msl"]]
                         + (attempt + [["sleep", "1"]]) * 4 + attempt)

    def test_poststop_timeout_tracks_msl_and_rounds_up(self):
        (self.base / "dying").touch()
        result = self.invoke("release", CONSOLE_MSL="1250")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("jail terminal release timed out", result.stderr)
        # 2 * 1250ms + 15s = 17.5s, rounded up to 18 one-second polls.
        self.assertEqual((self.base / "sleeps").read_text(), "18")
        self.assertEqual(self.events()[0], ["sysctl", "-n", "net.inet.tcp.msl"])
        self.assertEqual([x for x in self.events() if x[0] == "sleep"], [["sleep", "1"]] * 18)

    def test_poststop_msl_fallback_is_30000_milliseconds(self):
        (self.base / "dying").touch()
        for env in ({"FAIL_SYSCTL": "1"}, {"CONSOLE_MSL": "invalid"}):
            with self.subTest(env=env):
                (self.base / "sleeps").unlink(missing_ok=True)
                result = self.invoke("release", **env)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("jail terminal release timed out", result.stderr)
                self.assertEqual((self.base / "sleeps").read_text(), "75")

    def test_poststop_cleanup_proceeds_when_devfs_refresh_fails(self):
        (self.root / "dev").rmdir()  # jail -C can run after the mount is gone.
        (self.base / "dying").touch()
        result = self.invoke("release", FAIL_REFRESH="1", DYING_RELEASE_AFTER="2")
        self.assertEqual(result.returncode, 0, result.stderr)
        attempt = [["ls", "-1", str(self.root / "dev")],
                   ["ls", "-1", "/dev"], ["jls", "-d", "-j", "sony", "jid"]]
        self.assertEqual(self.events(), [["sysctl", "-n", "net.inet.tcp.msl"]]
                         + (attempt + [["sleep", "1"]]) * 2 + attempt)


class Integration(unittest.TestCase):
    def test_rules_hook_installation_and_contract_anchor(self):
        import contracts
        rules = (REPO / "config/devfs.orbis.rules").read_text().splitlines()
        self.assertEqual([x for x in rules if x.startswith("add path console")],
                         ["add path console unhide", "add path console type tty hide"])
        # B is hidden by the persistent ruleset, including after applyset.
        self.assertFalse(any(x.startswith("add path nmdm") and "B" in x and "unhide" in x
                             for x in rules))
        import re
        measured = (REPO / "tests/experiments/t2_dev_list.expected").read_text()
        for kind, node in (("console", "console"), ("deci", "deci_stdout")):
            mode = int(re.search(rf"/dev/{node} mode (0x[0-9a-f]+)", measured)[1], 16) & 0o777
            self.assertIn(f"add path {PREFIX}-{kind}A mode {mode:04o} unhide", rules)
        conf = (REPO / "tools/build/jail.conf").read_text()
        self.assertIn('exec.created = "/bin/sh /etc/orbis-console start sony /jails/sony"', conf)
        self.assertIn('exec.prestop = "/bin/sh /etc/orbis-console stop sony /jails/sony"', conf)
        self.assertIn('exec.poststop = "/bin/sh /etc/orbis-console release sony /jails/sony"', conf)
        self.assertIn("exec.timeout = 120;", conf)
        self.assertIn('"$REPO/tools/build/orbis-console.sh"',
                      (REPO / "tools/build/mkimage.sh").read_text())
        records = tomllib.loads((REPO / "contracts/orbis/devices.toml").read_text())["device"]
        record = next(d for d in records if d["name"] == "jail_terminal")
        contracts.check_test("jail_terminal", record["test"], str(REPO))
        self.assertEqual(set(record["paths"]), {"/dev/" + x for x in NODES})

    def test_native_probe_builds(self):
        import build
        cc = os.environ.get("CC") or shutil.which("clang")
        lld = shutil.which("ld.lld") or "/opt/homebrew/opt/lld/bin/ld.lld"
        with tempfile.TemporaryDirectory(prefix="orbis-console-image-") as tmp:
            build.build_native(cc, lld, "console_native", [str(Path(build.IMAGES, x))
                               for x in ("native_crt.S", "console_native.c")], tmp)

    def test_guest_commands_are_valid_shell_and_require_all_evidence(self):
        import run
        plan = run.make_plan({"self": {"refused": {}}}, {"setup", "console"})
        commands = [c[0] for c in plan.commands if c[3] == "console"]
        self.assertEqual(len(commands), 3)
        self.assertIn("service jail restart sony;", commands[-1])
        self.assertTrue(commands[-1].startswith("jls -j sony jid;"))
        for command in commands:
            subprocess.run(["/bin/sh", "-n"], input=command, text=True, check=True)
        from unittest.mock import Mock
        r = Mock()
        r.selected = None
        r.group.side_effect = lambda name: name == "console"
        r.sh.return_value = ""
        run.guest_checks(r, {"self": {"refused": {}}})
        self.assertTrue(all(not c.args[1] for c in r.check.call_args_list))

        good = ["console-rc=0\nconsole-log-polls=0\nOP-CONSOLE-OUT\nOP-CONSOLE-ERR\n"
                "OP-CONSOLE-TTY\nconsole opens, writes and TIOCSCTTY: ok\n"
                "deci read blocked without job-control stop: ok\nconsole-read-rc=0\n"
                "console-survive-rc=0\ndeci stdio survives console leader exit: ok\n"
                "OP-DECI-BEFORE-LEADER-EXIT\n"
                "OP-DECI-AFTER-LEADER-EXIT\nOP-DECI-ERR-AFTER-LEADER-EXIT\n",
                "console-distinct-rc=0\nconsole-applyset-rc=0\nconsole-links-rc=0\n"
                "console-covered-host-hidden-rc=0\nconsole-restore-rc=0\n",
                "console-stop-rc=0\nconsole-release-polls=0\nconsole-release-rc=0\n"
                "console-before-restart-rc=0\nconsole-before-stop-pairs-rc=0\n"
                "console-before-stop-mounts-rc=0\nconsole-shutdown-ready-polls=0\n"
                "console-unmount-rc=0\nconsole-shutdown-output-rc=0\nconsole-shutdown-writer-rc=0\n"
                "console-restart-rc=0\nconsole-restarted-node-rc=0\n"
                "console-start-rc=0\nconsole-restored-node-rc=0\n"]
        def verdict(outputs):
            r = Mock()
            r.selected = None
            r.group.side_effect = lambda name: name == "console"
            r.sh.side_effect = outputs
            run.guest_checks(r, {"self": {"refused": {}}})
            return all(c.args[1] for c in r.check.call_args_list)
        self.assertTrue(verdict(good))
        for index, output in enumerate(good):
            for line in output.splitlines(keepends=True):
                changed = good.copy()
                changed[index] = output.replace(line, "")
                self.assertFalse(verdict(changed), line)


if __name__ == "__main__":
    unittest.main()
