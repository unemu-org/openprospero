"""Host checks for the VNET guest harness; no privileged tools or VM are run.

Doubles exercise failure handling and namespace selection. The actual ioctl,
interface and lifecycle claims require the FreeBSD guest group `vnet`.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

import build
import run
import contracts

REPO = Path(__file__).resolve().parents[2]
SCRIPT = REPO / "tests/orbis/vnet_guest.sh"
SOURCE = REPO / "tests/orbis/images/vnet.c"

DOUBLE = r'''#!/usr/bin/env python3
import json, os, pathlib, sys, time
base = pathlib.Path(os.environ["VNET_DOUBLE"])
cmd, args = pathlib.Path(sys.argv[0]).name, sys.argv[1:]
with (base / "calls").open("a") as f: f.write(json.dumps([cmd, *args]) + "\n")
def option(name): return os.environ.get(name)
if cmd == "ifconfig":
    assert args == ["-a"], "host interface configuration is forbidden"
    count = base / "snapshots"
    n = int(count.read_text()) + 1 if count.exists() else 1
    count.write_text(str(n))
    if option("FAIL_SNAPSHOT"): sys.exit(1)
    print("lo0: host loopback")
    print("vtnet0: inet " + ("192.0.2.2" if n > 1 and option("HOST_CHANGED") else "192.0.2.1"))
elif cmd == "netstat":
    assert args[:2] == ["-rn", "-f"] and args[2] in ("inet", "inet6")
    if option("FAIL_ROUTES"): sys.exit(1)
    after = (base / "recreated").exists()
    print("route " + ("changed" if after and option("ROUTES_CHANGED") == args[2] else "stable"))
elif cmd == "nc":
    if args == ["-l", "-k", "127.0.0.1", "49334"]:
        while True: time.sleep(1)
    assert args == ["-z", "-w", "1", "127.0.0.1", "49334"]
    sys.exit(1 if option("NO_LISTENER") else 0)
elif cmd == "mount":
    assert args == ["-p"] and (base / "stopped").exists()
    print("/dev/gpt/rootfs / ufs rw 0 0")
    if option("STALE_MOUNT") is not None:
        print("/ /jails/sony" + option("STALE_MOUNT") + " nullfs rw 0 0")
elif cmd == "jexec":
    assert args[0] == "sony"
    assert not (base / "stopped").exists(), "probe ran with no jail"
    args = args[1:]
    if args == ["sysctl", "-n", "security.jail.vnet"]:
        print("0" if option("NO_VNET") else "1")
    elif args == ["ifconfig", "-l"]:
        if option("FAIL_ENUM"): sys.exit(1)
        print(option("INTERFACES") if option("INTERFACES") is not None else "lo0")
    elif args == ["ifconfig", "lo0"]:
        print("lo0: flags=8049<UP,LOOPBACK,RUNNING,MULTICAST>")
        if not option("NO_INET4"): print("    inet 127.0.0.1 netmask 0xff000000")
        if not option("NO_INET6"): print("    inet6 ::1 prefixlen 128")
    elif args == ["ifconfig", "eth0"]:
        print("eth0: flags=8802<BROADCAST,SIMPLEX,MULTICAST>")
        print("    status: " + ("active" if option("CARRIER") else "no carrier"))
    elif args == ["nc", "-z", "-w", "1", "127.0.0.1", "49334"]:
        sys.exit(int(option("JAIL_CONNECT_STATUS") or "1"))
    else:
        assert args in (["/root/orbis/vnet"], ["/root/orbis/vnet_native"])
        if option("FAIL_PROBE") == pathlib.Path(args[0]).name: sys.exit(2)
        phase = "after" if (base / "recreated").exists() else "before"
        if option("SILENT_PROBE") == phase + "-" + pathlib.Path(args[0]).name: sys.exit(0)
        print(os.environ["VNET_ANCHORS"])
elif cmd == "timeout":
    foreground = args[:1] == ["-f"]
    args = args[foreground:]
    assert args[:2] == ["-k", "2"] and args[2] in ("5", "15", "120", "240")
    # jail -c leaves the console drains running; only -f stops reaping them.
    assert foreground == (pathlib.Path(args[3]).name == "orbis-jail" and args[4] == "-c")
    os.execvp(args[3], args[3:])
elif cmd == "orbis-jail":
    assert args[1] == "sony"
    if args[0] == "-r":
        if option("FAIL_STOP"): sys.exit(1)
        (base / "stopped").touch()
    else:
        assert args[0] == "-c"
        if option("FAIL_START"): sys.exit(1)
        (base / "stopped").unlink()
        (base / "recreated").touch()
elif cmd == "jls":
    assert args == ["-d", "-j", "sony", "jid"]
    sys.exit(0 if option("DYING_JAIL") else 1)
else: raise AssertionError(cmd)
'''


class GuestScript(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="vnet-host-")
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name)
        binpath = self.base / "bin"
        binpath.mkdir()
        for name in ("ifconfig", "jexec", "timeout", "orbis-jail", "jls", "mount", "netstat", "nc"):
            command = binpath / name
            command.write_text(DOUBLE.replace("#!/usr/bin/env python3", "#!" + sys.executable))
            command.chmod(0o755)
        self.script = self.base / "vnet_guest.sh"
        self.script.write_text(SCRIPT.read_text().replace("/etc/orbis-jail", str(binpath / "orbis-jail")))
        self.env = dict(os.environ, PATH=f"{binpath}:{os.environ['PATH']}",
                        VNET_DOUBLE=str(self.base), VNET_ANCHORS="\n".join(
                            "ok   " + name for name in contracts.check_names(str(SOURCE), SOURCE.read_text())))

    def invoke(self, **env):
        return subprocess.run(["/bin/sh", str(self.script)], capture_output=True, text=True,
                              env=dict(self.env, **env), timeout=15)

    def test_success_checks_each_personality_before_and_after_recreation(self):
        result = self.invoke()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("vnet: isolated loopback restored; host unchanged", result.stdout)
        self.assertTrue(run.vnet_ok(result.stdout + "vnet-rc=0\n"), result.stdout)
        calls = [json.loads(line) for line in (self.base / "calls").read_text().splitlines()]
        for image in ("vnet", "vnet_native"):
            self.assertEqual(calls.count(["jexec", "sony", "/root/orbis/" + image]), 2)
        self.assertEqual(calls.count(["ifconfig", "-a"]), 2)
        self.assertEqual(calls.count(["netstat", "-rn", "-f", "inet"]), 2)
        self.assertEqual(calls.count(["netstat", "-rn", "-f", "inet6"]), 2)
        self.assertEqual(calls.count(["jexec", "sony", "nc", "-z", "-w", "1", "127.0.0.1", "49334"]), 2)
        self.assertLess(calls.index(["orbis-jail", "-r", "sony"]), calls.index(["mount", "-p"]))
        self.assertLess(calls.index(["mount", "-p"]), calls.index(["orbis-jail", "-c", "sony"]))

    def test_missing_interfaces_addresses_vnet_or_lifecycle_fail(self):
        for env in ({"INTERFACES": ""}, {"INTERFACES": "lo0 vtnet0"}, {"FAIL_ENUM": "1"},
                    {"NO_VNET": "1"}, {"NO_INET4": "1"}, {"NO_INET6": "1"},
                    {"FAIL_STOP": "1"}, {"DYING_JAIL": "1"}, {"FAIL_START": "1"},
                    {"FAIL_SNAPSHOT": "1"}, {"HOST_CHANGED": "1"},
                    {"FAIL_PROBE": "vnet"}, {"FAIL_PROBE": "vnet_native"},
                    {"FAIL_ROUTES": "1"}, {"ROUTES_CHANGED": "inet"}, {"ROUTES_CHANGED": "inet6"},
                    {"STALE_MOUNT": ""}, {"STALE_MOUNT": "/dev"}, {"STALE_MOUNT": "/fixture"},
                    {"JAIL_CONNECT_STATUS": "0"}, {"JAIL_CONNECT_STATUS": "124"},
                    {"JAIL_CONNECT_STATUS": "127"},
                    {"INTERFACES": "lo0 eth0", "CARRIER": "1"}):
            with self.subTest(env):
                (self.base / "stopped").unlink(missing_ok=True)
                (self.base / "recreated").unlink(missing_ok=True)
                (self.base / "snapshots").unlink(missing_ok=True)
                result = self.invoke(**env)
                self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertNotIn("vnet: isolated loopback restored; host unchanged", result.stdout)

    def test_cableless_wired_interface_is_allowed(self):
        result = self.invoke(INTERFACES="lo0 eth0")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_silent_success_in_any_probe_is_rejected_by_result_oracle(self):
        for phase in ("before", "after"):
            for image in ("vnet_native", "vnet"):
                with self.subTest(phase=phase, image=image):
                    for name in ("stopped", "recreated", "snapshots"):
                        (self.base / name).unlink(missing_ok=True)
                    result = self.invoke(SILENT_PROBE=f"{phase}-{image}")
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertFalse(run.vnet_ok(result.stdout + "vnet-rc=0\n"))


class Integration(unittest.TestCase):
    def test_ioctl_layouts_match_freebsd_headers(self):
        src = Path(os.environ.get("FREEBSD_SRC", Path.home() / "src/orbkit-dev/freebsd-src")) / "sys"
        cc = os.environ.get("CC") or shutil.which("clang")
        if not cc or not src.is_dir():
            self.skipTest("requires clang and pinned FreeBSD headers")
        with tempfile.TemporaryDirectory(prefix="vnet-layout-") as tmp:
            root = Path(tmp)
            (root / "machine").symlink_to(src / "amd64/include", target_is_directory=True)
            (root / "x86").symlink_to(src / "x86/include", target_is_directory=True)
            test = root / "layout.c"
            test.write_text('''#include <sys/param.h>
#include <sys/socket.h>
#include <sys/sockio.h>
#include <net/if.h>
#include <netinet/in.h>
#include <netinet6/in6_var.h>
''' + '#include "' + str(SOURCE) + '"\n' + '''
_Static_assert(sizeof(struct oin6_aliasreq)==sizeof(struct alias6_old), "old size");
_Static_assert(sizeof(struct in6_aliasreq)==sizeof(struct alias6), "new size");
_Static_assert(__builtin_offsetof(struct oin6_aliasreq, ifra_lifetime)==
    __builtin_offsetof(struct alias6_old, lifetime), "lifetime offset");
_Static_assert(__builtin_offsetof(struct sockaddr_in6, sin6_addr)==
    __builtin_offsetof(struct addr6, addr), "address offset");
_Static_assert(OSIOCAIFADDR_IN6==0x8080691aUL, "old ioctl");
_Static_assert(SIOCAIFADDR_IN6==0x8088691bUL, "new ioctl");
_Static_assert(sizeof(struct in6_ifreq)==sizeof(struct ifreq6), "query size");
_Static_assert(__builtin_offsetof(struct in6_ifreq, ifr_ifru)==
    __builtin_offsetof(struct ifreq6, data), "query offset");
_Static_assert(SIOCGIFADDR_IN6==0xc1206921UL, "query ioctl");
_Static_assert(SIOCDIFADDR_IN6==0x81206919UL, "delete ioctl");
''')
            result = subprocess.run([cc, "-target", "x86_64-unknown-freebsd15", "-ffreestanding",
                "-fsyntax-only", "-std=gnu11", "-nostdinc", "-I", tmp, "-I", str(src),
                "-I", str(src.parent / "include"), str(test)], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_real_plan_includes_bounded_harness_and_both_images_build(self):
        plan = run.make_plan({"self": {"refused": {}}}, {"setup", "vnet"})
        commands = [command for command in plan.commands if command[3] == "vnet"]
        self.assertEqual(len(commands), 1)
        self.assertEqual(commands[0][1], 300)
        subprocess.run(["/bin/sh", "-n", str(SCRIPT)], check=True)
        cc = os.environ.get("CC") or shutil.which("clang")
        lld = shutil.which("ld.lld") or "/opt/homebrew/opt/lld/bin/ld.lld"
        with tempfile.TemporaryDirectory(prefix="vnet-images-") as tmp:
            build.build_image(cc, lld, "vnet", [str(SOURCE.parent / name)
                              for name in ("sce_crt.S", "vnet.c")], tmp)
            build.build_native(cc, lld, "vnet_native", [str(SOURCE.parent / name)
                               for name in ("native_crt.S", "vnet_native.c")], tmp)

    def test_guest_oracle_requires_every_anchor_status_and_isolation_marker(self):
        from unittest.mock import Mock
        anchors = "\n".join("ok   " + name for name in contracts.check_names(str(SOURCE), SOURCE.read_text()))
        marker = "vnet: isolated loopback restored; host unchanged"
        stopped = "vnet: stopped jail has no remaining mounts"
        labels = [f"vnet-{phase}-{personality}" for phase in ("before", "after")
                  for personality in ("native", "orbis")]
        good = "".join(f"{label}-begin\n{anchors}\n{label}-rc=0\n{label}-end\n" for label in labels)
        good += f"{stopped}\n{marker}\nvnet-rc=0\n"
        for label in labels:
            with self.subTest(silent=label):
                # Three complete runs cannot mask one successful but silent run.
                silent = good.replace(f"{label}-begin\n{anchors}", f"{label}-begin")
                self.assertFalse(run.vnet_ok(silent))
                self.assertFalse(run.vnet_ok(good.replace(f"{label}-rc=0", f"{label}-rc=1")))
                self.assertFalse(run.vnet_ok(good.replace(f"{label}-end", "")))
        for out, expected in ((good, True), (good.replace("vnet-rc=0", "vnet-rc=1"), False),
                              (good.replace(marker, ""), False), (good.replace(stopped, ""), False),
                              (good + "FAIL ioctl\n", False),
                              (good.split("\n", 1)[1], False), ("", False)):
            with self.subTest(out=out):
                runner = Mock()
                runner.selected = None
                runner.group.side_effect = lambda name: name == "vnet"
                runner.sh.return_value = out
                run.guest_checks(runner, {"self": {"refused": {}}})
                self.assertEqual(runner.check.call_count, 1)
                self.assertIs(runner.check.call_args.args[1], expected)


if __name__ == "__main__":
    unittest.main()
